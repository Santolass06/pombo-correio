//! Ponte entre a interface e a camada de rede.
//!
//! **Os bytes dos ficheiros nunca passam por aqui.** O IPC do Tauri serializa
//! tudo para JSON e colapsa com cargas grandes; um ficheiro de 4 GB a atravessar
//! esta fronteira seria 4 GB de texto. O Rust é dono do ficheiro do princípio ao
//! fim, e para a WebView só vão acontecimentos: nomes, tamanhos, contagens.
//!
//! Esta regra é arquitetural, não uma otimização.

use std::sync::Arc;

mod familia;

use pombo_correio_core::identity::{Identity, PublicIdentity};
use pombo_correio_rede::{
    Cancelar, Cancelaveis, Evento, Metricas, descoberta,
    aceites::Aceites,
    destinos::{Destinos, PorConfirmar},
    enviar::{self, PorAceitar},
    nome, receber, troca,
};
use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager};

/// Nome do acontecimento na WebView. Um só canal: a interface junta envios e
/// receções no mesmo painel.
const CANAL: &str = "pombo";

use pombo_correio_rede::PORTA_PADRAO as PORTA;

struct Estado {
    eu: Identity,
    /// Sinais de cancelamento de tudo o que está a decorrer. Partilhado com o
    /// servidor de receção, que é quem ouve os avisos do outro lado.
    cancelaveis: Cancelaveis,
    /// O sinal de cada envio a decorrer, pela chave do cartão.
    envios: std::sync::Mutex<std::collections::HashMap<String, Cancelar>>,
    /// Registo de métricas, partilhado com o servidor e com cada envio.
    metricas: Metricas,
    rececao: EstadoDaRececao,
    /// Para quem já se confirmou o número de segurança.
    destinos: Arc<Destinos>,
    /// Envios parados à espera de uma pessoa.
    esperas: std::sync::Mutex<Esperas>,
    /// De quem este aparelho recebe.
    aceites: Arc<Aceites>,
    /// Aparelhos que quiseram enviar e esperam que a pessoa decida.
    pedidos: Pedidos,
}

/// Mais pedidos de aceitação à espera do que isto, e os seguintes ignoram-se até
/// a pessoa decidir alguns: um aparelho estranho na rede não enche a janela.
const MAXIMO_DE_PEDIDOS: usize = 32;

/// Pela impressão digital em hexadecimal: um pedido por aparelho, por muito que
/// ele insista. Guarda-se o aviso dado à janela, para o repetir se ela
/// recarregar.
type Pedidos = Arc<std::sync::Mutex<std::collections::HashMap<String, (PublicIdentity, ParaInterface)>>>;

/// Envios parados à espera de uma pessoa — de quem envia comparar o número do
/// destino, ou de o destino aceitar este aparelho —, **um por destino**: dois
/// envios para o mesmo destino desconhecido dão um só cartão, e confirmá-lo
/// retoma os dois. Ficam com os ficheiros já escolhidos (no Android não se volta
/// a abrir o seletor) e com o aviso dado à janela, para o repetir se ela
/// recarregar.
#[derive(Default)]
struct Esperas {
    /// Impressão digital do destino → espera.
    por_destino: std::collections::HashMap<String, Espera>,
}

struct Espera {
    chave: String,
    fontes: Vec<Box<dyn pombo_correio_rede::Fonte>>,
    endereco: std::net::SocketAddr,
    aviso: ParaInterface,
}

/// Porque é que um envio parou à espera de uma pessoa.
enum Motivo<'a> {
    Confirmar(&'a PorConfirmar),
    Aceitacao(&'a PorAceitar),
}

impl Motivo<'_> {
    fn de<'e>(e: &'e (dyn std::error::Error + Send + Sync + 'static)) -> Option<Motivo<'e>> {
        e.downcast_ref::<PorConfirmar>()
            .map(Motivo::Confirmar)
            .or_else(|| e.downcast_ref::<PorAceitar>().map(Motivo::Aceitacao))
    }

    fn destino(&self) -> &PublicIdentity {
        match self {
            Motivo::Confirmar(p) => &p.quem,
            Motivo::Aceitacao(p) => &p.destino,
        }
    }

    fn aviso(&self, chave: &str, eu: &PublicIdentity) -> ParaInterface {
        match self {
            Motivo::Confirmar(p) => ParaInterface::PorConfirmar {
                chave: chave.into(),
                nome: mostravel(&p.quem.label),
                numero_seguranca: p.quem.safety_number(),
                mudou: p.mudou,
            },
            Motivo::Aceitacao(p) => ParaInterface::AEsperaDeAceitacao {
                chave: chave.into(),
                nome: mostravel(&p.destino.label),
                meu_numero: eu.safety_number(),
            },
        }
    }
}

impl Esperas {
    /// Põe `fontes` à espera, juntas às que já esperassem pelo mesmo destino.
    /// Devolve o aviso a dar à janela: o motivo pode ter mudado (comparado o
    /// número, falta agora ser aceite), mas a chave fica a mesma.
    fn guardar(
        &mut self,
        motivo: &Motivo,
        eu: &PublicIdentity,
        fontes: Vec<Box<dyn pombo_correio_rede::Fonte>>,
        endereco: std::net::SocketAddr,
    ) -> ParaInterface {
        let impressao = pombo_correio_rede::aceites::impressao(motivo.destino());
        let espera = self.por_destino.entry(impressao.clone()).or_insert_with(|| Espera {
            chave: format!("espera-{impressao}"),
            fontes: Vec::new(),
            endereco,
            aviso: ParaInterface::Rececao(Rececao::AArrancar),
        });
        espera.fontes.extend(fontes);
        espera.endereco = endereco;
        espera.aviso = motivo.aviso(&espera.chave, eu);
        espera.aviso.clone()
    }

    /// Tira a espera desta chave, com todos os ficheiros.
    fn tirar(&mut self, chave: &str) -> Option<Espera> {
        let impressao = self.por_destino.iter().find(|(_, e)| e.chave == chave)?.0.clone();
        self.por_destino.remove(&impressao)
    }

    fn avisos(&self) -> impl Iterator<Item = ParaInterface> + '_ {
        self.por_destino.values().map(|e| e.aviso.clone())
    }
}

/// Como está a receção. Guarda-se, e não só se anuncia: o servidor arranca com a
/// aplicação, muitas vezes antes de a janela estar a ouvir.
#[derive(Serialize, Clone, Default, Debug, PartialEq)]
#[serde(tag = "estado", rename_all = "snake_case")]
enum Rececao {
    #[default]
    AArrancar,
    AEscuta { porta: u16, anunciado: bool },
    Falhou { erro: String },
}

type EstadoDaRececao = Arc<std::sync::Mutex<Rececao>>;

/// Guarda o novo estado e devolve o aviso a dar à janela.
fn anotar(guardado: &EstadoDaRececao, novo: Rececao) -> ParaInterface {
    *guardado.lock().unwrap() = novo.clone();
    ParaInterface::Rececao(novo)
}

#[tauri::command]
fn estado_da_rececao(estado: tauri::State<'_, Estado>) -> Rececao {
    estado.rececao.lock().unwrap().clone()
}

/// Como a interface vê este dispositivo.
#[derive(Serialize)]
struct Eu {
    nome: String,
    numero_seguranca: String,
}

