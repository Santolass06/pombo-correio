//! A lista da família neste aparelho: a que segue, desde quando vale, e o que
//! diz de cada aparelho.
//!
//! A lista em si (atos assinados, junção) está no `core`. Aqui conta-se a
//! validade, **no aparelho e por duração**: guarda-se quando a lista foi
//! recebida ou renovada e o maior instante já visto. O «agora» é o maior dos
//! dois, por isso um relógio posto para trás não estica a validade; posto para
//! a frente, encurta-a, que é o lado seguro.
//!
//! Expirada, a lista deixa de fazer membros; as revogações continuam. Nenhum
//! ato se apaga: as revogações vistas ficam para sempre.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use pombo_correio_core::{
    familia::{Acao, Chave, ChaveDeFamilia, Cumpridos, IdDeAto, Impressao, Lista, Pertenca, Rigor, Transporte},
    raiz,
    identity::PublicIdentity,
};
use serde::{Deserialize, Serialize};

const DIA: u64 = 24 * 60 * 60;
/// Maior `familia.json` que se lê ou grava. A lista só cresce (nenhum ato se
/// apaga) e cada ato tem um nome limitado: isto dá dezenas de milhares de atos.
/// Não é o limite dos registos de confiança, que não guardam revogações.
const LIMITE_DA_LISTA: u64 = 16 << 20;
/// De quanto em quanto se grava o maior instante visto só por se ter olhado
/// para a lista. Um relógio atrasado depois de um arranque ganha no máximo isto.
const GRAVAR_VISTO: u64 = 60 * 60;
/// Quanto tempo um pedido de retirada de um administrador tem de estar à
/// vista **neste aparelho** antes de valer.
pub const ESPERA_DA_RETIRADA: Duration = Duration::from_secs(48 * 60 * 60);

/// De quanto em quanto tempo um aparelho de administração assina uma presença.
pub const INTERVALO_DA_PRESENCA: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// O ficheiro, ao lado do `familia.json`, com a raiz da família a que este
/// aparelho entrou: um `familia.json` de outra não se segue.
const PINO: &str = "familia-raiz";

/// Grava `estado` sob a trava, **relido e junto** com o disco: outro processo
/// pode ter gravado um ato desde que se leu, e gravar o que se leu apagava-o.
/// Devolve o estado junto (o que ficou no disco, se gravou).
fn gravar_juntando(caminho: &Path, estado: &Estado) -> Estado {
    let _trava = trancar(caminho);
    let mut f = fundir(estado, ler_do_disco(caminho), caminho);
    if f.problema.is_none() && escrever(caminho, &f).is_ok() {
        f.visto_gravado = f.maior_visto;
        f.marca = marca(caminho);
    }
    f
}

/// Um aparelho que já seguia uma lista antes de haver pino (ou que a recebeu
/// por cópia) fixa a raiz no primeiro arranque com uma lista que vale. Confia
/// nesse ficheiro, e só nesse: a partir daí, um de outra raiz não se segue.
fn fixar_a_raiz_se_falta(caminho: &Path, estado: &Estado) {
    let pino = caminho.with_file_name(PINO);
    if let (Some(lista), None) = (&estado.lista, &estado.problema)
        && std::fs::symlink_metadata(&pino).is_err()
        && raiz_da_administracao(&caminho.with_file_name("administracao")).is_none()
    {
        let _ = crate::disco::gravar_inteiro(&pino, hex::encode(lista.raiz()).as_bytes());
    }
}

fn ler_pino(caminho: &Path) -> Option<Chave> {
    let texto = crate::disco::ler(caminho)?;
    hex::decode(String::from_utf8(texto).ok()?.trim()).ok()?.try_into().ok()
}

/// Como fica em disco.
#[derive(Default, Clone, Serialize, Deserialize)]
struct Guardado {
    lista: Option<Transporte>,
    /// Segundos desde 1970, pelo relógio deste aparelho, em que a lista foi
    /// recebida ou renovada.
    renovada: u64,
    /// O maior instante que este aparelho já viu.
    maior_visto: u64,
    /// Para cada pedido de retirada (identidade em hexadecimal), quando este
    /// aparelho o viu pela primeira vez. Uma versão anterior não o tinha: os
    /// pedidos contam a partir de agora.
    #[serde(default)]
    pedidos_vistos: BTreeMap<String, u64>,
}

#[derive(Clone)]
struct Estado {
    lista: Option<Lista>,
    renovada: u64,
    maior_visto: u64,
    /// O `maior_visto` que está em disco.
    visto_gravado: u64,
    pedidos_vistos: BTreeMap<IdDeAto, u64>,
    /// O `familia.json` existe mas não se conseguiu ler ou seguir. Enquanto
    /// for assim não se escreve por cima (as revogações que lá estão
    /// perdiam-se de vez) e quem tem ecrã deve dizê-lo.
    problema: Option<String>,
    /// Como estava o ficheiro da última vez que se leu ou gravou: se mudar,
    /// outro processo (o terminal, com a app aberta) escreveu lá.
    marca: Option<Marca>,
}

impl Estado {
    fn vazio() -> Self {
        Self {
            lista: None,
            renovada: 0,
            maior_visto: 0,
            visto_gravado: 0,
            pedidos_vistos: BTreeMap::new(),
            problema: None,
            marca: None,
        }
    }
}

/// O que se compara para saber se o ficheiro mudou desde que se leu.
#[derive(Clone, PartialEq, Eq)]
struct Marca {
    tamanho: u64,
    mudado: Option<SystemTime>,
    /// A gravação é por troca de nome: um ficheiro novo tem outro inode.
    #[cfg(unix)]
    no: u64,
}

fn marca(caminho: &Path) -> Option<Marca> {
    let m = std::fs::symlink_metadata(caminho).ok()?;
    Some(Marca {
        tamanho: m.len(),
        mudado: m.modified().ok(),
        #[cfg(unix)]
        no: std::os::unix::fs::MetadataExt::ino(&m),
    })
}

/// Tranca o `familia.json` entre processos (a app e o terminal) enquanto se
/// lê e grava. Sem trinco possível, segue-se: a junção ao reler cobre o resto.
fn trancar(caminho: &Path) -> Option<std::fs::File> {
    let trava = caminho.with_extension("trava");
    // Só um ficheiro normal: um FIFO prendia o `open` (e a app com ele), e uma
    // ligação simbólica levava-o para outro sítio. Sem trava, a fusão ao reler
    // cobre o resto.
    if std::fs::symlink_metadata(&trava).is_ok_and(|m| !m.is_file()) {
        return None;
    }
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(trava)
        .ok()?;
    f.lock().ok()?;
    Some(f)
}

/// O que está no disco, junto com o que está em memória: os atos de ambos
/// (são assinados, a união é segura), a renovação mais recente, o maior
/// instante, e cada pedido visto desde a primeira vez. Um disco com problema
/// manda: não se escreve até se resolver.
fn fundir(memoria: &Estado, disco: Estado, caminho: &Path) -> Estado {
    let mut f = disco;
    if f.problema.is_some() {
        return f;
    }
    // O ficheiro desapareceu com a lista em memória (e o pino lá): fica a da
    // memória, e quem chama regrava-a. Sair da família tira o pino primeiro.
    if f.lista.is_none() && memoria.lista.is_some() && std::fs::symlink_metadata(caminho.with_file_name(PINO)).is_ok() {
        f.lista = memoria.lista.clone();
        f.renovada = memoria.renovada;
        f.pedidos_vistos = memoria.pedidos_vistos.clone();
    }
    if let (Some(m), Some(d)) = (&memoria.lista, &mut f.lista)
        && m.raiz() == d.raiz()
        && d.juntar(m).is_ok()
    {
        f.renovada = f.renovada.max(memoria.renovada);
        for (id, t) in &memoria.pedidos_vistos {
            f.pedidos_vistos.entry(*id).and_modify(|v| *v = (*v).min(*t)).or_insert(*t);
        }
    }
    f.maior_visto = f.maior_visto.max(memoria.maior_visto);
    f
}

/// Lê o `familia.json` em `caminho`. Em falta: sem família. Dos atos, ficam
/// os que valerem, com um problema se algum não valer.
fn ler_do_disco(caminho: &Path) -> Estado {
    let marca = marca(caminho);
    let bytes = crate::disco::ler_com_limite(caminho, LIMITE_DA_LISTA);
    Estado { marca, ..interpretar(caminho, std::fs::symlink_metadata(caminho).is_ok(), bytes) }
}

