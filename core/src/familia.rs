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
            Acao::Nomear { nome, .. } | Acao::Inscrever { nome, .. } | Acao::Revogar { nome, .. } => cortar(nome),
            Acao::Validade { .. } | Acao::Desconhecida => {}
        }
    }
}

/// Bytes em hexadecimal no JSON, que se leem e comparam à vista.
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
}

/// O que um ato faz.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "tipo", rename_all = "snake_case")]
pub enum Acao {
    /// A raiz nomeia um administrador.
    Nomear {
        #[serde(with = "hexa")]
        admin: Chave,
        nome: String,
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
    fn id(&self) -> [u8; 32] {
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

/// Se o autor de `e` pode fazer aquela ação, nesta família com estes
/// administradores.
fn pode(raiz: &Chave, admins: &BTreeSet<Chave>, e: &Entrada) -> bool {
    match &e.acao {
        Acao::Nomear { .. } => e.autor == *raiz,
        Acao::Inscrever { .. } | Acao::Revogar { .. } => admins.contains(&e.autor),
        Acao::Validade { dias } => admins.contains(&e.autor) && dias.is_none_or(|d| VALIDADES.contains(&d)),
        Acao::Desconhecida => e.autor == *raiz || admins.contains(&e.autor),
    }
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
        let mut abertos = BTreeMap::new();
        for ato in t.atos {
            match abrir(&t.raiz, &ato) {
                Ok(entrada) => {
                    abertos.insert(ato.id(), (ato, entrada));
                }
                Err(e) if rigor == Rigor::Tudo => return Err(e),
                Err(_) => {}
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
        Ok(Self { raiz: t.raiz, atos: abertos })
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
            .checked_add(1)
            .ok_or_else(|| erro("a ordem dos atos chegou ao fim"))?;
        let corpo = serde_json::to_string(&Corpo { familia: self.raiz, ordem, quando, acao })
            .map_err(|e| erro(e.to_string()))?;
        let mut mensagem = DOMINIO.to_vec();
        mensagem.extend_from_slice(corpo.as_bytes());
        let ato = Ato { corpo, autor: chave.publica(), assinatura: chave.0.sign(&mensagem).to_bytes() };
        // Só o ato novo se confere: os outros já foram conferidos ao entrar, e
        // voltar a verificá-los todos a cada assinatura crescia com o quadrado.
        let entrada = abrir(&self.raiz, &ato)?;
        let admins: BTreeSet<Chave> = self.administradores().into_keys().collect();
        if !pode(&self.raiz, &admins, &entrada) {
            return Err(erro("ato de quem não o podia fazer"));
        }
        self.atos.insert(ato.id(), (ato.clone(), entrada));
        Ok(ato)
    }

    /// Os atos por ordem: o registo de ações.
    pub fn registo(&self) -> Vec<&Entrada> {
        let mut todos: Vec<(&[u8; 32], &Entrada)> = self.atos.iter().map(|(id, (_, e))| (id, e)).collect();
        todos.sort_by_key(|(id, e)| (e.ordem, **id));
        todos.into_iter().map(|(_, e)| e).collect()
    }

    pub fn administradores(&self) -> BTreeMap<Chave, String> {
        self.registo()
            .into_iter()
            .filter_map(|e| match &e.acao {
                Acao::Nomear { admin, nome } => Some((*admin, nome.clone())),
                _ => None,
            })
            .collect()
    }

    pub fn revogados(&self) -> BTreeSet<Impressao> {
        self.atos
            .values()
            .filter_map(|(_, e)| match e.acao {
                Acao::Revogar { impressao, .. } => Some(impressao),
                _ => None,
            })
            .collect()
    }

    /// Inscritos e não revogados: a revogação ganha à inscrição do mesmo
    /// aparelho, venha antes ou depois.
    pub fn membros(&self) -> BTreeMap<Impressao, String> {
        let revogados = self.revogados();
        self.registo()
            .into_iter()
            .filter_map(|e| match &e.acao {
                Acao::Inscrever { impressao, nome } if !revogados.contains(impressao) => {
                    Some((*impressao, nome.clone()))
                }
                _ => None,
            })
            .collect()
    }

    pub fn pertenca(&self, impressao: &Impressao) -> Pertenca {
        if self.revogados().contains(impressao) {
            return Pertenca::Revogado;
        }
        match self.membros().remove(impressao) {
            Some(nome) => Pertenca::Membro { nome },
            None => Pertenca::Fora,
        }
    }

    /// A validade escolhida, em dias; `None` é nunca. Vale o ato de validade
    /// mais recente pela ordem — os dois lados de uma junção escolhem o mesmo.
    pub fn dias_de_validade(&self) -> Option<u32> {
        self.registo()
            .into_iter()
            .rev()
            .find_map(|e| match e.acao {
                Acao::Validade { dias } => Some(dias),
                _ => None,
            })
            .unwrap_or(Some(VALIDADE_POR_OMISSAO))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        lista.assinar(&raiz, Acao::Nomear { admin: ana.publica(), nome: "A".into() }, 1).unwrap();
        lista.assinar(&raiz, Acao::Nomear { admin: rui.publica(), nome: "R".into() }, 2).unwrap();
        Familia { raiz, ana, rui, lista }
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
        assert_eq!(ab.membros().len(), 2);
        // As duas validades têm a mesma ordem: os dois lados escolhem a mesma.
        assert_eq!(ab.dias_de_validade(), ba.dias_de_validade());
        assert!(matches!(ab.dias_de_validade(), Some(30 | 365)));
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
        assert_eq!(j.pertenca(&[1; 32]), Pertenca::Revogado);
        assert!(j.membros().is_empty());
        assert_eq!(j.pertenca(&[9; 32]), Pertenca::Fora);
    }

    #[test]
    fn so_assina_quem_pode() {
        let f = familia();
        let mut l = f.lista.clone();
        // Quem não foi nomeado não inscreve; a raiz não inscreve; um
        // administrador não nomeia; uma validade fora da lista não vale.
        assert!(l.assinar(&ChaveDeFamilia::gerar(), inscrever(1), 1).is_err());
        assert!(l.assinar(&f.raiz, inscrever(1), 1).is_err());
        assert!(l.assinar(&f.ana, Acao::Nomear { admin: [7; 32], nome: "x".into() }, 1).is_err());
        assert!(l.assinar(&f.ana, Acao::Validade { dias: Some(1000) }, 1).is_err());
        assert_eq!(l, f.lista, "uma recusa mudou a lista");
        l.assinar(&f.ana, Acao::Validade { dias: None }, 1).unwrap();
        assert_eq!(l.dias_de_validade(), None);
        assert_eq!(f.lista.dias_de_validade(), Some(VALIDADE_POR_OMISSAO));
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
        assert_eq!(lida.membros().keys().collect::<Vec<_>>(), [&[2u8; 32]]);
        assert_eq!(lida.administradores().len(), 2);
    }

    #[test]
    fn um_ato_nao_serve_noutra_familia() {
        let f = familia();
        let mut a = f.lista.clone();
        a.assinar(&f.ana, revogar(1), 1).unwrap();
        // A mesma pessoa é administradora de outra família.
        let outra_raiz = ChaveDeFamilia::gerar();
        let mut outra = Lista::nova(outra_raiz.publica());
        outra.assinar(&outra_raiz, Acao::Nomear { admin: f.ana.publica(), nome: "A".into() }, 1).unwrap();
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

    #[test]
    fn o_nome_corta_se_mas_nunca_decide_quem_pode() {
        let f = familia();
        let mut l = f.lista.clone();
        // Ao assinar: o nome entra cortado, e revogar um rótulo longo funciona.
        let longo = "é".repeat(MAIOR_NOME + 30);
        l.assinar(&f.ana, Acao::Inscrever { impressao: [1; 32], nome: longo.clone() }, 1).unwrap();
        assert_eq!(l.membros()[&[1; 32]].chars().count(), MAIOR_NOME);
        l.assinar(&f.ana, Acao::Revogar { impressao: [1; 32], nome: longo.clone() }, 2).unwrap();
        assert_eq!(l.pertenca(&[1; 32]), Pertenca::Revogado);

        // Ao ler: uma revogação antiga com nome longo continua a revogar.
        let mut t = f.lista.exportar();
        t.atos.push(ato_a_mao(&f.ana, f.raiz.publica(), 5, inscrever(2)));
        t.atos.push(ato_a_mao(&f.ana, f.raiz.publica(), 6, Acao::Revogar { impressao: [2; 32], nome: longo.clone() }));
        assert_eq!(Lista::importar(t, Rigor::Tudo).unwrap().pertenca(&[2; 32]), Pertenca::Revogado);

        // Um administrador nomeado com nome longo vale, e a lista volta a
        // importar-se inteira: não ficam atos órfãos.
        let beto = ChaveDeFamilia::gerar();
        let mut t = f.lista.exportar();
        t.atos.push(ato_a_mao(&f.raiz, f.raiz.publica(), 7, Acao::Nomear { admin: beto.publica(), nome: longo }));
        t.atos.push(ato_a_mao(&beto, f.raiz.publica(), 8, inscrever(3)));
        let lida = Lista::importar(t, Rigor::OQueValer).unwrap();
        assert!(matches!(lida.pertenca(&[3; 32]), Pertenca::Membro { .. }));
        assert_eq!(Lista::importar(lida.exportar(), Rigor::Tudo).unwrap(), lida);
    }

    #[test]
    fn a_ordem_no_fim_nao_da_a_volta() {
        let f = familia();
        let mut t = f.lista.exportar();
        t.atos.push(ato_a_mao(&f.ana, f.raiz.publica(), u64::MAX, inscrever(1)));
        let mut l = Lista::importar(t, Rigor::Tudo).unwrap();
        assert!(l.assinar(&f.ana, inscrever(2), 1).is_err());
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
        l.assinar(&f.raiz, Acao::Nomear { admin: neutro, nome: "neutro".into() }, 1).unwrap();
        let corpo = serde_json::to_string(&Corpo { familia: f.raiz.publica(), ordem: 9, quando: 0, acao: inscrever(1) }).unwrap();
        let mut assinatura = [0u8; 64];
        assinatura[0] = 1;
        let mut t = l.exportar();
        t.atos.push(Ato { corpo, autor: neutro, assinatura });
        assert!(Lista::importar(t.clone(), Rigor::Tudo).is_err());
        assert_eq!(Lista::importar(t, Rigor::OQueValer).unwrap().pertenca(&[1; 32]), Pertenca::Fora);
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
        assert!(l.membros().is_empty());
    }
}