/// Como a interface vê um dispositivo encontrado na rede.
///
/// Também volta para cá tal e qual quando se envia: é o que permite aproveitar
/// o endereço já descoberto em vez de o procurar de novo.
#[derive(Serialize, Deserialize)]
pub(crate) struct Vizinho {
    nome: String,
    endereco: String,
    impressao: Option<String>,
}

/// Cópia da identidade, para levar a uma tarefa em segundo plano.
///
#[tauri::command]
fn identidade(estado: tauri::State<'_, Estado>) -> Eu {
    Eu {
        nome: estado.eu.label.clone(),
        numero_seguranca: estado.eu.public().safety_number(),
    }
}

/// Procura na rede local. Demora alguns segundos, por isso sai da thread da
/// interface — senão a janela congelava enquanto procura.
#[tauri::command]
async fn dispositivos(estado: tauri::State<'_, Estado>) -> Result<Vec<Vizinho>, String> {
    // Sem a própria impressão digital não se filtra o próprio dispositivo, que
    // também se anuncia na rede.
    let fp = descoberta::impressao_curta(&estado.eu.public());
    tokio::task::spawn_blocking(move || {
        descoberta::procurar(std::time::Duration::from_secs(3), Some(&fp))
    })
        .await
        .map_err(|e| e.to_string())?
        .map(|v| {
            v.into_iter()
                .map(|d| Vizinho {
                    nome: d.nome,
                    endereco: d.endereco.to_string(),
                    impressao: d.impressao,
                })
                .collect()
        })
        .map_err(|e| e.to_string())
}

/// Para onde enviar, partindo do que a interface já tinha na lista.
///
/// O endereço vem como dica e confirma-se num instante; só se não servir é que
/// se procura. Sem isto pagava-se a janela inteira da descoberta antes de cada
/// envio — e no Android antes mesmo de o seletor de ficheiros abrir.
pub(crate) async fn endereco_de(app: &tauri::AppHandle, destino: &Vizinho) -> Result<std::net::SocketAddr, String> {
    let fp = descoberta::impressao_curta(&app.state::<Estado>().eu.public());
    descoberta::resolver_com_dica(
        destino.endereco.parse().ok(),
        &destino.nome,
        destino.impressao.as_deref(),
        PORTA,
        Some(&fp),
    )
    .await
    .map_err(|e| e.to_string())
}

/// O que dizer quando o Android vai alterar algum destes ficheiros: sem a
/// permissão de localização de multimédia, apaga as coordenadas das fotos e dos
/// vídeos que a app lê.
///
/// Compilado em toda a parte para a regra ter teste onde é cómodo corrê-lo.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn alerta_de_localizacao(sem_permissao: bool, nomes: &[String]) -> Option<String> {
    const MULTIMEDIA: &[&str] = &[
        "jpg", "jpeg", "png", "webp", "heic", "heif", "avif", "tif", "tiff", "dng", "mp4", "m4v",
        "mov", "3gp", "mkv", "webm",
    ];
    let afetado = nomes.iter().any(|n| {
        std::path::Path::new(n)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| MULTIMEDIA.iter().any(|m| e.eq_ignore_ascii_case(m)))
    });
    (sem_permissao && afetado).then(|| {
        "O Android vai retirar a localização destas fotos ou vídeos, por isso não chegam \
         iguais ao original. Para irem completos, permite «Fotos e vídeos» nas definições \
         da app e envia de novo."
            .into()
    })
}

/// Põe ficheiros a caminho do destino e devolve logo; o resto conta-se por
/// acontecimentos, para a interface não ficar presa à espera.
///
/// **Um de cada vez, de propósito:** em paralelo dividiriam a mesma rede e
/// acabariam todos mais tarde. Cada um leva o seu sinal de cancelamento, para o
/// botão de um não parar os outros.
///
/// Se o destino ainda não foi confirmado, nada sai: o envio fica pendente e a
/// janela recebe o número para comparar. `confirmar` é o número que a pessoa
/// disse ser igual; confere-se dentro do envio, com a identidade que o destino
/// apresentar então.
fn despachar(
    app: &tauri::AppHandle,
    fontes: Vec<Box<dyn pombo_correio_rede::Fonte>>,
    endereco: std::net::SocketAddr,
    confirmar: Option<String>,
) {
    let eu = app.state::<Estado>().eu.clone();
    let metricas = app.state::<Estado>().metricas.clone();
    let destinos = app.state::<Estado>().destinos.clone();
    let app = app.clone();

    #[cfg(target_os = "android")]
    {
        let sem_permissao = app
            .path()
            .app_data_dir()
            .is_ok_and(|d| d.join("sem-localizacao").exists());
        let nomes: Vec<String> = fontes.iter().map(|f| f.nome()).collect();
        if let Some(texto) = alerta_de_localizacao(sem_permissao, &nomes) {
            let _ = app.emit(CANAL, ParaInterface::Alerta { texto });
        }
    }

    tauri::async_runtime::spawn(async move {
        let visto: std::sync::Mutex<Option<PublicIdentity>> = Default::default();
        let porteiro = |quem: &PublicIdentity| {
            *visto.lock().unwrap() = Some(quem.clone());
            destinos.conferir(quem, confirmar.as_deref())
        };
        let mut enviou = false;
        let mut fila = fontes.into_iter();
        while let Some(fonte) = fila.next() {
            let cancelar: Cancelar = Default::default();
            let chave = chave_de_envio();
            let estado = app.state::<Estado>();
            estado.envios.lock().unwrap().insert(chave.clone(), cancelar.clone());
            let ouvinte = estado
                .cancelaveis
                .acompanhar_envio(cancelar.clone(), ouvinte_de_envio(app.clone(), chave.clone()));
            // A app corre servidor na PORTA, por isso quem recebe pode avisá-la
            // de um cancelamento por esse endereço.
            let envio = enviar::enviar_fonte(
                &eu,
                fonte.as_ref(),
                endereco,
                ouvinte.clone(),
                cancelar,
                &metricas,
                PORTA,
                &porteiro,
            )
            .await;
            app.state::<Estado>().envios.lock().unwrap().remove(&chave);
            match &envio {
                Err(e) if let Some(motivo) = Motivo::de(e.as_ref()) => {
                    // Este e os que vinham a seguir esperam pela pessoa.
                    let fontes = std::iter::once(fonte).chain(fila).collect();
                    let estado = app.state::<Estado>();
                    let aviso = estado.esperas.lock().unwrap().guardar(&motivo, &eu.public(), fontes, endereco);
                    let _ = app.emit(CANAL, aviso);
                    return;
                }
                // Só chega aqui um erro anterior ao envio propriamente dito —
                // ligar ou abrir a origem. A partir do aceite, o próprio
                // `enviar` fecha a transferência por evento.
                Err(e) => ouvinte(Evento::Falhou { id: String::new(), erro: e.to_string() }),
                Ok(d) => enviou |= *d == enviar::Desfecho::Enviado,
            }
        }
        // Depois dos envios, troca-se a lista da família (uma vez por lote).
        let quem = visto.lock().unwrap().clone();
        if enviou && let Some(quem) = quem {
            let estado = app.state::<familia::EstadoDaFamilia>();
            if let Err(e) = troca::trocar(&eu, &estado.familia, &estado.admin(), endereco, &quem).await {
                eprintln!("A troca da lista da família falhou: {e:#}");
            }
        }
    });
}

