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
    family::{Action, Key, FamilyKey, Matured, EntryId, Fingerprint, List, Membership, Rigor, Transport},
    root,
    identity::PublicIdentity,
};
use serde::{Deserialize, Serialize};

const DAY: u64 = 24 * 60 * 60;
/// Maior `familia.json` que se lê ou grava. A lista só cresce (nenhum ato se
/// apaga) e cada ato tem um nome limitado: isto dá dezenas de milhares de atos.
/// Não é o limite dos registos de confiança, que não guardam revogações.
const LIST_LIMIT: u64 = 16 << 20;
/// De quanto em quanto se grava o maior instante visto só por se ter olhado
/// para a lista. Um relógio atrasado depois de um arranque ganha no máximo isto.
const SAVE_SEEN: u64 = 60 * 60;
/// Quanto tempo um pedido de retirada de um administrador tem de estar à
/// vista **neste aparelho** antes de valer.
pub const REMOVAL_WAIT: Duration = Duration::from_secs(48 * 60 * 60);

/// De quanto em quanto tempo um aparelho de administração assina uma presença.
pub const PRESENCE_INTERVAL: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// O ficheiro, ao lado do `familia.json`, com a raiz da família a que este
/// aparelho entrou: um `familia.json` de outra não se segue.
const PIN: &str = "familia-raiz";

/// Grava `estado` sob a trava, **relido e junto** com o disco: outro processo
/// pode ter gravado um ato desde que se leu, e gravar o que se leu apagava-o.
/// Devolve o estado junto (o que ficou no disco, se gravou).
fn save_merging(path: &Path, state: &State) -> State {
    let _lock = lock_file(path);
    let mut f = merge_with_disk(state, read_from_disk(path), path);
    if f.problem.is_none() && write(path, &f).is_ok() {
        f.seen_saved = f.max_seen;
        f.stamp = stamp(path);
    }
    f
}

/// Um aparelho que já seguia uma lista antes de haver pino (ou que a recebeu
/// por cópia) fixa a raiz no primeiro arranque com uma lista que vale. Confia
/// nesse ficheiro, e só nesse: a partir daí, um de outra raiz não se segue.
fn pin_root_if_missing(path: &Path, state: &State) {
    let pin = path.with_file_name(PIN);
    if let (Some(list), None) = (&state.list, &state.problem)
        && std::fs::symlink_metadata(&pin).is_err()
        && admin_key_root(&path.with_file_name("administracao")).is_none()
    {
        let _ = crate::disk::write_whole(&pin, hex::encode(list.root()).as_bytes());
    }
}

fn read_pin(path: &Path) -> Option<Key> {
    let text = crate::disk::read(path)?;
    hex::decode(String::from_utf8(text).ok()?.trim()).ok()?.try_into().ok()
}

/// Como fica em disco.
#[derive(Default, Clone, Serialize, Deserialize)]
struct Saved {
    #[serde(rename = "lista")]
    list: Option<Transport>,
    /// Segundos desde 1970, pelo relógio deste aparelho, em que a lista foi
    /// recebida ou renovada.
    #[serde(rename = "renovada")]
    renewed: u64,
    /// O maior instante que este aparelho já viu.
    #[serde(rename = "maior_visto")]
    max_seen: u64,
    /// Para cada pedido de retirada (identidade em hexadecimal), quando este
    /// aparelho o viu pela primeira vez. Uma versão anterior não o tinha: os
    /// pedidos contam a partir de agora.
    #[serde(default)]
    #[serde(rename = "pedidos_vistos")]
    seen_requests: BTreeMap<String, u64>,
}

#[derive(Clone)]
struct State {
    list: Option<List>,
    renewed: u64,
    max_seen: u64,
    /// O `maior_visto` que está em disco.
    seen_saved: u64,
    seen_requests: BTreeMap<EntryId, u64>,
    /// O `familia.json` existe mas não se conseguiu ler ou seguir. Enquanto
    /// for assim não se escreve por cima (as revogações que lá estão
    /// perdiam-se de vez) e quem tem ecrã deve dizê-lo.
    problem: Option<String>,
    /// Como estava o ficheiro da última vez que se leu ou gravou: se mudar,
    /// outro processo (o terminal, com a app aberta) escreveu lá.
    stamp: Option<Stamp>,
}

impl State {
    fn empty() -> Self {
        Self {
            list: None,
            renewed: 0,
            max_seen: 0,
            seen_saved: 0,
            seen_requests: BTreeMap::new(),
            problem: None,
            stamp: None,
        }
    }
}

/// O que se compara para saber se o ficheiro mudou desde que se leu.
#[derive(Clone, PartialEq, Eq)]
struct Stamp {
    size: u64,
    changed: Option<SystemTime>,
    /// A gravação é por troca de nome: um ficheiro novo tem outro inode.
    #[cfg(unix)]
    no: u64,
}

fn stamp(path: &Path) -> Option<Stamp> {
    let m = std::fs::symlink_metadata(path).ok()?;
    Some(Stamp {
        size: m.len(),
        changed: m.modified().ok(),
        #[cfg(unix)]
        no: std::os::unix::fs::MetadataExt::ino(&m),
    })
}

/// Tranca o `familia.json` entre processos (a app e o terminal) enquanto se
/// lê e grava. Sem trinco possível, segue-se: a junção ao reler cobre o resto.
fn lock_file(path: &Path) -> Option<std::fs::File> {
    let lock_path = path.with_extension("trava");
    // Só um ficheiro normal: um FIFO prendia o `open` (e a app com ele), e uma
    // ligação simbólica levava-o para outro sítio. Sem trava, a fusão ao reler
    // cobre o resto.
    if std::fs::symlink_metadata(&lock_path).is_ok_and(|m| !m.is_file()) {
        return None;
    }
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_path)
        .ok()?;
    f.lock().ok()?;
    Some(f)
}

/// O que está no disco, junto com o que está em memória: os atos de ambos
/// (são assinados, a união é segura), a renovação mais recente, o maior
/// instante, e cada pedido visto desde a primeira vez. Um disco com problema
/// manda: não se escreve até se resolver.
fn merge_with_disk(memory: &State, disk: State, path: &Path) -> State {
    let mut f = disk;
    if f.problem.is_some() {
        return f;
    }
    // O ficheiro desapareceu com a lista em memória (e o pino lá): fica a da
    // memória, e quem chama regrava-a. Sair da família tira o pino primeiro.
    if f.list.is_none() && memory.list.is_some() && std::fs::symlink_metadata(path.with_file_name(PIN)).is_ok() {
        f.list = memory.list.clone();
        f.renewed = memory.renewed;
        f.seen_requests = memory.seen_requests.clone();
    }
    if let (Some(m), Some(d)) = (&memory.list, &mut f.list)
        && m.root() == d.root()
        && d.merge(m).is_ok()
    {
        f.renewed = f.renewed.max(memory.renewed);
        for (id, t) in &memory.seen_requests {
            f.seen_requests.entry(*id).and_modify(|v| *v = (*v).min(*t)).or_insert(*t);
        }
    }
    f.max_seen = f.max_seen.max(memory.max_seen);
    f
}

/// Lê o `familia.json` em `caminho`. Em falta: sem família. Dos atos, ficam
/// os que valerem, com um problema se algum não valer.
fn read_from_disk(path: &Path) -> State {
    let stamp = stamp(path);
    let bytes = crate::disk::read_with_limit(path, LIST_LIMIT);
    State { stamp, ..interpret(path, std::fs::symlink_metadata(path).is_ok(), bytes) }
}