fn interpretar(caminho: &Path, existe: bool, bytes: Option<Vec<u8>>) -> Estado {
    let lido: Option<Guardado> = bytes.and_then(|b| serde_json::from_slice(&b).ok());
    let mut problema = (existe && lido.is_none()).then(|| {
        format!("não consegui ler {}: a lista da família e as revogações não valem", caminho.display())
    });
    let g = lido.unwrap_or_default();
    let mut lista = None;
    if let Some(t) = g.lista {
        // A raiz fixada ao entrar; num aparelho de administração, também
        // a da chave dele.
        let raiz_da_chave = raiz_da_administracao(&caminho.with_file_name("administracao"))
            .or_else(|| ler_pino(&caminho.with_file_name(PINO)));
        let nao_se_segue = |porque: &str| {
            format!("{} {porque}: não se segue; para recomeçar, tira-o de lá", caminho.display())
        };
        match Lista::importar_contando(t, Rigor::OQueValer) {
            Err(_) => problema = Some(nao_se_segue("não é uma lista que se leia")),
            // Uma lista vazia da raiz fabrica-a qualquer um que conheça a
            // chave pública: não é uma família (o mesmo que `seguir` recusa).
            Ok((l, _)) if l.administradores(&Cumpridos::new()).is_empty() => {
                problema = Some(nao_se_segue("tem uma lista sem administradores"));
            }
            // A raiz fixada diz de que família é: um ficheiro de outra não
            // troca de família em silêncio.
            Ok((l, _)) if raiz_da_chave.is_some_and(|r| r != l.raiz()) => {
                problema = Some(nao_se_segue("é de outra família, não da que este aparelho fixou ao entrar"));
            }
            Ok((l, descartados)) => {
                // Um ato que não vale pode ser uma revogação: gravar por
                // cima apagava-a.
                if descartados > 0 {
                    problema = Some(format!(
                        "{} tem atos que não valem ({descartados}): segue-se o resto, sem escrever por cima \
                         (repara-se na aba Família, ou com pombo familia reparar)",
                        caminho.display()
                    ));
                }
                lista = Some(l);
            }
        }
    }
    let pedidos_vistos = g
        .pedidos_vistos
        .iter()
        .filter_map(|(id, t)| Some((hex::decode(id).ok()?.try_into().ok()?, *t)))
        .collect();
    Estado {
        lista,
        renovada: g.renovada,
        maior_visto: g.maior_visto,
        visto_gravado: g.maior_visto,
        pedidos_vistos,
        problema,
        marca: None,
    }
}

impl Estado {
    fn guardado(&self) -> Guardado {
        Guardado {
            lista: self.lista.as_ref().map(Lista::exportar),
            renovada: self.renovada,
            maior_visto: self.maior_visto,
            pedidos_vistos: self.pedidos_vistos.iter().map(|(id, t)| (hex::encode(id), *t)).collect(),
        }
    }

    /// Começa a contar a espera dos pedidos que ainda não se tinham visto.
    fn ver_pedidos(&mut self, agora: u64) {
        let Some(lista) = &self.lista else { return };
        for p in lista.pedidos() {
            self.pedidos_vistos.entry(p.id).or_insert(agora);
        }
    }

    /// A validade recomeça se, dos atos que não estavam em `antes`, algum a
    /// renovar ([`Lista::renova`]). Uma lista já expirada também: um ato novo
    /// de quem administra é a prova de que a família está viva.
    fn renovar_se(&mut self, antes: &std::collections::BTreeSet<IdDeAto>, agora: u64) {
        let Some(lista) = &self.lista else { return };
        let novos = lista.ids().difference(antes).copied().collect();
        if lista.renova(&novos, &self.cumpridos(agora)) {
            self.renovada = agora;
        }
    }

    /// Os pedidos que este aparelho já viu há [`ESPERA_DA_RETIRADA`].
    fn cumpridos(&self, agora: u64) -> Cumpridos {
        let espera = ESPERA_DA_RETIRADA.as_secs();
        self.pedidos_vistos.iter().filter(|(_, visto)| agora >= visto.saturating_add(espera)).map(|(id, _)| *id).collect()
    }

    /// O instante que conta: nunca anda para trás.
    fn agora(&mut self, sistema: u64) -> u64 {
        self.maior_visto = self.maior_visto.max(sistema);
        self.maior_visto
    }

    fn em_dia(&self, agora: u64) -> bool {
        let Some(lista) = &self.lista else { return false };
        match lista.dias_de_validade(&self.cumpridos(agora)) {
            None => true,
            Some(dias) => agora.saturating_sub(self.renovada) <= u64::from(dias) * DIA,
        }
    }
}

/// Grava o estado em `caminho`, de uma vez.
fn escrever(caminho: &Path, estado: &Estado) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(&estado.guardado())?;
    // Gravar o que depois não se lê perdia a lista no arranque seguinte.
    if bytes.len() as u64 > LIMITE_DA_LISTA {
        bail!("a lista da família ficaria grande demais para ler");
    }
    crate::disco::gravar_inteiro(caminho, &bytes).with_context(|| format!("não consegui gravar {}", caminho.display()))
}

pub(crate) fn relogio() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A família que este aparelho segue. Lê o `familia.json` ao abrir e
/// volta a lê-lo sempre que outro processo o mudar (o terminal com a app
/// aberta), juntando o que lá estiver ao que está em memória.
pub struct Familia {
    /// `None`: só em memória.
    caminho: Option<PathBuf>,
    estado: Mutex<Estado>,
    /// O que as trocas disseram deste aparelho, desde que arrancou (só em
    /// memória): serve para avisar de uma família que nenhum membro conhece.
    reconhecimento: Mutex<Reconhecimento>,
}

#[derive(Default)]
struct Reconhecimento {
    /// Um membro já trocou com este aparelho (200).
    aceite: bool,
    /// Membros que responderam que não o conhecem (204).
    recusas: BTreeSet<Impressao>,
}

impl Familia {
    /// Lê a lista. Em falta: sem família. Dos atos, ficam os que valerem — um
    /// ficheiro tocado não leva as revogações todas consigo. Se existir mas não
    /// se conseguir ler, fica-se sem família **e** com um [`Familia::problema`];
    /// se algum ato não valer, segue-se o resto, também com um problema (e sem
    /// escrever por cima, que apagava o ato de vez).
    pub fn carregar(caminho: PathBuf) -> Self {
        let mut estado = ler_do_disco(&caminho);
        // Sem mexer no maior instante visto: carregar não é olhar para a lista.
        let antes = estado.pedidos_vistos.len();
        estado.ver_pedidos(estado.maior_visto.max(relogio()));
        // A espera de um pedido conta da primeira vez que se viu, não de cada
        // arranque: grava-se já. Se falhar, conta-se de novo na próxima vez,
        // que é o lado seguro.
        if estado.pedidos_vistos.len() > antes && estado.problema.is_none() {
            estado = gravar_juntando(&caminho, &estado);
        }
        fixar_a_raiz_se_falta(&caminho, &estado);
        Self {
            caminho: Some(caminho),
            estado: Mutex::new(estado),
            reconhecimento: Default::default(),
        }
    }

