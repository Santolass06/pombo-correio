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
pub type Chave = [u8; 32];
/// Impressão digital completa de um aparelho ([`crate::identity::PublicIdentity::fingerprint`]).
pub type Impressao = [u8; 32];
/// Identidade de um ato: o BLAKE3 do autor e do corpo.
pub type IdDeAto = [u8; 32];
/// Os pedidos de retirada que este aparelho já viu há tempo suficiente (48 h).
/// Conta-os a `rede`, com o relógio do aparelho; aqui não há relógio.
pub type Cumpridos = BTreeSet<IdDeAto>;
/// Máximo de administradores ao mesmo tempo.
pub const MAXIMO_DE_ADMINISTRADORES: usize = 3;

/// Separação de domínio: uma assinatura de um ato não serve para mais nada.
const DOMINIO: &[u8] = b"pombo-familia-v1\0";

/// Validades que os administradores podem escolher, em dias.
pub const VALIDADES: [u32; 3] = [30, 90, 365];
/// A validade quando nenhum administrador escolheu.
pub const VALIDADE_POR_OMISSAO: u32 = 90;
/// Maior nome num ato, em caracteres. Os atos novos assinam-se com o nome
/// cortado; ao ler, um nome maior corta-se para mostrar e o ato vale na mesma.
/// O nome nunca decide quem pode o quê: se decidisse, um aparelho de rótulo
/// longo não se conseguia revogar. O tamanho da lista limita-o quem a guarda.
pub const MAIOR_NOME: usize = 120;

fn cortar(nome: &mut String) {
    if let Some((fim, _)) = nome.char_indices().nth(MAIOR_NOME) {
        nome.truncate(fim);
    }
}

impl Acao {
    fn cortar_nome(&mut self) {
        match self {
            Acao::Nomear { nome, .. }
            | Acao::Inscrever { nome, .. }
            | Acao::Revogar { nome, .. }
            | Acao::Retirar { nome, .. }
            | Acao::PedirRetirada { nome, .. } => cortar(nome),
            Acao::Validade { .. } | Acao::CancelarRetirada { .. } | Acao::Presenca | Acao::Desconhecida => {}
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
        let texto = String::deserialize(d)?;
        hex::decode(&texto)
            .map_err(D::Error::custom)?
            .try_into()
            .map_err(|_| D::Error::custom("tamanho errado"))
    }
}

/// Como `hexa`, para um campo opcional (ausente nos atos de antes).
mod hexa_opcional {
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
pub struct ChaveDeFamilia(SigningKey);

/// Só mostra a chave pública: a secreta nunca vai parar a um registo.
impl std::fmt::Debug for ChaveDeFamilia {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ChaveDeFamilia({})", hex::encode(self.publica()))
    }
}

impl ChaveDeFamilia {
    pub fn gerar() -> Self {
        Self(SigningKey::generate(&mut rand::rng()))
    }

    pub fn de_bytes(bytes: [u8; 32]) -> Self {
        Self(SigningKey::from_bytes(&bytes))
    }

    /// O segredo, para guardar. Trata-o como tal.
    pub fn bytes(&self) -> [u8; 32] {
        self.0.to_bytes()
    }

    pub fn publica(&self) -> Chave {
        self.0.verifying_key().to_bytes()
    }

    /// Assina uma mensagem que não é um ato (por exemplo, um convite). Quem
    /// chama põe-lhe um domínio próprio, para não servir de ato.
    pub fn assinar_mensagem(&self, mensagem: &[u8]) -> [u8; 64] {
        self.0.sign(mensagem).to_bytes()
    }
}

/// Se `chave` assinou `mensagem` (verificação estrita, como nos atos).
pub fn confere_mensagem(chave: &Chave, mensagem: &[u8], assinatura: &[u8; 64]) -> bool {
    VerifyingKey::from_bytes(chave).is_ok_and(|k| {
        k.verify_strict(mensagem, &Signature::from_bytes(assinatura))
            .is_ok()
    })
}

/// O que um ato faz.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "tipo", rename_all = "snake_case")]
pub enum Acao {
    /// A raiz nomeia um administrador. `aparelho`: a impressão do aparelho
    /// que guarda a chave (os atos de antes não a têm): revogá-lo tira à
    /// chave o poder de renovar a lista, e o painel avisa que falta retirá-la.
    Nomear {
        #[serde(with = "hexa")]
        admin: Chave,
        nome: String,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            with = "hexa_opcional"
        )]
        aparelho: Option<Impressao>,
    },
    /// Um administrador inscreve um aparelho.
    Inscrever {
        #[serde(with = "hexa")]
        impressao: Impressao,
        nome: String,
    },
    /// Um administrador revoga um aparelho. Para sempre.
    Revogar {
        #[serde(with = "hexa")]
        impressao: Impressao,
        nome: String,
    },
    /// Um administrador escolhe a validade: um dos [`VALIDADES`] ou, com
    /// `None`, nunca expira.
    Validade { dias: Option<u32> },
    /// A raiz retira um administrador: na hora e para sempre. Dos atos dele só
    /// continuam a contar os de `mantem`; as revogações contam todas (D3).
    Retirar {
        #[serde(with = "hexa")]
        admin: Chave,
        nome: String,
        #[serde(with = "hexas")]
        mantem: Vec<IdDeAto>,
    },
    /// Um administrador pede a retirada de outro: vale quando o aparelho o viu
    /// há 48 h e ninguém o cancelou. `mantem` como em `Retirar`.
    PedirRetirada {
        #[serde(with = "hexa")]
        admin: Chave,
        nome: String,
        #[serde(with = "hexas")]
        mantem: Vec<IdDeAto>,
    },
    /// O visado (ou a raiz) anula um pedido de retirada, em qualquer altura.
    CancelarRetirada {
        #[serde(with = "hexa")]
        pedido: IdDeAto,
    },
    /// Um administrador diz que está cá. Não muda nada no estado; serve para
    /// a validade recomeçar nos aparelhos a que chegue (ver
    /// [`Lista::renova`]). Os aparelhos de administração assinam um por semana.
    Presenca,
    /// Uma ação de uma versão mais nova. Guarda-se e passa adiante, mas não
    /// muda nada aqui.
    #[serde(other)]
    Desconhecida,
}

#[derive(Serialize, Deserialize)]
struct Corpo {
    #[serde(with = "hexa")]
    familia: Chave,
    ordem: u64,
    quando: u64,
    acao: Acao,
}

/// Um ato tal como viaja e se guarda.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ato {
    /// O JSON do corpo; a assinatura cobre estes bytes.
    pub corpo: String,
    #[serde(with = "hexa")]
    pub autor: Chave,
    #[serde(with = "hexa")]
    pub assinatura: [u8; 64],
}

impl Ato {
    pub fn id(&self) -> IdDeAto {
        let mut h = blake3::Hasher::new();
        h.update(b"pombo-ato-v1");
        h.update(&self.autor);
        h.update(self.corpo.as_bytes());
        *h.finalize().as_bytes()
    }
}

/// Um ato já verificado, para ler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entrada {
    /// Relógio de Lamport: 1 + a maior ordem que o autor tinha visto.
    pub ordem: u64,
    /// Segundos desde 1970 no relógio de quem assinou. Só para mostrar.
    pub quando: u64,
    pub autor: Chave,
    pub acao: Acao,
}

/// A lista como viaja e se guarda: a raiz e os atos.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transporte {
    #[serde(with = "hexa")]
    pub raiz: Chave,
    pub atos: Vec<Ato>,
}

/// O que fazer a atos que não valem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rigor {
    /// Um só inválido recusa tudo: para listas que chegam de fora.
    Tudo,
    /// Fica o que valer: para ler do disco, onde um ficheiro tocado não deve
    /// levar consigo as revogações todas.
    OQueValer,
}

/// O que a lista diz de um aparelho. Sem validade: essa conta-se no aparelho.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pertenca {
    Membro { nome: String },
    Revogado,
    Fora,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lista {
    raiz: Chave,
    /// Pela identidade do ato.
    atos: BTreeMap<[u8; 32], (Ato, Entrada)>,
}