/// Envia um ficheiro escolhido pelo diálogo do desktop.
#[tauri::command]
async fn enviar_ficheiro(
    app: tauri::AppHandle,
    ficheiro: std::path::PathBuf,
    destino: Vizinho,
) -> Result<(), String> {
    let endereco = endereco_de(&app, &destino).await?;
    despachar(&app, vec![Box::new(pombo_correio_rede::FonteCaminho(ficheiro))], endereco, None);
    Ok(())
}

/// Tudo o que espera por uma pessoa: envios e pedidos de aceitação. A janela
/// pergunta ao arrancar, porque os avisos dados antes de ela ouvir (ou antes de
/// recarregar) perderam-se.
#[tauri::command]
fn pendencias(estado: tauri::State<'_, Estado>) -> Vec<ParaInterface> {
    todas_as_pendencias(&estado.esperas.lock().unwrap(), &estado.pedidos)
}

fn todas_as_pendencias(esperas: &Esperas, pedidos: &Pedidos) -> Vec<ParaInterface> {
    let mut todas: Vec<ParaInterface> = esperas.avisos().collect();
    todas.extend(pedidos.lock().unwrap().values().map(|(_, aviso)| aviso.clone()));
    todas
}

/// Retoma um envio que estava à espera. `numero`: o do destino, que a pessoa
/// disse ser igual ao que ele mostra; confere-se com a identidade que o destino
/// apresentar agora, não com a de antes. Sem número, só repete (o destino
/// entretanto aceitou este aparelho, espera-se).
#[tauri::command]
fn retomar_envio(app: tauri::AppHandle, chave: String, numero: Option<String>) -> Result<(), String> {
    let espera = app.state::<Estado>().esperas.lock().unwrap().tirar(&chave);
    let Some(Espera { fontes, endereco, .. }) = espera else {
        return Err("este envio já não está à espera".into());
    };
    despachar(&app, fontes, endereco, numero);
    Ok(())
}

/// A pessoa comparou o número e aceita o aparelho que quis enviar. Quem envia
/// tem de repetir.
#[tauri::command]
fn aceitar_aparelho(estado: tauri::State<'_, Estado>, impressao: String) -> Result<(), String> {
    aceitar_pedido(&estado.pedidos, &estado.aceites, &impressao)
}

/// O pedido só sai depois de a aceitação ficar gravada: se a gravação falhar,
/// continua à espera, e a janela pode voltar a tentar.
fn aceitar_pedido(pedidos: &Pedidos, aceites: &Aceites, impressao: &str) -> Result<(), String> {
    let Some((quem, _)) = pedidos.lock().unwrap().get(impressao).cloned() else {
        return Err("este pedido já não está à espera".into());
    };
    aceites.aceitar(&quem).map_err(|e| format!("{e:#}"))?;
    pedidos.lock().unwrap().remove(impressao);
    Ok(())
}

/// Não aceita, por agora. Se o aparelho voltar a tentar, volta a perguntar.
#[tauri::command]
fn recusar_aparelho(estado: tauri::State<'_, Estado>, impressao: String) {
    estado.pedidos.lock().unwrap().remove(&impressao);
}

/// Desiste de um envio que esperava por uma pessoa, com todos os ficheiros.
#[tauri::command]
fn desistir_do_envio(estado: tauri::State<'_, Estado>, chave: String) {
    estado.esperas.lock().unwrap().tirar(&chave);
}

/// Chave do cartão de um envio. Cada um tem a sua: o identificador de
/// transferência não distingue o mesmo ficheiro a ir para dois destinos.
fn chave_de_envio() -> String {
    static PROXIMO: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    format!("envio-{}", PROXIMO.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

/// Há no máximo uma receção por identificador, por isso ele basta para a chave.
const PREFIXO_RECECAO: &str = "rececao-";

/// Ouvinte de um envio: reencaminha para a WebView, com a chave dele.
fn ouvinte_de_envio(app: tauri::AppHandle, chave: String) -> pombo_correio_rede::Ouvinte {
    Arc::new(move |e: Evento| {
        let _ = app.emit(CANAL, para_interface(e, Some(&chave)));
    })
}

/// Origem de um ficheiro escolhido no Android — um URI `content://` que o
/// plugin resolve num `std::fs::File`. Reabre a cada chamada (o `enviar` lê a
/// origem duas vezes: manifesto e streaming).
#[cfg(target_os = "android")]
struct FonteAndroid {
    app: tauri::AppHandle,
    uri: tauri_plugin_android_fs::FsUri,
    nome: String,
}

#[cfg(target_os = "android")]
impl pombo_correio_rede::Fonte for FonteAndroid {
    fn nome(&self) -> String {
        self.nome.clone()
    }
    fn abrir(&self) -> std::io::Result<std::fs::File> {
        use tauri_plugin_android_fs::AndroidFsExt;
        self.app
            .android_fs()
            .open_file_readable(&self.uri)
            .map_err(std::io::Error::other)
    }
}

/// Envio a partir do Android: abre o seletor de ficheiros do sistema (que
/// devolve um `content://`), e envia. Comando separado do `enviar_ficheiro`
/// porque o Android não trabalha com caminhos.
#[tauri::command]
async fn enviar_android(app: tauri::AppHandle, destino: Vizinho) -> Result<(), String> {
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, destino);
        Err("só no Android".into())
    }
    #[cfg(target_os = "android")]
    {
        use tauri_plugin_android_fs::AndroidFsExt;

        // Antes do seletor, de propósito: se o destino já lá não estiver, mais
        // vale dizê-lo do que deixar escolher um ficheiro para nada. Custa
        // milissegundos enquanto a dica servir.
        let endereco = endereco_de(&app, &destino).await?;

        // O seletor é bloqueante (abre uma atividade e espera), por isso fora da
        // thread da interface.
        let app_sel = app.clone();
        let escolha = tokio::task::spawn_blocking(move || {
            let afs = app_sel.android_fs();
            let uri = afs
                .picker()
                .pick_file(None, &[], false)
                .map_err(|e| e.to_string())?;
            match uri {
                Some(uri) => {
                    let nome = afs.get_name(&uri).unwrap_or_else(|_| "ficheiro".into());
                    Ok::<_, String>(Some((uri, nome)))
                }
                None => Ok(None), // o utilizador cancelou o seletor
            }
        })
        .await
        .map_err(|e| e.to_string())??;

        let Some((uri, nome)) = escolha else {
            return Ok(()); // cancelado, sem erro
        };

        despachar(&app, vec![Box::new(FonteAndroid { app: app.clone(), uri, nome })], endereco, None);
        Ok(())
    }
}

/// Um ficheiro que outra app partilhou para cá, à espera de destino.
#[derive(Serialize, Deserialize, Clone)]
struct Partilhado {
    uri: String,
    nome: String,
}

/// Só `content://`: um `file://` seria aberto com as permissões desta app, e
/// há um que leva à identidade.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn partilhavel(uri: &str) -> bool {
    uri.starts_with("content://")
}