    /// O estado, relido e junto se o ficheiro mudou desde a última vez.
    fn estado(&self) -> std::sync::MutexGuard<'_, Estado> {
        let mut g = self.estado.lock().unwrap();
        if let Some(c) = &self.caminho
            && marca(c) != g.marca
        {
            let _trava = trancar(c);
            let disco = ler_do_disco(c);
            let no_disco = disco.lista.as_ref().map(Lista::ids);
            let mut f = fundir(&g, disco, c);
            // Quem gravou não tinha atos que esta memória tem (gravou um
            // retrato antigo): voltam ao disco já, senão perdiam-se ao fechar.
            if f.problema.is_none() && f.lista.as_ref().map(Lista::ids) != no_disco && escrever(c, &f).is_ok() {
                f.visto_gravado = f.maior_visto;
                f.marca = marca(c);
            }
            *g = f;
        }
        g
    }

    /// Repara um `familia.json` com atos que não valem: guarda-o tal como
    /// está ao lado (`familia.json.estragado-<instante>`) e grava só o que
    /// vale, nesta instância também. Devolve o caminho da cópia. Os atos
    /// estragados já não contavam; os outros aparelhos voltam a mandar os
    /// verdadeiros na troca de listas.
    pub fn reparar(&self) -> Result<PathBuf> {
        let caminho = self.caminho.as_ref().context("esta família não tem ficheiro")?;
        let mut g = self.estado.lock().unwrap();
        let _trava = trancar(caminho);
        // Lido uma só vez: a cópia e a reparação são dos mesmos bytes.
        let lida = marca(caminho);
        let bytes = crate::disco::ler_com_limite(caminho, LIMITE_DA_LISTA);
        let existe = lida.is_some();
        let lido = Estado { marca: lida, ..interpretar(caminho, existe, bytes.clone()) };
        // Com atos descartados, e só aí, há lista **e** problema; um ficheiro
        // que não se lê, ou que não se segue, não tem nada que se salve.
        if lido.problema.is_none() || lido.lista.is_none() {
            let porque = lido.problema.clone().unwrap_or_else(|| "não há nada a reparar".into());
            *g = lido;
            bail!("{porque}");
        }
        let original = bytes.context("o ficheiro desapareceu entretanto")?;
        let instante = relogio();
        let copia = (0..100)
            .map(|i| match i {
                0 => caminho.with_file_name(format!("familia.json.estragado-{instante}")),
                _ => caminho.with_file_name(format!("familia.json.estragado-{instante}-{i}")),
            })
            .find(|c| std::fs::symlink_metadata(c).is_err())
            .context("já há cópias estragadas demais ao lado")?;
        crate::disco::gravar_novo(&copia, &original).with_context(|| format!("não consegui gravar {}", copia.display()))?;
        let mut limpo = Estado { problema: None, ..lido };
        escrever(caminho, &limpo)?;
        limpo.visto_gravado = limpo.maior_visto;
        limpo.marca = marca(caminho);
        *g = limpo;
        Ok(copia)
    }

    /// Sem família e sem disco: o que usam os testes e quem ainda não entrou.
    pub fn nenhuma() -> Self {
        Self { caminho: None, estado: Mutex::new(Estado::vazio()), reconhecimento: Default::default() }
    }

    /// O `familia.json` existe mas não se leu: para mostrar a quem usa.
    pub fn problema(&self) -> Option<String> {
        self.estado().problema.clone()
    }

    /// Grava `novo` e só depois o põe em memória: se a gravação falhar, fica
    /// tudo como estava. Com o ficheiro trancado, e junto com o que outro
    /// processo lá tenha gravado entretanto: não se apaga o ato de ninguém.
    fn trocar(&self, estado: &mut Estado, novo: Estado) -> Result<()> {
        if let Some(problema) = &estado.problema {
            bail!("{problema}; não se escreve por cima");
        }
        let mut novo = novo;
        if let Some(caminho) = &self.caminho {
            let _trava = trancar(caminho);
            if marca(caminho) != estado.marca {
                novo = fundir(&novo, ler_do_disco(caminho), caminho);
                if let Some(problema) = novo.problema.clone() {
                    *estado = novo;
                    bail!("{problema}; não se escreve por cima");
                }
                // Saiu-se da família noutro processo (sem ficheiro nem pino).
                if novo.lista.is_none() {
                    *estado = novo;
                    bail!("este aparelho saiu da família");
                }
                let agora = novo.maior_visto;
                novo.ver_pedidos(agora);
            }
            escrever(caminho, &novo)?;
            novo.marca = marca(caminho);
        }
        *estado = Estado { visto_gravado: novo.maior_visto, ..novo };
        Ok(())
    }

    /// Um membro trocou com este aparelho.
    pub fn reconhecido(&self) {
        self.reconhecimento.lock().unwrap().aceite = true;
    }

    /// Um membro (`quem`) respondeu que não conhece este aparelho.
    pub fn nao_me_reconhece(&self, quem: &PublicIdentity) {
        self.reconhecimento.lock().unwrap().recusas.insert(quem.fingerprint());
    }

    /// Nenhum membro reconhece este aparelho: dois já o disseram (um, se só
    /// houver um outro), e nenhum trocou. Pode ser a cópia velha de um
    /// administrador retirado (ver «Revisão de `arrumacoes`» no PLANO).
    pub fn desconhecida(&self, eu: &PublicIdentity) -> bool {
        let Some(lista) = self.lista() else { return false };
        let outros = lista.membros(&self.cumpridos()).keys().filter(|i| **i != eu.fingerprint()).count();
        let r = self.reconhecimento.lock().unwrap();
        !r.aceite && outros > 0 && r.recusas.len() >= outros.min(2)
    }

    /// Sai da família: guarda o `familia.json` e o pino ao lado
    /// (`.saida-<instante>`), sem apagar, e fica sem família. Só num aparelho
    /// sem chave de administração desta família (esse retira-se pela raiz).
    pub fn sair(&self, caminho_admin: &Path) -> Result<()> {
        if self.minha_chave(caminho_admin).is_some() {
            bail!("este aparelho administra a família: retira-se com a raiz, não sai");
        }
        let mut estado = self.estado();
        if estado.lista.is_none() && estado.problema.is_none() {
            bail!("este aparelho não está em nenhuma família");
        }
        if let Some(caminho) = &self.caminho {
            let _trava = trancar(caminho);
            let sufixo = format!(".saida-{}", relogio());
            // O pino primeiro: sem ele, outro processo aberto já não regrava a
            // lista que tem em memória (ver `fundir`).
            for c in [caminho.with_file_name(PINO), caminho.clone()] {
                if std::fs::symlink_metadata(&c).is_ok() {
                    let mut destino = c.clone().into_os_string();
                    destino.push(&sufixo);
                    std::fs::rename(&c, &destino).with_context(|| format!("não consegui pôr de lado {}", c.display()))?;
                }
            }
        }
        *estado = Estado { marca: self.caminho.as_deref().and_then(marca), ..Estado::vazio() };
        *self.reconhecimento.lock().unwrap() = Reconhecimento::default();
        Ok(())
    }

    /// O que a lista diz de `quem`, agora.
    pub fn pertenca(&self, quem: &PublicIdentity) -> Pertenca {
        self.pertenca_em(quem, relogio())
    }

    fn pertenca_em(&self, quem: &PublicIdentity, sistema: u64) -> Pertenca {
        let mut estado = self.estado();
        let agora = estado.agora(sistema);
        if agora >= estado.visto_gravado.saturating_add(GRAVAR_VISTO) && estado.lista.is_some() {
            // Só protege contra um relógio atrasado depois de reabrir; se a
            // gravação falhar, a memória já tem o valor e segue-se.
            let novo = estado.clone();
            let _ = self.trocar(&mut estado, novo);
        }
        let Some(lista) = &estado.lista else { return Pertenca::Fora };
        match lista.pertenca(&quem.fingerprint(), &estado.cumpridos(agora)) {
            Pertenca::Membro { .. } if !estado.em_dia(agora) => Pertenca::Fora,
            p => p,
        }
    }

    /// Entra na família desta `lista`: fixa a raiz e a contagem começa agora.
    /// Só sem família ainda, e com pelo menos um administrador nomeado pela raiz
    /// (uma lista vazia fabrica-a qualquer um que conheça a chave pública da
    /// raiz). Já numa família, usa-se [`Familia::juntar`], que não renova.
    pub fn seguir(&self, lista: Lista) -> Result<()> {
        self.seguir_em(lista, relogio())
    }

    fn seguir_em(&self, lista: Lista, sistema: u64) -> Result<()> {
        *self.reconhecimento.lock().unwrap() = Reconhecimento::default();
        let mut estado = self.estado();
        if estado.lista.is_some() {
            bail!("este aparelho já está numa família");
        }
        if lista.administradores(&Cumpridos::new()).is_empty() {
            bail!("a lista não tem nenhum administrador nomeado pela raiz");
        }
        // A raiz fica fixada antes da lista: se a lista não gravar, o pino
        // não serve de nada e a próxima entrada substitui-o.
        if let (Some(caminho), None) = (&self.caminho, &estado.problema) {
            crate::disco::gravar_inteiro(&caminho.with_file_name(PINO), hex::encode(lista.raiz()).as_bytes())
                .context("não consegui fixar a raiz da família")?;
        }
        let agora = estado.agora(sistema);
        let mut novo = Estado { lista: Some(lista), renovada: agora, ..estado.clone() };
        novo.ver_pedidos(agora);
        self.trocar(&mut estado, novo)
    }

    /// Junta `lista` à que se segue. Devolve quantos atos eram novos. A
    /// validade recomeça se entrar um ato novo que conta, da raiz ou de um
    /// administrador em funções ([`Lista::renova`]); o contacto sozinho não
    /// renova (fecha o L1).
    pub fn juntar(&self, lista: &Lista) -> Result<usize> {
        self.juntar_em(lista, relogio())
    }

    fn juntar_em(&self, lista: &Lista, sistema: u64) -> Result<usize> {
        let mut estado = self.estado();
        let Some(atual) = &estado.lista else { bail!("este aparelho não está em nenhuma família") };
        let antes = atual.ids();
        let mut junta = atual.clone();
        let novos = junta.juntar(lista)?;
        if novos > 0 {
            let mut novo = Estado { lista: Some(junta), ..estado.clone() };
            let agora = novo.agora(sistema);
            novo.ver_pedidos(agora);
            novo.renovar_se(&antes, agora);
            self.trocar(&mut estado, novo)?;
        }
        Ok(novos)
    }

    /// Se este aparelho administra e a última presença dele tem mais de
    /// [`INTERVALO_DA_PRESENCA`], assina outra. Devolve se assinou.
    pub fn presenca(&self, caminho_admin: &Path) -> Result<bool> {
        self.presenca_em(caminho_admin, relogio())
    }

    fn presenca_em(&self, caminho_admin: &Path, sistema: u64) -> Result<bool> {
        let Some(lista) = self.lista() else { return Ok(false) };
        let Some(chave) = carregar_administracao(caminho_admin, &lista.raiz()) else { return Ok(false) };
        let eu = chave.publica();
        let cumpridos = {
            let mut e = self.estado();
            let agora = e.agora(sistema);
            e.cumpridos(agora)
        };
        if !lista.administradores(&cumpridos).contains_key(&eu) {
            return Ok(false);
        }
        // Pelo relógio de quem assina, nos dois lados da conta: um relógio
        // errado só muda quando sai a próxima.
        if lista.ultima_presenca(&eu).is_some_and(|t| sistema < t.saturating_add(INTERVALO_DA_PRESENCA.as_secs())) {
            return Ok(false);
        }
        self.assinar_em(&chave, Acao::Presenca, sistema)?;
        Ok(true)
    }

    /// A lista que se segue.
    pub fn lista(&self) -> Option<Lista> {
        self.estado().lista.clone()
    }

    /// A lista expirou neste aparelho (há lista, e já não está em dia).
    pub fn expirada(&self) -> bool {
        self.expirada_em(relogio())
    }

    fn expirada_em(&self, sistema: u64) -> bool {
        let mut estado = self.estado();
        let agora = estado.agora(sistema);
        estado.lista.is_some() && !estado.em_dia(agora)
    }

    /// Quanto falta para a lista expirar: `None` sem família ou se nunca
    /// expira; zero se já expirou.
    pub fn resta(&self) -> Option<Duration> {
        let mut estado = self.estado();
        let agora = estado.agora(relogio());
        let dias = estado.lista.as_ref()?.dias_de_validade(&estado.cumpridos(agora))?;
        let fim = estado.renovada.saturating_add(u64::from(dias) * DIA);
        Some(Duration::from_secs(fim.saturating_sub(agora)))
    }
}