/// Se o autor de `e` pode assinar aquela ação, nesta família com estes
/// nomeados. Não olha a retiradas: essas mudam o estado, não a validade do
/// ato, para a lista se juntar sem depender do relógio de ninguém.
fn pode(raiz: &Chave, nomeados: &BTreeSet<Chave>, e: &Entrada) -> bool {
    match &e.acao {
        Acao::Nomear { .. } | Acao::Retirar { .. } => e.autor == *raiz,
        Acao::Inscrever { .. } | Acao::Revogar { .. } | Acao::PedirRetirada { .. } | Acao::Presenca => {
            nomeados.contains(&e.autor)
        }
        Acao::Validade { dias } => nomeados.contains(&e.autor) && dias.is_none_or(|d| VALIDADES.contains(&d)),
        Acao::CancelarRetirada { .. } | Acao::Desconhecida => e.autor == *raiz || nomeados.contains(&e.autor),
    }
}

/// Um pedido de retirada, para mostrar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pedido {
    pub id: IdDeAto,
    /// Quem pediu.
    pub autor: Chave,
    /// Quem sai, e o nome com que foi pedido.
    pub admin: Chave,
    pub nome: String,
    pub cancelado: bool,
}

/// Quem administra agora, e o que ficou dos retirados.
struct Vista {
    /// Os administradores em funções, por ordem de nomeação (no máximo três).
    administradores: Vec<(Chave, String)>,
    /// Os retirados, com os atos deles que continuam a contar.
    retirados: BTreeMap<Chave, BTreeSet<IdDeAto>>,
    /// Nomeados para lá dos três: esperam, sem agir, que um dos três saia.
    reserva: Vec<(Chave, String)>,
    /// Quem esteve em funções em algum momento: as revogações destes contam
    /// sempre, saiam como saírem (revogar é para sempre, e um `mantem` vazio
    /// não a desfaz).
    revogam: BTreeSet<Chave>,
}

fn erro(motivo: impl Into<String>) -> Error {
    Error::Familia(motivo.into())
}

/// Confere a assinatura e lê o corpo, sem olhar a quem o autor pode assinar.
fn abrir(raiz: &Chave, ato: &Ato) -> Result<Entrada> {
    let chave = VerifyingKey::from_bytes(&ato.autor).map_err(|_| erro("autor não é uma chave"))?;
    let mut mensagem = DOMINIO.to_vec();
    mensagem.extend_from_slice(ato.corpo.as_bytes());
    chave
        .verify_strict(&mensagem, &Signature::from_bytes(&ato.assinatura))
        .map_err(|_| Error::BadSignature)?;
    let corpo: Corpo = serde_json::from_str(&ato.corpo).map_err(|e| erro(format!("corpo ilegível: {e}")))?;
    if corpo.familia != *raiz {
        return Err(erro("ato de outra família"));
    }
    let mut acao = corpo.acao;
    acao.cortar_nome();
    Ok(Entrada { ordem: corpo.ordem, quando: corpo.quando, autor: ato.autor, acao })
}

impl Lista {
    /// Uma lista vazia da família desta raiz.
    pub fn nova(raiz: Chave) -> Self {
        Self { raiz, atos: BTreeMap::new() }
    }

    /// A chave da raiz, que identifica a família.
    pub fn raiz(&self) -> Chave {
        self.raiz
    }

    /// Constrói a lista a partir dos atos, conferindo cada um.
    pub fn importar(t: Transporte, rigor: Rigor) -> Result<Self> {
        Ok(Self::importar_contando(t, rigor)?.0)
    }

    /// Como [`Lista::importar`], e diz quantos atos não valeram (assinatura,
    /// família ou autor). Um ato repetido não conta: é o mesmo ato.
    pub fn importar_contando(t: Transporte, rigor: Rigor) -> Result<(Self, usize)> {
        let mut abertos = BTreeMap::new();
        let mut descartados = 0;
        for ato in t.atos {
            match abrir(&t.raiz, &ato) {
                Ok(entrada) => {
                    abertos.insert(ato.id(), (ato, entrada));
                }
                Err(e) if rigor == Rigor::Tudo => return Err(e),
                Err(_) => descartados += 1,
            }
        }
        // Quem pode o quê depende dos atos todos (a nomeação pode vir depois
        // dos atos do nomeado), por isso confere-se só no fim.
        let admins: BTreeSet<Chave> = abertos
            .values()
            .filter_map(|(_, e)| match e.acao {
                Acao::Nomear { admin, .. } if e.autor == t.raiz => Some(admin),
                _ => None,
            })
            .collect();
        let antes = abertos.len();
        abertos.retain(|_, (_, e)| pode(&t.raiz, &admins, e));
        if rigor == Rigor::Tudo && abertos.len() != antes {
            return Err(erro("ato de quem não o podia fazer"));
        }
        descartados += antes - abertos.len();
        Ok((Self { raiz: t.raiz, atos: abertos }, descartados))
    }

    pub fn exportar(&self) -> Transporte {
        Transporte { raiz: self.raiz, atos: self.atos.values().map(|(a, _)| a.clone()).collect() }
    }

    /// Junta `outra` a esta lista, de uma vez: ou entra tudo, ou nada muda.
    /// Devolve quantos atos eram novos.
    pub fn juntar(&mut self, outra: &Lista) -> Result<usize> {
        if outra.raiz != self.raiz {
            return Err(erro("lista de outra família"));
        }
        // Nada de novo (quase todas as trocas): nada a verificar.
        if outra.atos.keys().all(|id| self.atos.contains_key(id)) {
            return Ok(0);
        }
        let mut uniao = self.exportar();
        uniao.atos.extend(outra.atos.values().map(|(a, _)| a.clone()));
        let junta = Self::importar(uniao, Rigor::Tudo)?;
        let novos = junta.atos.len() - self.atos.len();
        *self = junta;
        Ok(novos)
    }

    /// Assina e acrescenta um ato. `quando`: segundos desde 1970, só para
    /// mostrar. Recusa se `chave` não puder fazer esta ação.
    pub fn assinar(&mut self, chave: &ChaveDeFamilia, mut acao: Acao, quando: u64) -> Result<Ato> {
        acao.cortar_nome();
        let ordem = self
            .atos
            .values()
            .map(|(_, e)| e.ordem)
            .max()
            .unwrap_or(0)
            // Um ato com a ordem no fim (que um administrador pode assinar à
            // mão) não congela a lista: os seguintes ficam também no fim, e o
            // desempate é pela identidade do ato, como entre quaisquer iguais.
            .saturating_add(1);
        let corpo = serde_json::to_string(&Corpo { familia: self.raiz, ordem, quando, acao })
            .map_err(|e| erro(e.to_string()))?;
        let mut mensagem = DOMINIO.to_vec();
        mensagem.extend_from_slice(corpo.as_bytes());
        let ato = Ato { corpo, autor: chave.publica(), assinatura: chave.0.sign(&mensagem).to_bytes() };
        // Só o ato novo se confere: os outros já foram conferidos ao entrar, e
        // voltar a verificá-los todos a cada assinatura crescia com o quadrado.
        let entrada = abrir(&self.raiz, &ato)?;
        if !pode(&self.raiz, &self.nomeados(), &entrada) {
            return Err(erro("ato de quem não o podia fazer"));
        }
        self.atos.insert(ato.id(), (ato.clone(), entrada));
        Ok(ato)
    }

    /// Os atos por ordem, com a identidade.
    fn por_ordem(&self) -> Vec<(&IdDeAto, &Entrada)> {
        let mut todos: Vec<(&IdDeAto, &Entrada)> = self.atos.iter().map(|(id, (_, e))| (id, e)).collect();
        todos.sort_by_key(|(id, e)| (e.ordem, **id));
        todos
    }

    /// Os atos por ordem: o registo de ações.
    pub fn registo(&self) -> Vec<&Entrada> {
        self.por_ordem().into_iter().map(|(_, e)| e).collect()
    }

    /// Todos os que a raiz alguma vez nomeou: quem pode assinar atos.
    fn nomeados(&self) -> BTreeSet<Chave> {
        self.atos
            .values()
            .filter_map(|(_, e)| match e.acao {
                Acao::Nomear { admin, .. } if e.autor == self.raiz => Some(admin),
                _ => None,
            })
            .collect()
    }