fn interpret(path: &Path, exists: bool, bytes: Option<Vec<u8>>) -> State {
    let parsed: Option<Saved> = bytes.and_then(|b| serde_json::from_slice(&b).ok());
    let mut problem = (exists && parsed.is_none()).then(|| {
        format!("não consegui ler {}: a lista da família e as revogações não valem", path.display())
    });
    let g = parsed.unwrap_or_default();
    let mut list = None;
    if let Some(t) = g.list {
        // A raiz fixada ao entrar; num aparelho de administração, também
        // a da chave dele.
        let key_root = admin_key_root(&path.with_file_name("administracao"))
            .or_else(|| read_pin(&path.with_file_name(PIN)));
        let not_followed = |why: &str| {
            format!("{} {why}: não se segue; para recomeçar, tira-o de lá", path.display())
        };
        match List::import_counting(t, Rigor::WhatCounts) {
            Err(_) => problem = Some(not_followed("não é uma lista que se leia")),
            // Uma lista vazia da raiz fabrica-a qualquer um que conheça a
            // chave pública: não é uma família (o mesmo que `seguir` recusa).
            Ok((l, _)) if l.admins(&Matured::new()).is_empty() => {
                problem = Some(not_followed("tem uma lista sem administradores"));
            }
            // A raiz fixada diz de que família é: um ficheiro de outra não
            // troca de família em silêncio.
            Ok((l, _)) if key_root.is_some_and(|r| r != l.root()) => {
                problem = Some(not_followed("é de outra família, não da que este aparelho fixou ao entrar"));
            }
            Ok((l, discarded)) => {
                // Um ato que não vale pode ser uma revogação: gravar por
                // cima apagava-a.
                if discarded > 0 {
                    problem = Some(format!(
                        "{} tem atos que não valem ({discarded}): segue-se o resto, sem escrever por cima \
                         (repara-se na aba Família, ou com pombo familia reparar)",
                        path.display()
                    ));
                }
                list = Some(l);
            }
        }
    }
    let seen_requests = g
        .seen_requests
        .iter()
        .filter_map(|(id, t)| Some((hex::decode(id).ok()?.try_into().ok()?, *t)))
        .collect();
    State {
        list,
        renewed: g.renewed,
        max_seen: g.max_seen,
        seen_saved: g.max_seen,
        seen_requests,
        problem,
        stamp: None,
    }
}

impl State {
    fn saved(&self) -> Saved {
        Saved {
            list: self.list.as_ref().map(List::export),
            renewed: self.renewed,
            max_seen: self.max_seen,
            seen_requests: self.seen_requests.iter().map(|(id, t)| (hex::encode(id), *t)).collect(),
        }
    }

    /// Começa a contar a espera dos pedidos que ainda não se tinham visto.
    fn see_requests(&mut self, now: u64) {
        let Some(list) = &self.list else { return };
        for p in list.requests() {
            self.seen_requests.entry(p.id).or_insert(now);
        }
    }

    /// A validade recomeça se, dos atos que não estavam em `antes`, algum a
    /// renovar ([`Lista::renova`]). Uma lista já expirada também: um ato novo
    /// de quem administra é a prova de que a família está viva.
    fn renew_if(&mut self, before: &std::collections::BTreeSet<EntryId>, now: u64) {
        let Some(list) = &self.list else { return };
        let new_ones = list.ids().difference(before).copied().collect();
        if list.renews(&new_ones, &self.matured(now)) {
            self.renewed = now;
        }
    }

    /// Os pedidos que este aparelho já viu há [`ESPERA_DA_RETIRADA`].
    fn matured(&self, now: u64) -> Matured {
        let wait = REMOVAL_WAIT.as_secs();
        self.seen_requests.iter().filter(|(_, seen)| now >= seen.saturating_add(wait)).map(|(id, _)| *id).collect()
    }

    /// O instante que conta: nunca anda para trás.
    fn now(&mut self, system: u64) -> u64 {
        self.max_seen = self.max_seen.max(system);
        self.max_seen
    }

    fn up_to_date(&self, now: u64) -> bool {
        let Some(list) = &self.list else { return false };
        match list.validity_days(&self.matured(now)) {
            None => true,
            Some(days) => now.saturating_sub(self.renewed) <= u64::from(days) * DAY,
        }
    }
}

/// Grava o estado em `caminho`, de uma vez.
fn write(path: &Path, state: &State) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(&state.saved())?;
    // Gravar o que depois não se lê perdia a lista no arranque seguinte.
    if bytes.len() as u64 > LIST_LIMIT {
        bail!("a lista da família ficaria grande demais para ler");
    }
    crate::disk::write_whole(path, &bytes).with_context(|| format!("não consegui gravar {}", path.display()))
}

pub(crate) fn clock() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A família que este aparelho segue. Lê o `familia.json` ao abrir e
/// volta a lê-lo sempre que outro processo o mudar (o terminal com a app
/// aberta), juntando o que lá estiver ao que está em memória.
pub struct Family {
    /// `None`: só em memória.
    path: Option<PathBuf>,
    state: Mutex<State>,
    /// O que as trocas disseram deste aparelho, desde que arrancou (só em
    /// memória): serve para avisar de uma família que nenhum membro conhece.
    recognition: Mutex<Recognition>,
}

#[derive(Default)]
struct Recognition {
    /// Um membro já trocou com este aparelho (200).
    accepted: bool,
    /// Membros que responderam que não o conhecem (204).
    rejections: BTreeSet<Fingerprint>,
}

impl Family {
    /// Lê a lista. Em falta: sem família. Dos atos, ficam os que valerem — um
    /// ficheiro tocado não leva as revogações todas consigo. Se existir mas não
    /// se conseguir ler, fica-se sem família **e** com um [`Familia::problema`];
    /// se algum ato não valer, segue-se o resto, também com um problema (e sem
    /// escrever por cima, que apagava o ato de vez).
    pub fn load(path: PathBuf) -> Self {
        let mut state = read_from_disk(&path);
        // Sem mexer no maior instante visto: carregar não é olhar para a lista.
        let before = state.seen_requests.len();
        state.see_requests(state.max_seen.max(clock()));
        // A espera de um pedido conta da primeira vez que se viu, não de cada
        // arranque: grava-se já. Se falhar, conta-se de novo na próxima vez,
        // que é o lado seguro.
        if state.seen_requests.len() > before && state.problem.is_none() {
            state = save_merging(&path, &state);
        }
        pin_root_if_missing(&path, &state);
        Self {
            path: Some(path),
            state: Mutex::new(state),
            recognition: Default::default(),
        }
    }

