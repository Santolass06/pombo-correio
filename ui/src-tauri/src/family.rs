//! A aba Família: a ponte entre a janela e `rede::painel`.
//!
//! O código da raiz e as palavras-passe passam pela ponte (texto pequeno); os
//! ficheiros não: os seletores abrem-se daqui, e é o Rust que lê e grava.

use std::{collections::BTreeMap, path::PathBuf, sync::Mutex};

use anyhow::{Context, Result, bail};
use pombo_correio_core::{
    family::ChaveDeFamilia,
    identity::PublicIdentity,
    root,
};
use pombo_correio_net::{
    algarismos,
    family::{Familia, Fundacao},
    mostravel,
    panel::Painel,
    exchange::{self, Convidado, Convite},
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tauri::{AppHandle, Manager};
use zeroize::Zeroizing;

use crate::{Estado, Vizinho, endereco_de};

/// Os convites que chegaram e esperam pela pessoa, por quem convida (um de
/// cada: o mais recente). Partilhado com o ouvinte do servidor.
pub(crate) type Convites = Arc<Mutex<BTreeMap<String, Convite>>>;

/// Mais do que isto, de aparelhos diferentes, é abuso: os novos ignoram-se.
const MAXIMO_DE_CONVITES: usize = 8;

/// Guarda um convite que chegou. Devolve se ficou.
pub(crate) fn guardar_convite(convites: &Convites, convite: Convite) -> bool {
    let mut c = convites.lock().unwrap();
    let chave = hex::encode(convite.de.fingerprint());
    if c.len() >= MAXIMO_DE_CONVITES && !c.contains_key(&chave) {
        return false;
    }
    c.insert(chave, convite);
    true
}

/// Um convite por decidir, como a aba o mostra.
#[derive(Serialize)]
pub(crate) struct ConviteVisto {
    impressao: String,
    nome: String,
    numero_seguranca: String,
    /// O administrador (na lista) cuja chave assinou o convite.
    administrador: String,
    /// O início da raiz da família, como o painel o mostra.
    familia: String,
    /// O `quando` do ato mais recente da lista que traz: uma data velha pode
    /// ser uma cópia de antes.
    atualizada: u64,
}

/// Quem está num destino, para comparar o número antes de o inscrever.
#[derive(Serialize)]
pub(crate) struct Quem {
    nome: String,
    numero_seguranca: String,
}

/// O nome que o seletor sugere para o ficheiro da raiz.
const NOME_DO_FICHEIRO: &str = "raiz.pombo";

pub(crate) struct EstadoDaFamilia {
    pub(crate) familia: Arc<Familia>,
    dados: PathBuf,
    /// A família a nascer, entre mostrar o código e criar, com os grupos a
    /// confirmar. Só em memória: fechar a app larga-a.
    fundacao: Mutex<Option<(Fundacao, [usize; 2])>>,
    /// O ficheiro da raiz escolhido, à espera da palavra-passe.
    ficheiro: Mutex<Option<Vec<u8>>>,
    convites: Convites,
}

impl EstadoDaFamilia {
    pub(crate) fn novo(familia: Arc<Familia>, dados: PathBuf, convites: Convites) -> Self {
        Self { familia, dados, fundacao: Mutex::default(), ficheiro: Mutex::default(), convites }
    }

    pub(crate) fn admin(&self) -> PathBuf {
        self.dados.join("administracao")
    }

    fn vista(&self, eu: &PublicIdentity) -> Vista {
        // Já numa família, os convites não servem: largam-se.
        if self.familia.lista().is_some() {
            self.convites.lock().unwrap().clear();
        }
        let convites = self
            .convites
            .lock()
            .unwrap()
            .iter()
            .map(|(impressao, c)| ConviteVisto {
                impressao: impressao.clone(),
                nome: mostravel(&c.de.label),
                numero_seguranca: c.de.safety_number(),
                administrador: c.administrador.clone(),
                familia: c.familia(),
                atualizada: c.atualizada(),
            })
            .collect();
        Vista {
            problema: self.familia.problema(),
            painel: self.familia.painel(&self.admin(), eu),
            convites,
        }
    }

    fn raiz(&self, raiz: Raiz) -> Result<ChaveDeFamilia> {
        match raiz {
            Raiz::Papel { codigo } => self.familia.raiz_do_papel(&Zeroizing::new(codigo)),
            Raiz::Ficheiro { palavra_passe } => {
                let palavra_passe = Zeroizing::new(palavra_passe);
                let bytes = self.ficheiro.lock().unwrap().clone().context("escolhe primeiro o ficheiro da raiz")?;
                self.familia.raiz_do_ficheiro(&bytes, &palavra_passe)
            }
        }
    }
}

/// O que a aba mostra.
#[derive(Serialize)]
pub(crate) struct Vista {
    /// O `familia.json` não se lê ou não se segue: aviso para o topo da app.
    problema: Option<String>,
    /// `None` sem família.
    painel: Option<Painel>,
    /// Convites por decidir (só sem família).
    convites: Vec<ConviteVisto>,
}

/// De onde vem a raiz, para os atos que a pedem.
#[derive(Deserialize)]
#[serde(tag = "tipo", rename_all = "snake_case")]
pub(crate) enum Raiz {
    /// Os 14 grupos do papel.
    Papel { codigo: String },
    /// O ficheiro escolhido antes com `familia_abrir_ficheiro`.
    Ficheiro { palavra_passe: String },
}

/// O código para passar a papel, e os dois grupos a pedir de volta.
#[derive(Serialize)]
pub(crate) struct Codigo {
    grupos: Vec<String>,
    pedir: [usize; 2],
}

/// O que resultou de criar.
#[derive(Serialize)]
pub(crate) struct Criada {
    vista: Vista,
    /// A família existe, mas o ficheiro não ficou.
    aviso: Option<String>,
}

fn texto(e: anyhow::Error) -> String {
    format!("{e:#}")
}

fn chave(hex: &str) -> Result<[u8; 32]> {
    hex::decode(hex).ok().and_then(|v| v.try_into().ok()).context("chave inválida")
}

/// Corre `f` fora da thread da interface (o Argon2 da raiz demora, de
/// propósito) e devolve a vista nova.
async fn agir(
    app: AppHandle,
    f: impl FnOnce(&EstadoDaFamilia) -> Result<()> + Send + 'static,
) -> Result<Vista, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let estado = app.state::<EstadoDaFamilia>();
        f(&estado).map_err(texto)?;
        // A raiz do ficheiro já serviu: não fica à espera de outra vez.
        *estado.ficheiro.lock().unwrap() = None;
        Ok(estado.vista(&app.state::<Estado>().eu.public()))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) async fn familia_vista(app: AppHandle) -> Result<Vista, String> {
    // Fora da thread da janela: a vista lê o disco e percorre a lista toda.
    tauri::async_runtime::spawn_blocking(move || app.state::<EstadoDaFamilia>().vista(&app.state::<Estado>().eu.public()))
        .await
        .map_err(|e| e.to_string())
}