    /// Os pedidos cancelados: pelo visado ou pela raiz.
    fn cancelados(&self) -> BTreeSet<IdDeAto> {
        self.atos
            .values()
            .filter_map(|(_, e)| match e.acao {
                Acao::CancelarRetirada { pedido } => {
                    let visado = match self.atos.get(&pedido) {
                        Some((_, Entrada { acao: Acao::PedirRetirada { admin, .. }, .. })) => *admin,
                        _ => return None,
                    };
                    (e.autor == self.raiz || e.autor == visado).then_some(pedido)
                }
                _ => None,
            })
            .collect()
    }

    /// Quem administra, com estes pedidos cumpridos. Uma passagem pelos atos
    /// por ordem: a raiz nomeia e retira (para sempre); um pedido cumprido e
    /// não cancelado retira, se quem o fez ainda administrar. Nunca se fica sem
    /// administradores: o que deixasse a lista vazia salta-se.
    fn vista(&self, cumpridos: &Cumpridos) -> Vista {
        let cancelados = self.cancelados();
        let mut ativos: Vec<(Chave, String)> = Vec::new();
        let mut retirados: BTreeMap<Chave, BTreeSet<IdDeAto>> = BTreeMap::new();
        let mut para_sempre: BTreeSet<Chave> = BTreeSet::new();
        let mut revogam: BTreeSet<Chave> = BTreeSet::new();
        // Em funções são os três primeiros **naquele instante**: um quarto
        // nomeado espera na reserva e não pede nem sofre retiradas.
        let em_funcoes =
            |ativos: &[(Chave, String)], k: &Chave| ativos.iter().take(MAXIMO_DE_ADMINISTRADORES).any(|(a, _)| a == k);
        for (id, e) in self.por_ordem() {
            let ativo = |ativos: &[(Chave, String)], k: &Chave| ativos.iter().any(|(a, _)| a == k);
            match &e.acao {
                Acao::Nomear { admin, nome, .. } if e.autor == self.raiz => {
                    if !para_sempre.contains(admin) && !ativo(&ativos, admin) {
                        ativos.push((*admin, nome.clone()));
                    }
                }
                Acao::Retirar { admin, mantem, .. } if e.autor == self.raiz => {
                    if ativo(&ativos, admin) && ativos.len() == 1 {
                        continue;
                    }
                    ativos.retain(|(a, _)| a != admin);
                    para_sempre.insert(*admin);
                    retirados
                        .entry(*admin)
                        .or_default()
                        .extend(mantem.iter().copied());
                }
                Acao::PedirRetirada { admin, mantem, .. }
                    if cumpridos.contains(id)
                        && !cancelados.contains(id)
                        && em_funcoes(&ativos, &e.autor)
                        && em_funcoes(&ativos, admin)
                        && ativos.len() > 1 =>
                {
                    ativos.retain(|(a, _)| a != admin);
                    retirados
                        .entry(*admin)
                        .or_default()
                        .extend(mantem.iter().copied());
                }
                _ => {}
            }
            revogam.extend(ativos.iter().take(MAXIMO_DE_ADMINISTRADORES).map(|(a, _)| *a));
        }
        let reserva = ativos.split_off(ativos.len().min(MAXIMO_DE_ADMINISTRADORES));
        // Um retirado que voltou (pedido cancelado depois) volta a contar todo.
        retirados.retain(|k, _| !ativos.iter().any(|(a, _)| a == k));
        Vista {
            administradores: ativos,
            reserva,
            retirados,
            revogam,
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
    fn contam<'a>(
        &'a self,
        vista: &'a Vista,
    ) -> impl Iterator<Item = (&'a IdDeAto, &'a Entrada)> + 'a {
        self.por_ordem().into_iter().filter(move |(id, e)| {
            e.autor == self.raiz
                || vista.administradores.iter().any(|(a, _)| *a == e.autor)
                || (matches!(e.acao, Acao::Revogar { .. }) && vista.revogam.contains(&e.autor))
                || vista
                    .retirados
                    .get(&e.autor)
                    .is_some_and(|m| m.contains(*id))
        })
    }

    /// Os nomeados na reserva (raro: nomeações da raiz que se cruzaram), por
    /// ordem. Entram quando um dos três sai; a raiz pode retirá-los antes.
    pub fn reserva(&self, cumpridos: &Cumpridos) -> Vec<(Chave, String)> {
        self.vista(cumpridos).reserva
    }

    /// Os administradores em funções, com o nome com que foram nomeados.
    pub fn administradores(&self, cumpridos: &Cumpridos) -> BTreeMap<Chave, String> {
        self.vista(cumpridos).administradores.into_iter().collect()
    }

    pub fn revogados(&self, cumpridos: &Cumpridos) -> BTreeSet<Impressao> {
        let vista = self.vista(cumpridos);
        self.contam(&vista)
            .filter_map(|(_, e)| match e.acao {
                Acao::Revogar { impressao, .. } => Some(impressao),
                _ => None,
            })
            .collect()
    }

    /// Inscritos e não revogados: a revogação ganha à inscrição do mesmo
    /// aparelho, venha antes ou depois.
    pub fn membros(&self, cumpridos: &Cumpridos) -> BTreeMap<Impressao, String> {
        let revogados = self.revogados(cumpridos);
        let vista = self.vista(cumpridos);
        self.contam(&vista)
            .filter_map(|(_, e)| match &e.acao {
                Acao::Inscrever { impressao, nome } if !revogados.contains(impressao) => {
                    Some((*impressao, nome.clone()))
                }
                _ => None,
            })
            .collect()
    }

    pub fn pertenca(&self, impressao: &Impressao, cumpridos: &Cumpridos) -> Pertenca {
        if self.revogados(cumpridos).contains(impressao) {
            return Pertenca::Revogado;
        }
        match self.membros(cumpridos).remove(impressao) {
            Some(nome) => Pertenca::Membro { nome },
            None => Pertenca::Fora,
        }
    }

    /// A validade escolhida, em dias; `None` é nunca. Vale o ato de validade
    /// mais recente pela ordem — os dois lados de uma junção escolhem o mesmo.
    pub fn dias_de_validade(&self, cumpridos: &Cumpridos) -> Option<u32> {
        let vista = self.vista(cumpridos);
        let validades: Vec<Option<u32>> = self
            .contam(&vista)
            .filter_map(|(_, e)| match e.acao {
                Acao::Validade { dias } => Some(dias),
                _ => None,
            })
            .collect();
        validades.last().copied().unwrap_or(Some(VALIDADE_POR_OMISSAO))
    }

    /// Os pedidos de retirada, por ordem.
    pub fn pedidos(&self) -> Vec<Pedido> {
        let cancelados = self.cancelados();
        self.por_ordem()
            .into_iter()
            .filter_map(|(id, e)| match &e.acao {
                Acao::PedirRetirada { admin, nome, .. } => Some(Pedido {
                    id: *id,
                    autor: e.autor,
                    admin: *admin,
                    nome: nome.clone(),
                    cancelado: cancelados.contains(id),
                }),
                _ => None,
            })
            .collect()
    }

    /// As identidades de todos os atos.
    pub fn ids(&self) -> BTreeSet<IdDeAto> {
        self.atos.keys().copied().collect()
    }

    /// Se algum dos atos `novos` renova a validade: conta, e assinou-o a raiz
    /// ou um administrador em funções. Um membro sozinho não renova (um
    /// revogado noutro lado, que ainda o é nesta cópia, não estica nada).
    ///
    /// Uma chave cujo aparelho foi revogado não renova: um aparelho de
    /// administração roubado e revogado não mantém a lista viva (a chave
    /// continua até ser retirada; o painel avisa).
    pub fn renova(&self, novos: &BTreeSet<IdDeAto>, cumpridos: &Cumpridos) -> bool {
        let vista = self.vista(cumpridos);
        let revogados = self.revogados(cumpridos);
        let aparelho_revogado =
            |k: &Chave| self.aparelho_de(k).is_some_and(|i| revogados.contains(&i));
        self.contam(&vista).any(|(id, e)| {
            novos.contains(id)
                && (e.autor == self.raiz
                    || (vista.administradores.iter().any(|(a, _)| *a == e.autor)
                        && !aparelho_revogado(&e.autor)))
        })
    }