    /// O estado, relido e junto se o ficheiro mudou desde a última vez.
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        let mut g = self.state.lock().unwrap();
        if let Some(c) = &self.path
            && stamp(c) != g.stamp
        {
            let _lock = lock_file(c);
            let disk = read_from_disk(c);
            let no_disk = disk.list.as_ref().map(List::ids);
            let mut f = merge_with_disk(&g, disk, c);
            // Quem gravou não tinha atos que esta memória tem (gravou um
            // retrato antigo): voltam ao disco já, senão perdiam-se ao fechar.
            if f.problem.is_none() && f.list.as_ref().map(List::ids) != no_disk && write(c, &f).is_ok() {
                f.seen_saved = f.max_seen;
                f.stamp = stamp(c);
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
    pub fn repair(&self) -> Result<PathBuf> {
        let path = self.path.as_ref().context("esta família não tem ficheiro")?;
        let mut g = self.state.lock().unwrap();
        let _lock = lock_file(path);
        // Lido uma só vez: a cópia e a reparação são dos mesmos bytes.
        let read_back = stamp(path);
        let bytes = crate::disk::read_with_limit(path, LIST_LIMIT);
        let exists = read_back.is_some();
        let parsed = State { stamp: read_back, ..interpret(path, exists, bytes.clone()) };
        // Com atos descartados, e só aí, há lista **e** problema; um ficheiro
        // que não se lê, ou que não se segue, não tem nada que se salve.
        if parsed.problem.is_none() || parsed.list.is_none() {
            let why = parsed.problem.clone().unwrap_or_else(|| "não há nada a reparar".into());
            *g = parsed;
            bail!("{why}");
        }
        let original = bytes.context("o ficheiro desapareceu entretanto")?;
        let instant = clock();
        let copy = (0..100)
            .map(|i| match i {
                0 => path.with_file_name(format!("familia.json.estragado-{instant}")),
                _ => path.with_file_name(format!("familia.json.estragado-{instant}-{i}")),
            })
            .find(|c| std::fs::symlink_metadata(c).is_err())
            .context("já há cópias estragadas demais ao lado")?;
        crate::disk::save_new(&copy, &original).with_context(|| format!("não consegui gravar {}", copy.display()))?;
        let mut clean = State { problem: None, ..parsed };
        write(path, &clean)?;
        clean.seen_saved = clean.max_seen;
        clean.stamp = stamp(path);
        *g = clean;
        Ok(copy)
    }

    /// Sem família e sem disco: o que usam os testes e quem ainda não entrou.
    pub fn none() -> Self {
        Self { path: None, state: Mutex::new(State::empty()), recognition: Default::default() }
    }

    /// O `familia.json` existe mas não se leu: para mostrar a quem usa.
    pub fn problem(&self) -> Option<String> {
        self.state().problem.clone()
    }

    /// Grava `novo` e só depois o põe em memória: se a gravação falhar, fica
    /// tudo como estava. Com o ficheiro trancado, e junto com o que outro
    /// processo lá tenha gravado entretanto: não se apaga o ato de ninguém.
    fn exchange(&self, state: &mut State, new: State) -> Result<()> {
        if let Some(problem) = &state.problem {
            bail!("{problem}; não se escreve por cima");
        }
        let mut new = new;
        if let Some(path) = &self.path {
            let _lock = lock_file(path);
            if stamp(path) != state.stamp {
                new = merge_with_disk(&new, read_from_disk(path), path);
                if let Some(problem) = new.problem.clone() {
                    *state = new;
                    bail!("{problem}; não se escreve por cima");
                }
                // Saiu-se da família noutro processo (sem ficheiro nem pino).
                if new.list.is_none() {
                    *state = new;
                    bail!("este aparelho saiu da família");
                }
                let now = new.max_seen;
                new.see_requests(now);
            }
            write(path, &new)?;
            new.stamp = stamp(path);
        }
        *state = State { seen_saved: new.max_seen, ..new };
        Ok(())
    }

    /// Um membro trocou com este aparelho.
    pub fn recognized(&self) {
        self.recognition.lock().unwrap().accepted = true;
    }

    /// Um membro (`quem`) respondeu que não conhece este aparelho.
    pub fn does_not_recognize_me(&self, who: &PublicIdentity) {
        self.recognition.lock().unwrap().rejections.insert(who.fingerprint());
    }

    /// Nenhum membro reconhece este aparelho: dois já o disseram (um, se só
    /// houver um outro), e nenhum trocou. Pode ser a cópia velha de um
    /// administrador retirado (ver «Revisão de `arrumacoes`» no PLANO).
    pub fn unknown(&self, me: &PublicIdentity) -> bool {
        let Some(list) = self.list() else { return false };
        let others = list.members(&self.matured()).keys().filter(|i| **i != me.fingerprint()).count();
        let r = self.recognition.lock().unwrap();
        !r.accepted && others > 0 && r.rejections.len() >= others.min(2)
    }

    /// Sai da família: guarda o `familia.json` e o pino ao lado
    /// (`.saida-<instante>`), sem apagar, e fica sem família. Só num aparelho
    /// sem chave de administração desta família (esse retira-se pela raiz).
    pub fn leave(&self, admin_path: &Path) -> Result<()> {
        if self.my_key(admin_path).is_some() {
            bail!("este aparelho administra a família: retira-se com a raiz, não sai");
        }
        let mut state = self.state();
        if state.list.is_none() && state.problem.is_none() {
            bail!("este aparelho não está em nenhuma família");
        }
        if let Some(path) = &self.path {
            let _lock = lock_file(path);
            let suffix = format!(".saida-{}", clock());
            // O pino primeiro: sem ele, outro processo aberto já não regrava a
            // lista que tem em memória (ver `fundir`).
            for c in [path.with_file_name(PIN), path.clone()] {
                if std::fs::symlink_metadata(&c).is_ok() {
                    let mut destination = c.clone().into_os_string();
                    destination.push(&suffix);
                    std::fs::rename(&c, &destination).with_context(|| format!("não consegui pôr de lado {}", c.display()))?;
                }
            }
        }
        *state = State { stamp: self.path.as_deref().and_then(stamp), ..State::empty() };
        *self.recognition.lock().unwrap() = Recognition::default();
        Ok(())
    }

    /// O que a lista diz de `quem`, agora.
    pub fn membership(&self, who: &PublicIdentity) -> Membership {
        self.membership_at(who, clock())
    }

    fn membership_at(&self, who: &PublicIdentity, system: u64) -> Membership {
        let mut state = self.state();
        let now = state.now(system);
        if now >= state.seen_saved.saturating_add(SAVE_SEEN) && state.list.is_some() {
            // Só protege contra um relógio atrasado depois de reabrir; se a
            // gravação falhar, a memória já tem o valor e segue-se.
            let new = state.clone();
            let _ = self.exchange(&mut state, new);
        }
        let Some(list) = &state.list else { return Membership::Outsider };
        match list.membership(&who.fingerprint(), &state.matured(now)) {
            Membership::Member { .. } if !state.up_to_date(now) => Membership::Outsider,
            p => p,
        }
    }

    /// Entra na família desta `lista`: fixa a raiz e a contagem começa agora.
    /// Só sem família ainda, e com pelo menos um administrador nomeado pela raiz
    /// (uma lista vazia fabrica-a qualquer um que conheça a chave pública da
    /// raiz). Já numa família, usa-se [`Familia::juntar`], que não renova.
    pub fn follow(&self, list: List) -> Result<()> {
        self.follow_at(list, clock())
    }

    fn follow_at(&self, list: List, system: u64) -> Result<()> {
        *self.recognition.lock().unwrap() = Recognition::default();
        let mut state = self.state();
        if state.list.is_some() {
            bail!("este aparelho já está numa família");
        }
        if list.admins(&Matured::new()).is_empty() {
            bail!("a lista não tem nenhum administrador nomeado pela raiz");
        }
        // A raiz fica fixada antes da lista: se a lista não gravar, o pino
        // não serve de nada e a próxima entrada substitui-o.
        if let (Some(path), None) = (&self.path, &state.problem) {
            crate::disk::write_whole(&path.with_file_name(PIN), hex::encode(list.root()).as_bytes())
                .context("não consegui fixar a raiz da família")?;
        }
        let now = state.now(system);
        let mut new = State { list: Some(list), renewed: now, ..state.clone() };
        new.see_requests(now);
        self.exchange(&mut state, new)
    }

    /// Junta `lista` à que se segue. Devolve quantos atos eram novos. A
    /// validade recomeça se entrar um ato novo que conta, da raiz ou de um
    /// administrador em funções ([`Lista::renova`]); o contacto sozinho não
    /// renova (fecha o L1).
    pub fn merge(&self, list: &List) -> Result<usize> {
        self.merge_at(list, clock())
    }

    fn merge_at(&self, list: &List, system: u64) -> Result<usize> {
        let mut state = self.state();
        let Some(current) = &state.list else { bail!("este aparelho não está em nenhuma família") };
        let before = current.ids();
        let mut merged = current.clone();
        let new_ones = merged.merge(list)?;
        if new_ones > 0 {
            let mut new = State { list: Some(merged), ..state.clone() };
            let now = new.now(system);
            new.see_requests(now);
            new.renew_if(&before, now);
            self.exchange(&mut state, new)?;
        }
        Ok(new_ones)
    }

    /// Se este aparelho administra e a última presença dele tem mais de
    /// [`INTERVALO_DA_PRESENCA`], assina outra. Devolve se assinou.
    pub fn presence(&self, admin_path: &Path) -> Result<bool> {
        self.presence_at(admin_path, clock())
    }

    fn presence_at(&self, admin_path: &Path, system: u64) -> Result<bool> {
        let Some(list) = self.list() else { return Ok(false) };
        let Some(key) = load_admin_key(admin_path, &list.root()) else { return Ok(false) };
        let me = key.public();
        let matured = {
            let mut e = self.state();
            let now = e.now(system);
            e.matured(now)
        };
        if !list.admins(&matured).contains_key(&me) {
            return Ok(false);
        }
        // Pelo relógio de quem assina, nos dois lados da conta: um relógio
        // errado só muda quando sai a próxima.
        if list.last_presence(&me).is_some_and(|t| system < t.saturating_add(PRESENCE_INTERVAL.as_secs())) {
            return Ok(false);
        }
        self.sign_at(&key, Action::Presence, system)?;
        Ok(true)
    }

    /// A lista que se segue.
    pub fn list(&self) -> Option<List> {
        self.state().list.clone()
    }

    /// A lista expirou neste aparelho (há lista, e já não está em dia).
    pub fn expired(&self) -> bool {
        self.expired_at(clock())
    }

    fn expired_at(&self, system: u64) -> bool {
        let mut state = self.state();
        let now = state.now(system);
        state.list.is_some() && !state.up_to_date(now)
    }

    /// Quanto falta para a lista expirar: `None` sem família ou se nunca
    /// expira; zero se já expirou.
    pub fn remaining(&self) -> Option<Duration> {
        let mut state = self.state();
        let now = state.now(clock());
        let days = state.list.as_ref()?.validity_days(&state.matured(now))?;
        let end = state.renewed.saturating_add(u64::from(days) * DAY);
        Some(Duration::from_secs(end.saturating_sub(now)))
    }
}

/// Uma família acabada de fundar, ainda só em memória: a raiz, a chave de
/// administração deste aparelho e a lista em que a raiz a nomeia e ela inscreve
/// este aparelho. Nada se grava até [`Familia::criar`]; se se desistir antes, a
/// raiz perde-se e não fica família nenhuma.
pub struct Founding {
    root: FamilyKey,
    admin: FamilyKey,
    list: List,
}

impl Founding {
    /// Funda uma família com `eu` como primeiro aparelho e administrador.
    pub fn new(me: &PublicIdentity) -> Result<Self> {
        let root = FamilyKey::generate();
        let admin = FamilyKey::generate();
        let name = crate::displayable(&me.label);
        let mut list = List::new(root.public());
        let now = clock();
        list.sign(
            &root,
            Action::Appoint {
                admin: admin.public(),
                name: name.clone(),
                device: Some(me.fingerprint()),
            },
            now,
        )?;
        list.sign(
            &admin,
            Action::Enroll {
                fingerprint: me.fingerprint(),
                name,
            },
            now,
        )?;
        Ok(Self { root, admin, list })
    }

    /// A raiz, para a passar a papel ou a ficheiro antes de [`Familia::criar`].
    pub fn root(&self) -> &FamilyKey {
        &self.root
    }
}

const ADMIN_FORMAT: &str = "pombo-administracao-v1";

/// A chave de administração em disco, com a raiz da família a que pertence.
#[derive(Serialize, Deserialize)]
struct AdminKeyFile {
    #[serde(rename = "formato")]
    format: String,
    #[serde(rename = "raiz")]
    root: String,
    #[serde(rename = "chave")]
    key: String,
}

/// De que família é a chave de administração em `caminho`, sem a abrir.
fn admin_key_root(path: &Path) -> Option<Key> {
    let a: AdminKeyFile = serde_json::from_slice(&crate::disk::read(path)?).ok()?;
    hex::decode(&a.root).ok()?.try_into().ok()
}

/// Lê a chave de administração de `caminho`, se for desta `raiz`.
pub fn load_admin_key(path: &Path, root: &Key) -> Option<FamilyKey> {
    let a: AdminKeyFile = serde_json::from_slice(&crate::disk::read(path)?).ok()?;
    if a.format != ADMIN_FORMAT || a.root != hex::encode(root) {
        return None;
    }
    let bytes: [u8; 32] = hex::decode(&a.key).ok()?.try_into().ok()?;
    Some(FamilyKey::from_bytes(bytes))
}

/// Grava a chave de administração deste aparelho, com a raiz a que pertence.
pub fn save_admin_key(path: &Path, root: &Key, key: &FamilyKey) -> Result<()> {
    let kept =
        AdminKeyFile { format: ADMIN_FORMAT.into(), root: hex::encode(root), key: hex::encode(key.bytes()) };
    crate::disk::write_whole(path, &serde_json::to_vec_pretty(&kept)?)
        .with_context(|| format!("não consegui gravar {}", path.display()))
}

/// Grava a raiz cifrada com `palavra_passe` num ficheiro novo: nunca por cima de
/// outro, que podia ser a única cópia de uma chave.
pub fn save_encrypted_root(path: &Path, key: &FamilyKey, password: &str) -> Result<()> {
    crate::disk::save_new(path, &root::encrypt(key, password)).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            anyhow::anyhow!("{} já existe; escolhe outro nome", path.display())
        } else {
            anyhow::Error::new(e).context(format!("não consegui gravar {}", path.display()))
        }
    })
}