/// Uma família acabada de fundar, ainda só em memória: a raiz, a chave de
/// administração deste aparelho e a lista em que a raiz a nomeia e ela inscreve
/// este aparelho. Nada se grava até [`Familia::criar`]; se se desistir antes, a
/// raiz perde-se e não fica família nenhuma.
pub struct Fundacao {
    raiz: ChaveDeFamilia,
    admin: ChaveDeFamilia,
    lista: Lista,
}

impl Fundacao {
    /// Funda uma família com `eu` como primeiro aparelho e administrador.
    pub fn nova(eu: &PublicIdentity) -> Result<Self> {
        let raiz = ChaveDeFamilia::gerar();
        let admin = ChaveDeFamilia::gerar();
        let nome = crate::mostravel(&eu.label);
        let mut lista = Lista::nova(raiz.publica());
        let agora = relogio();
        lista.assinar(
            &raiz,
            Acao::Nomear {
                admin: admin.publica(),
                nome: nome.clone(),
                aparelho: Some(eu.fingerprint()),
            },
            agora,
        )?;
        lista.assinar(
            &admin,
            Acao::Inscrever {
                impressao: eu.fingerprint(),
                nome,
            },
            agora,
        )?;
        Ok(Self { raiz, admin, lista })
    }

    /// A raiz, para a passar a papel ou a ficheiro antes de [`Familia::criar`].
    pub fn raiz(&self) -> &ChaveDeFamilia {
        &self.raiz
    }
}

const FORMATO_ADMIN: &str = "pombo-administracao-v1";

/// A chave de administração em disco, com a raiz da família a que pertence.
#[derive(Serialize, Deserialize)]
struct Administracao {
    formato: String,
    raiz: String,
    chave: String,
}

/// De que família é a chave de administração em `caminho`, sem a abrir.
fn raiz_da_administracao(caminho: &Path) -> Option<Chave> {
    let a: Administracao = serde_json::from_slice(&crate::disco::ler(caminho)?).ok()?;
    hex::decode(&a.raiz).ok()?.try_into().ok()
}

/// Lê a chave de administração de `caminho`, se for desta `raiz`.
pub fn carregar_administracao(caminho: &Path, raiz: &Chave) -> Option<ChaveDeFamilia> {
    let a: Administracao = serde_json::from_slice(&crate::disco::ler(caminho)?).ok()?;
    if a.formato != FORMATO_ADMIN || a.raiz != hex::encode(raiz) {
        return None;
    }
    let bytes: [u8; 32] = hex::decode(&a.chave).ok()?.try_into().ok()?;
    Some(ChaveDeFamilia::de_bytes(bytes))
}

/// Grava a chave de administração deste aparelho, com a raiz a que pertence.
pub fn gravar_administracao(caminho: &Path, raiz: &Chave, chave: &ChaveDeFamilia) -> Result<()> {
    let guardada =
        Administracao { formato: FORMATO_ADMIN.into(), raiz: hex::encode(raiz), chave: hex::encode(chave.bytes()) };
    crate::disco::gravar_inteiro(caminho, &serde_json::to_vec_pretty(&guardada)?)
        .with_context(|| format!("não consegui gravar {}", caminho.display()))
}

/// Grava a raiz cifrada com `palavra_passe` num ficheiro novo: nunca por cima de
/// outro, que podia ser a única cópia de uma chave.
pub fn gravar_raiz_cifrada(caminho: &Path, chave: &ChaveDeFamilia, palavra_passe: &str) -> Result<()> {
    crate::disco::gravar_novo(caminho, &raiz::cifrar(chave, palavra_passe)).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            anyhow::anyhow!("{} já existe; escolhe outro nome", caminho.display())
        } else {
            anyhow::Error::new(e).context(format!("não consegui gravar {}", caminho.display()))
        }
    })
}

impl Familia {
    /// Grava a família fundada: primeiro a chave de administração em
    /// `caminho_admin`, depois a lista. Só sem família ainda. A raiz não se grava
    /// e apaga-se da memória ao sair daqui. Se o programa morrer entre as duas
    /// gravações, fica uma chave de administração sem família, inofensiva, que
    /// a próxima criação substitui.
    pub fn criar(&self, fundacao: Fundacao, caminho_admin: &Path) -> Result<()> {
        if let Some(problema) = self.problema() {
            bail!("{problema}; não se escreve por cima");
        }
        if self.estado().lista.is_some() {
            bail!("este aparelho já está numa família");
        }
        let Fundacao { raiz, admin, lista } = fundacao;
        drop(raiz);
        gravar_administracao(caminho_admin, &lista.raiz(), &admin)?;
        self.seguir(lista)
    }

    /// Assina `acao` com `chave` (a raiz ou a de administração deste aparelho)
    /// e grava. Recusa o que não faria nada (ver `Lista::porque_nao`).
    pub fn assinar(&self, chave: &ChaveDeFamilia, acao: Acao) -> Result<()> {
        self.assinar_em(chave, acao, relogio())
    }