    /// O `quando` do ato mais recente (pelo relógio de quem o assinou): uma
    /// lista com uma data velha pode ser uma cópia de antes.
    pub fn mais_recente(&self) -> u64 {
        self.atos.values().map(|(_, e)| e.quando).max().unwrap_or(0)
    }

    /// O aparelho que guarda a chave `admin`, se a nomeação o disse (a mais
    /// recente da raiz que o diga).
    pub fn aparelho_de(&self, admin: &Chave) -> Option<Impressao> {
        self.por_ordem()
            .into_iter()
            .rev()
            .find_map(|(_, e)| match &e.acao {
                Acao::Nomear {
                    admin: a,
                    aparelho: Some(i),
                    ..
                } if a == admin && e.autor == self.raiz => Some(*i),
                _ => None,
            })
    }

    /// O `quando` da última presença assinada por `admin`.
    pub fn ultima_presenca(&self, admin: &Chave) -> Option<u64> {
        self.atos
            .values()
            .filter(|(_, e)| e.autor == *admin && matches!(e.acao, Acao::Presenca))
            .map(|(_, e)| e.quando)
            .max()
    }

    /// Os atos de `autor` que existem agora: o `mantem` de uma retirada.
    pub fn atos_de(&self, autor: &Chave) -> Vec<IdDeAto> {
        self.atos.iter().filter(|(_, (_, e))| e.autor == *autor).map(|(id, _)| *id).collect()
    }

