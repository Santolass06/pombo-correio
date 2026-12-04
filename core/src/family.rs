//! A lista da família: um conjunto de atos assinados.
//!
//! A lista **é** o registo de ações. Cada ato diz quem o fez (`autor`, uma chave
//! Ed25519), o que fez e em que família, e vem assinado. O estado — quem é
//! administrador, quem é membro, quem foi revogado, quanto tempo vale a lista —
//! deriva dos atos. Juntar duas listas é juntar os conjuntos: o resultado não
//! depende da ordem e juntar duas vezes não muda nada, por isso dois
//! administradores podem mexer ao mesmo tempo sem perder nenhuma alteração.
//!
//! A assinatura cobre os bytes do corpo tal como viajam e se guardam; não é
//! preciso uma serialização canónica.
//!
//! Aqui não há disco nem relógio: a validade conta-se no aparelho, na `rede`.

use std::collections::{BTreeMap, BTreeSet};

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};

use crate::{Error, Result};

/// Chave pública Ed25519 da raiz ou de um administrador.
pub type Key = [u8; 32];
/// Impressão digital completa de um aparelho ([`crate::identity::PublicIdentity::fingerprint`]).
pub type Fingerprint = [u8; 32];
/// Identidade de um ato: o BLAKE3 do autor e do corpo.
pub type EntryId = [u8; 32];
/// Os pedidos de retirada que este aparelho já viu há tempo suficiente (48 h).
/// Conta-os a `rede`, com o relógio do aparelho; aqui não há relógio.
pub type Matured = BTreeSet<EntryId>;
/// Máximo de administradores ao mesmo tempo.
pub const MAX_ADMINS: usize = 3;

/// Separação de domínio: uma assinatura de um ato não serve para mais nada.
const DOMAIN: &[u8] = b"pombo-familia-v1\0";

/// Validades que os administradores podem escolher, em dias.
pub const VALIDITIES: [u32; 3] = [30, 90, 365];
/// A validade quando nenhum administrador escolheu.
pub const DEFAULT_VALIDITY: u32 = 90;
/// Maior nome num ato, em caracteres. Os atos novos assinam-se com o nome
/// cortado; ao ler, um nome maior corta-se para mostrar e o ato vale na mesma.
/// O nome nunca decide quem pode o quê: se decidisse, um aparelho de rótulo
/// longo não se conseguia revogar. O tamanho da lista limita-o quem a guarda.
pub const MAX_NAME: usize = 120;

fn cut(name: &mut String) {
    if let Some((end, _)) = name.char_indices().nth(MAX_NAME) {
        name.truncate(end);
    }
}

impl Action {
    fn cut_name(&mut self) {
        match self {
            Action::Appoint { name, .. }
            | Action::Enroll { name, .. }
            | Action::Revoke { name, .. }
            | Action::Remove { name, .. }
            | Action::RequestRemoval { name, .. } => cut(name),
            Action::Validity { .. } | Action::CancelRemoval { .. } | Action::Presence | Action::Unknown => {}
        }
    }
}

/// Bytes em hexadecimal no JSON, que se leem e comparam à vista.
/// Listas de identidades em hexadecimal.
mod hexas {
    use serde::{Deserialize, Deserializer, Serializer, de::Error, ser::SerializeSeq};

    pub fn serialize<S: Serializer>(v: &[[u8; 32]], s: S) -> Result<S::Ok, S::Error> {
        let mut seq = s.serialize_seq(Some(v.len()))?;
        for b in v {
            seq.serialize_element(&hex::encode(b))?;
        }
        seq.end()
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<[u8; 32]>, D::Error> {
        Vec::<String>::deserialize(d)?
            .iter()
            .map(|t| hex::decode(t).map_err(D::Error::custom)?.try_into().map_err(|_| D::Error::custom("tamanho errado")))
            .collect()
    }
}

pub(crate) mod hexa {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer, const N: usize>(b: &[u8; N], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&hex::encode(b))
    }

    pub fn deserialize<'de, D: Deserializer<'de>, const N: usize>(d: D) -> Result<[u8; N], D::Error> {
        let text = String::deserialize(d)?;
        hex::decode(&text)
            .map_err(D::Error::custom)?
            .try_into()
            .map_err(|_| D::Error::custom("tamanho errado"))
    }
}

/// Como `hexa`, para um campo opcional (ausente nos atos de antes).
mod hexa_optional {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(b: &Option<[u8; 32]>, s: S) -> Result<S::Ok, S::Error> {
        match b {
            Some(b) => super::hexa::serialize(b, s),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<[u8; 32]>, D::Error> {
        #[derive(Deserialize)]
        struct Hexa(#[serde(with = "super::hexa")] [u8; 32]);
        Ok(Option::<Hexa>::deserialize(d)?.map(|h| h.0))
    }
}

/// Uma chave de assinatura da família: a da raiz ou a de um administrador.
/// Separada da identidade do aparelho.
pub struct FamilyKey(SigningKey);

/// Só mostra a chave pública: a secreta nunca vai parar a um registo.
impl std::fmt::Debug for FamilyKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ChaveDeFamilia({})", hex::encode(self.public()))
    }
}

impl FamilyKey {
    pub fn generate() -> Self {
        Self(SigningKey::generate(&mut rand::rng()))
    }

    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(SigningKey::from_bytes(&bytes))
    }

    /// O segredo, para guardar. Trata-o como tal.
    pub fn bytes(&self) -> [u8; 32] {
        self.0.to_bytes()
    }

    pub fn public(&self) -> Key {
        self.0.verifying_key().to_bytes()
    }

    /// Assina uma mensagem que não é um ato (por exemplo, um convite). Quem
    /// chama põe-lhe um domínio próprio, para não servir de ato.
    pub fn sign_message(&self, message: &[u8]) -> [u8; 64] {
        self.0.sign(message).to_bytes()
    }
}

/// Se `chave` assinou `mensagem` (verificação estrita, como nos atos).
pub fn verify_message(key: &Key, message: &[u8], signature: &[u8; 64]) -> bool {
    VerifyingKey::from_bytes(key).is_ok_and(|k| {
        k.verify_strict(message, &Signature::from_bytes(signature))
            .is_ok()
    })
}

/// O que um ato faz.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "tipo", rename_all = "snake_case")]
pub enum Action {
    /// A raiz nomeia um administrador. `aparelho`: a impressão do aparelho
    /// que guarda a chave (os atos de antes não a têm): revogá-lo tira à
    /// chave o poder de renovar a lista, e o painel avisa que falta retirá-la.
    #[serde(rename = "nomear")]
    Appoint {
        #[serde(with = "hexa")]
        admin: Key,
        #[serde(rename = "nome")]
        name: String,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            with = "hexa_optional"
        )]
        #[serde(rename = "aparelho")]
        device: Option<Fingerprint>,
    },
    /// Um administrador inscreve um aparelho.
    #[serde(rename = "inscrever")]
    Enroll {
        #[serde(with = "hexa")]
        #[serde(rename = "impressao")]
        fingerprint: Fingerprint,
        #[serde(rename = "nome")]
        name: String,
    },
    /// Um administrador revoga um aparelho. Para sempre.
    #[serde(rename = "revogar")]
    Revoke {
        #[serde(with = "hexa")]
        #[serde(rename = "impressao")]
        fingerprint: Fingerprint,
        #[serde(rename = "nome")]
        name: String,
    },
    /// Um administrador escolhe a validade: um dos [`VALIDADES`] ou, com
    /// `None`, nunca expira.
    #[serde(rename = "validade")]
    Validity { #[serde(rename = "dias")] days: Option<u32> },
    /// A raiz retira um administrador: na hora e para sempre. Dos atos dele só
    /// continuam a contar os de `mantem`; as revogações contam todas (D3).
    #[serde(rename = "retirar")]
    Remove {
        #[serde(with = "hexa")]
        admin: Key,
        #[serde(rename = "nome")]
        name: String,
        #[serde(with = "hexas")]
        #[serde(rename = "mantem")]
        keep: Vec<EntryId>,
    },
    /// Um administrador pede a retirada de outro: vale quando o aparelho o viu
    /// há 48 h e ninguém o cancelou. `mantem` como em `Retirar`.
    #[serde(rename = "pedir_retirada")]
    RequestRemoval {
        #[serde(with = "hexa")]
        admin: Key,
        #[serde(rename = "nome")]
        name: String,
        #[serde(with = "hexas")]
        #[serde(rename = "mantem")]
        keep: Vec<EntryId>,
    },
    /// O visado (ou a raiz) anula um pedido de retirada, em qualquer altura.
    #[serde(rename = "cancelar_retirada")]
    CancelRemoval {
        #[serde(with = "hexa")]
        #[serde(rename = "pedido")]
        request: EntryId,
    },
    /// Um administrador diz que está cá. Não muda nada no estado; serve para
    /// a validade recomeçar nos aparelhos a que chegue (ver
    /// [`Lista::renova`]). Os aparelhos de administração assinam um por semana.
    #[serde(rename = "presenca")]
    Presence,
    /// Uma ação de uma versão mais nova. Guarda-se e passa adiante, mas não
    /// muda nada aqui.
    #[serde(other)]
    #[serde(rename = "desconhecida")]
    Unknown,
}