/// Lê e **apaga** a lista de URIs que a `MainActivity` deixou em disco.
///
/// Apagar não é limpeza, é correção: a permissão de leitura de um `content://`
/// partilhado morre com a atividade que o recebeu, por isso entregar o mesmo URI
/// uma segunda vez seria entregar uma coisa que já não abre.
///
/// Fora do Android só o teste lhe pega — não há folha de partilha em mais lado
/// nenhum — mas fica compilada em toda a parte para a regra "consome uma vez"
/// ter teste onde é cómodo corrê-lo.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn consumir_pendentes(caminho: &std::path::Path) -> Vec<String> {
    let Ok(texto) = std::fs::read_to_string(caminho) else {
        return Vec::new();
    };
    let _ = std::fs::remove_file(caminho);
    texto
        .lines()
        .map(str::trim)
        .filter(|l| partilhavel(l))
        .map(str::to_string)
        .collect()
}

/// O que outra app partilhou para cá desde a última vez que se perguntou.
///
/// A interface pergunta ao montar e sempre que a janela volta a ficar visível —
/// é por aí que entra uma partilha com a app já aberta.
#[tauri::command]
fn partilha_pendente(app: tauri::AppHandle) -> Vec<Partilhado> {
    #[cfg(not(target_os = "android"))]
    {
        // Só o Android tem folha de partilha; no desktop não há nada à espera.
        let _ = app;
        Vec::new()
    }
    #[cfg(target_os = "android")]
    {
        use tauri_plugin_android_fs::{AndroidFsExt, FsUri};

        let Ok(dados) = app.path().app_data_dir() else {
            return Vec::new();
        };
        let afs = app.android_fs();
        consumir_pendentes(&dados.join("partilha-pendente"))
            .into_iter()
            .map(|uri| {
                let nome = afs
                    .get_name(&FsUri::from_uri(uri.clone()))
                    .unwrap_or_else(|_| "ficheiro".into());
                Partilhado { uri, nome }
            })
            .collect()
    }
}

/// Envia o que outra app partilhou para cá.
///
/// Os URIs vêm da interface, e não do disco: o ficheiro já foi consumido em
/// `partilha_pendente`, de propósito.
#[tauri::command]
async fn enviar_partilhados(
    app: tauri::AppHandle,
    destino: Vizinho,
    ficheiros: Vec<Partilhado>,
) -> Result<(), String> {
    #[cfg(not(target_os = "android"))]
    {
        let _ = (app, destino, ficheiros);
        Err("só no Android".into())
    }
    #[cfg(target_os = "android")]
    {
        if ficheiros.is_empty() {
            return Ok(());
        }
        if !ficheiros.iter().all(|f| partilhavel(&f.uri)) {
            return Err("só se enviam ficheiros que outra app tenha partilhado".into());
        }
        let endereco = endereco_de(&app, &destino).await?;
        let fontes = ficheiros
            .into_iter()
            .map(|f| {
                Box::new(FonteAndroid {
                    app: app.clone(),
                    uri: tauri_plugin_android_fs::FsUri::from_uri(f.uri),
                    nome: f.nome,
                }) as Box<dyn pombo_correio_rede::Fonte>
            })
            .collect();
        despachar(&app, fontes, endereco, None);
        Ok(())
    }
}

/// Manda parar um envio a decorrer. Silencioso se já terminou — a interface
/// pode carregar em cancelar mesmo no instante em que a transferência acaba.
#[tauri::command]
fn cancelar(estado: tauri::State<'_, Estado>, chave: String) {
    if let Some(sinal) = estado.envios.lock().unwrap().get(&chave) {
        sinal.store(true, std::sync::atomic::Ordering::Relaxed);
    } else if let Some(id) = chave.strip_prefix(PREFIXO_RECECAO) {
        estado.cancelaveis.cancelar_rececao(id);
    }
}

/// Os acontecimentos do servidor de receção, prontos para a janela. O estado
/// fica guardado antes de seguir, para quem perguntar depois.
/// O aviso a dar à janela; `None` se o acontecimento não merece um.
fn do_recetor(
    guardado: &EstadoDaRececao,
    pedidos: &Pedidos,
    convites: &familia::Convites,
    e: Evento,
) -> Option<ParaInterface> {
    match e {
        Evento::Convite(ref c) => {
            familia::guardar_convite(convites, c.clone()).then(|| para_interface(e, None))
        }
        Evento::AEscutar { porta, anunciado } => {
            Some(anotar(guardado, Rececao::AEscuta { porta, anunciado }))
        }
        Evento::PorAceitar { ref de, .. } => {
            let impressao = pombo_correio_rede::aceites::impressao(de);
            let mut pedidos = pedidos.lock().unwrap();
            if pedidos.len() >= MAXIMO_DE_PEDIDOS && !pedidos.contains_key(&impressao) {
                return None;
            }
            let quem = de.clone();
            let aviso = para_interface(e, None);
            pedidos.insert(impressao, (quem, aviso.clone()));
            Some(aviso)
        }
        e => Some(para_interface(e, None)),
    }
}

use pombo_correio_rede::mostravel;

/// Os acontecimentos, na forma que a interface consome.
///
/// Tipo próprio em vez de serializar o [`Evento`] diretamente: a chave `tipo`
/// dá à interface um `switch` simples, e a fronteira fica documentada num sítio
/// só em vez de espalhada pelo TypeScript.
#[derive(Serialize, Clone)]
#[serde(tag = "tipo")]
enum ParaInterface {
    #[serde(rename = "rececao")]
    Rececao(Rececao),

    #[serde(rename = "oferta")]
    Oferta {
        chave: String,
        id: String,
        envio: bool,
        de: String,
        numero_seguranca: String,
        ficheiro: String,
        tamanho: u64,
        nome_anterior: Option<String>,
        retoma: u32,
        total: u32,
    },

    /// Um envio parou antes de sair: falta comparar o número do destino.
    #[serde(rename = "por_confirmar")]
    PorConfirmar {
        chave: String,
        nome: String,
        numero_seguranca: String,
        /// Já se confirmou um aparelho com este nome, mas com outra chave.
        mudou: bool,
    },

    /// Um envio parou antes de sair: o destino ainda não aceitou este aparelho.
    #[serde(rename = "a_espera_de_aceitacao")]
    AEsperaDeAceitacao {
        chave: String,
        nome: String,
        /// Para o outro lado comparar com o que lhe aparece no pedido.
        meu_numero: String,
    },

    /// Um aparelho por aceitar quis enviar para cá.
    #[serde(rename = "pedido")]
    Pedido {
        impressao: String,
        nome: String,
        numero_seguranca: String,
        ficheiro: String,
        tamanho: u64,
    },

    #[serde(rename = "destino")]
    Destino {
        nome: String,
        numero_seguranca: String,
    },

    #[serde(rename = "progresso")]
    Progresso {
        chave: String,
        feitos: u32,
        total: u32,
        bytes: u64,
        bytes_por_seg: f64,
    },

    #[serde(rename = "recebido")]
    Recebido { chave: String, caminho: String },

    #[serde(rename = "enviado")]
    Enviado { chave: String },

    #[serde(rename = "cancelado")]
    Cancelado { chave: String },

    #[serde(rename = "falhou")]
    Falhou { chave: String, erro: String },