impl Family {
    /// Grava a família fundada: primeiro a chave de administração em
    /// `caminho_admin`, depois a lista. Só sem família ainda. A raiz não se grava
    /// e apaga-se da memória ao sair daqui. Se o programa morrer entre as duas
    /// gravações, fica uma chave de administração sem família, inofensiva, que
    /// a próxima criação substitui.
    pub fn create(&self, founding: Founding, admin_path: &Path) -> Result<()> {
        if let Some(problem) = self.problem() {
            bail!("{problem}; não se escreve por cima");
        }
        if self.state().list.is_some() {
            bail!("este aparelho já está numa família");
        }
        let Founding { root, admin, list } = founding;
        drop(root);
        save_admin_key(admin_path, &list.root(), &admin)?;
        self.follow(list)
    }

    /// Assina `acao` com `chave` (a raiz ou a de administração deste aparelho)
    /// e grava. Recusa o que não faria nada (ver `Lista::porque_nao`).
    pub fn sign(&self, key: &FamilyKey, action: Action) -> Result<()> {
        self.sign_at(key, action, clock())
    }

    fn sign_at(&self, key: &FamilyKey, action: Action, system: u64) -> Result<()> {
        let mut state = self.state();
        let now = state.now(system);
        let Some(current) = &state.list else { bail!("este aparelho não está em nenhuma família") };
        if let Some(why) = current.why_not(&key.public(), &action, &state.matured(now)) {
            bail!("{why}");
        }
        let before = current.ids();
        let mut list = current.clone();
        list.sign(key, action, system)?;
        let mut new = State { list: Some(list), ..state.clone() };
        new.see_requests(now);
        new.renew_if(&before, now);
        self.exchange(&mut state, new)
    }