#[derive(Serialize, Deserialize)]
struct Body {
    #[serde(with = "hexa")]
    #[serde(rename = "familia")]
    family: Key,
    #[serde(rename = "ordem")]
    order: u64,
    #[serde(rename = "quando")]
    when: u64,
    #[serde(rename = "acao")]
    action: Action,
}

/// Um ato tal como viaja e se guarda.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// O JSON do corpo; a assinatura cobre estes bytes.
    #[serde(rename = "corpo")]
    pub body: String,
    #[serde(with = "hexa")]
    #[serde(rename = "autor")]
    pub author: Key,
    #[serde(with = "hexa")]
    #[serde(rename = "assinatura")]
    pub signature: [u8; 64],
}

impl Entry {
    pub fn id(&self) -> EntryId {
        let mut h = blake3::Hasher::new();
        h.update(b"pombo-ato-v1");
        h.update(&self.author);
        h.update(self.body.as_bytes());
        *h.finalize().as_bytes()
    }
}

/// Um ato já verificado, para ler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Admission {
    /// Relógio de Lamport: 1 + a maior ordem que o autor tinha visto.
    pub order: u64,
    /// Segundos desde 1970 no relógio de quem assinou. Só para mostrar.
    pub when: u64,
    pub author: Key,
    pub action: Action,
}

/// A lista como viaja e se guarda: a raiz e os atos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transport {
    #[serde(with = "hexa")]
    #[serde(rename = "raiz")]
    pub root: Key,
    #[serde(rename = "atos")]
    pub entries: Vec<Entry>,
}

/// O que fazer a atos que não valem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rigor {
    /// Um só inválido recusa tudo: para listas que chegam de fora.
    All,
    /// Fica o que valer: para ler do disco, onde um ficheiro tocado não deve
    /// levar consigo as revogações todas.
    WhatCounts,
}

/// O que a lista diz de um aparelho. Sem validade: essa conta-se no aparelho.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Membership {
    Member { name: String },
    Revoked,
    Outsider,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct List {
    root: Key,
    /// Pela identidade do ato.
    entries: BTreeMap<[u8; 32], (Entry, Admission)>,
}

/// Se o autor de `e` pode assinar aquela ação, nesta família com estes
/// nomeados. Não olha a retiradas: essas mudam o estado, não a validade do
/// ato, para a lista se juntar sem depender do relógio de ninguém.
fn may(root: &Key, appointed: &BTreeSet<Key>, e: &Admission) -> bool {
    match &e.action {
        Action::Appoint { .. } | Action::Remove { .. } => e.author == *root,
        Action::Enroll { .. } | Action::Revoke { .. } | Action::RequestRemoval { .. } | Action::Presence => {
            appointed.contains(&e.author)
        }
        Action::Validity { days } => appointed.contains(&e.author) && days.is_none_or(|d| VALIDITIES.contains(&d)),
        Action::CancelRemoval { .. } | Action::Unknown => e.author == *root || appointed.contains(&e.author),
    }
}

/// Um pedido de retirada, para mostrar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub id: EntryId,
    /// Quem pediu.
    pub author: Key,
    /// Quem sai, e o nome com que foi pedido.
    pub admin: Key,
    pub name: String,
    pub cancelled: bool,
}

/// Quem administra agora, e o que ficou dos retirados.
struct View {
    /// Os administradores em funções, por ordem de nomeação (no máximo três).
    admins: Vec<(Key, String)>,
    /// Os retirados, com os atos deles que continuam a contar.
    removed: BTreeMap<Key, BTreeSet<EntryId>>,
    /// Nomeados para lá dos três: esperam, sem agir, que um dos três saia.
    standby: Vec<(Key, String)>,
    /// Quem esteve em funções em algum momento: as revogações destes contam
    /// sempre, saiam como saírem (revogar é para sempre, e um `mantem` vazio
    /// não a desfaz).
    revoke_them: BTreeSet<Key>,
}

fn error(reason: impl Into<String>) -> Error {
    Error::Family(reason.into())
}

/// Confere a assinatura e lê o corpo, sem olhar a quem o autor pode assinar.
fn open(root: &Key, entry: &Entry) -> Result<Admission> {
    let key = VerifyingKey::from_bytes(&entry.author).map_err(|_| error("autor não é uma chave"))?;
    let mut message = DOMAIN.to_vec();
    message.extend_from_slice(entry.body.as_bytes());
    key
        .verify_strict(&message, &Signature::from_bytes(&entry.signature))
        .map_err(|_| Error::BadSignature)?;
    let body: Body = serde_json::from_str(&entry.body).map_err(|e| error(format!("corpo ilegível: {e}")))?;
    if body.family != *root {
        return Err(error("ato de outra família"));
    }
    let mut action = body.action;
    action.cut_name();
    Ok(Admission { order: body.order, when: body.when, author: entry.author, action })
}

impl List {
    /// Uma lista vazia da família desta raiz.
    pub fn new(root: Key) -> Self {
        Self { root, entries: BTreeMap::new() }
    }

    /// A chave da raiz, que identifica a família.
    pub fn root(&self) -> Key {
        self.root
    }

    /// Constrói a lista a partir dos atos, conferindo cada um.
    pub fn import(t: Transport, rigor: Rigor) -> Result<Self> {
        Ok(Self::import_counting(t, rigor)?.0)
    }

    /// Como [`Lista::importar`], e diz quantos atos não valeram (assinatura,
    /// família ou autor). Um ato repetido não conta: é o mesmo ato.
    pub fn import_counting(t: Transport, rigor: Rigor) -> Result<(Self, usize)> {
        let mut open_ones = BTreeMap::new();
        let mut discarded = 0;
        for entry in t.entries {
            match open(&t.root, &entry) {
                Ok(item) => {
                    open_ones.insert(entry.id(), (entry, item));
                }
                Err(e) if rigor == Rigor::All => return Err(e),
                Err(_) => discarded += 1,
            }
        }
        // Quem pode o quê depende dos atos todos (a nomeação pode vir depois
        // dos atos do nomeado), por isso confere-se só no fim.
        let admins: BTreeSet<Key> = open_ones
            .values()
            .filter_map(|(_, e)| match e.action {
                Action::Appoint { admin, .. } if e.author == t.root => Some(admin),
                _ => None,
            })
            .collect();
        let before = open_ones.len();
        open_ones.retain(|_, (_, e)| may(&t.root, &admins, e));
        if rigor == Rigor::All && open_ones.len() != before {
            return Err(error("ato de quem não o podia fazer"));
        }
        discarded += before - open_ones.len();
        Ok((Self { root: t.root, entries: open_ones }, discarded))
    }

    pub fn export(&self) -> Transport {
        Transport { root: self.root, entries: self.entries.values().map(|(a, _)| a.clone()).collect() }
    }