    /// Porque é que `autor` assinar `acao` agora não faria nada, se for o caso.
    /// Quem assina pergunta antes: um ato inútil ficava na lista para sempre.
    pub fn porque_nao(&self, autor: &Chave, acao: &Acao, cumpridos: &Cumpridos) -> Option<&'static str> {
        let vista = self.vista(cumpridos);
        let ativo = |k: &Chave| vista.administradores.iter().any(|(a, _)| a == k);
        let raiz = *autor == self.raiz;
        // O visado cancela mesmo já retirado: é o que o traz de volta.
        if !raiz && !ativo(autor) && !matches!(acao, Acao::CancelarRetirada { .. }) {
            return Some("quem assina não é administrador desta família");
        }
        let ultimo = vista.administradores.len() == 1;
        match acao {
            Acao::Nomear { admin, .. } => {
                if ativo(admin) {
                    Some("já é administrador")
                } else if self.atos.values().any(|(_, e)| e.autor == self.raiz && matches!(&e.acao, Acao::Retirar { admin: a, .. } if a == admin)) {
                    Some("essa chave foi retirada para sempre; usa outra")
                } else if vista.administradores.len() >= MAXIMO_DE_ADMINISTRADORES {
                    Some("já há três administradores")
                } else {
                    None
                }
            }
            // A raiz também retira quem está na reserva, antes de entrar.
            Acao::Retirar { admin, .. } if raiz && vista.reserva.iter().any(|(a, _)| a == admin) => None,
            Acao::Retirar { admin, .. } | Acao::PedirRetirada { admin, .. } => {
                if !ativo(admin) {
                    Some("não é administrador")
                } else if ultimo {
                    Some("é o último administrador: nomeia outro primeiro")
                } else if matches!(acao, Acao::PedirRetirada { .. })
                    && self.pedidos().iter().any(|p| p.admin == *admin && !p.cancelado && !cumpridos.contains(&p.id))
                {
                    Some("já há um pedido para retirar esse administrador")
                } else {
                    None
                }
            }
            Acao::CancelarRetirada { pedido } => match self.pedidos().into_iter().find(|p| p.id == *pedido) {
                None => Some("não há esse pedido"),
                Some(p) if p.cancelado => Some("esse pedido já foi cancelado"),
                Some(p) if !raiz && p.admin != *autor => Some("só o visado ou a raiz cancelam um pedido"),
                Some(_) => None,
            },
            Acao::Inscrever { .. } | Acao::Revogar { .. } | Acao::Validade { .. } | Acao::Presenca if raiz => {
                Some("a raiz só nomeia e retira administradores")
            }
            Acao::Inscrever { impressao, .. } | Acao::Revogar { impressao, .. }
                if self.revogados(cumpridos).contains(impressao) =>
            {
                Some("esse aparelho foi revogado, e é para sempre")
            }
            Acao::Validade { dias: Some(d) } if !VALIDADES.contains(d) => Some("a validade é 30, 90 ou 365 dias, ou nunca"),
            Acao::Validade { dias } if *dias == self.dias_de_validade(cumpridos) => Some("a validade já é essa"),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sem pedidos de retirada cumpridos.
    static NADA: Cumpridos = BTreeSet::new();

    struct Familia {
        raiz: ChaveDeFamilia,
        ana: ChaveDeFamilia,
        rui: ChaveDeFamilia,
        lista: Lista,
    }

    /// Uma família com dois administradores.
    fn familia() -> Familia {
        let raiz = ChaveDeFamilia::gerar();
        let (ana, rui) = (ChaveDeFamilia::gerar(), ChaveDeFamilia::gerar());
        let mut lista = Lista::nova(raiz.publica());
        lista
            .assinar(
                &raiz,
                Acao::Nomear {
                    admin: ana.publica(),
                    nome: "A".into(),
                    aparelho: None,
                },
                1,
            )
            .unwrap();
        lista
            .assinar(
                &raiz,
                Acao::Nomear {
                    admin: rui.publica(),
                    nome: "R".into(),
                    aparelho: None,
                },
                2,
            )
            .unwrap();
        Familia {
            raiz,
            ana,
            rui,
            lista,
        }
    }

    fn inscrever(i: u8) -> Acao {
        Acao::Inscrever { impressao: [i; 32], nome: format!("aparelho {i}") }
    }

    fn revogar(i: u8) -> Acao {
        Acao::Revogar { impressao: [i; 32], nome: format!("aparelho {i}") }
    }

    fn juntas(a: &Lista, b: &Lista) -> Lista {
        let mut j = a.clone();
        j.juntar(b).unwrap();
        j
    }

    #[test]
    fn juntar_nao_depende_da_ordem_nem_de_repetir() {
        let f = familia();
        // Dois administradores mexem ao mesmo tempo, cada um na sua cópia.
        let (mut a, mut b) = (f.lista.clone(), f.lista.clone());
        a.assinar(&f.ana, inscrever(1), 10).unwrap();
        a.assinar(&f.ana, Acao::Validade { dias: Some(30) }, 11).unwrap();
        b.assinar(&f.rui, inscrever(2), 10).unwrap();
        b.assinar(&f.rui, Acao::Validade { dias: Some(365) }, 12).unwrap();

        let (ab, ba) = (juntas(&a, &b), juntas(&b, &a));
        assert_eq!(ab, ba);
        assert_eq!(juntas(&ab, &ab), ab);
        assert_eq!(juntas(&ab, &a), ab);
        // Nenhuma alteração se perdeu.
        assert_eq!(ab.membros(&NADA).len(), 2);
        // As duas validades têm a mesma ordem: os dois lados escolhem a mesma.
        assert_eq!(ab.dias_de_validade(&NADA), ba.dias_de_validade(&NADA));
        assert!(matches!(ab.dias_de_validade(&NADA), Some(30 | 365)));
    }

    #[test]
    fn a_revogacao_ganha_a_inscricao() {
        let f = familia();
        let (mut a, mut b) = (f.lista.clone(), f.lista.clone());
        a.assinar(&f.ana, revogar(1), 10).unwrap();
        // O outro administrador, sem saber, inscreve-o depois.
        b.assinar(&f.rui, inscrever(1), 20).unwrap();
        b.assinar(&f.rui, inscrever(1), 21).unwrap();
        let j = juntas(&b, &a);
        assert_eq!(j.pertenca(&[1; 32], &NADA), Pertenca::Revogado);
        assert!(j.membros(&NADA).is_empty());
        assert_eq!(j.pertenca(&[9; 32], &NADA), Pertenca::Fora);
    }

    #[test]
    fn so_assina_quem_pode() {
        let f = familia();
        let mut l = f.lista.clone();
        // Quem não foi nomeado não inscreve; a raiz não inscreve; um
        // administrador não nomeia; uma validade fora da lista não vale.
        assert!(l.assinar(&ChaveDeFamilia::gerar(), inscrever(1), 1).is_err());
        assert!(l.assinar(&f.raiz, inscrever(1), 1).is_err());
        assert!(
            l.assinar(
                &f.ana,
                Acao::Nomear {
                    admin: [7; 32],
                    nome: "x".into(),
                    aparelho: None
                },
                1
            )
            .is_err()
        );
        assert!(
            l.assinar(&f.ana, Acao::Validade { dias: Some(1000) }, 1)
                .is_err()
        );
        assert_eq!(l, f.lista, "uma recusa mudou a lista");
        l.assinar(&f.ana, Acao::Validade { dias: None }, 1).unwrap();
        assert_eq!(l.dias_de_validade(&NADA), None);
        assert_eq!(f.lista.dias_de_validade(&NADA), Some(VALIDADE_POR_OMISSAO));
    }

    #[test]
    fn uma_lista_com_um_ato_estragado_recusa_se_inteira() {
        let f = familia();
        let mut boa = f.lista.clone();
        boa.assinar(&f.ana, inscrever(1), 1).unwrap();
        boa.assinar(&f.ana, inscrever(2), 2).unwrap();

        // Alguém troca o aparelho inscrito sem voltar a assinar.
        let mut t = boa.exportar();
        let alvo = t.atos.iter_mut().find(|a| a.corpo.contains(&hex::encode([1u8; 32]))).unwrap();
        alvo.corpo = alvo.corpo.replace(&hex::encode([1u8; 32]), &hex::encode([6u8; 32]));
        assert!(Lista::importar(t.clone(), Rigor::Tudo).is_err());

        // Ao ler do disco fica o que vale: o outro inscrito e os nomeados.
        let lida = Lista::importar(t, Rigor::OQueValer).unwrap();
        assert_eq!(lida.membros(&NADA).keys().collect::<Vec<_>>(), [&[2u8; 32]]);
        assert_eq!(lida.administradores(&NADA).len(), 2);
    }

    #[test]
    fn um_ato_nao_serve_noutra_familia() {
        let f = familia();
        let mut a = f.lista.clone();
        a.assinar(&f.ana, revogar(1), 1).unwrap();
        // A mesma pessoa é administradora de outra família.
        let outra_raiz = ChaveDeFamilia::gerar();
        let mut outra = Lista::nova(outra_raiz.publica());
        outra
            .assinar(
                &outra_raiz,
                Acao::Nomear {
                    admin: f.ana.publica(),
                    nome: "A".into(),
                    aparelho: None,
                },
                1,
            )
            .unwrap();
        let mut t = outra.exportar();
        t.atos.extend(a.exportar().atos);
        assert!(Lista::importar(t, Rigor::Tudo).is_err());
        assert!(outra.clone().juntar(&a).is_err());
    }

    /// Assina um corpo à mão, para fabricar atos que `assinar` não faria.
    fn ato_a_mao(chave: &ChaveDeFamilia, raiz: Chave, ordem: u64, acao: Acao) -> Ato {
        let corpo = serde_json::to_string(&Corpo { familia: raiz, ordem, quando: 0, acao }).unwrap();
        let mut mensagem = DOMINIO.to_vec();
        mensagem.extend_from_slice(corpo.as_bytes());
        Ato { corpo, autor: chave.publica(), assinatura: chave.0.sign(&mensagem).to_bytes() }
    }

    /// Uma retirada assinada no ramo da inscrição levava `alcance` (que saiu,
    /// revisão da inscrição): lê-se na mesma, e as revogações do retirado
    /// contam todas, também contra quem não estava no `alcance` (D3).
    #[test]
    fn uma_retirada_com_o_alcance_antigo_le_se_e_as_revogacoes_contam() {
        let f = familia();
        let mut l = f.lista.clone();
        l.assinar(&f.rui, inscrever(7), 1).unwrap();
        l.assinar(&f.ana, revogar(7), 2).unwrap();
        let acao = Acao::Retirar {
            admin: f.ana.publica(),
            nome: "A".into(),
            mantem: vec![],
        };
        let mut corpo: serde_json::Value = serde_json::to_value(Corpo {
            familia: f.raiz.publica(),
            ordem: 3,
            quando: 0,
            acao,
        })
        .unwrap();
        corpo["acao"]["alcance"] = serde_json::json!([]);
        let corpo = corpo.to_string();
        let mut mensagem = DOMINIO.to_vec();
        mensagem.extend_from_slice(corpo.as_bytes());
        let mut t = l.exportar();
        t.atos.push(Ato {
            corpo,
            autor: f.raiz.publica(),
            assinatura: f.raiz.0.sign(&mensagem).to_bytes(),
        });
        let l = Lista::importar(t, Rigor::Tudo).unwrap();
        assert_eq!(admins(&l, &NADA), [f.rui.publica()], "a retirada valeu");
        assert_eq!(l.pertenca(&[7; 32], &NADA), Pertenca::Revogado);
    }

    /// Uma chave cujo aparelho foi revogado não renova (P14 da inscrição);
    /// sem aparelho na nomeação (um ato de antes), renova como sempre.
    #[test]
    fn a_chave_de_um_aparelho_revogado_nao_renova() {
        let f = familia();
        let mut l = f.lista.clone();
        let carlos = ChaveDeFamilia::gerar();
        l.assinar(
            &f.raiz,
            Acao::Nomear {
                admin: carlos.publica(),
                nome: "C".into(),
                aparelho: Some([9; 32]),
            },
            1,
        )
        .unwrap();
        assert_eq!(l.aparelho_de(&carlos.publica()), Some([9; 32]));
        assert_eq!(l.aparelho_de(&f.ana.publica()), None);
        let presenca =
            |l: &mut Lista, k: &ChaveDeFamilia, o| l.assinar(k, Acao::Presenca, o).unwrap().id();
        let id = presenca(&mut l, &carlos, 2);
        assert!(l.renova(&[id].into(), &NADA));
        l.assinar(&f.ana, inscrever(9), 3).unwrap();
        l.assinar(&f.ana, revogar(9), 4).unwrap();
        let id = presenca(&mut l, &carlos, 5);
        assert!(
            !l.renova(&[id].into(), &NADA),
            "o aparelho dele foi revogado"
        );
        let id = presenca(&mut l, &f.ana, 6);
        assert!(
            l.renova(&[id].into(), &NADA),
            "sem aparelho conhecido, renova"
        );
        // Um ato de antes, sem o campo, lê-se; e o campo não se escreve vazio.
        let antigo = r#"{"tipo":"nomear","admin":"0101010101010101010101010101010101010101010101010101010101010101","nome":"X"}"#;
        assert!(matches!(
            serde_json::from_str::<Acao>(antigo).unwrap(),
            Acao::Nomear { aparelho: None, .. }
        ));
        let sem = Acao::Nomear {
            admin: [1; 32],
            nome: "X".into(),
            aparelho: None,
        };
        assert!(!serde_json::to_string(&sem).unwrap().contains("aparelho"));
    }

    #[test]
    fn o_nome_corta_se_mas_nunca_decide_quem_pode() {
        let f = familia();
        let mut l = f.lista.clone();
        // Ao assinar: o nome entra cortado, e revogar um rótulo longo funciona.
        let longo = "é".repeat(MAIOR_NOME + 30);
        let ato = l.assinar(&f.ana, Acao::Inscrever { impressao: [1; 32], nome: longo.clone() }, 1).unwrap();
        assert_eq!(l.membros(&NADA)[&[1; 32]].chars().count(), MAIOR_NOME);
        // Cortado no que se assina, não só no que se lê.
        let corpo: serde_json::Value = serde_json::from_str(&ato.corpo).unwrap();
        assert_eq!(corpo["acao"]["nome"].as_str().unwrap().chars().count(), MAIOR_NOME);
        l.assinar(&f.ana, Acao::Revogar { impressao: [1; 32], nome: longo.clone() }, 2).unwrap();
        assert_eq!(l.pertenca(&[1; 32], &NADA), Pertenca::Revogado);

        // Ao ler: uma revogação antiga com nome longo continua a revogar.
        let mut t = f.lista.exportar();
        t.atos.push(ato_a_mao(&f.ana, f.raiz.publica(), 5, inscrever(2)));
        t.atos.push(ato_a_mao(&f.ana, f.raiz.publica(), 6, Acao::Revogar { impressao: [2; 32], nome: longo.clone() }));
        assert_eq!(Lista::importar(t, Rigor::Tudo).unwrap().pertenca(&[2; 32], &NADA), Pertenca::Revogado);

        // Um administrador nomeado com nome longo vale, e a lista volta a
        // importar-se inteira: não ficam atos órfãos.
        let beto = ChaveDeFamilia::gerar();
        let mut t = f.lista.exportar();
        t.atos.push(ato_a_mao(
            &f.raiz,
            f.raiz.publica(),
            7,
            Acao::Nomear {
                admin: beto.publica(),
                nome: longo,
                aparelho: None,
            },
        ));
        t.atos
            .push(ato_a_mao(&beto, f.raiz.publica(), 8, inscrever(3)));
        let lida = Lista::importar(t, Rigor::OQueValer).unwrap();
        assert!(matches!(lida.pertenca(&[3; 32], &NADA), Pertenca::Membro { .. }));
        assert_eq!(Lista::importar(lida.exportar(), Rigor::Tudo).unwrap(), lida);
    }

    #[test]
    fn so_atos_novos_de_quem_administra_renovam() {
        let mut f = familia();
        let antes = f.lista.ids();
        // Uma presença de quem administra renova.
        f.lista.assinar(&f.ana, Acao::Presenca, 7).unwrap();
        let novos: BTreeSet<_> = f.lista.ids().difference(&antes).copied().collect();
        assert!(f.lista.renova(&novos, &NADA));
        assert_eq!(f.lista.ultima_presenca(&f.ana.publica()), Some(7));
        assert!(f.lista.porque_nao(&f.raiz.publica(), &Acao::Presenca, &NADA).is_some(), "a raiz não precisa");
        // Nada de novo, ou só de um retirado, não renova.
        assert!(!f.lista.renova(&BTreeSet::new(), &NADA));
        let mantem = f.lista.atos_de(&f.ana.publica());
        f.lista
            .assinar(
                &f.raiz,
                Acao::Retirar {
                    admin: f.ana.publica(),
                    nome: "A".into(),
                    mantem,
                },
                8,
            )
            .unwrap();
        let mut t = f.lista.exportar();
        let tarde = ato_a_mao(&f.ana, f.raiz.publica(), 1, Acao::Presenca);
        let id = tarde.id();
        t.atos.push(tarde);
        let l = Lista::importar(t, Rigor::Tudo).unwrap();
        assert!(!l.renova(&[id].into(), &NADA), "a presença de um retirado renovou");
        // Uma presença não muda quem é membro nem administrador.
        assert_eq!(admins(&l, &NADA), [f.rui.publica()]);
    }

    #[test]
    fn a_ordem_no_fim_nao_da_a_volta_nem_congela_a_lista() {
        let f = familia();
        let mut t = f.lista.exportar();
        t.atos.push(ato_a_mao(&f.ana, f.raiz.publica(), u64::MAX, inscrever(1)));
        let mut l = Lista::importar(t, Rigor::Tudo).unwrap();
        // Continua a poder-se assinar, também a raiz, e o ato novo fica no fim.
        let ato = l.assinar(&f.rui, inscrever(2), 1).unwrap();
        assert_eq!(abrir(&f.raiz.publica(), &ato).unwrap().ordem, u64::MAX);
        l.assinar(
            &f.raiz,
            Acao::Retirar {
                admin: f.ana.publica(),
                nome: "A".into(),
                mantem: vec![],
            },
            2,
        )
        .unwrap();
        assert!(matches!(
            l.pertenca(&[2; 32], &NADA),
            Pertenca::Membro { .. }
        ));
        assert_eq!(admins(&l, &NADA), [f.rui.publica()]);
    }

    /// Quatro nomeados, o quarto na reserva: `d`.
    fn com_reserva() -> (Familia, ChaveDeFamilia) {
        let mut f = familia();
        let carlos = ChaveDeFamilia::gerar();
        let d = ChaveDeFamilia::gerar();
        f.lista
            .assinar(
                &f.raiz,
                Acao::Nomear {
                    admin: carlos.publica(),
                    nome: "C".into(),
                    aparelho: None,
                },
                3,
            )
            .unwrap();
        f.lista
            .assinar(
                &f.raiz,
                Acao::Nomear {
                    admin: d.publica(),
                    nome: "D".into(),
                    aparelho: None,
                },
                4,
            )
            .unwrap();
        (f, d)
    }

    fn pedir_contra(k: Chave) -> Acao {
        Acao::PedirRetirada {
            admin: k,
            nome: "x".into(),
            mantem: vec![],
        }
    }

    #[test]
    fn a_reserva_ve_se_e_a_raiz_retira_a_antes_de_entrar() {
        let (mut f, d) = com_reserva();
        assert_eq!(
            f.lista
                .reserva(&NADA)
                .iter()
                .map(|(k, _)| *k)
                .collect::<Vec<_>>(),
            [d.publica()]
        );
        let retirar = |k: Chave| Acao::Retirar {
            admin: k,
            nome: "x".into(),
            mantem: vec![],
        };
        assert!(
            f.lista
                .porque_nao(&f.raiz.publica(), &retirar(d.publica()), &NADA)
                .is_none()
        );
        assert!(
            f.lista
                .porque_nao(&f.ana.publica(), &pedir_contra(d.publica()), &NADA)
                .is_some(),
            "só a raiz"
        );
        f.lista.assinar(&f.raiz, retirar(d.publica()), 5).unwrap();
        assert!(f.lista.reserva(&NADA).is_empty());
        // Saindo um dos três, já não entra ninguém.
        f.lista.assinar(&f.raiz, retirar(f.ana.publica()), 6).unwrap();
        assert_eq!(admins(&f.lista, &NADA).len(), 2);
    }

    #[test]
    fn o_quarto_nomeado_nao_retira_ninguem() {
        let (mut f, d) = com_reserva();
        let antes = admins(&f.lista, &NADA);
        assert_eq!(antes.len(), 3);
        assert!(!antes.contains(&d.publica()));
        // Assinado pela biblioteca (só `pode`), como um cliente feito à mão.
        let pedido = f.lista.assinar(&d, pedir_contra(f.ana.publica()), 5).unwrap().id();
        let cumprido: Cumpridos = [pedido].into();
        assert_eq!(admins(&f.lista, &cumprido), antes, "o quarto retirou alguém e entrou");
    }

    #[test]
    fn um_pedido_contra_o_quarto_nao_o_tira_da_reserva() {
        let (mut f, d) = com_reserva();
        let contra_d = f.lista.assinar(&f.ana, pedir_contra(d.publica()), 5).unwrap().id();
        // A sai pela raiz: o quarto entra, porque o pedido contra ele não valeu.
        f.lista
            .assinar(
                &f.raiz,
                Acao::Retirar {
                    admin: f.ana.publica(),
                    nome: "A".into(),
                    mantem: vec![],
                },
                6,
            )
            .unwrap();
        assert!(admins(&f.lista, &[contra_d].into()).contains(&d.publica()));
    }

    #[test]
    fn quem_volta_por_cancelamento_desloca_o_substituto_para_a_reserva() {
        // A sai por um pedido de R; a raiz nomeia C e D; D pede a retirada de
        // R. A cancela o pedido contra si e volta: A, R e C ficam em funções,
        // D é o quarto, e o pedido que D fez não vale.
        let mut f = familia();
        let (carlos, d) = (ChaveDeFamilia::gerar(), ChaveDeFamilia::gerar());
        let contra_a = f
            .lista
            .assinar(&f.rui, pedir_contra(f.ana.publica()), 3)
            .unwrap()
            .id();
        f.lista
            .assinar(
                &f.raiz,
                Acao::Nomear {
                    admin: carlos.publica(),
                    nome: "C".into(),
                    aparelho: None,
                },
                4,
            )
            .unwrap();
        f.lista
            .assinar(
                &f.raiz,
                Acao::Nomear {
                    admin: d.publica(),
                    nome: "D".into(),
                    aparelho: None,
                },
                5,
            )
            .unwrap();
        let de_d = f
            .lista
            .assinar(&d, pedir_contra(f.rui.publica()), 6)
            .unwrap()
            .id();
        let cumpridos: Cumpridos = [contra_a, de_d].into();
        let com_a_fora = admins(&f.lista, &cumpridos);
        assert!(!com_a_fora.contains(&f.ana.publica()));
        f.lista.assinar(&f.ana, Acao::CancelarRetirada { pedido: contra_a }, 7).unwrap();
        let depois = admins(&f.lista, &cumpridos);
        assert_eq!(depois.len(), 3);
        for quem in [f.ana.publica(), f.rui.publica(), carlos.publica()] {
            assert!(depois.contains(&quem));
        }
    }

    #[test]
    fn um_mantem_vazio_nao_desfaz_uma_revogacao() {
        let mut f = familia();
        f.lista.assinar(&f.ana, inscrever(7), 3).unwrap();
        f.lista.assinar(&f.ana, revogar(7), 4).unwrap();
        // R inscreve-o de novo (pela biblioteca) e pede a retirada de A sem nada a manter.
        f.lista.assinar(&f.rui, inscrever(7), 5).unwrap();
        let pedido = f
            .lista
            .assinar(
                &f.rui,
                Acao::PedirRetirada {
                    admin: f.ana.publica(),
                    nome: "A".into(),
                    mantem: vec![],
                },
                6,
            )
            .unwrap()
            .id();
        let cumprido: Cumpridos = [pedido].into();
        assert_eq!(admins(&f.lista, &cumprido), [f.rui.publica()]);
        assert_eq!(f.lista.pertenca(&[7; 32], &cumprido), Pertenca::Revogado);
        // O mesmo com a raiz.
        f.lista
            .assinar(
                &f.raiz,
                Acao::Retirar {
                    admin: f.ana.publica(),
                    nome: "A".into(),
                    mantem: vec![],
                },
                7,
            )
            .unwrap();
        assert_eq!(f.lista.pertenca(&[7; 32], &NADA), Pertenca::Revogado);
        // Uma inscrição de A sem `mantem` deixa de contar; a revogação, não.
        let mut t = f.lista.exportar();
        t.atos.push(ato_a_mao(&f.ana, f.raiz.publica(), 2, inscrever(8)));
        assert_eq!(Lista::importar(t, Rigor::Tudo).unwrap().pertenca(&[8; 32], &NADA), Pertenca::Fora);
    }

    /// Uma assinatura que só a verificação branda aceita: a chave do autor é o
    /// ponto neutro (ordem baixa), e com R neutro e s = 0 «confere» com
    /// qualquer mensagem. Mesmo que a raiz a tenha nomeado por engano, os atos
    /// dela não podem valer.
    #[test]
    fn so_vale_a_verificacao_estrita() {
        let f = familia();
        let mut neutro = [0u8; 32];
        neutro[0] = 1;
        let mut l = f.lista.clone();
        l.assinar(
            &f.raiz,
            Acao::Nomear {
                admin: neutro,
                nome: "neutro".into(),
                aparelho: None,
            },
            1,
        )
        .unwrap();
        let corpo = serde_json::to_string(&Corpo {
            familia: f.raiz.publica(),
            ordem: 9,
            quando: 0,
            acao: inscrever(1),
        })
        .unwrap();
        let mut assinatura = [0u8; 64];
        assinatura[0] = 1;
        let mut t = l.exportar();
        t.atos.push(Ato { corpo, autor: neutro, assinatura });
        assert!(Lista::importar(t.clone(), Rigor::Tudo).is_err());
        assert_eq!(Lista::importar(t, Rigor::OQueValer).unwrap().pertenca(&[1; 32], &NADA), Pertenca::Fora);
    }

    fn cumpridos(ids: &[IdDeAto]) -> Cumpridos {
        ids.iter().copied().collect()
    }

    fn admins(l: &Lista, c: &Cumpridos) -> Vec<Chave> {
        l.administradores(c).into_keys().collect()
    }

    #[test]
    fn a_raiz_retira_na_hora_e_o_que_ele_assinar_depois_nao_conta() {
        let f = familia();
        let mut l = f.lista.clone();
        l.assinar(&f.rui, inscrever(1), 1).unwrap();
        let mantem = l.atos_de(&f.rui.publica());
        l.assinar(
            &f.raiz,
            Acao::Retirar {
                admin: f.rui.publica(),
                nome: "R".into(),
                mantem,
            },
            2,
        )
        .unwrap();
        assert_eq!(admins(&l, &NADA), [f.ana.publica()]);
        // O que ele inscreveu antes fica; o que inscrever depois, mesmo com
        // ordem antiga, entra na lista mas não conta.
        let mut t = l.exportar();
        t.atos.push(ato_a_mao(&f.rui, f.raiz.publica(), 1, inscrever(2)));
        let l = Lista::importar(t, Rigor::Tudo).unwrap();
        assert!(matches!(l.pertenca(&[1; 32], &NADA), Pertenca::Membro { .. }));
        assert_eq!(l.pertenca(&[2; 32], &NADA), Pertenca::Fora);
        // Uma revogação dele conta contra o que já existia na retirada, mesmo
        // assinada depois: a ordem é de quem assina e não separa o antes do
        // depois. Desfazer uma revogação deixava entrar um aparelho roubado
        // (decidido a 2026-12-03).
        let mut t = l.exportar();
        t.atos
            .push(ato_a_mao(&f.rui, f.raiz.publica(), 1, revogar(1)));
        assert_eq!(
            Lista::importar(t, Rigor::Tudo)
                .unwrap()
                .pertenca(&[1; 32], &NADA),
            Pertenca::Revogado
        );
        // Também um aparelho inscrito depois da retirada: é o preço da D3
        // (uma chave retirada e roubada revoga a mais, nunca a menos).
        let mut depois = l.clone();
        depois.assinar(&f.ana, inscrever(3), 4).unwrap();
        let mut t = depois.exportar();
        t.atos
            .push(ato_a_mao(&f.rui, f.raiz.publica(), 9, revogar(3)));
        assert_eq!(
            Lista::importar(t, Rigor::Tudo)
                .unwrap()
                .pertenca(&[3; 32], &NADA),
            Pertenca::Revogado
        );
        // A mesma chave não volta.
        let mut volta = l.clone();
        volta
            .assinar(
                &f.raiz,
                Acao::Nomear {
                    admin: f.rui.publica(),
                    nome: "R".into(),
                    aparelho: None,
                },
                3,
            )
            .unwrap();
        assert_eq!(admins(&volta, &NADA), [f.ana.publica()]);
        assert!(
            l.porque_nao(
                &f.raiz.publica(),
                &Acao::Nomear {
                    admin: f.rui.publica(),
                    nome: "R".into(),
                    aparelho: None
                },
                &NADA
            )
            .is_some()
        );
    }

    #[test]
    fn o_pedido_so_vale_cumprido_e_o_cancelamento_do_visado_vale_sempre() {
        let f = familia();
        let mut l = f.lista.clone();
        let pedido = l
            .assinar(
                &f.ana,
                Acao::PedirRetirada {
                    admin: f.rui.publica(),
                    nome: "R".into(),
                    mantem: vec![],
                },
                1,
            )
            .unwrap()
            .id();
        let feito = cumpridos(&[pedido]);
        // Antes de cumprido, o visado continua; depois, sai.
        assert_eq!(admins(&l, &NADA).len(), 2);
        assert_eq!(admins(&l, &feito), [f.ana.publica()]);
        // O que ele inscreveu depois do pedido não conta quando sai.
        l.assinar(&f.rui, inscrever(5), 2).unwrap();
        assert!(matches!(l.pertenca(&[5; 32], &NADA), Pertenca::Membro { .. }));
        assert_eq!(l.pertenca(&[5; 32], &feito), Pertenca::Fora);
        // Um terceiro não cancela; o visado cancela, mesmo depois de cumprido, e
        // volta com os atos dele.
        let mut outro = l.clone();
        let carlos = ChaveDeFamilia::gerar();
        outro
            .assinar(
                &f.raiz,
                Acao::Nomear {
                    admin: carlos.publica(),
                    nome: "C".into(),
                    aparelho: None,
                },
                3,
            )
            .unwrap();
        outro
            .assinar(&carlos, Acao::CancelarRetirada { pedido }, 4)
            .unwrap();
        assert!(!admins(&outro, &feito).contains(&f.rui.publica()));
        l.assinar(&f.rui, Acao::CancelarRetirada { pedido }, 5).unwrap();
        assert_eq!(admins(&l, &feito).len(), 2);
        assert!(matches!(l.pertenca(&[5; 32], &feito), Pertenca::Membro { .. }));
        assert!(l.pedidos()[0].cancelado);
    }

    #[test]
    fn o_ultimo_administrador_nunca_sai() {
        let f = familia();
        let mut l = f.lista.clone();
        // Dois pedidos cruzados, os dois cumpridos: o segundo salta-se.
        let a = l
            .assinar(
                &f.ana,
                Acao::PedirRetirada {
                    admin: f.rui.publica(),
                    nome: "R".into(),
                    mantem: vec![],
                },
                1,
            )
            .unwrap()
            .id();
        let b = l
            .assinar(
                &f.rui,
                Acao::PedirRetirada {
                    admin: f.ana.publica(),
                    nome: "A".into(),
                    mantem: vec![],
                },
                1,
            )
            .unwrap()
            .id();
        assert_eq!(admins(&l, &cumpridos(&[a, b])).len(), 1);
        assert_eq!(admins(&l, &cumpridos(&[b])), [f.rui.publica()]);
        // Nem a raiz retira o último (por um ato feito à mão; assinar recusa-o).
        let so_ana = cumpridos(&[a]);
        let retirar_ana = Acao::Retirar {
            admin: f.ana.publica(),
            nome: "A".into(),
            mantem: vec![],
        };
        assert!(
            l.porque_nao(&f.raiz.publica(), &retirar_ana, &so_ana)
                .is_some()
        );
        let mut t = l.exportar();
        t.atos.push(ato_a_mao(&f.raiz, f.raiz.publica(), 99, retirar_ana));
        let l = Lista::importar(t, Rigor::Tudo).unwrap();
        assert_eq!(admins(&l, &so_ana), [f.ana.publica()]);
    }

    #[test]
    fn no_maximo_tres_e_assinar_recusa_o_que_nao_faria_nada() {
        let f = familia();
        let mut l = f.lista.clone();
        let carlos = ChaveDeFamilia::gerar();
        l.assinar(
            &f.raiz,
            Acao::Nomear {
                admin: carlos.publica(),
                nome: "C".into(),
                aparelho: None,
            },
            1,
        )
        .unwrap();
        let quarto = ChaveDeFamilia::gerar();
        let nomear_quarto = Acao::Nomear {
            admin: quarto.publica(),
            nome: "Q".into(),
            aparelho: None,
        };
        assert!(
            l.porque_nao(&f.raiz.publica(), &nomear_quarto, &NADA)
                .is_some()
        );
        // Forçado por um ato feito à mão, o quarto não administra.
        let mut t = l.exportar();
        t.atos.push(ato_a_mao(&f.raiz, f.raiz.publica(), 50, nomear_quarto));
        t.atos.push(ato_a_mao(&quarto, f.raiz.publica(), 51, inscrever(4)));
        let l = Lista::importar(t, Rigor::Tudo).unwrap();
        assert_eq!(admins(&l, &NADA).len(), MAXIMO_DE_ADMINISTRADORES);
        assert_eq!(l.pertenca(&[4; 32], &NADA), Pertenca::Fora);

        let ana = f.ana.publica();
        let pedir = |k: Chave| Acao::PedirRetirada {
            admin: k,
            nome: "x".into(),
            mantem: vec![],
        };
        assert!(
            l.porque_nao(&ana, &pedir(quarto.publica()), &NADA)
                .is_some(),
            "quem não administra"
        );
        assert!(
            l.porque_nao(&quarto.publica(), &inscrever(9), &NADA)
                .is_some(),
            "autor sem funções"
        );
        assert!(
            l.porque_nao(&f.raiz.publica(), &inscrever(9), &NADA)
                .is_some(),
            "a raiz não inscreve"
        );
        assert!(
            l.porque_nao(&ana, &Acao::CancelarRetirada { pedido: [7; 32] }, &NADA)
                .is_some()
        );
        assert!(
            l.porque_nao(&ana, &pedir(carlos.publica()), &NADA)
                .is_none()
        );
        let mut l = l;
        let pedido = l.assinar(&f.ana, pedir(carlos.publica()), 60).unwrap().id();
        assert!(l.porque_nao(&ana, &pedir(carlos.publica()), &NADA).is_some(), "pedido repetido");
        assert!(l.porque_nao(&ana, &Acao::CancelarRetirada { pedido }, &NADA).is_some(), "só o visado");
        assert!(l.porque_nao(&carlos.publica(), &Acao::CancelarRetirada { pedido }, &NADA).is_none());

        // Validade: fora das opções, ou a que já está.
        assert!(l.porque_nao(&ana, &Acao::Validade { dias: Some(7) }, &NADA).is_some());
        assert!(l.porque_nao(&ana, &Acao::Validade { dias: Some(VALIDADE_POR_OMISSAO) }, &NADA).is_some());
        assert!(l.porque_nao(&ana, &Acao::Validade { dias: None }, &NADA).is_none());
        // Um revogado não se revoga nem se inscreve outra vez.
        l.assinar(&f.ana, inscrever(5), 61).unwrap();
        let revogar = Acao::Revogar { impressao: [5; 32], nome: "x".into() };
        assert!(l.porque_nao(&ana, &revogar, &NADA).is_none());
        l.assinar(&f.ana, revogar.clone(), 62).unwrap();
        assert!(l.porque_nao(&ana, &revogar, &NADA).is_some(), "revogar duas vezes");
        assert!(l.porque_nao(&ana, &inscrever(5), &NADA).is_some(), "inscrever um revogado");
    }

    #[test]
    fn as_acoes_novas_juntam_se_nas_duas_ordens_e_viajam() {
        let f = familia();
        let (mut a, mut b) = (f.lista.clone(), f.lista.clone());
        a.assinar(&f.ana, inscrever(1), 1).unwrap();
        let mantem = a.atos_de(&f.rui.publica());
        b.assinar(
            &f.ana,
            Acao::PedirRetirada {
                admin: f.rui.publica(),
                nome: "R".into(),
                mantem,
            },
            1,
        )
        .unwrap();
        let (mut ab, mut ba) = (a.clone(), b.clone());
        ab.juntar(&b).unwrap();
        ba.juntar(&a).unwrap();
        assert_eq!(ab, ba);
        let json = serde_json::to_string(&ab.exportar()).unwrap();
        assert_eq!(Lista::importar(serde_json::from_str(&json).unwrap(), Rigor::Tudo).unwrap(), ab);
    }

    #[test]
    fn um_ato_repetido_nao_conta_como_descartado() {
        let f = familia();
        let mut t = f.lista.exportar();
        t.atos.push(t.atos[0].clone());
        assert_eq!(Lista::importar_contando(t.clone(), Rigor::OQueValer).unwrap().1, 0);
        t.atos[1].assinatura[0] ^= 1;
        assert_eq!(Lista::importar_contando(t, Rigor::OQueValer).unwrap().1, 1);
    }

    #[test]
    fn viaja_em_json_e_volta_igual() {
        let f = familia();
        let mut l = f.lista.clone();
        l.assinar(&f.ana, inscrever(1), 1).unwrap();
        let json = serde_json::to_string(&l.exportar()).unwrap();
        let t: Transporte = serde_json::from_str(&json).unwrap();
        assert_eq!(Lista::importar(t, Rigor::Tudo).unwrap(), l);
    }

    #[test]
    fn uma_acao_de_uma_versao_mais_nova_passa_adiante_sem_mudar_nada() {
        let f = familia();
        let corpo = format!(
            r#"{{"familia":"{}","ordem":9,"quando":0,"acao":{{"tipo":"de_amanha","x":1}}}}"#,
            hex::encode(f.raiz.publica())
        );
        let mut mensagem = DOMINIO.to_vec();
        mensagem.extend_from_slice(corpo.as_bytes());
        let ato = Ato { corpo, autor: f.ana.publica(), assinatura: f.ana.0.sign(&mensagem).to_bytes() };
        let mut t = f.lista.exportar();
        t.atos.push(ato.clone());
        let l = Lista::importar(t, Rigor::Tudo).unwrap();
        assert!(l.exportar().atos.contains(&ato));
        assert!(l.membros(&NADA).is_empty());
    }
}