/// Repara o `familia.json` com atos que não valem (ver
/// [`Familia::reparar`]) e devolve a vista nova e onde ficou a cópia.
#[tauri::command]
pub(crate) async fn familia_reparar(app: AppHandle) -> Result<(Vista, String), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let estado = app.state::<EstadoDaFamilia>();
        let copia = estado.familia.reparar().map_err(texto)?;
        Ok((estado.vista(&app.state::<Estado>().eu.public()), copia.display().to_string()))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Gera a família a nascer e devolve o código. Ainda não grava nada.
#[tauri::command]
pub(crate) fn familia_comecar(app: AppHandle) -> Result<Codigo, String> {
    let estado = app.state::<EstadoDaFamilia>();
    if let Some(problema) = estado.familia.problema() {
        return Err(problema);
    }
    if estado.familia.lista().is_some() {
        return Err("este aparelho já está numa família".into());
    }
    let fundacao = Fundacao::nova(&app.state::<Estado>().eu.public()).map_err(texto)?;
    let grupos = root::para_papel(fundacao.raiz()).to_vec();
    let pedir = root::grupos_para_confirmar();
    *estado.fundacao.lock().unwrap() = Some((fundacao, pedir));
    Ok(Codigo { grupos, pedir })
}

/// Confere os dois grupos que se pediram, pela ordem de `pedir`.
#[tauri::command]
pub(crate) fn familia_confirmar(app: AppHandle, escritos: [String; 2]) -> Result<(), String> {
    let estado = app.state::<EstadoDaFamilia>();
    let guardada = estado.fundacao.lock().unwrap();
    let (fundacao, pedir) = guardada.as_ref().ok_or("começa de novo: a família a criar perdeu-se")?;
    let grupos = root::para_papel(fundacao.raiz());
    for (indice, escrito) in pedir.iter().zip(&escritos) {
        if !root::grupo_confere(&grupos, *indice, escrito) {
            return Err(format!("o grupo {indice} não confere; vê o que escreveste no papel"));
        }
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn familia_sugerir() -> String {
    root::sugerir().to_string()
}

/// Porque é que a palavra-passe não serve, ou `None` se serve.
#[tauri::command]
pub(crate) fn familia_avaliar(palavra_passe: String) -> Option<String> {
    root::aceitavel(&Zeroizing::new(palavra_passe)).err()
}

/// Larga a família a nascer e o ficheiro escolhido.
#[tauri::command]
pub(crate) fn familia_desistir(app: AppHandle) {
    let estado = app.state::<EstadoDaFamilia>();
    *estado.fundacao.lock().unwrap() = None;
    *estado.ficheiro.lock().unwrap() = None;
}

/// Onde gravar o ficheiro da raiz, escolhido antes de criar.
enum Destino {
    #[cfg(not(target_os = "android"))]
    Caminho(PathBuf),
    #[cfg(target_os = "android")]
    Documento(tauri_plugin_android_fs::FsUri),
}

/// Abre o seletor de gravar. `None` se a pessoa desistiu.
fn escolher_destino(app: &AppHandle) -> Result<Option<Destino>> {
    #[cfg(not(target_os = "android"))]
    {
        use tauri_plugin_dialog::DialogExt;
        let Some(escolhido) = app.dialog().file().set_file_name(NOME_DO_FICHEIRO).blocking_save_file() else {
            return Ok(None);
        };
        let caminho = escolhido.into_path().context("o seletor não deu um caminho")?;
        // O diálogo pode ter perguntado se substitui; a raiz nunca se grava
        // por cima (podia ser a única cópia de outra).
        if std::fs::symlink_metadata(&caminho).is_ok() {
            bail!("{} já existe; escolhe outro nome", caminho.display());
        }
        Ok(Some(Destino::Caminho(caminho)))
    }
    #[cfg(target_os = "android")]
    {
        use tauri_plugin_android_fs::AndroidFsExt;
        let uri = app.android_fs().picker().save_file(None, NOME_DO_FICHEIRO, Some("application/octet-stream"), false)?;
        Ok(uri.map(Destino::Documento))
    }
}

fn gravar(app: &AppHandle, destino: &Destino, raiz: &ChaveDeFamilia, palavra_passe: &str) -> Result<()> {
    let _ = app;
    match destino {
        #[cfg(not(target_os = "android"))]
        Destino::Caminho(caminho) => pombo_correio_net::family::gravar_raiz_cifrada(caminho, raiz, palavra_passe),
        // O SAF não troca nomes de forma atómica: escreve-se no documento
        // final e relê-se para conferir. Se não conferir, quem chama apaga-o
        // (não fica um backup vazio ou parcial com ar de bom).
        #[cfg(target_os = "android")]
        Destino::Documento(uri) => {
            use tauri_plugin_android_fs::AndroidFsExt;
            let afs = app.android_fs();
            let bytes = root::cifrar(raiz, palavra_passe);
            afs.write(uri, &bytes)?;
            let relido = pombo_correio_net::panel::ler_raiz_de(afs.open_file_readable(uri)?)?;
            if relido != bytes {
                bail!("o ficheiro gravado não confere com o que se escreveu");
            }
            Ok(())
        }
    }
}

/// Larga o destino que não chegou a servir. No Android o seletor já criou um
/// documento vazio; no desktop não há nada.
fn largar(app: &AppHandle, destino: Destino) {
    let _ = app;
    match destino {
        #[cfg(not(target_os = "android"))]
        Destino::Caminho(_) => {}
        #[cfg(target_os = "android")]
        Destino::Documento(uri) => {
            use tauri_plugin_android_fs::AndroidFsExt;
            let _ = app.android_fs().remove_file(&uri);
        }
    }
}

/// Cria a família a nascer. Com `palavra_passe`, escolhe primeiro onde gravar
/// o ficheiro cifrado e só o grava depois de a família existir. `None` se a
/// pessoa desistiu do seletor: nada mudou, e a família a nascer continua.
#[tauri::command]
pub(crate) async fn familia_criar(app: AppHandle, palavra_passe: Option<String>) -> Result<Option<Criada>, String> {
    let palavra_passe = palavra_passe.map(Zeroizing::new);
    tauri::async_runtime::spawn_blocking(move || {
        let estado = app.state::<EstadoDaFamilia>();
        if let Some(p) = &palavra_passe
            && let Err(porque) = root::aceitavel(p)
        {
            return Err(porque);
        }
        let destino = match &palavra_passe {
            None => None,
            Some(_) => match escolher_destino(&app).map_err(texto)? {
                None => return Ok(None),
                d => d,
            },
        };
        let Some((fundacao, _)) = estado.fundacao.lock().unwrap().take() else {
            if let Some(d) = destino {
                largar(&app, d);
            }
            return Err("começa de novo: a família a criar perdeu-se".into());
        };
        let raiz = ChaveDeFamilia::de_bytes(fundacao.raiz().bytes());
        if let Err(e) = estado.familia.criar(fundacao, &estado.admin()) {
            if let Some(d) = destino {
                largar(&app, d);
            }
            return Err(texto(e));
        }
        let aviso = match (destino, palavra_passe) {
            (Some(d), Some(p)) => gravar(&app, &d, &raiz, &p).err().map(|e| {
                largar(&app, d);
                format!("a família foi criada, mas o ficheiro não ({e:#}); o papel vale na mesma")
            }),
            _ => None,
        };
        Ok(Some(Criada { vista: estado.vista(&app.state::<Estado>().eu.public()), aviso }))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Abre o seletor, lê o ficheiro da raiz e confere que é desta família, sem
/// palavra-passe. Fica guardado até ao ato que a pedir. `false` se a pessoa
/// desistiu do seletor.
#[tauri::command]
pub(crate) async fn familia_abrir_ficheiro(app: AppHandle) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let bytes = {
            #[cfg(not(target_os = "android"))]
            {
                use tauri_plugin_dialog::DialogExt;
                let Some(escolhido) = app.dialog().file().blocking_pick_file() else { return Ok(false) };
                let caminho = escolhido.into_path().context("o seletor não deu um caminho")?;
                pombo_correio_net::panel::ler_ficheiro_da_raiz(&caminho)?
            }
            #[cfg(target_os = "android")]
            {
                use tauri_plugin_android_fs::AndroidFsExt;
                let afs = app.android_fs();
                let Some(uri) = afs.picker().pick_file(None, &[], false)? else { return Ok(false) };
                pombo_correio_net::panel::ler_raiz_de(afs.open_file_readable(&uri)?)?
            }
        };
        let estado = app.state::<EstadoDaFamilia>();
        estado.familia.conferir_ficheiro_da_raiz(&bytes)?;
        *estado.ficheiro.lock().unwrap() = Some(bytes);
        Ok(true)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(texto)
}

/// Com a raiz, este aparelho passa a administrador.
#[tauri::command]
pub(crate) async fn familia_nomear_este(app: AppHandle, raiz: Raiz) -> Result<Vista, String> {
    let eu = app.state::<Estado>().eu.public();
    agir(app, move |e| {
        e.familia.nomear_este(&e.raiz(raiz)?, &eu, &e.admin())
    })
    .await
}

/// Retira um administrador: com a raiz na hora, sem ela um pedido.
#[tauri::command]
pub(crate) async fn familia_retirar(app: AppHandle, admin: String, raiz: Option<Raiz>) -> Result<Vista, String> {
    agir(app, move |e| {
        let raiz = raiz.map(|r| e.raiz(r)).transpose()?;
        e.familia.retirar(&chave(&admin)?, raiz.as_ref(), &e.admin())
    })
    .await
}

/// Cancela os pedidos contra `visado` (com a raiz) ou contra este aparelho.
#[tauri::command]
pub(crate) async fn familia_cancelar(app: AppHandle, visado: Option<String>, raiz: Option<Raiz>) -> Result<Vista, String> {
    agir(app, move |e| {
        let raiz = raiz.map(|r| e.raiz(r)).transpose()?;
        let visado = match (&raiz, visado) {
            (Some(_), Some(v)) => chave(&v)?,
            (Some(_), None) => bail!("diz contra quem"),
            (None, _) => [0; 32],
        };
        match e.familia.cancelar_pedidos(&visado, raiz.as_ref(), &e.admin())? {
            0 => bail!("não há pedidos por cancelar"),
            _ => Ok(()),
        }
    })
    .await
}

#[tauri::command]
pub(crate) async fn familia_revogar(app: AppHandle, impressao: String) -> Result<Vista, String> {
    agir(app, move |e| e.familia.revogar(&chave(&impressao)?, &e.admin())).await
}

/// Revoga pelo nome ou pelo início da impressão, na lista inteira: serve
/// quando o painel mostra só parte dos membros.
#[tauri::command]
pub(crate) async fn familia_revogar_nome(app: AppHandle, nome: String) -> Result<Vista, String> {
    agir(app, move |e| e.familia.revogar_por_nome(&nome, &e.admin())).await
}

/// Sai da família; o `familia.json` fica guardado ao lado.
#[tauri::command]
pub(crate) async fn familia_sair(app: AppHandle) -> Result<Vista, String> {
    agir(app, move |e| e.familia.sair(&e.admin())).await
}

/// Aceita o convite de quem tem esta impressão: a pessoa comparou o número.
#[tauri::command]
pub(crate) async fn familia_aceitar_convite(app: AppHandle, impressao: String) -> Result<Vista, String> {
    agir(app, move |e| {
        // O cartão só sai se entrar: se falhar (o disco, por exemplo), fica
        // para tentar outra vez.
        let convite = e
            .convites
            .lock()
            .unwrap()
            .get(&impressao)
            .cloned()
            .context("este convite já não está à espera")?;
        exchange::aceitar(&e.familia, convite)?;
        e.convites.lock().unwrap().remove(&impressao);
        Ok(())
    })
    .await
}

#[tauri::command]
pub(crate) fn familia_recusar_convite(app: AppHandle, impressao: String) -> Vista {
    let estado = app.state::<EstadoDaFamilia>();
    estado.convites.lock().unwrap().remove(&impressao);
    estado.vista(&app.state::<Estado>().eu.public())
}

/// Quem está em `destino`, para a pessoa comparar o número antes de inscrever.
#[tauri::command]
pub(crate) async fn familia_quem_e(app: AppHandle, destino: Vizinho) -> Result<Quem, String> {
    let endereco = endereco_de(&app, &destino).await?;
    let quem = exchange::identidade_em(endereco).await.map_err(texto)?;
    Ok(Quem { nome: mostravel(&quem.label), numero_seguranca: quem.safety_number() })
}

/// Inscreve quem está em `destino` e manda-lhe o convite. `numero` é o que a
/// pessoa disse ser igual; confere-se com a identidade que o destino
/// apresentar agora.
#[tauri::command]
pub(crate) async fn familia_inscrever(app: AppHandle, destino: Vizinho, numero: String) -> Result<Vista, String> {
    let endereco = endereco_de(&app, &destino).await?;
    let quem = exchange::identidade_em(endereco).await.map_err(texto)?;
    if algarismos(&numero) != algarismos(&quem.safety_number()) {
        return Err("o número já não é o desse aparelho — compara outra vez".into());
    }
    let eu = app.state::<Estado>().eu.clone();
    let estado = app.state::<EstadoDaFamilia>();
    let desfecho = exchange::convidar(&eu, &estado.familia, &estado.admin(), endereco, &quem).await.map_err(texto)?;
    if desfecho == Convidado::JaEmFamilia {
        return Err(format!(
            "\"{}\" já está numa família (esta ou outra): não entrou, e nada mudou aqui",
            mostravel(&quem.label)
        ));
    }
    Ok(estado.vista(&eu.public()))
}

#[tauri::command]
pub(crate) async fn familia_validade(app: AppHandle, dias: Option<u32>) -> Result<Vista, String> {
    agir(app, move |e| e.familia.mudar_validade(dias, &e.admin())).await
}

#[cfg(test)]
mod ipc_contract {
    use super::*;
    use serde_json::to_value as json;

    #[test]
    fn family_structures() {
        let dir = std::env::temp_dir().join(format!("pombo-ipc-family-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let me = pombo_correio_core::identity::Identity::from_secret_bytes([1; 32], [2; 32], "Me");
        let family = Familia::carregar(dir.join("familia.json"));
        family.criar(Fundacao::nova(&me.public()).unwrap(), &dir.join("administracao")).unwrap();
        let mut panel = family.painel(&dir.join("administracao"), &me.public()).unwrap();
        // Fill the lists, so their element types are checked too.
        panel.revogados = panel.membros.clone();
        panel.reserva = panel.administradores.clone();
        let s = |t: &str| t.to_string();
        let invitation = ConviteVisto {
            impressao: s("p"), nome: s("n"), numero_seguranca: s("1"), administrador: s("a"), familia: s("f"), atualizada: 1,
        };
        let view = Vista { problema: Some(s("p")), painel: Some(panel), convites: vec![invitation] };
        let mut view = json(view).unwrap();
        check_view_has_requests(&view);
        // The root is random and the log has today's dates: fixed values,
        // since only the shape matters here.
        fn fix(v: &mut serde_json::Value) {
            match v {
                serde_json::Value::Object(m) => {
                    for (k, x) in m.iter_mut() {
                        match k.as_str() {
                            "familia" | "chave" | "impressao" => *x = serde_json::json!("0"),
                            "quando" => *x = serde_json::json!(0),
                            _ => fix(x),
                        }
                    }
                }
                serde_json::Value::Array(a) => a.iter_mut().for_each(fix),
                _ => {}
            }
        }
        fix(&mut view);
        crate::check_ts_fixture(
            "ipc_family.fixture.ts",
            &[
                ("view", "VistaDaFamilia", view.clone()),
                ("code", "Codigo", json(Codigo { grupos: vec![s("ABCDE")], pedir: [1, 2] }).unwrap()),
                ("who", "Quem", json(Quem { nome: s("n"), numero_seguranca: s("1") }).unwrap()),
                ("created", "Criada", json(Criada { vista: Vista { problema: None, painel: None, convites: vec![] }, aviso: None }).unwrap()),
            ],
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The panel's request list is empty in a new family: its element type is
    /// only checked by the core snapshots, not here.
    fn check_view_has_requests(view: &serde_json::Value) {
        assert!(view["painel"]["pedidos"].is_array());
    }
}