    /// Junta `outra` a esta lista, de uma vez: ou entra tudo, ou nada muda.
    /// Devolve quantos atos eram novos.
    pub fn merge(&mut self, other: &List) -> Result<usize> {
        if other.root != self.root {
            return Err(error("lista de outra família"));
        }
        // Nada de novo (quase todas as trocas): nada a verificar.
        if other.entries.keys().all(|id| self.entries.contains_key(id)) {
            return Ok(0);
        }
        let mut union = self.export();
        union.entries.extend(other.entries.values().map(|(a, _)| a.clone()));
        let merged = Self::import(union, Rigor::All)?;
        let new_ones = merged.entries.len() - self.entries.len();
        *self = merged;
        Ok(new_ones)
    }

    /// Assina e acrescenta um ato. `quando`: segundos desde 1970, só para
    /// mostrar. Recusa se `chave` não puder fazer esta ação.
    pub fn sign(&mut self, key: &FamilyKey, mut action: Action, when: u64) -> Result<Entry> {
        action.cut_name();
        let order = self
            .entries
            .values()
            .map(|(_, e)| e.order)
            .max()
            .unwrap_or(0)
            // Um ato com a ordem no fim (que um administrador pode assinar à
            // mão) não congela a lista: os seguintes ficam também no fim, e o
            // desempate é pela identidade do ato, como entre quaisquer iguais.
            .saturating_add(1);
        let body = serde_json::to_string(&Body { family: self.root, order, when, action })
            .map_err(|e| error(e.to_string()))?;
        let mut message = DOMAIN.to_vec();
        message.extend_from_slice(body.as_bytes());
        let entry = Entry { body, author: key.public(), signature: key.0.sign(&message).to_bytes() };
        // Só o ato novo se confere: os outros já foram conferidos ao entrar, e
        // voltar a verificá-los todos a cada assinatura crescia com o quadrado.
        let item = open(&self.root, &entry)?;
        if !may(&self.root, &self.appointed(), &item) {
            return Err(error("ato de quem não o podia fazer"));
        }
        self.entries.insert(entry.id(), (entry.clone(), item));
        Ok(entry)
    }

    /// Os atos por ordem, com a identidade.
    fn in_order(&self) -> Vec<(&EntryId, &Admission)> {
        let mut everyone: Vec<(&EntryId, &Admission)> = self.entries.iter().map(|(id, (_, e))| (id, e)).collect();
        everyone.sort_by_key(|(id, e)| (e.order, **id));
        everyone
    }

    /// Os atos por ordem: o registo de ações.
    pub fn log(&self) -> Vec<&Admission> {
        self.in_order().into_iter().map(|(_, e)| e).collect()
    }

    /// Todos os que a raiz alguma vez nomeou: quem pode assinar atos.
    fn appointed(&self) -> BTreeSet<Key> {
        self.entries
            .values()
            .filter_map(|(_, e)| match e.action {
                Action::Appoint { admin, .. } if e.author == self.root => Some(admin),
                _ => None,
            })
            .collect()
    }

    /// Os pedidos cancelados: pelo visado ou pela raiz.
    fn cancellations(&self) -> BTreeSet<EntryId> {
        self.entries
            .values()
            .filter_map(|(_, e)| match e.action {
                Action::CancelRemoval { request } => {
                    let target_admin = match self.entries.get(&request) {
                        Some((_, Admission { action: Action::RequestRemoval { admin, .. }, .. })) => *admin,
                        _ => return None,
                    };
                    (e.author == self.root || e.author == target_admin).then_some(request)
                }
                _ => None,
            })
            .collect()
    }

    /// Quem administra, com estes pedidos cumpridos. Uma passagem pelos atos
    /// por ordem: a raiz nomeia e retira (para sempre); um pedido cumprido e
    /// não cancelado retira, se quem o fez ainda administrar. Nunca se fica sem
    /// administradores: o que deixasse a lista vazia salta-se.
    fn view(&self, matured: &Matured) -> View {
        let cancellations = self.cancellations();
        let mut active_ones: Vec<(Key, String)> = Vec::new();
        let mut removed: BTreeMap<Key, BTreeSet<EntryId>> = BTreeMap::new();
        let mut forever: BTreeSet<Key> = BTreeSet::new();
        let mut revoke_them: BTreeSet<Key> = BTreeSet::new();
        // Em funções são os três primeiros **naquele instante**: um quarto
        // nomeado espera na reserva e não pede nem sofre retiradas.
        let in_office =
            |active_ones: &[(Key, String)], k: &Key| active_ones.iter().take(MAX_ADMINS).any(|(a, _)| a == k);
        for (id, e) in self.in_order() {
            let active = |active_ones: &[(Key, String)], k: &Key| active_ones.iter().any(|(a, _)| a == k);
            match &e.action {
                Action::Appoint { admin, name, .. } if e.author == self.root => {
                    if !forever.contains(admin) && !active(&active_ones, admin) {
                        active_ones.push((*admin, name.clone()));
                    }
                }
                Action::Remove { admin, keep, .. } if e.author == self.root => {
                    if active(&active_ones, admin) && active_ones.len() == 1 {
                        continue;
                    }
                    active_ones.retain(|(a, _)| a != admin);
                    forever.insert(*admin);
                    removed
                        .entry(*admin)
                        .or_default()
                        .extend(keep.iter().copied());
                }
                Action::RequestRemoval { admin, keep, .. }
                    if matured.contains(id)
                        && !cancellations.contains(id)
                        && in_office(&active_ones, &e.author)
                        && in_office(&active_ones, admin)
                        && active_ones.len() > 1 =>
                {
                    active_ones.retain(|(a, _)| a != admin);
                    removed
                        .entry(*admin)
                        .or_default()
                        .extend(keep.iter().copied());
                }
                _ => {}
            }
            revoke_them.extend(active_ones.iter().take(MAX_ADMINS).map(|(a, _)| *a));
        }
        let standby = active_ones.split_off(active_ones.len().min(MAX_ADMINS));
        // Um retirado que voltou (pedido cancelado depois) volta a contar todo.
        removed.retain(|k, _| !active_ones.iter().any(|(a, _)| a == k));
        View {
            admins: active_ones,
            standby,
            removed,
            revoke_them,
        }
    }