    /// Chegou um convite para a família: a aba Família mostra-o.
    #[serde(rename = "convite")]
    Convite { nome: String },

    /// Fica à vista até a pessoa o fechar. Só o Android o emite.
    #[serde(rename = "alerta")]
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    Alerta { texto: String },
}

/// `envio` é a chave do cartão quando o acontecimento é de um envio; os outros
/// vêm do servidor de receção.
fn para_interface(e: Evento, envio: Option<&str>) -> ParaInterface {
    let chave = |id: &str| match envio {
        Some(chave) => chave.to_string(),
        None => format!("{PREFIXO_RECECAO}{id}"),
    };
    match e {
        Evento::AEscutar { porta, anunciado } => {
            ParaInterface::Rececao(Rececao::AEscuta { porta, anunciado })
        }
        Evento::Oferta {
            id,
            sessao: _,
            de,
            ficheiro,
            tamanho,
            nome_anterior,
            retoma,
            total,
        } => ParaInterface::Oferta {
            chave: chave(&id),
            id,
            envio: envio.is_some(),
            numero_seguranca: de.safety_number(),
            de: mostravel(&de.label),
            ficheiro: mostravel(&ficheiro),
            tamanho,
            nome_anterior: nome_anterior.as_deref().map(mostravel),
            retoma,
            total,
        },
        Evento::PorAceitar { de, ficheiro, tamanho } => ParaInterface::Pedido {
            impressao: pombo_correio_rede::aceites::impressao(&de),
            numero_seguranca: de.safety_number(),
            nome: mostravel(&de.label),
            ficheiro: mostravel(&ficheiro),
            tamanho,
        },
        Evento::Destino { quem } => ParaInterface::Destino {
            numero_seguranca: quem.safety_number(),
            nome: mostravel(&quem.label),
        },
        Evento::Progresso { id, feitos, total, bytes, bytes_por_seg } => ParaInterface::Progresso {
            chave: chave(&id),
            feitos,
            total,
            bytes,
            bytes_por_seg,
        },
        Evento::Recebido { id, caminho } => ParaInterface::Recebido {
            chave: chave(&id),
            caminho: caminho.display().to_string(),
        },
        Evento::Enviado { id } => ParaInterface::Enviado { chave: chave(&id) },
        Evento::Cancelado { id } => ParaInterface::Cancelado { chave: chave(&id) },
        Evento::Falhou { id, erro } => ParaInterface::Falhou { chave: chave(&id), erro },
        Evento::Convite(c) => ParaInterface::Convite { nome: mostravel(&c.de.label) },
    }
}

fn nome_do_dispositivo(dados: &std::path::Path) -> String {
    // No Android o nome que a pessoa reconhece é o das Definições
    // (`Settings.Global.device_name`, ex. "Tablet da sala"), não o modelo. Só é
    // acessível por código Android, por isso a MainActivity (Kotlin) lê-o e
    // escreve-o neste ficheiro antes de o Rust arrancar. Cai para o modelo se
    // ainda não estiver.
    #[cfg(target_os = "android")]
    if let Ok(nome) = std::fs::read_to_string(dados.join("nome-dispositivo"))
        && !nome.trim().is_empty()
    {
        return pombo_correio_rede::nome::limitar(&nome);
    }

    // Só o Android lê o nome da pasta de dados.
    #[cfg(not(target_os = "android"))]
    let _ = dados;

    nome::do_sistema()
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // No Android, o foreground service que mantém a app a receber em segundo
    // plano é um serviço Kotlin nativo (RecetorService), arrancado pela
    // MainActivity — não um plugin. A tentativa com o plugin de segundo plano
    // ficou registada no PLANO.md: a arquitetura headless dele exige símbolos
    // JNI que não temos, e rebentava o processo. O serviço nativo é simples e
    // fiável. O servidor de receção continua a correr no processo (no `setup`).
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_android_fs::init())
        .setup(|app| {
            let dados = app.path().app_data_dir()?;
            let eu = Identity::load_or_create(&dados.join("identidade"), nome_do_dispositivo(&dados))?;

            // O servidor arranca com a aplicação: ter a janela aberta é o que
            // significa estar disponível para receber. Pedir que se ligue algo à
            // parte seria a primeira coisa que alguém esqueceria.
            // Criado antes de o servidor arrancar, e não lido do `Estado`, que
            // só é registado a seguir.
            let rececao: EstadoDaRececao = Default::default();
            let pedidos: Pedidos = Default::default();
            let convites: familia::Convites = Default::default();
            let (guardado, janela, anotados, chegados) =
                (rececao.clone(), app.handle().clone(), pedidos.clone(), convites.clone());
            // Perder um acontecimento não pode derrubar uma transferência: se a
            // janela já fechou, não há para onde o enviar, e isso é normal.
            let ouvinte: pombo_correio_rede::Ouvinte = Arc::new(move |e| {
                if let Some(aviso) = do_recetor(&guardado, &anotados, &chegados, e) {
                    let _ = janela.emit(CANAL, aviso);
                }
            });
            let (guardado, janela) = (rececao.clone(), app.handle().clone());
            let recetor = eu.clone();
            let destino = dados.join("recebidos");
            let familia = Arc::new(pombo_correio_rede::familia::Familia::carregar(dados.join("familia.json")));
            // A janela mostra-o no topo (`familia_vista`); aqui fica para quem
            // corre a app pelo terminal.
            if let Some(problema) = familia.problema() {
                eprintln!("Atenção: {problema}.");
            }
            // Um aparelho de administração diz que está cá ao arrancar.
            let _ = familia.presenca(&dados.join("administracao"));
            app.manage(familia::EstadoDaFamilia::novo(familia.clone(), dados.clone(), convites));
            let familia_recetor = familia.clone();
            // As revogações chegam a quem está ligado sem esperar por uma
            // transferência.
            tauri::async_runtime::spawn(pombo_correio_rede::troca::trocar_periodicamente(
                eu.clone(),
                familia.clone(),
                dados.join("administracao"),
            ));
            let aceites = Arc::new(
                Aceites::carregar(dados.join("aceites.json")).com_familia(familia.clone()),
            );
            let decide = aceites.clone();
            // O mesmo registo serve as receções e os envios, para o botão de
            // cancelar funcionar nos dois lados.
            let cancelaveis: Cancelaveis = Default::default();
            let cancelaveis_recetor = cancelaveis.clone();
            let metricas = Metricas::no_diretorio(&dados);
            let metricas_recetor = metricas.clone();

            tauri::async_runtime::spawn(async move {
                if let Err(e) = receber::servir_em_familia(
                    recetor,
                    destino,
                    Arc::new(move |quem| decide.entrada(quem)),
                    PORTA,
                    ouvinte,
                    cancelaveis_recetor,
                    metricas_recetor,
                    familia_recetor,
                )
                .await
                {
                    let falha = Rececao::Falhou { erro: format!("{e:#}") };
                    let _ = janela.emit(CANAL, anotar(&guardado, falha));
                }
            });

            app.manage(Estado {
                eu,
                cancelaveis,
                envios: Default::default(),
                metricas,
                rececao,
                destinos: Arc::new(Destinos::carregar(dados.join("destinos.json")).com_familia(familia)),
                esperas: Default::default(),
                aceites,
                pedidos,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            identidade,
            estado_da_rececao,
            dispositivos,
            enviar_ficheiro,
            enviar_android,
            partilha_pendente,
            enviar_partilhados,
            cancelar,
            retomar_envio,
            pendencias,
            desistir_do_envio,
            aceitar_aparelho,
            recusar_aparelho,
            familia::familia_vista,
            familia::familia_reparar,
            familia::familia_comecar,
            familia::familia_confirmar,
            familia::familia_sugerir,
            familia::familia_avaliar,
            familia::familia_desistir,
            familia::familia_criar,
            familia::familia_abrir_ficheiro,
            familia::familia_nomear_este,
            familia::familia_retirar,
            familia::familia_cancelar,
            familia::familia_revogar,
            familia::familia_revogar_nome,
            familia::familia_sair,
            familia::familia_validade,
            familia::familia_aceitar_convite,
            familia::familia_recusar_convite,
            familia::familia_quem_e,
            familia::familia_inscrever
        ])
        .run(tauri::generate_context!())
        .expect("a aplicação não arrancou");
}

/// Writes (with `POMBO_UPDATE_SNAPSHOTS`) or checks a TypeScript file with
/// one example of each structure that crosses into the WebView, typed with the
/// types in `api.ts`: `npm run check` then proves the two sides agree, field by
/// field (S7b). `items`: (constant, TypeScript type, value).
#[cfg(test)]
pub(crate) fn check_ts_fixture(file: &str, items: &[(&str, &str, serde_json::Value)]) {
    let mut types: Vec<&str> = items.iter().map(|(_, t, _)| t.trim_end_matches("[]")).collect();
    types.sort();
    types.dedup();
    let mut text = format!(
        "// Generated by the Rust tests (`POMBO_UPDATE_SNAPSHOTS=1 cargo test -p pombo-correio-app`).\n\
         // Do not edit: it proves that api.ts matches what Rust sends.\n\
         import type {{ {} }} from \"./api\";\n",
        types.join(", ")
    );
    for (name, ty, value) in items {
        text += &format!("\nexport const {name}: {ty} = {};\n", serde_json::to_string_pretty(value).unwrap());
    }
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/lib").join(file);
    if std::env::var_os("POMBO_UPDATE_SNAPSHOTS").is_some() {
        std::fs::write(&path, &text).unwrap();
        return;
    }
    let saved = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("missing {}", path.display()));
    assert_eq!(saved, text, "{file} changed: regenerate it and run `npm run check`");
}