    /// Os pedidos de retirada que já valem neste aparelho.
    pub fn matured(&self) -> Matured {
        let mut state = self.state();
        let now = state.now(clock());
        state.matured(now)
    }

    /// Quanto falta para o pedido `id` valer neste aparelho (zero se já vale).
    pub fn missing(&self, id: &EntryId) -> Option<Duration> {
        let mut state = self.state();
        let now = state.now(clock());
        let seen = *state.seen_requests.get(id)?;
        let end = seen.saturating_add(REMOVAL_WAIT.as_secs());
        Some(Duration::from_secs(end.saturating_sub(now)))
    }

    /// Se `chave` é a raiz da família que este aparelho segue.
    pub fn is_root(&self, key: &Key) -> bool {
        self.state().list.as_ref().is_some_and(|l| &l.root() == key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pombo_correio_core::{
        family::{Action, FamilyKey},
        identity::Identity,
    };

    struct Setup {
        root: FamilyKey,
        admin: FamilyKey,
        list: List,
        tablet: PublicIdentity,
    }

    /// Uma família com um administrador e o tablet inscrito.
    fn setup() -> Setup {
        let root = FamilyKey::generate();
        let admin = FamilyKey::generate();
        let tablet = Identity::generate("Tablet").public();
        let mut list = List::new(root.public());
        list.sign(&root, Action::Appoint { admin: admin.public(), name: "A".into(), device: None }, 0).unwrap();
        list.sign(&admin, Action::Enroll { fingerprint: tablet.fingerprint(), name: "Tablet".into() }, 0).unwrap();
        Setup { root, admin, list, tablet }
    }

    /// Bem no futuro: o relógio real nunca o apanha, e os testes com tempo
    /// injetado não dependem do dia em que correm.
    const T0: u64 = 4_000_000_000;

    /// A lista de `f` com uma presença nova de `admin`.
    fn with_presence(f: &Family, admin: &FamilyKey, when: u64) -> List {
        let mut l = f.list().unwrap();
        l.sign(admin, Action::Presence, when).unwrap();
        l
    }

    #[test]
    fn create_saves_the_admin_key_and_the_list_and_only_once() {
        let d = std::env::temp_dir().join(format!("pombo-criar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let me = Identity::generate("Portátil").public();
        let f = Family::load(d.join("familia.json"));
        let founding = Founding::new(&me).unwrap();
        let root = founding.root().public();
        let secret_value = hex::encode(founding.root().bytes());
        f.create(founding, &d.join("administracao")).unwrap();

        // A lista sobrevive a reabrir; este aparelho é membro; a raiz confere.
        let reopened = Family::load(d.join("familia.json"));
        assert!(matches!(reopened.membership(&me), Membership::Member { .. }));
        assert!(reopened.is_root(&root));
        assert!(!reopened.is_root(&FamilyKey::generate().public()));
        // A chave de administração é a nomeada pela raiz, e só abre para ela.
        let admin = load_admin_key(&d.join("administracao"), &root).unwrap();
        assert!(reopened.list().unwrap().admins(&Matured::new()).contains_key(&admin.public()));
        assert!(load_admin_key(&d.join("administracao"), &[0; 32]).is_none());
        // A raiz não ficou em claro em lado nenhum.
        for file in std::fs::read_dir(&d).unwrap() {
            let bytes = std::fs::read(file.unwrap().path()).unwrap();
            assert!(!String::from_utf8_lossy(&bytes).contains(&secret_value));
        }
        // Criar outra vez, já com família, não mexe na administração.
        let before = std::fs::read(d.join("administracao")).unwrap();
        assert!(reopened.create(Founding::new(&me).unwrap(), &d.join("administracao")).is_err());
        assert_eq!(std::fs::read(d.join("administracao")).unwrap(), before);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_broken_entry_in_the_file_warns_and_is_not_overwritten() {
        let d = std::env::temp_dir().join(format!("pombo-estragado-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let mut m = setup();
        m.list
            .sign(&m.admin, Action::Revoke { fingerprint: m.tablet.fingerprint(), name: "Tablet".into() }, 0)
            .unwrap();
        let f = Family::load(d.join("familia.json"));
        f.follow_at(m.list, T0).unwrap();
        // Estraga a assinatura de um ato no disco.
        let path = d.join("familia.json");
        let mut g: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        // A revogação: é o que não se pode perder.
        let i = g["lista"]["atos"]
            .as_array()
            .unwrap()
            .iter()
            .position(|a| a["corpo"].as_str().unwrap().contains("\"revogar\""))
            .unwrap();
        let signature = g["lista"]["atos"][i]["assinatura"].as_str().unwrap().to_string();
        let swapped = format!("{}{}", if signature.starts_with('0') { '1' } else { '0' }, &signature[1..]);
        g["lista"]["atos"][i]["assinatura"] = swapped.into();
        std::fs::write(&path, serde_json::to_vec(&g).unwrap()).unwrap();
        let before = std::fs::read(&path).unwrap();

        let reopened = Family::load(path.clone());
        assert!(reopened.problem().is_some_and(|p| p.contains("não valem")));
        // Gravar (o instante visto, uma renovação) não apaga o ato do disco.
        let _ = reopened.membership_at(&m.tablet, T0 + 10 * DAY);
        assert!(reopened.merge_at(&with_presence(&reopened, &m.admin, 1), T0 + 10 * DAY).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);

        // Reparar na instância aberta (a da app): o ficheiro fica copiado tal
        // como estava, o novo só tem o que vale, e a própria instância deixa
        // de ter o problema e volta a gravar.
        let copy = reopened.repair().unwrap();
        assert_eq!(std::fs::read(&copy).unwrap(), before);
        assert!(reopened.problem().is_none());
        reopened.merge_at(&with_presence(&reopened, &m.admin, 1), T0 + 11 * DAY).unwrap();
        assert!(Family::load(path.clone()).problem().is_none());
        assert!(reopened.repair().is_err(), "não há nada a reparar");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A app aberta e o terminal na mesma pasta: o que um grava, o outro vê
    /// e não apaga.
    #[test]
    fn two_processes_on_the_same_file_do_not_lose_each_others_entries() {
        let d = dir("dois-processos");
        let m = setup();
        let path = d.join("familia.json");
        let app = Family::load(path.clone());
        app.follow_at(m.list.clone(), T0).unwrap();
        assert!(matches!(app.membership_at(&m.tablet, T0), Membership::Member { .. }));
        // O terminal revoga o tablet.
        let terminal = Family::load(path.clone());
        terminal
            .sign_at(&m.admin, Action::Revoke { fingerprint: m.tablet.fingerprint(), name: "Tablet".into() }, T0 + 1)
            .unwrap();
        // A app vê-o logo, sem reabrir...
        assert_eq!(app.membership_at(&m.tablet, T0 + 2), Membership::Revoked);
        // ...e a ação seguinte dela não o apaga.
        app.sign_at(&m.admin, Action::Validity { days: Some(30) }, T0 + 3).unwrap();
        assert_eq!(Family::load(path.clone()).membership_at(&m.tablet, T0 + 4), Membership::Revoked);
        // Ao contrário também: o terminal com um retrato antigo grava, e o
        // que a app tinha gravado depois volta a juntar-se.
        let old = Family::load(path.clone());
        app.sign_at(&m.admin, Action::Validity { days: Some(365) }, T0 + 5).unwrap();
        old.sign_at(&m.admin, Action::Presence, T0 + 6).unwrap();
        let read_back = Family::load(path.clone()).list().unwrap();
        assert_eq!(read_back.validity_days(&Matured::new()), Some(365), "a validade da app perdeu-se");
        assert_eq!(read_back.last_presence(&m.admin.public()), Some(T0 + 6));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Desconhecida: dois membros dizem que não conhecem este aparelho e
    /// nenhum trocou. Um que troque desfaz o aviso; entrar noutra recomeça.
    #[test]
    fn unknown_only_without_any_member_that_exchanges() {
        let m = setup();
        let me = Identity::generate("Eu").public();
        let other = Identity::generate("Outro").public();
        let mut list = m.list.clone();
        for who in [&me, &other] {
            list.sign(&m.admin, Action::Enroll { fingerprint: who.fingerprint(), name: "x".into() }, 0).unwrap();
        }
        let f = Family::none();
        f.follow_at(list, T0).unwrap();
        f.does_not_recognize_me(&m.tablet);
        assert!(!f.unknown(&me), "um só, havendo dois outros membros");
        f.does_not_recognize_me(&other);
        assert!(f.unknown(&me));
        f.recognized();
        assert!(!f.unknown(&me), "um membro trocou");
    }

    /// O `familia.json` desaparece com a app aberta (o pino fica): a lista em
    /// memória não se perde, e a ação seguinte volta a gravá-la. Sair tira o
    /// pino primeiro, e aí outro processo não a regrava.
    #[test]
    fn a_vanishing_file_does_not_take_the_list_but_leaving_does() {
        let d = dir("desaparece");
        let m = setup();
        let path = d.join("familia.json");
        let app = Family::load(path.clone());
        app.follow_at(m.list.clone(), T0).unwrap();
        std::fs::remove_file(&path).unwrap();
        app.sign_at(&m.admin, Action::Validity { days: Some(30) }, T0 + 1).unwrap();
        let read_back = Family::load(path.clone()).list().expect("a lista perdeu-se");
        assert!(matches!(read_back.membership(&m.tablet.fingerprint(), &Matured::new()), Membership::Member { .. }));
        // Sair noutro processo: a app, ao agir, não ressuscita a família.
        let other = Family::load(path.clone());
        other.leave(&d.join("administracao")).unwrap();
        assert!(app.sign_at(&m.admin, Action::Validity { days: Some(90) }, T0 + 2).is_err());
        assert!(!path.exists(), "a família voltou depois de sair");
        assert!(app.list().is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Alguém grava por cima um retrato antigo, sem juntar (uma versão
    /// anterior, uma cópia à mão): quem tem os atos em memória volta a
    /// pô-los no disco ao dar pela mudança, sem esperar pela próxima ação.
    #[test]
    fn an_old_snapshot_written_over_is_healed_on_read() {
        let d = dir("curar");
        let m = setup();
        let path = d.join("familia.json");
        let app = Family::load(path.clone());
        app.follow_at(m.list.clone(), T0).unwrap();
        let before = std::fs::read(&path).unwrap();
        app.sign_at(&m.admin, Action::Revoke { fingerprint: m.tablet.fingerprint(), name: "Tablet".into() }, T0 + 1)
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&path, before).unwrap();
        assert_eq!(app.membership_at(&m.tablet, T0 + 2), Membership::Revoked);
        assert_eq!(Family::load(path.clone()).membership_at(&m.tablet, T0 + 3), Membership::Revoked);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_wait_for_a_request_that_arrives_in_the_file_is_saved_on_open() {
        let d = dir("pedido-no-ficheiro");
        let m = setup();
        let other = FamilyKey::generate();
        let path = d.join("familia.json");
        let f = Family::load(path.clone());
        f.follow_at(m.list, T0).unwrap();
        f.sign_at(
            &m.root,
            Action::Appoint {
                admin: other.public(),
                name: "O".into(),
                device: None,
            },
            T0,
        )
        .unwrap();
        f.sign_at(
            &other,
            Action::RequestRemoval {
                admin: m.admin.public(),
                name: "A".into(),
                keep: vec![],
            },
            T0,
        )
        .unwrap();
        // Como um ficheiro copiado de outro aparelho, ou de uma versão anterior:
        // o pedido está lá, a hora a que se viu não.
        let mut g: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        g.as_object_mut().unwrap().remove("pedidos_vistos");
        std::fs::write(&path, serde_json::to_vec(&g).unwrap()).unwrap();

        let seen = |path: &Path| -> Option<u64> {
            let g: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
            g["pedidos_vistos"].as_object()?.values().next()?.as_u64()
        };
        drop(Family::load(path.clone()));
        let first = seen(&path).expect("abrir não gravou quando se viu o pedido");
        // Abrir outra vez não recomeça a contagem.
        drop(Family::load(path.clone()));
        assert_eq!(seen(&path), Some(first));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_removal_wait_counts_on_this_device_and_survives_reopening() {
        let d = std::env::temp_dir().join(format!("pombo-retirada-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let m = setup();
        let root = m.root;
        let other = FamilyKey::generate();
        let f = Family::load(d.join("familia.json"));
        f.follow_at(m.list, T0).unwrap();
        f.sign_at(
            &root,
            Action::Appoint {
                admin: other.public(),
                name: "O".into(),
                device: None,
            },
            T0,
        )
        .unwrap();
        let ask = Action::RequestRemoval {
            admin: m.admin.public(),
            name: "A".into(),
            keep: vec![],
        };
        f.sign_at(&other, ask.clone(), T0).unwrap();
        // Repetir o pedido não faz nada, e recusa-se.
        assert!(f.sign_at(&other, ask, T0).is_err());
        let admin_of = |f: &Family, t: u64| {
            let mut e = f.state.lock().unwrap();
            let now = e.now(t);
            e.list.as_ref().unwrap().admins(&e.matured(now)).contains_key(&m.admin.public())
        };
        let wait = REMOVAL_WAIT.as_secs();
        assert!(admin_of(&f, T0 + wait - 1));
        // Reaberto, a contagem continua do mesmo sítio.
        let f = Family::load(d.join("familia.json"));
        assert!(admin_of(&f, T0 + wait - 1));
        assert!(!admin_of(&f, T0 + wait));
        // Saiu, e o pedido tinha `mantem` vazio: o tablet que ele inscreveu
        // deixa de ser membro.
        assert_eq!(f.membership_at(&m.tablet, T0 + wait), Membership::Outsider);
        // O visado cancela depois de valer: volta, e o tablet com ele.
        let request = f.list().unwrap().requests()[0].id;
        f.sign_at(&m.admin, Action::CancelRemoval { request }, T0 + wait).unwrap();
        assert!(admin_of(&f, T0 + wait + 1));
        assert!(matches!(f.membership_at(&m.tablet, T0 + wait + 1), Membership::Member { .. }));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_request_that_arrives_by_merge_counts_from_arrival() {
        let m = setup();
        let other = FamilyKey::generate();
        let mut list = m.list.clone();
        list
            .sign(
                &m.root,
                Action::Appoint {
                    admin: other.public(),
                    name: "O".into(),
                    device: None,
                },
                0,
            )
            .unwrap();
        let f = Family::none();
        f.follow_at(list.clone(), T0).unwrap();
        // O pedido foi assinado «há muito tempo», mas só chega agora.
        list
            .sign(
                &other,
                Action::RequestRemoval {
                    admin: m.admin.public(),
                    name: "A".into(),
                    keep: vec![],
                },
                0,
            )
            .unwrap();
        f.state.lock().unwrap().now(T0 + 100 * DAY);
        f.merge(&list).unwrap();
        let id = list.requests()[0].id;
        assert!(f.missing(&id).unwrap() > REMOVAL_WAIT - Duration::from_secs(60));
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pombo-familia-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_repeated_entry_in_the_file_is_not_a_problem() {
        let d = dir("repetido");
        let m = setup();
        Family::load(d.join("familia.json")).follow_at(m.list, T0).unwrap();
        let path = d.join("familia.json");
        let mut g: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let first = g["lista"]["atos"][0].clone();
        g["lista"]["atos"].as_array_mut().unwrap().push(first);
        std::fs::write(&path, serde_json::to_vec(&g).unwrap()).unwrap();
        let f = Family::load(path);
        assert!(f.problem().is_none(), "{:?}", f.problem());
        f.merge_at(&with_presence(&f, &m.admin, 1), T0 + DAY).unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_forged_empty_list_is_not_a_family() {
        let d = dir("vazia");
        let root = FamilyKey::generate().public();
        let saved = serde_json::json!({ "lista": { "raiz": hex::encode(root), "atos": [] }, "renovada": 0, "maior_visto": 0 });
        std::fs::write(d.join("familia.json"), serde_json::to_vec(&saved).unwrap()).unwrap();
        let f = Family::load(d.join("familia.json"));
        assert!(f.list().is_none());
        assert!(f.problem().is_some_and(|p| p.contains("sem administradores")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_family_json_from_another_family_does_not_switch_family_silently() {
        let (a, b) = (dir("troca-a"), dir("troca-b"));
        let me = Identity::generate("Portátil").public();
        let fa = Founding::new(&me).unwrap();
        let root_a = fa.root().public();
        Family::load(a.join("familia.json")).create(fa, &a.join("administracao")).unwrap();
        Family::load(b.join("familia.json")).create(Founding::new(&me).unwrap(), &b.join("administracao")).unwrap();
        std::fs::copy(b.join("familia.json"), a.join("familia.json")).unwrap();
        let f = Family::load(a.join("familia.json"));
        assert!(f.list().is_none() && !f.is_root(&root_a));
        assert!(f.problem().is_some_and(|p| p.contains("outra família")));
        // E não se grava por cima: a família de A volta se o ficheiro voltar.
        assert!(f.create(Founding::new(&me).unwrap(), &a.join("administracao")).is_err());
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn expires_by_duration_and_a_clock_set_back_does_not_extend_it() {
        let m = setup();
        let f = Family::none();
        f.follow_at(m.list, T0).unwrap();
        let member = |t| matches!(f.membership_at(&m.tablet, t), Membership::Member { .. });

        // Uma presença nova do administrador recomeça a contagem.
        f.merge_at(&with_presence(&f, &m.admin, 1), T0 + 89 * DAY).unwrap();
        assert!(member(T0 + 179 * DAY));
        assert!(!member(T0 + 179 * DAY + 1));
        // Já se viu um instante depois do fim: atrasar o relógio não ressuscita.
        assert!(!member(T0));
        // A mesma lista outra vez não traz nada de novo, e não renova.
        let same = f.list().unwrap();
        assert_eq!(f.merge_at(&same, T0 + 180 * DAY).unwrap(), 0);
        assert!(!member(T0 + 180 * DAY));
    }

    #[test]
    fn expiry_is_shown_and_an_admins_entry_revives() {
        let m = setup();
        let f = Family::none();
        f.follow_at(m.list, T0).unwrap();
        assert!(!f.expired_at(T0 + 90 * DAY));
        assert!(f.expired_at(T0 + 90 * DAY + 1));
        f.merge_at(&with_presence(&f, &m.admin, 1), T0 + 100 * DAY).unwrap();
        assert!(!f.expired_at(T0 + 100 * DAY));
    }

    #[test]
    fn only_a_member_renews_and_joining_only_once() {
        let m = setup();
        let f = Family::none();
        // Uma lista vazia da mesma raiz fabrica-a qualquer um: não serve para entrar.
        assert!(f.follow_at(List::new(m.list.root()), T0).is_err());
        f.follow_at(m.list.clone(), T0).unwrap();
        // Já dentro, entrar outra vez (mesmo com a mesma lista) não renova.
        assert!(f.follow_at(m.list.clone(), T0 + 80 * DAY).is_err());
        // Um ato novo de um administrador retirado não renova: é o caso de
        // quem já não manda, e de um revogado que traga listas de outro lado.
        let other = FamilyKey::generate();
        let mut l = m.list.clone();
        l.sign(
            &m.root,
            Action::Appoint {
                admin: other.public(),
                name: "O".into(),
                device: None,
            },
            0,
        )
        .unwrap();
        l.sign(&other, Action::Presence, 0).unwrap();
        let keep = l.entries_of(&other.public());
        l.sign(
            &m.root,
            Action::Remove {
                admin: other.public(),
                name: "O".into(),
                keep,
            },
            0,
        )
        .unwrap();
        let g = Family::none();
        g.follow_at(l.clone(), T0).unwrap();
        // Assinada pela biblioteca depois de retirado: entra, não conta, não renova.
        let mut late = l;
        late.sign(&other, Action::Presence, 9).unwrap();
        assert_eq!(g.merge_at(&late, T0 + 85 * DAY).unwrap(), 1);
        assert!(!matches!(g.membership_at(&m.tablet, T0 + 91 * DAY), Membership::Member { .. }), "renovou sem ato de quem administra");
    }

    #[test]
    fn presence_is_signed_once_a_week_and_renews_whoever_receives_it() {
        let d = dir("presenca");
        let me = Identity::generate("Portátil").public();
        let f = Family::load(d.join("familia.json"));
        f.create(Founding::new(&me).unwrap(), &d.join("administracao")).unwrap();
        let admin = d.join("administracao");
        assert!(f.presence_at(&admin, T0).unwrap(), "a primeira presença");
        assert!(!f.presence_at(&admin, T0 + DAY).unwrap(), "outra no mesmo dia");
        let week = PRESENCE_INTERVAL.as_secs();
        assert!(f.presence_at(&admin, T0 + week).unwrap());
        // Quem não administra não assina.
        assert!(!Family::none().presence_at(&admin, T0).unwrap());
        assert!(!f.presence_at(&d.join("sem-chave"), T0 + 3 * week).unwrap());
        // Um membro que a recebe renova: segue a lista antiga e expira sem ela.
        let member = Family::none();
        let mut old = f.list().unwrap();
        old = {
            let mut t = old.export();
            t.entries.retain(|a| !a.body.contains("\"presenca\""));
            List::import(t, pombo_correio_core::family::Rigor::All).unwrap()
        };
        member.follow_at(old, T0).unwrap();
        member.merge_at(&f.list().unwrap(), T0 + 89 * DAY).unwrap();
        assert_eq!(member.state.lock().unwrap().renewed, T0 + 89 * DAY);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn joining_pins_the_root_and_another_family_in_the_file_is_not_followed() {
        let (a, b) = (dir("pino-a"), dir("pino-b"));
        let m = setup();
        let n = Family::load(a.join("familia.json"));
        n.follow_at(m.list.clone(), T0).unwrap();
        assert_eq!(read_pin(&a.join(PIN)), Some(m.list.root()));
        // Um familia.json de outra família posto no lugar: não se segue, e diz-se.
        let other = setup();
        Family::load(b.join("familia.json")).follow_at(other.list, T0).unwrap();
        std::fs::copy(b.join("familia.json"), a.join("familia.json")).unwrap();
        let f = Family::load(a.join("familia.json"));
        assert!(f.list().is_none());
        assert!(f.problem().is_some_and(|p| p.contains("outra família")));
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }

    /// Um membro que já seguia a lista antes do pino fixa a raiz no primeiro
    /// arranque; daí em diante, um ficheiro de outra raiz não se segue.
    #[test]
    fn a_member_without_a_pin_pins_the_root_on_open() {
        let (a, b) = (dir("sem-pino-a"), dir("sem-pino-b"));
        let m = setup();
        Family::load(a.join("familia.json"))
            .follow_at(m.list.clone(), T0)
            .unwrap();
        std::fs::remove_file(a.join(PIN)).unwrap();
        assert!(Family::load(a.join("familia.json")).list().is_some());
        assert_eq!(
            read_pin(&a.join(PIN)),
            Some(m.list.root()),
            "fixou ao abrir"
        );
        let other = setup();
        Family::load(b.join("familia.json"))
            .follow_at(other.list, T0)
            .unwrap();
        std::fs::copy(b.join("familia.json"), a.join("familia.json")).unwrap();
        assert!(Family::load(a.join("familia.json")).list().is_none());
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }

    /// O `carregar` grava os pedidos vistos juntando o disco: um ato que
    /// outro processo gravou entretanto não se apaga.
    #[test]
    fn saving_seen_requests_does_not_erase_another_processs_entry() {
        let d = dir("pedidos-juntando");
        let m = setup();
        let path = d.join("familia.json");
        Family::load(path.clone())
            .follow_at(m.list.clone(), T0)
            .unwrap();
        let parsed = read_from_disk(&path);
        // Outro processo revoga o tablet depois desta leitura.
        Family::load(path.clone())
            .sign_at(
                &m.admin,
                Action::Revoke {
                    fingerprint: m.tablet.fingerprint(),
                    name: "Tablet".into(),
                },
                T0 + 1,
            )
            .unwrap();
        save_merging(&path, &parsed);
        assert_eq!(
            Family::load(path).membership_at(&m.tablet, T0 + 2),
            Membership::Revoked
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Um FIFO no lugar da trava não prende quem escreve (era a classe do D6).
    #[cfg(unix)]
    #[test]
    fn a_fifo_at_the_lock_does_not_hang() {
        let d = dir("trava-fifo");
        let path = d.join("familia.json");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(path.with_extension("trava"))
                .status()
                .unwrap()
                .success()
        );
        let m = setup();
        let (tx, rx) = std::sync::mpsc::channel();
        let c = path.clone();
        std::thread::spawn(move || {
            let r = Family::load(c).follow_at(m.list, T0);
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
    fn extreme_values_in_the_file_do_not_crash() {
        let m = setup();
        let f = Family::none();
        f.follow_at(m.list, T0).unwrap();
        {
            let mut e = f.state.lock().unwrap();
            e.seen_saved = u64::MAX;
            e.renewed = u64::MAX;
        }
        drop(f.membership_at(&m.tablet, u64::MAX));
        let _ = f.remaining();
    }

    #[test]
    fn expired_the_revoked_stay_revoked() {
        let mut m = setup();
        m.list
            .sign(&m.admin, Action::Revoke { fingerprint: m.tablet.fingerprint(), name: "Tablet".into() }, 0)
            .unwrap();
        let f = Family::none();
        f.follow_at(m.list, T0).unwrap();
        assert_eq!(f.membership_at(&m.tablet, T0 + 1000 * DAY), Membership::Revoked);
    }

    #[test]
    fn never_does_not_expire_and_without_family_nobody_is_a_member() {
        let mut m = setup();
        m.list.sign(&m.admin, Action::Validity { days: None }, 0).unwrap();
        let f = Family::none();
        assert_eq!(f.membership_at(&m.tablet, T0), Membership::Outsider);
        f.follow_at(m.list, T0).unwrap();
        assert!(matches!(f.membership_at(&m.tablet, T0 + 5000 * DAY), Membership::Member { .. }));
    }

    #[test]
    fn another_family_is_rejected_and_merge_does_not_renew() {
        let m = setup();
        let f = Family::none();
        f.follow_at(m.list.clone(), T0).unwrap();
        assert!(f.follow_at(setup().list, T0).is_err());
        assert!(f.merge(&setup().list).is_err(), "juntou uma lista de outra família");

        let mut more = m.list.clone();
        more.sign(&m.admin, Action::Enroll { fingerprint: [5; 32], name: "x".into() }, 0).unwrap();
        assert_eq!(f.merge(&more).unwrap(), 1);
        assert_eq!(f.merge(&more).unwrap(), 0);
        // A contagem continua a ser a de T0.
        assert!(!matches!(f.membership_at(&m.tablet, T0 + 91 * DAY), Membership::Member { .. }));
    }

    #[test]
    fn a_large_list_is_read_and_an_unreadable_file_is_not_erased() {
        let dir = std::env::temp_dir().join(format!("pombo-familia-grande-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("familia.json");
        // Mais de 1 MiB, o limite dos outros registos.
        let mut m = setup();
        for i in 0..2500u32 {
            let mut fingerprint = [0u8; 32];
            fingerprint[..4].copy_from_slice(&i.to_be_bytes());
            let name = format!("{i:>120}");
            m.list.sign(&m.admin, Action::Revoke { fingerprint, name }, 0).unwrap();
        }
        Family::load(path.clone()).follow_at(m.list, T0).unwrap();
        assert!(std::fs::metadata(&path).unwrap().len() > 1 << 20);
        let f = Family::load(path.clone());
        assert!(f.problem().is_none());
        assert_eq!(f.list().unwrap().revoked(&Matured::new()).len(), 2500);

        // Ilegível: sem família, com o problema à vista, e nada por cima.
        std::fs::write(&path, b"lixo").unwrap();
        let f = Family::load(path.clone());
        assert!(f.problem().is_some());
        assert!(f.follow_at(setup().list, T0).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"lixo");
        // Em falta não é problema: é só não estar numa família.
        assert!(Family::load(dir.join("nenhum.json")).problem().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn survives_reopening_with_the_count_and_the_latest_instant() {
        let dir = std::env::temp_dir().join(format!("pombo-familia-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("familia.json");
        let m = setup();
        let f = Family::load(path.clone());
        f.follow_at(m.list, T0).unwrap();
        // Visto um instante muito à frente (grava-se, passada a margem).
        assert_eq!(f.membership_at(&m.tablet, T0 + 100 * DAY), Membership::Outsider);
        drop(f);

        let f = Family::load(path.clone());
        // O relógio voltou atrás com o aparelho desligado: continua expirada.
        assert_eq!(f.membership_at(&m.tablet, T0 + DAY), Membership::Outsider);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