    /// Os atos que contam para o estado: da raiz, de administradores em
    /// funções, as revogações de quem esteve em funções (todas: D3) e, dos
    /// outros atos dos retirados, só os de `mantem`.
    ///
    /// O preço da D3 (revisto a 2026-12-03, revisão da inscrição): uma chave
    /// retirada e roubada revoga também aparelhos inscritos depois. Limitá-la
    /// a um «alcance» escolhido por quem retira deixava uma cópia atrasada
    /// desfazer revogações; revoga-se a mais, nunca a menos, e quem foi
    /// revogado assim volta com outra identidade.
    fn count<'a>(
        &'a self,
        view: &'a View,
    ) -> impl Iterator<Item = (&'a EntryId, &'a Admission)> + 'a {
        self.in_order().into_iter().filter(move |(id, e)| {
            e.author == self.root
                || view.admins.iter().any(|(a, _)| *a == e.author)
                || (matches!(e.action, Action::Revoke { .. }) && view.revoke_them.contains(&e.author))
                || view
                    .removed
                    .get(&e.author)
                    .is_some_and(|m| m.contains(*id))
        })
    }

    /// Os nomeados na reserva (raro: nomeações da raiz que se cruzaram), por
    /// ordem. Entram quando um dos três sai; a raiz pode retirá-los antes.
    pub fn standby(&self, matured: &Matured) -> Vec<(Key, String)> {
        self.view(matured).standby
    }

    /// Os administradores em funções, com o nome com que foram nomeados.
    pub fn admins(&self, matured: &Matured) -> BTreeMap<Key, String> {
        self.view(matured).admins.into_iter().collect()
    }

    pub fn revoked(&self, matured: &Matured) -> BTreeSet<Fingerprint> {
        let view = self.view(matured);
        self.count(&view)
            .filter_map(|(_, e)| match e.action {
                Action::Revoke { fingerprint, .. } => Some(fingerprint),
                _ => None,
            })
            .collect()
    }

    /// Inscritos e não revogados: a revogação ganha à inscrição do mesmo
    /// aparelho, venha antes ou depois.
    pub fn members(&self, matured: &Matured) -> BTreeMap<Fingerprint, String> {
        let revoked = self.revoked(matured);
        let view = self.view(matured);
        self.count(&view)
            .filter_map(|(_, e)| match &e.action {
                Action::Enroll { fingerprint, name } if !revoked.contains(fingerprint) => {
                    Some((*fingerprint, name.clone()))
                }
                _ => None,
            })
            .collect()
    }

    pub fn membership(&self, fingerprint: &Fingerprint, matured: &Matured) -> Membership {
        if self.revoked(matured).contains(fingerprint) {
            return Membership::Revoked;
        }
        match self.members(matured).remove(fingerprint) {
            Some(name) => Membership::Member { name },
            None => Membership::Outsider,
        }
    }

    /// A validade escolhida, em dias; `None` é nunca. Vale o ato de validade
    /// mais recente pela ordem — os dois lados de uma junção escolhem o mesmo.
    pub fn validity_days(&self, matured: &Matured) -> Option<u32> {
        let view = self.view(matured);
        let validities: Vec<Option<u32>> = self
            .count(&view)
            .filter_map(|(_, e)| match e.action {
                Action::Validity { days } => Some(days),
                _ => None,
            })
            .collect();
        validities.last().copied().unwrap_or(Some(DEFAULT_VALIDITY))
    }

    /// Os pedidos de retirada, por ordem.
    pub fn requests(&self) -> Vec<Request> {
        let cancellations = self.cancellations();
        self.in_order()
            .into_iter()
            .filter_map(|(id, e)| match &e.action {
                Action::RequestRemoval { admin, name, .. } => Some(Request {
                    id: *id,
                    author: e.author,
                    admin: *admin,
                    name: name.clone(),
                    cancelled: cancellations.contains(id),
                }),
                _ => None,
            })
            .collect()
    }

    /// As identidades de todos os atos.
    pub fn ids(&self) -> BTreeSet<EntryId> {
        self.entries.keys().copied().collect()
    }

    /// Se algum dos atos `novos` renova a validade: conta, e assinou-o a raiz
    /// ou um administrador em funções. Um membro sozinho não renova (um
    /// revogado noutro lado, que ainda o é nesta cópia, não estica nada).
    ///
    /// Uma chave cujo aparelho foi revogado não renova: um aparelho de
    /// administração roubado e revogado não mantém a lista viva (a chave
    /// continua até ser retirada; o painel avisa).
    pub fn renews(&self, new_ones: &BTreeSet<EntryId>, matured: &Matured) -> bool {
        let view = self.view(matured);
        let revoked = self.revoked(matured);
        let revoked_device =
            |k: &Key| self.device_of(k).is_some_and(|i| revoked.contains(&i));
        self.count(&view).any(|(id, e)| {
            new_ones.contains(id)
                && (e.author == self.root
                    || (view.admins.iter().any(|(a, _)| *a == e.author)
                        && !revoked_device(&e.author)))
        })
    }

    /// O `quando` do ato mais recente (pelo relógio de quem o assinou): uma
    /// lista com uma data velha pode ser uma cópia de antes.
    pub fn latest(&self) -> u64 {
        self.entries.values().map(|(_, e)| e.when).max().unwrap_or(0)
    }

    /// O aparelho que guarda a chave `admin`, se a nomeação o disse (a mais
    /// recente da raiz que o diga).
    pub fn device_of(&self, admin: &Key) -> Option<Fingerprint> {
        self.in_order()
            .into_iter()
            .rev()
            .find_map(|(_, e)| match &e.action {
                Action::Appoint {
                    admin: a,
                    device: Some(i),
                    ..
                } if a == admin && e.author == self.root => Some(*i),
                _ => None,
            })
    }

    /// O `quando` da última presença assinada por `admin`.
    pub fn last_presence(&self, admin: &Key) -> Option<u64> {
        self.entries
            .values()
            .filter(|(_, e)| e.author == *admin && matches!(e.action, Action::Presence))
            .map(|(_, e)| e.when)
            .max()
    }

    /// Os atos de `autor` que existem agora: o `mantem` de uma retirada.
    pub fn entries_of(&self, author: &Key) -> Vec<EntryId> {
        self.entries.iter().filter(|(_, (_, e))| e.author == *author).map(|(id, _)| *id).collect()
    }

    /// Porque é que `autor` assinar `acao` agora não faria nada, se for o caso.
    /// Quem assina pergunta antes: um ato inútil ficava na lista para sempre.
    pub fn why_not(&self, author: &Key, action: &Action, matured: &Matured) -> Option<&'static str> {
        let view = self.view(matured);
        let active = |k: &Key| view.admins.iter().any(|(a, _)| a == k);
        let root = *author == self.root;
        // O visado cancela mesmo já retirado: é o que o traz de volta.
        if !root && !active(author) && !matches!(action, Action::CancelRemoval { .. }) {
            return Some("quem assina não é administrador desta família");
        }
        let last = view.admins.len() == 1;
        match action {
            Action::Appoint { admin, .. } => {
                if active(admin) {
                    Some("já é administrador")
                } else if self.entries.values().any(|(_, e)| e.author == self.root && matches!(&e.action, Action::Remove { admin: a, .. } if a == admin)) {
                    Some("essa chave foi retirada para sempre; usa outra")
                } else if view.admins.len() >= MAX_ADMINS {
                    Some("já há três administradores")
                } else {
                    None
                }
            }
            // A raiz também retira quem está na reserva, antes de entrar.
            Action::Remove { admin, .. } if root && view.standby.iter().any(|(a, _)| a == admin) => None,
            Action::Remove { admin, .. } | Action::RequestRemoval { admin, .. } => {
                if !active(admin) {
                    Some("não é administrador")
                } else if last {
                    Some("é o último administrador: nomeia outro primeiro")
                } else if matches!(action, Action::RequestRemoval { .. })
                    && self.requests().iter().any(|p| p.admin == *admin && !p.cancelled && !matured.contains(&p.id))
                {
                    Some("já há um pedido para retirar esse administrador")
                } else {
                    None
                }
            }
            Action::CancelRemoval { request } => match self.requests().into_iter().find(|p| p.id == *request) {
                None => Some("não há esse pedido"),
                Some(p) if p.cancelled => Some("esse pedido já foi cancelado"),
                Some(p) if !root && p.admin != *author => Some("só o visado ou a raiz cancelam um pedido"),
                Some(_) => None,
            },
            Action::Enroll { .. } | Action::Revoke { .. } | Action::Validity { .. } | Action::Presence if root => {
                Some("a raiz só nomeia e retira administradores")
            }
            Action::Enroll { fingerprint, .. } | Action::Revoke { fingerprint, .. }
                if self.revoked(matured).contains(fingerprint) =>
            {
                Some("esse aparelho foi revogado, e é para sempre")
            }
            Action::Validity { days: Some(d) } if !VALIDITIES.contains(d) => Some("a validade é 30, 90 ou 365 dias, ou nunca"),
            Action::Validity { days } if *days == self.validity_days(matured) => Some("a validade já é essa"),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sem pedidos de retirada cumpridos.
    static NOTHING: Matured = BTreeSet::new();

    struct Family {
        root: FamilyKey,
        ana: FamilyKey,
        rui: FamilyKey,
        list: List,
    }

    /// Uma família com dois administradores.
    fn family() -> Family {
        let root = FamilyKey::generate();
        let (ana, rui) = (FamilyKey::generate(), FamilyKey::generate());
        let mut list = List::new(root.public());
        list
            .sign(
                &root,
                Action::Appoint {
                    admin: ana.public(),
                    name: "A".into(),
                    device: None,
                },
                1,
            )
            .unwrap();
        list
            .sign(
                &root,
                Action::Appoint {
                    admin: rui.public(),
                    name: "R".into(),
                    device: None,
                },
                2,
            )
            .unwrap();
        Family {
            root,
            ana,
            rui,
            list,
        }
    }

    fn enroll(i: u8) -> Action {
        Action::Enroll { fingerprint: [i; 32], name: format!("aparelho {i}") }
    }

    fn revoke(i: u8) -> Action {
        Action::Revoke { fingerprint: [i; 32], name: format!("aparelho {i}") }
    }

    fn merged(a: &List, b: &List) -> List {
        let mut j = a.clone();
        j.merge(b).unwrap();
        j
    }

    #[test]
    fn merge_does_not_depend_on_order_or_repetition() {
        let f = family();
        // Dois administradores mexem ao mesmo tempo, cada um na sua cópia.
        let (mut a, mut b) = (f.list.clone(), f.list.clone());
        a.sign(&f.ana, enroll(1), 10).unwrap();
        a.sign(&f.ana, Action::Validity { days: Some(30) }, 11).unwrap();
        b.sign(&f.rui, enroll(2), 10).unwrap();
        b.sign(&f.rui, Action::Validity { days: Some(365) }, 12).unwrap();

        let (ab, ba) = (merged(&a, &b), merged(&b, &a));
        assert_eq!(ab, ba);
        assert_eq!(merged(&ab, &ab), ab);
        assert_eq!(merged(&ab, &a), ab);
        // Nenhuma alteração se perdeu.
        assert_eq!(ab.members(&NOTHING).len(), 2);
        // As duas validades têm a mesma ordem: os dois lados escolhem a mesma.
        assert_eq!(ab.validity_days(&NOTHING), ba.validity_days(&NOTHING));
        assert!(matches!(ab.validity_days(&NOTHING), Some(30 | 365)));
    }

    #[test]
    fn revocation_beats_enrollment() {
        let f = family();
        let (mut a, mut b) = (f.list.clone(), f.list.clone());
        a.sign(&f.ana, revoke(1), 10).unwrap();
        // O outro administrador, sem saber, inscreve-o depois.
        b.sign(&f.rui, enroll(1), 20).unwrap();
        b.sign(&f.rui, enroll(1), 21).unwrap();
        let j = merged(&b, &a);
        assert_eq!(j.membership(&[1; 32], &NOTHING), Membership::Revoked);
        assert!(j.members(&NOTHING).is_empty());
        assert_eq!(j.membership(&[9; 32], &NOTHING), Membership::Outsider);
    }

    #[test]
    fn only_who_may_signs() {
        let f = family();
        let mut l = f.list.clone();
        // Quem não foi nomeado não inscreve; a raiz não inscreve; um
        // administrador não nomeia; uma validade fora da lista não vale.
        assert!(l.sign(&FamilyKey::generate(), enroll(1), 1).is_err());
        assert!(l.sign(&f.root, enroll(1), 1).is_err());
        assert!(
            l.sign(
                &f.ana,
                Action::Appoint {
                    admin: [7; 32],
                    name: "x".into(),
                    device: None
                },
                1
            )
            .is_err()
        );
        assert!(
            l.sign(&f.ana, Action::Validity { days: Some(1000) }, 1)
                .is_err()
        );
        assert_eq!(l, f.list, "uma recusa mudou a lista");
        l.sign(&f.ana, Action::Validity { days: None }, 1).unwrap();
        assert_eq!(l.validity_days(&NOTHING), None);
        assert_eq!(f.list.validity_days(&NOTHING), Some(DEFAULT_VALIDITY));
    }

    #[test]
    fn a_list_with_a_broken_entry_is_rejected_whole() {
        let f = family();
        let mut good = f.list.clone();
        good.sign(&f.ana, enroll(1), 1).unwrap();
        good.sign(&f.ana, enroll(2), 2).unwrap();

        // Alguém troca o aparelho inscrito sem voltar a assinar.
        let mut t = good.export();
        let target = t.entries.iter_mut().find(|a| a.body.contains(&hex::encode([1u8; 32]))).unwrap();
        target.body = target.body.replace(&hex::encode([1u8; 32]), &hex::encode([6u8; 32]));
        assert!(List::import(t.clone(), Rigor::All).is_err());

        // Ao ler do disco fica o que vale: o outro inscrito e os nomeados.
        let read_back = List::import(t, Rigor::WhatCounts).unwrap();
        assert_eq!(read_back.members(&NOTHING).keys().collect::<Vec<_>>(), [&[2u8; 32]]);
        assert_eq!(read_back.admins(&NOTHING).len(), 2);
    }

    #[test]
    fn an_entry_does_not_work_in_another_family() {
        let f = family();
        let mut a = f.list.clone();
        a.sign(&f.ana, revoke(1), 1).unwrap();
        // A mesma pessoa é administradora de outra família.
        let other_root = FamilyKey::generate();
        let mut other = List::new(other_root.public());
        other
            .sign(
                &other_root,
                Action::Appoint {
                    admin: f.ana.public(),
                    name: "A".into(),
                    device: None,
                },
                1,
            )
            .unwrap();
        let mut t = other.export();
        t.entries.extend(a.export().entries);
        assert!(List::import(t, Rigor::All).is_err());
        assert!(other.clone().merge(&a).is_err());
    }

    /// Assina um corpo à mão, para fabricar atos que `assinar` não faria.
    fn hand_made_entry(key: &FamilyKey, root: Key, order: u64, action: Action) -> Entry {
        let body = serde_json::to_string(&Body { family: root, order, when: 0, action }).unwrap();
        let mut message = DOMAIN.to_vec();
        message.extend_from_slice(body.as_bytes());
        Entry { body, author: key.public(), signature: key.0.sign(&message).to_bytes() }
    }

    /// Uma retirada assinada no ramo da inscrição levava `alcance` (que saiu,
    /// revisão da inscrição): lê-se na mesma, e as revogações do retirado
    /// contam todas, também contra quem não estava no `alcance` (D3).
    #[test]
    fn a_removal_with_the_old_scope_reads_and_revocations_count() {
        let f = family();
        let mut l = f.list.clone();
        l.sign(&f.rui, enroll(7), 1).unwrap();
        l.sign(&f.ana, revoke(7), 2).unwrap();
        let action = Action::Remove {
            admin: f.ana.public(),
            name: "A".into(),
            keep: vec![],
        };
        let mut body: serde_json::Value = serde_json::to_value(Body {
            family: f.root.public(),
            order: 3,
            when: 0,
            action,
        })
        .unwrap();
        body["acao"]["alcance"] = serde_json::json!([]);
        let body = body.to_string();
        let mut message = DOMAIN.to_vec();
        message.extend_from_slice(body.as_bytes());
        let mut t = l.export();
        t.entries.push(Entry {
            body,
            author: f.root.public(),
            signature: f.root.0.sign(&message).to_bytes(),
        });
        let l = List::import(t, Rigor::All).unwrap();
        assert_eq!(admins(&l, &NOTHING), [f.rui.public()], "a retirada valeu");
        assert_eq!(l.membership(&[7; 32], &NOTHING), Membership::Revoked);
    }

    /// Uma chave cujo aparelho foi revogado não renova (P14 da inscrição);
    /// sem aparelho na nomeação (um ato de antes), renova como sempre.
    #[test]
    fn a_revoked_devices_key_does_not_renew() {
        let f = family();
        let mut l = f.list.clone();
        let carlos = FamilyKey::generate();
        l.sign(
            &f.root,
            Action::Appoint {
                admin: carlos.public(),
                name: "C".into(),
                device: Some([9; 32]),
            },
            1,
        )
        .unwrap();
        assert_eq!(l.device_of(&carlos.public()), Some([9; 32]));
        assert_eq!(l.device_of(&f.ana.public()), None);
        let presence =
            |l: &mut List, k: &FamilyKey, o| l.sign(k, Action::Presence, o).unwrap().id();
        let id = presence(&mut l, &carlos, 2);
        assert!(l.renews(&[id].into(), &NOTHING));
        l.sign(&f.ana, enroll(9), 3).unwrap();
        l.sign(&f.ana, revoke(9), 4).unwrap();
        let id = presence(&mut l, &carlos, 5);
        assert!(
            !l.renews(&[id].into(), &NOTHING),
            "o aparelho dele foi revogado"
        );
        let id = presence(&mut l, &f.ana, 6);
        assert!(
            l.renews(&[id].into(), &NOTHING),
            "sem aparelho conhecido, renova"
        );
        // Um ato de antes, sem o campo, lê-se; e o campo não se escreve vazio.
        let old = r#"{"tipo":"nomear","admin":"0101010101010101010101010101010101010101010101010101010101010101","nome":"X"}"#;
        assert!(matches!(
            serde_json::from_str::<Action>(old).unwrap(),
            Action::Appoint { device: None, .. }
        ));
        let without = Action::Appoint {
            admin: [1; 32],
            name: "X".into(),
            device: None,
        };
        assert!(!serde_json::to_string(&without).unwrap().contains("aparelho"));
    }

    #[test]
    fn the_name_is_cut_but_never_decides_who_may() {
        let f = family();
        let mut l = f.list.clone();
        // Ao assinar: o nome entra cortado, e revogar um rótulo longo funciona.
        let long = "é".repeat(MAX_NAME + 30);
        let entry = l.sign(&f.ana, Action::Enroll { fingerprint: [1; 32], name: long.clone() }, 1).unwrap();
        assert_eq!(l.members(&NOTHING)[&[1; 32]].chars().count(), MAX_NAME);
        // Cortado no que se assina, não só no que se lê.
        let body: serde_json::Value = serde_json::from_str(&entry.body).unwrap();
        assert_eq!(body["acao"]["nome"].as_str().unwrap().chars().count(), MAX_NAME);
        l.sign(&f.ana, Action::Revoke { fingerprint: [1; 32], name: long.clone() }, 2).unwrap();
        assert_eq!(l.membership(&[1; 32], &NOTHING), Membership::Revoked);

        // Ao ler: uma revogação antiga com nome longo continua a revogar.
        let mut t = f.list.export();
        t.entries.push(hand_made_entry(&f.ana, f.root.public(), 5, enroll(2)));
        t.entries.push(hand_made_entry(&f.ana, f.root.public(), 6, Action::Revoke { fingerprint: [2; 32], name: long.clone() }));
        assert_eq!(List::import(t, Rigor::All).unwrap().membership(&[2; 32], &NOTHING), Membership::Revoked);

        // Um administrador nomeado com nome longo vale, e a lista volta a
        // importar-se inteira: não ficam atos órfãos.
        let beto = FamilyKey::generate();
        let mut t = f.list.export();
        t.entries.push(hand_made_entry(
            &f.root,
            f.root.public(),
            7,
            Action::Appoint {
                admin: beto.public(),
                name: long,
                device: None,
            },
        ));
        t.entries
            .push(hand_made_entry(&beto, f.root.public(), 8, enroll(3)));
        let read_back = List::import(t, Rigor::WhatCounts).unwrap();
        assert!(matches!(read_back.membership(&[3; 32], &NOTHING), Membership::Member { .. }));
        assert_eq!(List::import(read_back.export(), Rigor::All).unwrap(), read_back);
    }

    #[test]
    fn only_new_entries_from_admins_renew() {
        let mut f = family();
        let before = f.list.ids();
        // Uma presença de quem administra renova.
        f.list.sign(&f.ana, Action::Presence, 7).unwrap();
        let new_ones: BTreeSet<_> = f.list.ids().difference(&before).copied().collect();
        assert!(f.list.renews(&new_ones, &NOTHING));
        assert_eq!(f.list.last_presence(&f.ana.public()), Some(7));
        assert!(f.list.why_not(&f.root.public(), &Action::Presence, &NOTHING).is_some(), "a raiz não precisa");
        // Nada de novo, ou só de um retirado, não renova.
        assert!(!f.list.renews(&BTreeSet::new(), &NOTHING));
        let keep = f.list.entries_of(&f.ana.public());
        f.list
            .sign(
                &f.root,
                Action::Remove {
                    admin: f.ana.public(),
                    name: "A".into(),
                    keep,
                },
                8,
            )
            .unwrap();
        let mut t = f.list.export();
        let late = hand_made_entry(&f.ana, f.root.public(), 1, Action::Presence);
        let id = late.id();
        t.entries.push(late);
        let l = List::import(t, Rigor::All).unwrap();
        assert!(!l.renews(&[id].into(), &NOTHING), "a presença de um retirado renovou");
        // Uma presença não muda quem é membro nem administrador.
        assert_eq!(admins(&l, &NOTHING), [f.rui.public()]);
    }

    #[test]
    fn the_order_at_the_end_does_not_wrap_or_freeze_the_list() {
        let f = family();
        let mut t = f.list.export();
        t.entries.push(hand_made_entry(&f.ana, f.root.public(), u64::MAX, enroll(1)));
        let mut l = List::import(t, Rigor::All).unwrap();
        // Continua a poder-se assinar, também a raiz, e o ato novo fica no fim.
        let entry = l.sign(&f.rui, enroll(2), 1).unwrap();
        assert_eq!(open(&f.root.public(), &entry).unwrap().order, u64::MAX);
        l.sign(
            &f.root,
            Action::Remove {
                admin: f.ana.public(),
                name: "A".into(),
                keep: vec![],
            },
            2,
        )
        .unwrap();
        assert!(matches!(
            l.membership(&[2; 32], &NOTHING),
            Membership::Member { .. }
        ));
        assert_eq!(admins(&l, &NOTHING), [f.rui.public()]);
    }

    /// Quatro nomeados, o quarto na reserva: `d`.
    fn with_standby() -> (Family, FamilyKey) {
        let mut f = family();
        let carlos = FamilyKey::generate();
        let d = FamilyKey::generate();
        f.list
            .sign(
                &f.root,
                Action::Appoint {
                    admin: carlos.public(),
                    name: "C".into(),
                    device: None,
                },
                3,
            )
            .unwrap();
        f.list
            .sign(
                &f.root,
                Action::Appoint {
                    admin: d.public(),
                    name: "D".into(),
                    device: None,
                },
                4,
            )
            .unwrap();
        (f, d)
    }

    fn request_against(k: Key) -> Action {
        Action::RequestRemoval {
            admin: k,
            name: "x".into(),
            keep: vec![],
        }
    }

    #[test]
    fn the_standby_is_visible_and_the_root_removes_it_before_it_enters() {
        let (mut f, d) = with_standby();
        assert_eq!(
            f.list
                .standby(&NOTHING)
                .iter()
                .map(|(k, _)| *k)
                .collect::<Vec<_>>(),
            [d.public()]
        );
        let remove = |k: Key| Action::Remove {
            admin: k,
            name: "x".into(),
            keep: vec![],
        };
        assert!(
            f.list
                .why_not(&f.root.public(), &remove(d.public()), &NOTHING)
                .is_none()
        );
        assert!(
            f.list
                .why_not(&f.ana.public(), &request_against(d.public()), &NOTHING)
                .is_some(),
            "só a raiz"
        );
        f.list.sign(&f.root, remove(d.public()), 5).unwrap();
        assert!(f.list.standby(&NOTHING).is_empty());
        // Saindo um dos três, já não entra ninguém.
        f.list.sign(&f.root, remove(f.ana.public()), 6).unwrap();
        assert_eq!(admins(&f.list, &NOTHING).len(), 2);
    }

    #[test]
    fn the_fourth_appointee_removes_nobody() {
        let (mut f, d) = with_standby();
        let before = admins(&f.list, &NOTHING);
        assert_eq!(before.len(), 3);
        assert!(!before.contains(&d.public()));
        // Assinado pela biblioteca (só `pode`), como um cliente feito à mão.
        let request = f.list.sign(&d, request_against(f.ana.public()), 5).unwrap().id();
        let has_matured: Matured = [request].into();
        assert_eq!(admins(&f.list, &has_matured), before, "o quarto retirou alguém e entrou");
    }

    #[test]
    fn a_request_against_the_fourth_does_not_take_it_out_of_standby() {
        let (mut f, d) = with_standby();
        let against_d = f.list.sign(&f.ana, request_against(d.public()), 5).unwrap().id();
        // A sai pela raiz: o quarto entra, porque o pedido contra ele não valeu.
        f.list
            .sign(
                &f.root,
                Action::Remove {
                    admin: f.ana.public(),
                    name: "A".into(),
                    keep: vec![],
                },
                6,
            )
            .unwrap();
        assert!(admins(&f.list, &[against_d].into()).contains(&d.public()));
    }

    #[test]
    fn who_returns_by_cancellation_moves_the_substitute_to_standby() {
        // A sai por um pedido de R; a raiz nomeia C e D; D pede a retirada de
        // R. A cancela o pedido contra si e volta: A, R e C ficam em funções,
        // D é o quarto, e o pedido que D fez não vale.
        let mut f = family();
        let (carlos, d) = (FamilyKey::generate(), FamilyKey::generate());
        let against_a = f
            .list
            .sign(&f.rui, request_against(f.ana.public()), 3)
            .unwrap()
            .id();
        f.list
            .sign(
                &f.root,
                Action::Appoint {
                    admin: carlos.public(),
                    name: "C".into(),
                    device: None,
                },
                4,
            )
            .unwrap();
        f.list
            .sign(
                &f.root,
                Action::Appoint {
                    admin: d.public(),
                    name: "D".into(),
                    device: None,
                },
                5,
            )
            .unwrap();
        let from_d = f
            .list
            .sign(&d, request_against(f.rui.public()), 6)
            .unwrap()
            .id();
        let matured: Matured = [against_a, from_d].into();
        let with_outsider = admins(&f.list, &matured);
        assert!(!with_outsider.contains(&f.ana.public()));
        f.list.sign(&f.ana, Action::CancelRemoval { request: against_a }, 7).unwrap();
        let after = admins(&f.list, &matured);
        assert_eq!(after.len(), 3);
        for who in [f.ana.public(), f.rui.public(), carlos.public()] {
            assert!(after.contains(&who));
        }
    }

    #[test]
    fn an_empty_keep_does_not_undo_a_revocation() {
        let mut f = family();
        f.list.sign(&f.ana, enroll(7), 3).unwrap();
        f.list.sign(&f.ana, revoke(7), 4).unwrap();
        // R inscreve-o de novo (pela biblioteca) e pede a retirada de A sem nada a manter.
        f.list.sign(&f.rui, enroll(7), 5).unwrap();
        let request = f
            .list
            .sign(
                &f.rui,
                Action::RequestRemoval {
                    admin: f.ana.public(),
                    name: "A".into(),
                    keep: vec![],
                },
                6,
            )
            .unwrap()
            .id();
        let has_matured: Matured = [request].into();
        assert_eq!(admins(&f.list, &has_matured), [f.rui.public()]);
        assert_eq!(f.list.membership(&[7; 32], &has_matured), Membership::Revoked);
        // O mesmo com a raiz.
        f.list
            .sign(
                &f.root,
                Action::Remove {
                    admin: f.ana.public(),
                    name: "A".into(),
                    keep: vec![],
                },
                7,
            )
            .unwrap();
        assert_eq!(f.list.membership(&[7; 32], &NOTHING), Membership::Revoked);
        // Uma inscrição de A sem `mantem` deixa de contar; a revogação, não.
        let mut t = f.list.export();
        t.entries.push(hand_made_entry(&f.ana, f.root.public(), 2, enroll(8)));
        assert_eq!(List::import(t, Rigor::All).unwrap().membership(&[8; 32], &NOTHING), Membership::Outsider);
    }

    /// Uma assinatura que só a verificação branda aceita: a chave do autor é o
    /// ponto neutro (ordem baixa), e com R neutro e s = 0 «confere» com
    /// qualquer mensagem. Mesmo que a raiz a tenha nomeado por engano, os atos
    /// dela não podem valer.
    #[test]
    fn only_strict_verification_counts() {
        let f = family();
        let mut neutral = [0u8; 32];
        neutral[0] = 1;
        let mut l = f.list.clone();
        l.sign(
            &f.root,
            Action::Appoint {
                admin: neutral,
                name: "neutro".into(),
                device: None,
            },
            1,
        )
        .unwrap();
        let body = serde_json::to_string(&Body {
            family: f.root.public(),
            order: 9,
            when: 0,
            action: enroll(1),
        })
        .unwrap();
        let mut signature = [0u8; 64];
        signature[0] = 1;
        let mut t = l.export();
        t.entries.push(Entry { body, author: neutral, signature });
        assert!(List::import(t.clone(), Rigor::All).is_err());
        assert_eq!(List::import(t, Rigor::WhatCounts).unwrap().membership(&[1; 32], &NOTHING), Membership::Outsider);
    }

    fn matured(ids: &[EntryId]) -> Matured {
        ids.iter().copied().collect()
    }

    fn admins(l: &List, c: &Matured) -> Vec<Key> {
        l.admins(c).into_keys().collect()
    }

    #[test]
    fn the_root_removes_at_once_and_what_they_sign_after_does_not_count() {
        let f = family();
        let mut l = f.list.clone();
        l.sign(&f.rui, enroll(1), 1).unwrap();
        let keep = l.entries_of(&f.rui.public());
        l.sign(
            &f.root,
            Action::Remove {
                admin: f.rui.public(),
                name: "R".into(),
                keep,
            },
            2,
        )
        .unwrap();
        assert_eq!(admins(&l, &NOTHING), [f.ana.public()]);
        // O que ele inscreveu antes fica; o que inscrever depois, mesmo com
        // ordem antiga, entra na lista mas não conta.
        let mut t = l.export();
        t.entries.push(hand_made_entry(&f.rui, f.root.public(), 1, enroll(2)));
        let l = List::import(t, Rigor::All).unwrap();
        assert!(matches!(l.membership(&[1; 32], &NOTHING), Membership::Member { .. }));
        assert_eq!(l.membership(&[2; 32], &NOTHING), Membership::Outsider);
        // Uma revogação dele conta contra o que já existia na retirada, mesmo
        // assinada depois: a ordem é de quem assina e não separa o antes do
        // depois. Desfazer uma revogação deixava entrar um aparelho roubado
        // (decidido a 2026-12-03).
        let mut t = l.export();
        t.entries
            .push(hand_made_entry(&f.rui, f.root.public(), 1, revoke(1)));
        assert_eq!(
            List::import(t, Rigor::All)
                .unwrap()
                .membership(&[1; 32], &NOTHING),
            Membership::Revoked
        );
        // Também um aparelho inscrito depois da retirada: é o preço da D3
        // (uma chave retirada e roubada revoga a mais, nunca a menos).
        let mut after = l.clone();
        after.sign(&f.ana, enroll(3), 4).unwrap();
        let mut t = after.export();
        t.entries
            .push(hand_made_entry(&f.rui, f.root.public(), 9, revoke(3)));
        assert_eq!(
            List::import(t, Rigor::All)
                .unwrap()
                .membership(&[3; 32], &NOTHING),
            Membership::Revoked
        );
        // A mesma chave não volta.
        let mut round = l.clone();
        round
            .sign(
                &f.root,
                Action::Appoint {
                    admin: f.rui.public(),
                    name: "R".into(),
                    device: None,
                },
                3,
            )
            .unwrap();
        assert_eq!(admins(&round, &NOTHING), [f.ana.public()]);
        assert!(
            l.why_not(
                &f.root.public(),
                &Action::Appoint {
                    admin: f.rui.public(),
                    name: "R".into(),
                    device: None
                },
                &NOTHING
            )
            .is_some()
        );
    }

    #[test]
    fn the_request_only_counts_when_matured_and_the_targets_cancel_always_counts() {
        let f = family();
        let mut l = f.list.clone();
        let request = l
            .sign(
                &f.ana,
                Action::RequestRemoval {
                    admin: f.rui.public(),
                    name: "R".into(),
                    keep: vec![],
                },
                1,
            )
            .unwrap()
            .id();
        let done = matured(&[request]);
        // Antes de cumprido, o visado continua; depois, sai.
        assert_eq!(admins(&l, &NOTHING).len(), 2);
        assert_eq!(admins(&l, &done), [f.ana.public()]);
        // O que ele inscreveu depois do pedido não conta quando sai.
        l.sign(&f.rui, enroll(5), 2).unwrap();
        assert!(matches!(l.membership(&[5; 32], &NOTHING), Membership::Member { .. }));
        assert_eq!(l.membership(&[5; 32], &done), Membership::Outsider);
        // Um terceiro não cancela; o visado cancela, mesmo depois de cumprido, e
        // volta com os atos dele.
        let mut other = l.clone();
        let carlos = FamilyKey::generate();
        other
            .sign(
                &f.root,
                Action::Appoint {
                    admin: carlos.public(),
                    name: "C".into(),
                    device: None,
                },
                3,
            )
            .unwrap();
        other
            .sign(&carlos, Action::CancelRemoval { request }, 4)
            .unwrap();
        assert!(!admins(&other, &done).contains(&f.rui.public()));
        l.sign(&f.rui, Action::CancelRemoval { request }, 5).unwrap();
        assert_eq!(admins(&l, &done).len(), 2);
        assert!(matches!(l.membership(&[5; 32], &done), Membership::Member { .. }));
        assert!(l.requests()[0].cancelled);
    }

    #[test]
    fn the_last_admin_never_leaves() {
        let f = family();
        let mut l = f.list.clone();
        // Dois pedidos cruzados, os dois cumpridos: o segundo salta-se.
        let a = l
            .sign(
                &f.ana,
                Action::RequestRemoval {
                    admin: f.rui.public(),
                    name: "R".into(),
                    keep: vec![],
                },
                1,
            )
            .unwrap()
            .id();
        let b = l
            .sign(
                &f.rui,
                Action::RequestRemoval {
                    admin: f.ana.public(),
                    name: "A".into(),
                    keep: vec![],
                },
                1,
            )
            .unwrap()
            .id();
        assert_eq!(admins(&l, &matured(&[a, b])).len(), 1);
        assert_eq!(admins(&l, &matured(&[b])), [f.rui.public()]);
        // Nem a raiz retira o último (por um ato feito à mão; assinar recusa-o).
        let only_ana = matured(&[a]);
        let remove_ana = Action::Remove {
            admin: f.ana.public(),
            name: "A".into(),
            keep: vec![],
        };
        assert!(
            l.why_not(&f.root.public(), &remove_ana, &only_ana)
                .is_some()
        );
        let mut t = l.export();
        t.entries.push(hand_made_entry(&f.root, f.root.public(), 99, remove_ana));
        let l = List::import(t, Rigor::All).unwrap();
        assert_eq!(admins(&l, &only_ana), [f.ana.public()]);
    }

    #[test]
    fn at_most_three_and_signing_rejects_what_would_do_nothing() {
        let f = family();
        let mut l = f.list.clone();
        let carlos = FamilyKey::generate();
        l.sign(
            &f.root,
            Action::Appoint {
                admin: carlos.public(),
                name: "C".into(),
                device: None,
            },
            1,
        )
        .unwrap();
        let fourth = FamilyKey::generate();
        let appoint_fourth = Action::Appoint {
            admin: fourth.public(),
            name: "Q".into(),
            device: None,
        };
        assert!(
            l.why_not(&f.root.public(), &appoint_fourth, &NOTHING)
                .is_some()
        );
        // Forçado por um ato feito à mão, o quarto não administra.
        let mut t = l.export();
        t.entries.push(hand_made_entry(&f.root, f.root.public(), 50, appoint_fourth));
        t.entries.push(hand_made_entry(&fourth, f.root.public(), 51, enroll(4)));
        let l = List::import(t, Rigor::All).unwrap();
        assert_eq!(admins(&l, &NOTHING).len(), MAX_ADMINS);
        assert_eq!(l.membership(&[4; 32], &NOTHING), Membership::Outsider);

        let ana = f.ana.public();
        let ask = |k: Key| Action::RequestRemoval {
            admin: k,
            name: "x".into(),
            keep: vec![],
        };
        assert!(
            l.why_not(&ana, &ask(fourth.public()), &NOTHING)
                .is_some(),
            "quem não administra"
        );
        assert!(
            l.why_not(&fourth.public(), &enroll(9), &NOTHING)
                .is_some(),
            "autor sem funções"
        );
        assert!(
            l.why_not(&f.root.public(), &enroll(9), &NOTHING)
                .is_some(),
            "a raiz não inscreve"
        );
        assert!(
            l.why_not(&ana, &Action::CancelRemoval { request: [7; 32] }, &NOTHING)
                .is_some()
        );
        assert!(
            l.why_not(&ana, &ask(carlos.public()), &NOTHING)
                .is_none()
        );
        let mut l = l;
        let request = l.sign(&f.ana, ask(carlos.public()), 60).unwrap().id();
        assert!(l.why_not(&ana, &ask(carlos.public()), &NOTHING).is_some(), "pedido repetido");
        assert!(l.why_not(&ana, &Action::CancelRemoval { request }, &NOTHING).is_some(), "só o visado");
        assert!(l.why_not(&carlos.public(), &Action::CancelRemoval { request }, &NOTHING).is_none());

        // Validade: fora das opções, ou a que já está.
        assert!(l.why_not(&ana, &Action::Validity { days: Some(7) }, &NOTHING).is_some());
        assert!(l.why_not(&ana, &Action::Validity { days: Some(DEFAULT_VALIDITY) }, &NOTHING).is_some());
        assert!(l.why_not(&ana, &Action::Validity { days: None }, &NOTHING).is_none());
        // Um revogado não se revoga nem se inscreve outra vez.
        l.sign(&f.ana, enroll(5), 61).unwrap();
        let revoke = Action::Revoke { fingerprint: [5; 32], name: "x".into() };
        assert!(l.why_not(&ana, &revoke, &NOTHING).is_none());
        l.sign(&f.ana, revoke.clone(), 62).unwrap();
        assert!(l.why_not(&ana, &revoke, &NOTHING).is_some(), "revogar duas vezes");
        assert!(l.why_not(&ana, &enroll(5), &NOTHING).is_some(), "inscrever um revogado");
    }

    #[test]
    fn new_actions_merge_in_both_orders_and_travel() {
        let f = family();
        let (mut a, mut b) = (f.list.clone(), f.list.clone());
        a.sign(&f.ana, enroll(1), 1).unwrap();
        let keep = a.entries_of(&f.rui.public());
        b.sign(
            &f.ana,
            Action::RequestRemoval {
                admin: f.rui.public(),
                name: "R".into(),
                keep,
            },
            1,
        )
        .unwrap();
        let (mut ab, mut ba) = (a.clone(), b.clone());
        ab.merge(&b).unwrap();
        ba.merge(&a).unwrap();
        assert_eq!(ab, ba);
        let json = serde_json::to_string(&ab.export()).unwrap();
        assert_eq!(List::import(serde_json::from_str(&json).unwrap(), Rigor::All).unwrap(), ab);
    }

    #[test]
    fn a_repeated_entry_does_not_count_as_discarded() {
        let f = family();
        let mut t = f.list.export();
        t.entries.push(t.entries[0].clone());
        assert_eq!(List::import_counting(t.clone(), Rigor::WhatCounts).unwrap().1, 0);
        t.entries[1].signature[0] ^= 1;
        assert_eq!(List::import_counting(t, Rigor::WhatCounts).unwrap().1, 1);
    }

    #[test]
    fn travels_in_json_and_returns_identical() {
        let f = family();
        let mut l = f.list.clone();
        l.sign(&f.ana, enroll(1), 1).unwrap();
        let json = serde_json::to_string(&l.export()).unwrap();
        let t: Transport = serde_json::from_str(&json).unwrap();
        assert_eq!(List::import(t, Rigor::All).unwrap(), l);
    }

    #[test]
    fn an_action_from_a_newer_version_passes_along_without_changing_anything() {
        let f = family();
        let body = format!(
            r#"{{"familia":"{}","ordem":9,"quando":0,"acao":{{"tipo":"de_amanha","x":1}}}}"#,
            hex::encode(f.root.public())
        );
        let mut message = DOMAIN.to_vec();
        message.extend_from_slice(body.as_bytes());
        let entry = Entry { body, author: f.ana.public(), signature: f.ana.0.sign(&message).to_bytes() };
        let mut t = f.list.export();
        t.entries.push(entry.clone());
        let l = List::import(t, Rigor::All).unwrap();
        assert!(l.export().entries.contains(&entry));
        assert!(l.members(&NOTHING).is_empty());
    }
}