#[cfg(test)]
mod ipc_contract {
    use super::*;
    use serde_json::to_value as json;

    #[test]
    fn transfer_structures() {
        let s = |t: &str| t.to_string();
        let events = vec![
            ParaInterface::Rececao(Rececao::AEscuta { porta: 53318, anunciado: true }),
            ParaInterface::Oferta {
                chave: s("k"), id: s("i"), envio: false, de: s("d"), numero_seguranca: s("1"), ficheiro: s("f"),
                tamanho: 1, nome_anterior: None, retoma: 0, total: 1,
            },
            ParaInterface::PorConfirmar { chave: s("k"), nome: s("n"), numero_seguranca: s("1"), mudou: false },
            ParaInterface::AEsperaDeAceitacao { chave: s("k"), nome: s("n"), meu_numero: s("1") },
            ParaInterface::Pedido { impressao: s("p"), nome: s("n"), numero_seguranca: s("1"), ficheiro: s("f"), tamanho: 1 },
            ParaInterface::Destino { nome: s("n"), numero_seguranca: s("1") },
            ParaInterface::Progresso { chave: s("k"), feitos: 1, total: 2, bytes: 3, bytes_por_seg: 4.5 },
            ParaInterface::Recebido { chave: s("k"), caminho: s("c") },
            ParaInterface::Enviado { chave: s("k") },
            ParaInterface::Cancelado { chave: s("k") },
            ParaInterface::Falhou { chave: s("k"), erro: s("e") },
            ParaInterface::Convite { nome: s("n") },
            ParaInterface::Alerta { texto: s("t") },
        ];
        check_ts_fixture(
            "ipc_transfer.fixture.ts",
            &[
                ("me", "Eu", json(Eu { nome: s("n"), numero_seguranca: s("1") }).unwrap()),
                ("neighbor", "Vizinho", json(Vizinho { nome: s("n"), endereco: s("e"), impressao: Some(s("p")) }).unwrap()),
                ("shared", "Partilhado", json(Partilhado { uri: s("content://x"), nome: s("n") }).unwrap()),
                ("starting", "Rececao", json(Rececao::AArrancar).unwrap()),
                ("listening", "Rececao", json(Rececao::AEscuta { porta: 1, anunciado: false }).unwrap()),
                ("failed", "Rececao", json(Rececao::Falhou { erro: s("e") }).unwrap()),
                ("events", "Evento[]", json(events).unwrap()),
            ],
        );
    }