    fn assinar_em(&self, chave: &ChaveDeFamilia, acao: Acao, sistema: u64) -> Result<()> {
        let mut estado = self.estado();
        let agora = estado.agora(sistema);
        let Some(atual) = &estado.lista else { bail!("este aparelho não está em nenhuma família") };
        if let Some(porque) = atual.porque_nao(&chave.publica(), &acao, &estado.cumpridos(agora)) {
            bail!("{porque}");
        }
        let antes = atual.ids();
        let mut lista = atual.clone();
        lista.assinar(chave, acao, sistema)?;
        let mut novo = Estado { lista: Some(lista), ..estado.clone() };
        novo.ver_pedidos(agora);
        novo.renovar_se(&antes, agora);
        self.trocar(&mut estado, novo)
    }

    /// Os pedidos de retirada que já valem neste aparelho.
    pub fn cumpridos(&self) -> Cumpridos {
        let mut estado = self.estado();
        let agora = estado.agora(relogio());
        estado.cumpridos(agora)
    }

    /// Quanto falta para o pedido `id` valer neste aparelho (zero se já vale).
    pub fn falta(&self, id: &IdDeAto) -> Option<Duration> {
        let mut estado = self.estado();
        let agora = estado.agora(relogio());
        let visto = *estado.pedidos_vistos.get(id)?;
        let fim = visto.saturating_add(ESPERA_DA_RETIRADA.as_secs());
        Some(Duration::from_secs(fim.saturating_sub(agora)))
    }