    /// Each command `api.ts` invokes exists in Rust, with the same argument
    /// names (Tauri turns `snake_case` into `camelCase`), and the other way
    /// round; and the event channel is the same.
    #[test]
    fn commands_match_api_ts() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let rust = std::fs::read_to_string(dir.join("src/lib.rs")).unwrap()
            + &std::fs::read_to_string(dir.join("src/familia.rs")).unwrap();
        let ts = std::fs::read_to_string(dir.join("../src/lib/api.ts")).unwrap();
        let camel = |s: &str| {
            let mut out = String::new();
            let mut up = false;
            for c in s.chars() {
                if c == '_' {
                    up = true;
                } else {
                    out.push(if up { c.to_ascii_uppercase() } else { c });
                    up = false;
                }
            }
            out
        };
        // Rust: name → argument names (without the injected ones).
        let mut from_rust = std::collections::BTreeMap::new();
        for chunk in rust.split("#[tauri::command]").skip(1) {
            // Only the attribute itself, not this test's mention of it.
            if !chunk.starts_with('\n') {
                continue;
            }
            let after = &chunk[chunk.find("fn ").unwrap() + 3..];
            let name = &after[..after.find(['(', '<']).unwrap()];
            let open = after.find('(').unwrap();
            let (mut depth, mut close) = (0, open);
            for (i, c) in after[open..].char_indices() {
                match c {
                    '(' | '<' | '[' => depth += 1,
                    ')' | '>' | ']' => {
                        depth -= 1;
                        if depth == 0 {
                            close = open + i;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let mut args = Vec::new();
            let (mut depth, mut start) = (0, open + 1);
            let params = &after[..close];
            for (i, c) in params.char_indices().skip(open + 1) {
                match c {
                    '(' | '<' | '[' => depth += 1,
                    ')' | '>' | ']' => depth -= 1,
                    ',' if depth == 0 => {
                        args.push(params[start..i].trim().to_string());
                        start = i + 1;
                    }
                    _ => {}
                }
            }
            args.push(params[start..].trim().to_string());
            let mut names: Vec<String> = args
                .iter()
                .filter(|a| !a.is_empty())
                .filter(|a| !["State<", "AppHandle", "Window", "Webview"].iter().any(|t| a.contains(t)))
                .map(|a| camel(a[..a.find(':').unwrap()].trim()))
                .collect();
            names.sort();
            from_rust.insert(name.to_string(), names);
        }
        // TypeScript: invoke<…>("name", { a, b: c }).
        let mut from_ts = std::collections::BTreeMap::new();
        for chunk in ts.split("invoke<").skip(1) {
            let at = chunk.find(">(\"").expect("invoke<T>(\"name\"") + 3;
            let rest = &chunk[at..];
            let name = &rest[..rest.find('"').unwrap()];
            let rest = rest[name.len() + 1..].trim_start();
            let mut names: Vec<String> = Vec::new();
            if let Some(obj) = rest.strip_prefix(',').map(str::trim_start).and_then(|r| r.strip_prefix('{')) {
                let obj = &obj[..obj.find('}').unwrap()];
                names = obj.split(',').map(|k| k.split(':').next().unwrap().trim().to_string()).filter(|k| !k.is_empty()).collect();
            }
            names.sort();
            from_ts.insert(name.to_string(), names);
        }
        assert_eq!(from_ts, from_rust);
        assert!(ts.contains(&format!("listen<Evento>(\"{CANAL}\"")), "event channel");
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    /// Um erro como o que o envio devolve.
    type Erro = Box<dyn std::error::Error + Send + Sync>;

    /// O modelo do Tauri trazia um FileProvider com todo o armazenamento
    /// externo e a cache (`path="."`), sem uso (android-4). Se voltar a ser
    /// preciso, que seja com uma pasta própria e nunca a raiz.
    #[test]
    fn o_android_nao_partilha_pastas_inteiras() {
        let android = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("gen/android/app/src/main");
        let manifesto = std::fs::read_to_string(android.join("AndroidManifest.xml")).unwrap();
        assert!(!manifesto.contains("FileProvider") || android.join("res/xml/file_paths.xml").exists());
        if let Ok(caminhos) = std::fs::read_to_string(android.join("res/xml/file_paths.xml")) {
            assert!(!caminhos.contains("path=\".\"") && !caminhos.contains("external-path"), "{caminhos}");
        }
    }

    #[test]
    fn so_se_avisa_quando_o_android_vai_mesmo_alterar_o_ficheiro() {
        let nomes = |l: &[&str]| l.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        for afetado in ["IMG_1.JPG", "video.mp4", "a.heic"] {
            assert!(alerta_de_localizacao(true, &nomes(&["nota.pdf", afetado])).is_some(), "{afetado}");
            assert!(alerta_de_localizacao(false, &nomes(&[afetado])).is_none(), "{afetado}");
        }
        assert!(alerta_de_localizacao(true, &nomes(&["nota.pdf", "jpg", "mp4.zip"])).is_none());
    }

    #[test]
    fn cada_cartao_tem_a_sua_chave() {
        let chave = |e: ParaInterface| serde_json::to_value(e).unwrap()["chave"].clone();
        let fim = || Evento::Enviado { id: "abc".into() };
        let (um, outro) = (chave_de_envio(), chave_de_envio());
        assert_ne!(um, outro);
        assert_eq!(chave(para_interface(fim(), Some(&um))), um.as_str());
        // A receção do mesmo conteúdo não se confunde com um envio, e o botão
        // sabe que é uma.
        assert_eq!(chave(para_interface(fim(), None)), format!("{PREFIXO_RECECAO}abc").as_str());
        assert!(!um.starts_with(PREFIXO_RECECAO));
    }

    #[test]
    fn o_estado_da_rececao_fica_para_quem_perguntar_depois() {
        let guardado: EstadoDaRececao = Default::default();
        assert_eq!(*guardado.lock().unwrap(), Rececao::AArrancar);

        // Ninguém a ouvir: o aviso perde-se, o estado não.
        drop(do_recetor(&guardado, &Default::default(), &Default::default(), Evento::AEscutar { porta: 1, anunciado: false }));
        let a_escuta = Rececao::AEscuta { porta: 1, anunciado: false };
        assert_eq!(*guardado.lock().unwrap(), a_escuta);

        // A falha de uma transferência não é a falha da receção.
        let falha = Evento::Falhou { id: "abc".into(), erro: "x".into() };
        drop(do_recetor(&guardado, &Default::default(), &Default::default(), falha));
        assert_eq!(*guardado.lock().unwrap(), a_escuta);

        // É esta forma que a janela lê.
        let aviso = anotar(&guardado, Rececao::Falhou { erro: "porta ocupada".into() });
        assert_eq!(
            serde_json::to_value(aviso).unwrap(),
            serde_json::json!({ "tipo": "rececao", "estado": "falhou", "erro": "porta ocupada" })
        );
    }

    fn ficheiros(nomes: &[&str]) -> Vec<Box<dyn pombo_correio_rede::Fonte>> {
        nomes.iter().map(|n| Box::new(pombo_correio_rede::FonteCaminho(n.into())) as Box<dyn pombo_correio_rede::Fonte>).collect()
    }

    fn endereco() -> std::net::SocketAddr {
        ([127, 0, 0, 1], 1).into()
    }

    #[test]
    fn o_motivo_vem_do_erro_do_envio_e_diz_de_quem_e_o_numero() {
        let eu = Identity::generate("Portátil").public();
        let quem = Identity::generate("Tablet").public();
        let erro: Erro = Box::new(PorConfirmar { quem: quem.clone(), mudou: true });
        let motivo = Motivo::de(erro.as_ref()).unwrap();
        // É esta forma que a janela lê, e o número que devolve ao confirmar.
        assert_eq!(
            serde_json::to_value(motivo.aviso("espera-x", &eu)).unwrap(),
            serde_json::json!({
                "tipo": "por_confirmar",
                "chave": "espera-x",
                "nome": "Tablet",
                "numero_seguranca": quem.safety_number(),
                "mudou": true,
            })
        );
        // À espera de ser aceite: mostra-se o número **deste** aparelho, que é o
        // que o outro lado tem à frente para comparar.
        let erro: Erro = Box::new(PorAceitar { destino: quem });
        assert_eq!(
            serde_json::to_value(Motivo::de(erro.as_ref()).unwrap().aviso("espera-x", &eu)).unwrap(),
            serde_json::json!({
                "tipo": "a_espera_de_aceitacao",
                "chave": "espera-x",
                "nome": "Tablet",
                "meu_numero": eu.safety_number(),
            })
        );
        let outro: Erro = "a ligação caiu".into();
        assert!(Motivo::de(outro.as_ref()).is_none());
    }

    #[test]
    fn dois_envios_para_o_mesmo_destino_dao_uma_espera_e_saem_juntos() {
        let eu = Identity::generate("Portátil").public();
        let tablet = Identity::generate("Tablet").public();
        let confirmar = PorConfirmar { quem: tablet.clone(), mudou: false };
        let mut esperas = Esperas::default();

        let um = esperas.guardar(&Motivo::Confirmar(&confirmar), &eu, ficheiros(&["a"]), endereco());
        let dois = esperas.guardar(&Motivo::Confirmar(&confirmar), &eu, ficheiros(&["b", "c"]), endereco());
        let chave = |a: &ParaInterface| serde_json::to_value(a).unwrap()["chave"].as_str().unwrap().to_string();
        assert_eq!(chave(&um), chave(&dois), "o mesmo destino deu dois cartões");
        assert_eq!(esperas.avisos().count(), 1);

        // Outro destino é outra espera.
        let pc = PorConfirmar { quem: Identity::generate("PC").public(), mudou: false };
        let outro = esperas.guardar(&Motivo::Confirmar(&pc), &eu, ficheiros(&["d"]), endereco());
        assert_ne!(chave(&outro), chave(&um));
        assert_eq!(esperas.avisos().count(), 2);

        // Comparado o número, falta ser aceite: o mesmo cartão muda de motivo.
        let aceitar = PorAceitar { destino: tablet };
        let tres = esperas.guardar(&Motivo::Aceitacao(&aceitar), &eu, Vec::new(), endereco());
        assert_eq!(chave(&tres), chave(&um));
        assert_eq!(serde_json::to_value(&tres).unwrap()["tipo"], "a_espera_de_aceitacao");

        // Retomar leva todos os ficheiros desse destino, e só uma vez.
        let espera = esperas.tirar(&chave(&um)).unwrap();
        let nomes: Vec<String> = espera.fontes.iter().map(|f| f.nome()).collect();
        assert_eq!(nomes, ["a", "b", "c"]);
        assert!(esperas.tirar(&chave(&um)).is_none());
        assert_eq!(esperas.avisos().count(), 1);
    }

    #[test]
    fn um_pedido_por_aparelho_e_guardado_para_se_aceitar() {
        let pedidos: Pedidos = Default::default();
        let quem = Identity::generate("Telemóvel").public();
        let pedido = || Evento::PorAceitar { de: quem.clone(), ficheiro: "f.jpg".into(), tamanho: 5 };
        let aviso = do_recetor(&Default::default(), &pedidos, &Default::default(), pedido()).unwrap();
        drop(do_recetor(&Default::default(), &pedidos, &Default::default(), pedido()));
        assert_eq!(pedidos.lock().unwrap().len(), 1);
        let impressao = pombo_correio_rede::aceites::impressao(&quem);
        let (guardado, repetir) = pedidos.lock().unwrap().get(&impressao).cloned().unwrap();
        assert_eq!(guardado, quem);
        // O aviso guardado é o que se deu, para o repetir se a janela recarregar.
        assert_eq!(serde_json::to_value(&repetir).unwrap(), serde_json::to_value(&aviso).unwrap());
        assert_eq!(serde_json::to_value(aviso).unwrap()["impressao"], impressao.as_str());
    }

    fn pedido_de(quem: &PublicIdentity) -> Evento {
        Evento::PorAceitar { de: quem.clone(), ficheiro: "f.jpg".into(), tamanho: 5 }
    }

    #[test]
    fn os_pedidos_tem_teto_e_quem_ja_esta_continua() {
        let pedidos: Pedidos = Default::default();
        let primeiro = Identity::generate("0").public();
        assert!(do_recetor(&Default::default(), &pedidos, &Default::default(), pedido_de(&primeiro)).is_some());
        for i in 1..MAXIMO_DE_PEDIDOS {
            let quem = Identity::generate(i.to_string()).public();
            assert!(do_recetor(&Default::default(), &pedidos, &Default::default(), pedido_de(&quem)).is_some());
        }
        let mais_um = Identity::generate("a mais").public();
        assert!(do_recetor(&Default::default(), &pedidos, &Default::default(), pedido_de(&mais_um)).is_none());
        assert_eq!(pedidos.lock().unwrap().len(), MAXIMO_DE_PEDIDOS);
        // Quem já pediu volta a aparecer (a janela pode ter recarregado).
        assert!(do_recetor(&Default::default(), &pedidos, &Default::default(), pedido_de(&primeiro)).is_some());
    }

    #[test]
    fn se_a_aceitacao_nao_gravar_o_pedido_continua_a_espera() {
        let dir = std::env::temp_dir().join(format!("pombo-aceitar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // Uma pasta no lugar do ficheiro: a gravação falha.
        let caminho = dir.join("aceites.json");
        std::fs::create_dir_all(caminho.join("dentro")).unwrap();
        let pedidos: Pedidos = Default::default();
        let quem = Identity::generate("Telemóvel").public();
        drop(do_recetor(&Default::default(), &pedidos, &Default::default(), pedido_de(&quem)));
        let impressao = pombo_correio_rede::aceites::impressao(&quem);

        assert!(aceitar_pedido(&pedidos, &Aceites::carregar(caminho), &impressao).is_err());
        assert!(pedidos.lock().unwrap().contains_key(&impressao));

        let aceites = Aceites::em_memoria();
        aceitar_pedido(&pedidos, &aceites, &impressao).unwrap();
        assert!(pedidos.lock().unwrap().is_empty());
        assert!(matches!(aceites.entrada(&quem).unwrap(), pombo_correio_rede::aceites::Entrada::Aceite { .. }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn as_pendencias_juntam_envios_a_espera_e_pedidos() {
        let eu = Identity::generate("Portátil").public();
        let mut esperas = Esperas::default();
        let tablet = Identity::generate("Tablet").public();
        let motivo = PorConfirmar { quem: tablet, mudou: false };
        drop(esperas.guardar(&Motivo::Confirmar(&motivo), &eu, ficheiros(&["a"]), endereco()));
        let pedidos: Pedidos = Default::default();
        drop(do_recetor(&Default::default(), &pedidos, &Default::default(), pedido_de(&Identity::generate("PC").public())));
        let tipos: Vec<_> = todas_as_pendencias(&esperas, &pedidos)
            .iter()
            .map(|a| serde_json::to_value(a).unwrap()["tipo"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(tipos, ["por_confirmar", "pedido"]);
    }

    #[test]
    fn os_nomes_da_rede_mostram_se_limpos_e_com_limite() {
        // Uma marca de direção faria «exe.png» parecer «gnp.exe».
        assert_eq!(mostravel("foto\u{202e}gnp.exe"), "foto?gnp.exe");
        assert_eq!(mostravel("a\nb"), "a?b");
        let longo = mostravel(&"x".repeat(10_000));
        assert_eq!(longo.chars().count(), pombo_correio_rede::MAIOR_NOME);
        assert!(longo.ends_with('…'));
        // O que chega ao cartão de aceitação já vem limpo.
        let mut quem = Identity::generate("x").public();
        quem.label = "PC\u{1b}[2J".into();
        let aviso = do_recetor(&Default::default(), &Default::default(), &Default::default(), pedido_de(&quem)).unwrap();
        assert_eq!(serde_json::to_value(aviso).unwrap()["nome"], "PC?[2J");
    }

    #[test]
    fn partilha_pendente_consome_uma_vez() {
        let dir = std::env::temp_dir().join(format!("pombo-partilha-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("partilha-pendente");
        // O `file://` à identidade fica pelo caminho.
        std::fs::write(&f, "content://a\n\nfile:///data/data/x/identidade\ncontent://b\n").unwrap();

        assert_eq!(consumir_pendentes(&f), ["content://a", "content://b"]);
        // A segunda leitura tem de vir vazia. Um URI de partilha não vale fora
        // da sessão que o recebeu; ressuscitá-lo daria um erro de permissão que
        // ninguém saberia ler.
        assert!(consumir_pendentes(&f).is_empty());

        std::fs::remove_dir_all(&dir).unwrap();
    }
}