    /// Se `chave` é a raiz da família que este aparelho segue.
    pub fn e_a_raiz(&self, chave: &Chave) -> bool {
        self.estado().lista.as_ref().is_some_and(|l| &l.raiz() == chave)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pombo_correio_core::{
        familia::{Acao, ChaveDeFamilia},
        identity::Identity,
    };

    struct Montagem {
        raiz: ChaveDeFamilia,
        admin: ChaveDeFamilia,
        lista: Lista,
        tablet: PublicIdentity,
    }

    /// Uma família com um administrador e o tablet inscrito.
    fn montagem() -> Montagem {
        let raiz = ChaveDeFamilia::gerar();
        let admin = ChaveDeFamilia::gerar();
        let tablet = Identity::generate("Tablet").public();
        let mut lista = Lista::nova(raiz.publica());
        lista.assinar(&raiz, Acao::Nomear { admin: admin.publica(), nome: "A".into(), aparelho: None }, 0).unwrap();
        lista.assinar(&admin, Acao::Inscrever { impressao: tablet.fingerprint(), nome: "Tablet".into() }, 0).unwrap();
        Montagem { raiz, admin, lista, tablet }
    }

    /// Bem no futuro: o relógio real nunca o apanha, e os testes com tempo
    /// injetado não dependem do dia em que correm.
    const T0: u64 = 4_000_000_000;

    /// A lista de `f` com uma presença nova de `admin`.
    fn com_presenca(f: &Familia, admin: &ChaveDeFamilia, quando: u64) -> Lista {
        let mut l = f.lista().unwrap();
        l.assinar(admin, Acao::Presenca, quando).unwrap();
        l
    }

    #[test]
    fn criar_grava_a_administracao_e_a_lista_e_so_uma_vez() {
        let d = std::env::temp_dir().join(format!("pombo-criar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let eu = Identity::generate("Portátil").public();
        let f = Familia::carregar(d.join("familia.json"));
        let fundacao = Fundacao::nova(&eu).unwrap();
        let raiz = fundacao.raiz().publica();
        let segredo = hex::encode(fundacao.raiz().bytes());
        f.criar(fundacao, &d.join("administracao")).unwrap();

        // A lista sobrevive a reabrir; este aparelho é membro; a raiz confere.
        let reaberta = Familia::carregar(d.join("familia.json"));
        assert!(matches!(reaberta.pertenca(&eu), Pertenca::Membro { .. }));
        assert!(reaberta.e_a_raiz(&raiz));
        assert!(!reaberta.e_a_raiz(&ChaveDeFamilia::gerar().publica()));
        // A chave de administração é a nomeada pela raiz, e só abre para ela.
        let admin = carregar_administracao(&d.join("administracao"), &raiz).unwrap();
        assert!(reaberta.lista().unwrap().administradores(&Cumpridos::new()).contains_key(&admin.publica()));
        assert!(carregar_administracao(&d.join("administracao"), &[0; 32]).is_none());
        // A raiz não ficou em claro em lado nenhum.
        for ficheiro in std::fs::read_dir(&d).unwrap() {
            let bytes = std::fs::read(ficheiro.unwrap().path()).unwrap();
            assert!(!String::from_utf8_lossy(&bytes).contains(&segredo));
        }
        // Criar outra vez, já com família, não mexe na administração.
        let antes = std::fs::read(d.join("administracao")).unwrap();
        assert!(reaberta.criar(Fundacao::nova(&eu).unwrap(), &d.join("administracao")).is_err());
        assert_eq!(std::fs::read(d.join("administracao")).unwrap(), antes);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn um_ato_estragado_no_ficheiro_avisa_e_nao_se_escreve_por_cima() {
        let d = std::env::temp_dir().join(format!("pombo-estragado-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mut m = montagem();
        m.lista
            .assinar(&m.admin, Acao::Revogar { impressao: m.tablet.fingerprint(), nome: "Tablet".into() }, 0)
            .unwrap();
        let f = Familia::carregar(d.join("familia.json"));
        f.seguir_em(m.lista, T0).unwrap();
        // Estraga a assinatura de um ato no disco.
        let caminho = d.join("familia.json");
        let mut g: serde_json::Value = serde_json::from_slice(&std::fs::read(&caminho).unwrap()).unwrap();
        // A revogação: é o que não se pode perder.
        let i = g["lista"]["atos"]
            .as_array()
            .unwrap()
            .iter()
            .position(|a| a["corpo"].as_str().unwrap().contains("\"revogar\""))
            .unwrap();
        let assinatura = g["lista"]["atos"][i]["assinatura"].as_str().unwrap().to_string();
        let trocada = format!("{}{}", if assinatura.starts_with('0') { '1' } else { '0' }, &assinatura[1..]);
        g["lista"]["atos"][i]["assinatura"] = trocada.into();
        std::fs::write(&caminho, serde_json::to_vec(&g).unwrap()).unwrap();
        let antes = std::fs::read(&caminho).unwrap();

        let reaberta = Familia::carregar(caminho.clone());
        assert!(reaberta.problema().is_some_and(|p| p.contains("não valem")));
        // Gravar (o instante visto, uma renovação) não apaga o ato do disco.
        let _ = reaberta.pertenca_em(&m.tablet, T0 + 10 * DIA);
        assert!(reaberta.juntar_em(&com_presenca(&reaberta, &m.admin, 1), T0 + 10 * DIA).is_err());
        assert_eq!(std::fs::read(&caminho).unwrap(), antes);

        // Reparar na instância aberta (a da app): o ficheiro fica copiado tal
        // como estava, o novo só tem o que vale, e a própria instância deixa
        // de ter o problema e volta a gravar.
        let copia = reaberta.reparar().unwrap();
        assert_eq!(std::fs::read(&copia).unwrap(), antes);
        assert!(reaberta.problema().is_none());
        reaberta.juntar_em(&com_presenca(&reaberta, &m.admin, 1), T0 + 11 * DIA).unwrap();
        assert!(Familia::carregar(caminho.clone()).problema().is_none());
        assert!(reaberta.reparar().is_err(), "não há nada a reparar");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A app aberta e o terminal na mesma pasta: o que um grava, o outro vê
    /// e não apaga.
    #[test]
    fn dois_processos_no_mesmo_ficheiro_nao_perdem_atos_um_do_outro() {
        let d = pasta("dois-processos");
        let m = montagem();
        let caminho = d.join("familia.json");
        let app = Familia::carregar(caminho.clone());
        app.seguir_em(m.lista.clone(), T0).unwrap();
        assert!(matches!(app.pertenca_em(&m.tablet, T0), Pertenca::Membro { .. }));
        // O terminal revoga o tablet.
        let terminal = Familia::carregar(caminho.clone());
        terminal
            .assinar_em(&m.admin, Acao::Revogar { impressao: m.tablet.fingerprint(), nome: "Tablet".into() }, T0 + 1)
            .unwrap();
        // A app vê-o logo, sem reabrir...
        assert_eq!(app.pertenca_em(&m.tablet, T0 + 2), Pertenca::Revogado);
        // ...e a ação seguinte dela não o apaga.
        app.assinar_em(&m.admin, Acao::Validade { dias: Some(30) }, T0 + 3).unwrap();
        assert_eq!(Familia::carregar(caminho.clone()).pertenca_em(&m.tablet, T0 + 4), Pertenca::Revogado);
        // Ao contrário também: o terminal com um retrato antigo grava, e o
        // que a app tinha gravado depois volta a juntar-se.
        let antigo = Familia::carregar(caminho.clone());
        app.assinar_em(&m.admin, Acao::Validade { dias: Some(365) }, T0 + 5).unwrap();
        antigo.assinar_em(&m.admin, Acao::Presenca, T0 + 6).unwrap();
        let lida = Familia::carregar(caminho.clone()).lista().unwrap();
        assert_eq!(lida.dias_de_validade(&Cumpridos::new()), Some(365), "a validade da app perdeu-se");
        assert_eq!(lida.ultima_presenca(&m.admin.publica()), Some(T0 + 6));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Desconhecida: dois membros dizem que não conhecem este aparelho e
    /// nenhum trocou. Um que troque desfaz o aviso; entrar noutra recomeça.
    #[test]
    fn desconhecida_so_sem_nenhum_membro_que_troque() {
        let m = montagem();
        let eu = Identity::generate("Eu").public();
        let outro = Identity::generate("Outro").public();
        let mut lista = m.lista.clone();
        for quem in [&eu, &outro] {
            lista.assinar(&m.admin, Acao::Inscrever { impressao: quem.fingerprint(), nome: "x".into() }, 0).unwrap();
        }
        let f = Familia::nenhuma();
        f.seguir_em(lista, T0).unwrap();
        f.nao_me_reconhece(&m.tablet);
        assert!(!f.desconhecida(&eu), "um só, havendo dois outros membros");
        f.nao_me_reconhece(&outro);
        assert!(f.desconhecida(&eu));
        f.reconhecido();
        assert!(!f.desconhecida(&eu), "um membro trocou");
    }

    /// O `familia.json` desaparece com a app aberta (o pino fica): a lista em
    /// memória não se perde, e a ação seguinte volta a gravá-la. Sair tira o
    /// pino primeiro, e aí outro processo não a regrava.
    #[test]
    fn um_ficheiro_que_desaparece_nao_leva_a_lista_mas_sair_leva() {
        let d = pasta("desaparece");
        let m = montagem();
        let caminho = d.join("familia.json");
        let app = Familia::carregar(caminho.clone());
        app.seguir_em(m.lista.clone(), T0).unwrap();
        std::fs::remove_file(&caminho).unwrap();
        app.assinar_em(&m.admin, Acao::Validade { dias: Some(30) }, T0 + 1).unwrap();
        let lida = Familia::carregar(caminho.clone()).lista().expect("a lista perdeu-se");
        assert!(matches!(lida.pertenca(&m.tablet.fingerprint(), &Cumpridos::new()), Pertenca::Membro { .. }));
        // Sair noutro processo: a app, ao agir, não ressuscita a família.
        let outro = Familia::carregar(caminho.clone());
        outro.sair(&d.join("administracao")).unwrap();
        assert!(app.assinar_em(&m.admin, Acao::Validade { dias: Some(90) }, T0 + 2).is_err());
        assert!(!caminho.exists(), "a família voltou depois de sair");
        assert!(app.lista().is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Alguém grava por cima um retrato antigo, sem juntar (uma versão
    /// anterior, uma cópia à mão): quem tem os atos em memória volta a
    /// pô-los no disco ao dar pela mudança, sem esperar pela próxima ação.
    #[test]
    fn um_retrato_antigo_gravado_por_cima_e_curado_ao_ler() {
        let d = pasta("curar");
        let m = montagem();
        let caminho = d.join("familia.json");
        let app = Familia::carregar(caminho.clone());
        app.seguir_em(m.lista.clone(), T0).unwrap();
        let antes = std::fs::read(&caminho).unwrap();
        app.assinar_em(&m.admin, Acao::Revogar { impressao: m.tablet.fingerprint(), nome: "Tablet".into() }, T0 + 1)
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&caminho, antes).unwrap();
        assert_eq!(app.pertenca_em(&m.tablet, T0 + 2), Pertenca::Revogado);
        assert_eq!(Familia::carregar(caminho.clone()).pertenca_em(&m.tablet, T0 + 3), Pertenca::Revogado);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_espera_de_um_pedido_que_chega_no_ficheiro_grava_se_ao_abrir() {
        let d = pasta("pedido-no-ficheiro");
        let m = montagem();
        let outro = ChaveDeFamilia::gerar();
        let caminho = d.join("familia.json");
        let f = Familia::carregar(caminho.clone());
        f.seguir_em(m.lista, T0).unwrap();
        f.assinar_em(
            &m.raiz,
            Acao::Nomear {
                admin: outro.publica(),
                nome: "O".into(),
                aparelho: None,
            },
            T0,
        )
        .unwrap();
        f.assinar_em(
            &outro,
            Acao::PedirRetirada {
                admin: m.admin.publica(),
                nome: "A".into(),
                mantem: vec![],
            },
            T0,
        )
        .unwrap();
        // Como um ficheiro copiado de outro aparelho, ou de uma versão anterior:
        // o pedido está lá, a hora a que se viu não.
        let mut g: serde_json::Value = serde_json::from_slice(&std::fs::read(&caminho).unwrap()).unwrap();
        g.as_object_mut().unwrap().remove("pedidos_vistos");
        std::fs::write(&caminho, serde_json::to_vec(&g).unwrap()).unwrap();

        let visto = |caminho: &Path| -> Option<u64> {
            let g: serde_json::Value = serde_json::from_slice(&std::fs::read(caminho).unwrap()).unwrap();
            g["pedidos_vistos"].as_object()?.values().next()?.as_u64()
        };
        drop(Familia::carregar(caminho.clone()));
        let primeira = visto(&caminho).expect("abrir não gravou quando se viu o pedido");
        // Abrir outra vez não recomeça a contagem.
        drop(Familia::carregar(caminho.clone()));
        assert_eq!(visto(&caminho), Some(primeira));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_espera_da_retirada_conta_se_neste_aparelho_e_sobrevive_a_reabrir() {
        let d = std::env::temp_dir().join(format!("pombo-retirada-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let m = montagem();
        let raiz = m.raiz;
        let outro = ChaveDeFamilia::gerar();
        let f = Familia::carregar(d.join("familia.json"));
        f.seguir_em(m.lista, T0).unwrap();
        f.assinar_em(
            &raiz,
            Acao::Nomear {
                admin: outro.publica(),
                nome: "O".into(),
                aparelho: None,
            },
            T0,
        )
        .unwrap();
        let pedir = Acao::PedirRetirada {
            admin: m.admin.publica(),
            nome: "A".into(),
            mantem: vec![],
        };
        f.assinar_em(&outro, pedir.clone(), T0).unwrap();
        // Repetir o pedido não faz nada, e recusa-se.
        assert!(f.assinar_em(&outro, pedir, T0).is_err());
        let administra = |f: &Familia, t: u64| {
            let mut e = f.estado.lock().unwrap();
            let agora = e.agora(t);
            e.lista.as_ref().unwrap().administradores(&e.cumpridos(agora)).contains_key(&m.admin.publica())
        };
        let espera = ESPERA_DA_RETIRADA.as_secs();
        assert!(administra(&f, T0 + espera - 1));
        // Reaberto, a contagem continua do mesmo sítio.
        let f = Familia::carregar(d.join("familia.json"));
        assert!(administra(&f, T0 + espera - 1));
        assert!(!administra(&f, T0 + espera));
        // Saiu, e o pedido tinha `mantem` vazio: o tablet que ele inscreveu
        // deixa de ser membro.
        assert_eq!(f.pertenca_em(&m.tablet, T0 + espera), Pertenca::Fora);
        // O visado cancela depois de valer: volta, e o tablet com ele.
        let pedido = f.lista().unwrap().pedidos()[0].id;
        f.assinar_em(&m.admin, Acao::CancelarRetirada { pedido }, T0 + espera).unwrap();
        assert!(administra(&f, T0 + espera + 1));
        assert!(matches!(f.pertenca_em(&m.tablet, T0 + espera + 1), Pertenca::Membro { .. }));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn um_pedido_que_chega_por_juntar_conta_desde_que_chegou() {
        let m = montagem();
        let outro = ChaveDeFamilia::gerar();
        let mut lista = m.lista.clone();
        lista
            .assinar(
                &m.raiz,
                Acao::Nomear {
                    admin: outro.publica(),
                    nome: "O".into(),
                    aparelho: None,
                },
                0,
            )
            .unwrap();
        let f = Familia::nenhuma();
        f.seguir_em(lista.clone(), T0).unwrap();
        // O pedido foi assinado «há muito tempo», mas só chega agora.
        lista
            .assinar(
                &outro,
                Acao::PedirRetirada {
                    admin: m.admin.publica(),
                    nome: "A".into(),
                    mantem: vec![],
                },
                0,
            )
            .unwrap();
        f.estado.lock().unwrap().agora(T0 + 100 * DIA);
        f.juntar(&lista).unwrap();
        let id = lista.pedidos()[0].id;
        assert!(f.falta(&id).unwrap() > ESPERA_DA_RETIRADA - Duration::from_secs(60));
    }

    fn pasta(nome: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pombo-familia-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn um_ato_repetido_no_ficheiro_nao_e_um_problema() {
        let d = pasta("repetido");
        let m = montagem();
        Familia::carregar(d.join("familia.json")).seguir_em(m.lista, T0).unwrap();
        let caminho = d.join("familia.json");
        let mut g: serde_json::Value = serde_json::from_slice(&std::fs::read(&caminho).unwrap()).unwrap();
        let primeiro = g["lista"]["atos"][0].clone();
        g["lista"]["atos"].as_array_mut().unwrap().push(primeiro);
        std::fs::write(&caminho, serde_json::to_vec(&g).unwrap()).unwrap();
        let f = Familia::carregar(caminho);
        assert!(f.problema().is_none(), "{:?}", f.problema());
        f.juntar_em(&com_presenca(&f, &m.admin, 1), T0 + DIA).unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn uma_lista_vazia_fabricada_nao_e_uma_familia() {
        let d = pasta("vazia");
        let raiz = ChaveDeFamilia::gerar().publica();
        let guardado = serde_json::json!({ "lista": { "raiz": hex::encode(raiz), "atos": [] }, "renovada": 0, "maior_visto": 0 });
        std::fs::write(d.join("familia.json"), serde_json::to_vec(&guardado).unwrap()).unwrap();
        let f = Familia::carregar(d.join("familia.json"));
        assert!(f.lista().is_none());
        assert!(f.problema().is_some_and(|p| p.contains("sem administradores")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn um_familia_json_de_outra_familia_nao_troca_de_familia_calado() {
        let (a, b) = (pasta("troca-a"), pasta("troca-b"));
        let eu = Identity::generate("Portátil").public();
        let fa = Fundacao::nova(&eu).unwrap();
        let raiz_a = fa.raiz().publica();
        Familia::carregar(a.join("familia.json")).criar(fa, &a.join("administracao")).unwrap();
        Familia::carregar(b.join("familia.json")).criar(Fundacao::nova(&eu).unwrap(), &b.join("administracao")).unwrap();
        std::fs::copy(b.join("familia.json"), a.join("familia.json")).unwrap();
        let f = Familia::carregar(a.join("familia.json"));
        assert!(f.lista().is_none() && !f.e_a_raiz(&raiz_a));
        assert!(f.problema().is_some_and(|p| p.contains("outra família")));
        // E não se grava por cima: a família de A volta se o ficheiro voltar.
        assert!(f.criar(Fundacao::nova(&eu).unwrap(), &a.join("administracao")).is_err());
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn expira_por_duracao_e_o_relogio_para_tras_nao_estica() {
        let m = montagem();
        let f = Familia::nenhuma();
        f.seguir_em(m.lista, T0).unwrap();
        let membro = |t| matches!(f.pertenca_em(&m.tablet, t), Pertenca::Membro { .. });

        // Uma presença nova do administrador recomeça a contagem.
        f.juntar_em(&com_presenca(&f, &m.admin, 1), T0 + 89 * DIA).unwrap();
        assert!(membro(T0 + 179 * DIA));
        assert!(!membro(T0 + 179 * DIA + 1));
        // Já se viu um instante depois do fim: atrasar o relógio não ressuscita.
        assert!(!membro(T0));
        // A mesma lista outra vez não traz nada de novo, e não renova.
        let mesma = f.lista().unwrap();
        assert_eq!(f.juntar_em(&mesma, T0 + 180 * DIA).unwrap(), 0);
        assert!(!membro(T0 + 180 * DIA));
    }

    #[test]
    fn expirada_diz_se_e_um_ato_de_quem_administra_ressuscita() {
        let m = montagem();
        let f = Familia::nenhuma();
        f.seguir_em(m.lista, T0).unwrap();
        assert!(!f.expirada_em(T0 + 90 * DIA));
        assert!(f.expirada_em(T0 + 90 * DIA + 1));
        f.juntar_em(&com_presenca(&f, &m.admin, 1), T0 + 100 * DIA).unwrap();
        assert!(!f.expirada_em(T0 + 100 * DIA));
    }

    #[test]
    fn so_um_membro_renova_e_entrar_so_uma_vez() {
        let m = montagem();
        let f = Familia::nenhuma();
        // Uma lista vazia da mesma raiz fabrica-a qualquer um: não serve para entrar.
        assert!(f.seguir_em(Lista::nova(m.lista.raiz()), T0).is_err());
        f.seguir_em(m.lista.clone(), T0).unwrap();
        // Já dentro, entrar outra vez (mesmo com a mesma lista) não renova.
        assert!(f.seguir_em(m.lista.clone(), T0 + 80 * DIA).is_err());
        // Um ato novo de um administrador retirado não renova: é o caso de
        // quem já não manda, e de um revogado que traga listas de outro lado.
        let outro = ChaveDeFamilia::gerar();
        let mut l = m.lista.clone();
        l.assinar(
            &m.raiz,
            Acao::Nomear {
                admin: outro.publica(),
                nome: "O".into(),
                aparelho: None,
            },
            0,
        )
        .unwrap();
        l.assinar(&outro, Acao::Presenca, 0).unwrap();
        let mantem = l.atos_de(&outro.publica());
        l.assinar(
            &m.raiz,
            Acao::Retirar {
                admin: outro.publica(),
                nome: "O".into(),
                mantem,
            },
            0,
        )
        .unwrap();
        let g = Familia::nenhuma();
        g.seguir_em(l.clone(), T0).unwrap();
        // Assinada pela biblioteca depois de retirado: entra, não conta, não renova.
        let mut tarde = l;
        tarde.assinar(&outro, Acao::Presenca, 9).unwrap();
        assert_eq!(g.juntar_em(&tarde, T0 + 85 * DIA).unwrap(), 1);
        assert!(!matches!(g.pertenca_em(&m.tablet, T0 + 91 * DIA), Pertenca::Membro { .. }), "renovou sem ato de quem administra");
    }

    #[test]
    fn a_presenca_assina_se_uma_vez_por_semana_e_renova_quem_a_recebe() {
        let d = pasta("presenca");
        let eu = Identity::generate("Portátil").public();
        let f = Familia::carregar(d.join("familia.json"));
        f.criar(Fundacao::nova(&eu).unwrap(), &d.join("administracao")).unwrap();
        let admin = d.join("administracao");
        assert!(f.presenca_em(&admin, T0).unwrap(), "a primeira presença");
        assert!(!f.presenca_em(&admin, T0 + DIA).unwrap(), "outra no mesmo dia");
        let semana = INTERVALO_DA_PRESENCA.as_secs();
        assert!(f.presenca_em(&admin, T0 + semana).unwrap());
        // Quem não administra não assina.
        assert!(!Familia::nenhuma().presenca_em(&admin, T0).unwrap());
        assert!(!f.presenca_em(&d.join("sem-chave"), T0 + 3 * semana).unwrap());
        // Um membro que a recebe renova: segue a lista antiga e expira sem ela.
        let membro = Familia::nenhuma();
        let mut antiga = f.lista().unwrap();
        antiga = {
            let mut t = antiga.exportar();
            t.atos.retain(|a| !a.corpo.contains("\"presenca\""));
            Lista::importar(t, pombo_correio_core::familia::Rigor::Tudo).unwrap()
        };
        membro.seguir_em(antiga, T0).unwrap();
        membro.juntar_em(&f.lista().unwrap(), T0 + 89 * DIA).unwrap();
        assert_eq!(membro.estado.lock().unwrap().renovada, T0 + 89 * DIA);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn entrar_fixa_a_raiz_e_outra_familia_no_ficheiro_nao_se_segue() {
        let (a, b) = (pasta("pino-a"), pasta("pino-b"));
        let m = montagem();
        let n = Familia::carregar(a.join("familia.json"));
        n.seguir_em(m.lista.clone(), T0).unwrap();
        assert_eq!(ler_pino(&a.join(PINO)), Some(m.lista.raiz()));
        // Um familia.json de outra família posto no lugar: não se segue, e diz-se.
        let outra = montagem();
        Familia::carregar(b.join("familia.json")).seguir_em(outra.lista, T0).unwrap();
        std::fs::copy(b.join("familia.json"), a.join("familia.json")).unwrap();
        let f = Familia::carregar(a.join("familia.json"));
        assert!(f.lista().is_none());
        assert!(f.problema().is_some_and(|p| p.contains("outra família")));
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }

    /// Um membro que já seguia a lista antes do pino fixa a raiz no primeiro
    /// arranque; daí em diante, um ficheiro de outra raiz não se segue.
    #[test]
    fn um_membro_sem_pino_fixa_a_raiz_ao_abrir() {
        let (a, b) = (pasta("sem-pino-a"), pasta("sem-pino-b"));
        let m = montagem();
        Familia::carregar(a.join("familia.json"))
            .seguir_em(m.lista.clone(), T0)
            .unwrap();
        std::fs::remove_file(a.join(PINO)).unwrap();
        assert!(Familia::carregar(a.join("familia.json")).lista().is_some());
        assert_eq!(
            ler_pino(&a.join(PINO)),
            Some(m.lista.raiz()),
            "fixou ao abrir"
        );
        let outra = montagem();
        Familia::carregar(b.join("familia.json"))
            .seguir_em(outra.lista, T0)
            .unwrap();
        std::fs::copy(b.join("familia.json"), a.join("familia.json")).unwrap();
        assert!(Familia::carregar(a.join("familia.json")).lista().is_none());
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }

    /// O `carregar` grava os pedidos vistos juntando o disco: um ato que
    /// outro processo gravou entretanto não se apaga.
    #[test]
    fn gravar_os_pedidos_vistos_nao_apaga_um_ato_de_outro_processo() {
        let d = pasta("pedidos-juntando");
        let m = montagem();
        let caminho = d.join("familia.json");
        Familia::carregar(caminho.clone())
            .seguir_em(m.lista.clone(), T0)
            .unwrap();
        let lido = ler_do_disco(&caminho);
        // Outro processo revoga o tablet depois desta leitura.
        Familia::carregar(caminho.clone())
            .assinar_em(
                &m.admin,
                Acao::Revogar {
                    impressao: m.tablet.fingerprint(),
                    nome: "Tablet".into(),
                },
                T0 + 1,
            )
            .unwrap();
        gravar_juntando(&caminho, &lido);
        assert_eq!(
            Familia::carregar(caminho).pertenca_em(&m.tablet, T0 + 2),
            Pertenca::Revogado
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Um FIFO no lugar da trava não prende quem escreve (era a classe do D6).
    #[cfg(unix)]
    #[test]
    fn um_fifo_na_trava_nao_prende() {
        let d = pasta("trava-fifo");
        let caminho = d.join("familia.json");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(caminho.with_extension("trava"))
                .status()
                .unwrap()
                .success()
        );
        let m = montagem();
        let (tx, rx) = std::sync::mpsc::channel();
        let c = caminho.clone();
        std::thread::spawn(move || {
            let r = Familia::carregar(c).seguir_em(m.lista, T0);
            let _ = tx.send(r.is_ok());
        });
        assert_eq!(
            rx.recv_timeout(std::time::Duration::from_secs(5)),
            Ok(true),
            "prendeu ou falhou"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn valores_extremos_no_ficheiro_nao_rebentam() {
        let m = montagem();
        let f = Familia::nenhuma();
        f.seguir_em(m.lista, T0).unwrap();
        {
            let mut e = f.estado.lock().unwrap();
            e.visto_gravado = u64::MAX;
            e.renovada = u64::MAX;
        }
        drop(f.pertenca_em(&m.tablet, u64::MAX));
        let _ = f.resta();
    }

    #[test]
    fn expirada_os_revogados_continuam_revogados() {
        let mut m = montagem();
        m.lista
            .assinar(&m.admin, Acao::Revogar { impressao: m.tablet.fingerprint(), nome: "Tablet".into() }, 0)
            .unwrap();
        let f = Familia::nenhuma();
        f.seguir_em(m.lista, T0).unwrap();
        assert_eq!(f.pertenca_em(&m.tablet, T0 + 1000 * DIA), Pertenca::Revogado);
    }

    #[test]
    fn nunca_nao_expira_e_sem_familia_ninguem_e_membro() {
        let mut m = montagem();
        m.lista.assinar(&m.admin, Acao::Validade { dias: None }, 0).unwrap();
        let f = Familia::nenhuma();
        assert_eq!(f.pertenca_em(&m.tablet, T0), Pertenca::Fora);
        f.seguir_em(m.lista, T0).unwrap();
        assert!(matches!(f.pertenca_em(&m.tablet, T0 + 5000 * DIA), Pertenca::Membro { .. }));
    }

    #[test]
    fn outra_familia_recusa_se_e_juntar_nao_renova() {
        let m = montagem();
        let f = Familia::nenhuma();
        f.seguir_em(m.lista.clone(), T0).unwrap();
        assert!(f.seguir_em(montagem().lista, T0).is_err());
        assert!(f.juntar(&montagem().lista).is_err(), "juntou uma lista de outra família");

        let mut mais = m.lista.clone();
        mais.assinar(&m.admin, Acao::Inscrever { impressao: [5; 32], nome: "x".into() }, 0).unwrap();
        assert_eq!(f.juntar(&mais).unwrap(), 1);
        assert_eq!(f.juntar(&mais).unwrap(), 0);
        // A contagem continua a ser a de T0.
        assert!(!matches!(f.pertenca_em(&m.tablet, T0 + 91 * DIA), Pertenca::Membro { .. }));
    }

    #[test]
    fn uma_lista_grande_le_se_e_um_ficheiro_ilegivel_nao_se_apaga() {
        let dir = std::env::temp_dir().join(format!("pombo-familia-grande-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let caminho = dir.join("familia.json");
        // Mais de 1 MiB, o limite dos outros registos.
        let mut m = montagem();
        for i in 0..2500u32 {
            let mut impressao = [0u8; 32];
            impressao[..4].copy_from_slice(&i.to_be_bytes());
            let nome = format!("{i:>120}");
            m.lista.assinar(&m.admin, Acao::Revogar { impressao, nome }, 0).unwrap();
        }
        Familia::carregar(caminho.clone()).seguir_em(m.lista, T0).unwrap();
        assert!(std::fs::metadata(&caminho).unwrap().len() > 1 << 20);
        let f = Familia::carregar(caminho.clone());
        assert!(f.problema().is_none());
        assert_eq!(f.lista().unwrap().revogados(&Cumpridos::new()).len(), 2500);

        // Ilegível: sem família, com o problema à vista, e nada por cima.
        std::fs::write(&caminho, b"lixo").unwrap();
        let f = Familia::carregar(caminho.clone());
        assert!(f.problema().is_some());
        assert!(f.seguir_em(montagem().lista, T0).is_err());
        assert_eq!(std::fs::read(&caminho).unwrap(), b"lixo");
        // Em falta não é problema: é só não estar numa família.
        assert!(Familia::carregar(dir.join("nenhum.json")).problema().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sobrevive_a_reabrir_com_a_contagem_e_o_maior_instante() {
        let dir = std::env::temp_dir().join(format!("pombo-familia-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let caminho = dir.join("familia.json");
        let m = montagem();
        let f = Familia::carregar(caminho.clone());
        f.seguir_em(m.lista, T0).unwrap();
        // Visto um instante muito à frente (grava-se, passada a margem).
        assert_eq!(f.pertenca_em(&m.tablet, T0 + 100 * DIA), Pertenca::Fora);
        drop(f);

        let f = Familia::carregar(caminho.clone());
        // O relógio voltou atrás com o aparelho desligado: continua expirada.
        assert_eq!(f.pertenca_em(&m.tablet, T0 + DIA), Pertenca::Fora);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&caminho).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
