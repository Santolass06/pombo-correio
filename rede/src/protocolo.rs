//! Tipos que atravessam a rede.
//!
//! O modelo é sempre o mesmo, seja o outro lado um dispositivo na LAN, pelo
//! Tailscale, ou o relay de casa: quem recebe expõe um servidor, quem envia
//! empurra. Manter uma só direção evita ter duas implementações de servidor.

use pombo_correio_core::{crypto::Envelope, identity::PublicIdentity};
use serde::{Deserialize, Serialize};

/// Versão do formato de fio. Muda sempre que os dois lados deixem de se
/// entender; versões diferentes recusam-se com uma mensagem, em vez de falharem
/// a meio. Começa em 2: o 1 foi usado por trabalho que se descartou.
pub const VERSAO: u32 = 2;

/// Maior pedido de oferta aceite. O manifesto leva um resumo por MiB e viaja
/// como JSON (cerca de 400 bytes por MiB de ficheiro), por isso 64 MiB chegam
/// para ficheiros de mais de 100 GiB.
pub const LIMITE_DA_OFERTA: usize = 64 << 20;

/// Proposta de transferência: o envelope com a chave, e o manifesto selado.
///
/// O manifesto vai selado porque traz o nome do ficheiro. O envelope vai em
/// claro — é a chave embrulhada e só o destinatário a consegue abrir.
#[derive(Debug, Serialize, Deserialize)]
pub struct Oferta {
    /// Ausente numa app antiga, e então vale zero.
    #[serde(default)]
    pub versao: u32,
    pub de: PublicIdentity,
    pub envelope: Envelope,
    pub manifesto_selado: Vec<u8>,
    /// Assinatura de quem envia sobre o manifesto selado.
    #[serde(with = "sig")]
    pub assinatura: [u8; 64],
    /// Porta do servidor de quem envia, para quem recebe o poder avisar de um
    /// cancelamento. Zero se não tiver servidor (o CLI a enviar), e então não se
    /// avisa — nada mau, o CLI interrompe-se com Ctrl+C.
    #[serde(default)]
    pub porta_resposta: u16,
}

/// Resposta a uma oferta.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Aceite {
    #[serde(default)]
    pub versao: u32,
    /// Identifica a transferência. É a raiz de Merkle em hexadecimal, por isso
    /// duas tentativas do mesmo ficheiro reencontram o mesmo trabalho a meio.
    pub id: String,
    /// Blocos que quem recebe já tem verificados. Zero numa transferência nova.
    pub tenho: u32,
    /// Distingue esta oferta de outra do mesmo ficheiro; vai no envio dos
    /// blocos. Vazio quando já não há blocos a enviar.
    #[serde(default)]
    pub sessao: String,
}

/// Porque é que quem recebe recusou. Viaja como código, e não como texto, para
/// cada lado o mostrar na sua língua (ver [`crate::textos`]).
///
/// Os nomes no fio são para sempre: um código novo acrescenta-se; um antigo
/// nunca muda de nome nem de sentido.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Recusa {
    /// Os dois lados falam versões diferentes do formato.
    VersaoDiferente,
    AssinaturaInvalida,
    /// O envelope não abre com a chave de quem recebe.
    NaoEParaMim,
    ManifestoInvalido,
    /// Quem recebe ainda não aceitou quem envia.
    PorAceitar,
    /// O mesmo ficheiro já está a ser recebido noutra ligação.
    Ocupado,
    /// Demasiadas transferências a decorrer.
    Cheio,
    /// Blocos para uma transferência que não está à espera deles.
    Desconhecida,
    /// Quem recebe cancelou.
    Cancelado,
    /// Quem recebe não conseguiu gravar.
    NaoGravou,
    /// O que já tinha chegado mudou entretanto em disco.
    Mudou,
    /// Chegou um bloco que não confere.
    NaoConfere,
    /// Os blocos não começaram onde quem recebe esperava.
    ForaDeOrdem,
    /// A ligação caiu a meio.
    Caiu,
    /// Quem envia deixou de mandar.
    Calou,
    /// Outra falha de quem recebe.
    Interno,
    /// Quem envia foi revogado pela família de quem recebe.
    Revogado,
    /// Um convite para a família a um aparelho que já está numa.
    JaEmFamilia,
    /// Um código que esta versão não conhece: veio de uma mais nova.
    #[serde(other)]
    Desconhecido,
}

/// O corpo de uma resposta de recusa: só o código. O pormenor fica em quem
/// recusa (pode ter caminhos e erros locais); um campo a mais, de uma versão
/// antiga ou nova, ignora-se.
#[derive(Debug, Serialize, Deserialize)]
pub struct Recusado {
    pub codigo: Recusa,
}

/// O `serde` não trata arrays grandes por omissão: em hexadecimal na
/// fronteira (assinaturas de 64 bytes, chaves de 32).
mod sig {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer, const N: usize>(v: &[u8; N], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&hex::encode(v))
    }

    pub fn deserialize<'de, D: Deserializer<'de>, const N: usize>(
        d: D,
    ) -> Result<[u8; N], D::Error> {
        let s = String::deserialize(d)?;
        let v = hex::decode(&s).map_err(serde::de::Error::custom)?;
        v.try_into()
            .map_err(|_| serde::de::Error::custom(format!("não tem {N} bytes")))
    }
}

/// Bytes em hexadecimal: a lista selada pode ter 16 MiB, e em números JSON
/// seria quatro vezes isso.
mod hexa {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&hex::encode(v))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        hex::decode(String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

/// Para que serve uma lista assinada: o domínio da assinatura, para uma não
/// servir pela outra.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Proposito {
    /// Um administrador convida um aparelho para a família.
    Convite,
    /// Dois membros trocam listas depois de uma transferência.
    Troca,
}

/// Uma lista da família entregue por um aparelho, assinado pela identidade
/// dele, já decifrada (no fio vai como [`ListaCifrada`]): o corpo de
/// `POST /familia/convite` e de `/familia/troca`, e a resposta da troca. A lista vale por si (cada ato é assinado); a assinatura
/// diz **quem** a entrega, para quem recebe saber se é de um membro.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListaEntregue {
    /// A lista (`ListaTransporte` em JSON), tal como foi assinada.
    pub lista: String,
    pub de: PublicIdentity,
    #[serde(with = "sig")]
    pub assinatura: [u8; 64],
    /// Num convite, a chave de administração de quem convida e a assinatura
    /// dela: prova que quem entrega administra a família (ver
    /// [`ListaEntregue::chave_de_quem_convida`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin: Option<PeloAdmin>,
}

/// O que viaja: a [`ListaEntregue`] com a lista cifrada para quem a recebe
/// (o envelope das transferências, domínio `pombo-lista-v1`). As assinaturas
/// são sobre a lista em claro: quem recebe decifra e depois confere. Um
/// impostor com a identidade pública de um membro recebe bytes que não abre.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ListaCifrada {
    pub de: PublicIdentity,
    pub envelope: Envelope,
    #[serde(with = "hexa")]
    pub selada: Vec<u8>,
    #[serde(with = "sig")]
    pub assinatura: [u8; 64],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin: Option<PeloAdmin>,
}

impl ListaCifrada {
    /// Decifra com a chave de `eu`. `None` se não for para `eu`, ou se não
    /// abrir. Falta conferir as assinaturas (quem chama).
    pub fn abrir(self, eu: &pombo_correio_core::identity::Identity) -> Option<ListaEntregue> {
        let chave = self.envelope.open(eu).ok()?;
        let lista = String::from_utf8(pombo_correio_core::crypto::open_list(&chave, &self.selada).ok()?).ok()?;
        Some(ListaEntregue { lista, de: self.de, assinatura: self.assinatura, admin: self.admin })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeloAdmin {
    #[serde(with = "sig")]
    pub chave: [u8; 32],
    #[serde(with = "sig")]
    pub assinatura: [u8; 64],
}

fn mensagem_do_admin(lista: &str, de: &PublicIdentity, para: &PublicIdentity) -> Vec<u8> {
    let mut m = b"pombo-convite-admin-v1\0".to_vec();
    m.extend_from_slice(&para.fingerprint());
    m.extend_from_slice(&de.fingerprint());
    m.extend_from_slice(lista.as_bytes());
    m
}

fn mensagem_da_lista(proposito: Proposito, lista: &str, para: &PublicIdentity) -> Vec<u8> {
    let mut m = match proposito {
        Proposito::Convite => b"pombo-convite-v1\0".to_vec(),
        Proposito::Troca => b"pombo-troca-v1\0".to_vec(),
    };
    m.extend_from_slice(&para.fingerprint());
    m.extend_from_slice(lista.as_bytes());
    m
}

impl ListaEntregue {
    /// `eu` entrega `lista` a `para`.
    pub fn assinar(eu: &pombo_correio_core::identity::Identity, proposito: Proposito, lista: String, para: &PublicIdentity) -> Self {
        let assinatura = eu.sign(&mensagem_da_lista(proposito, &lista, para));
        Self {
            lista,
            de: eu.public(),
            assinatura,
            admin: None,
        }
    }

    /// Um convite de `eu` para `para`, assinado também pela chave de
    /// administração de `eu`.
    pub fn convite(
        eu: &pombo_correio_core::identity::Identity,
        chave: &pombo_correio_core::familia::ChaveDeFamilia,
        lista: String,
        para: &PublicIdentity,
    ) -> Self {
        let mut e = Self::assinar(eu, Proposito::Convite, lista, para);
        let assinatura = chave.assinar_mensagem(&mensagem_do_admin(&e.lista, &e.de, para));
        e.admin = Some(PeloAdmin {
            chave: chave.publica(),
            assinatura,
        });
        e
    }

    /// Num convite para `eu` que confere, a chave de administração que o
    /// assinou. Falta ver se está em funções na lista (quem chama).
    pub fn chave_de_quem_convida(&self, eu: &PublicIdentity) -> Option<[u8; 32]> {
        let a = self.admin.as_ref()?;
        (self.confere(Proposito::Convite, eu)
            && pombo_correio_core::familia::confere_mensagem(
                &a.chave,
                &mensagem_do_admin(&self.lista, &self.de, eu),
                &a.assinatura,
            ))
        .then_some(a.chave)
    }

    /// Cifra a lista para `para` (a quem já foi assinada), para ir no fio.
    pub fn cifrar(&self, para: &PublicIdentity) -> pombo_correio_core::Result<ListaCifrada> {
        let chave = pombo_correio_core::crypto::TransferKey::generate();
        Ok(ListaCifrada {
            de: self.de.clone(),
            envelope: Envelope::seal(&chave, para)?,
            selada: pombo_correio_core::crypto::seal_list(&chave, self.lista.as_bytes()),
            assinatura: self.assinatura,
            admin: self.admin.clone(),
        })
    }

    /// Se `de` assinou esta lista para `eu`, com este propósito.
    pub fn confere(&self, proposito: Proposito, eu: &PublicIdentity) -> bool {
        self.de.verify(&mensagem_da_lista(proposito, &self.lista, eu), &self.assinatura).is_ok()
    }
}

#[cfg(test)]
mod testes_lista_entregue {
    use super::*;
    use pombo_correio_core::identity::Identity;

    #[test]
    fn so_confere_para_quem_e_e_para_o_que_e() {
        let (a, n, outro) = (Identity::generate("A"), Identity::generate("N"), Identity::generate("O"));
        let e = ListaEntregue::assinar(&a, Proposito::Convite, "{}".into(), &n.public());
        assert!(e.confere(Proposito::Convite, &n.public()));
        assert!(!e.confere(Proposito::Troca, &n.public()), "um convite não serve de troca");
        assert!(!e.confere(Proposito::Convite, &outro.public()), "nem para outro aparelho");
        let mut mexida = e.clone();
        mexida.lista = "{ }".into();
        assert!(!mexida.confere(Proposito::Convite, &n.public()));
        let mut outro_de = e;
        outro_de.de = outro.public();
        assert!(!outro_de.confere(Proposito::Convite, &n.public()));
    }

    #[test]
    fn o_convite_leva_a_chave_de_quem_administra() {
        use pombo_correio_core::familia::ChaveDeFamilia;
        let (a, n, outro) = (
            Identity::generate("A"),
            Identity::generate("N"),
            Identity::generate("O"),
        );
        let chave = ChaveDeFamilia::gerar();
        let c = ListaEntregue::convite(&a, &chave, "{}".into(), &n.public());
        assert_eq!(c.chave_de_quem_convida(&n.public()), Some(chave.publica()));
        assert_eq!(
            c.chave_de_quem_convida(&outro.public()),
            None,
            "para outro aparelho"
        );
        // Sem a assinatura da chave, ou com outra lista, não há convite.
        assert_eq!(
            ListaEntregue::assinar(&a, Proposito::Convite, "{}".into(), &n.public())
                .chave_de_quem_convida(&n.public()),
            None
        );
        let mut mexida = c.clone();
        mexida.lista = "{ }".into();
        mexida.assinatura = a.sign(&mensagem_da_lista(
            Proposito::Convite,
            &mexida.lista,
            &n.public(),
        ));
        assert_eq!(
            mexida.chave_de_quem_convida(&n.public()),
            None,
            "a chave assinou outra lista"
        );
        // A chave de um não serve para a entrega de outro.
        let mut trocada = c;
        trocada.de = outro.public();
        trocada.assinatura = outro.sign(&mensagem_da_lista(
            Proposito::Convite,
            &trocada.lista,
            &n.public(),
        ));
        assert_eq!(trocada.chave_de_quem_convida(&n.public()), None);
    }
}

/// Os dois lados de uma transferência.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lado {
    Envio,
    Rececao,
}

impl Lado {
    pub fn outro(self) -> Self {
        match self {
            Lado::Envio => Lado::Rececao,
            Lado::Rececao => Lado::Envio,
        }
    }
}

/// O que quem cancela assina: o lado de onde vem o aviso, a transferência e a
/// sessão. Com o lado, um aviso de um sentido não serve no outro.
fn aviso_de_cancelamento(de: Lado, id: &str, sessao: &str) -> Vec<u8> {
    let mut m = b"pombo-cancelar-v1\0".to_vec();
    m.push(match de {
        Lado::Envio => b'e',
        Lado::Rececao => b'r',
    });
    m.extend_from_slice(id.as_bytes());
    m.push(0);
    m.extend_from_slice(sessao.as_bytes());
    m
}

/// Assina o aviso de que `eu`, deste `lado`, cancela esta transferência.
pub fn assinar_cancelamento(eu: &pombo_correio_core::identity::Identity, de: Lado, id: &str, sessao: &str) -> Cancelamento {
    Cancelamento { assinatura: hex::encode(eu.sign(&aviso_de_cancelamento(de, id, sessao))) }
}

/// O corpo de `POST /cancelar/{id}?sessao=…`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Cancelamento {
    /// Ed25519, em hexadecimal.
    pub assinatura: String,
}

impl Cancelamento {
    /// Se foi `par`, do lado `de`, quem assinou o cancelamento desta
    /// transferência.
    pub fn confere(&self, par: &PublicIdentity, de: Lado, id: &str, sessao: &str) -> bool {
        let Ok(Ok(assinatura)) = hex::decode(&self.assinatura).map(<[u8; 64]>::try_from) else {
            return false;
        };
        par.verify(&aviso_de_cancelamento(de, id, sessao), &assinatura).is_ok()
    }
}

#[cfg(test)]
mod testes_lista_cifrada {
    use super::*;
    use pombo_correio_core::identity::Identity;

    /// Só o destinatário abre; no fio não vai nada da lista em claro (P3).
    #[test]
    fn so_quem_recebe_abre_a_lista() {
        let (a, n, impostor) = (Identity::generate("a"), Identity::generate("n"), Identity::generate("i"));
        let lista = r#"{"raiz":"segredo-da-familia"}"#.to_string();
        let e = ListaEntregue::assinar(&a, Proposito::Troca, lista.clone(), &n.public());
        let fio = serde_json::to_string(&e.cifrar(&n.public()).unwrap()).unwrap();
        assert!(!fio.contains("segredo-da-familia"));
        let chegou: ListaCifrada = serde_json::from_str(&fio).unwrap();
        assert!(chegou.clone().abrir(&impostor).is_none());
        let aberta = chegou.abrir(&n).unwrap();
        assert_eq!(aberta.lista, lista);
        assert!(aberta.confere(Proposito::Troca, &n.public()));
    }
}

#[cfg(test)]
mod testes_cancelamento {
    use super::*;
    use pombo_correio_core::identity::Identity;

    #[test]
    fn so_confere_quem_assinou_esta_transferencia_deste_lado() {
        let (eu, outro) = (Identity::generate("emissor"), Identity::generate("outro"));
        let aviso = assinar_cancelamento(&eu, Lado::Envio, "raiz", "5e55");
        assert!(aviso.confere(&eu.public(), Lado::Envio, "raiz", "5e55"));
        // Outro aparelho, outra transferência, outra sessão, o outro sentido.
        assert!(!aviso.confere(&outro.public(), Lado::Envio, "raiz", "5e55"));
        assert!(!aviso.confere(&eu.public(), Lado::Envio, "outra", "5e55"));
        assert!(!aviso.confere(&eu.public(), Lado::Envio, "raiz", "5e56"));
        assert!(!aviso.confere(&eu.public(), Lado::Rececao, "raiz", "5e55"));
        // As fronteiras entre campos contam: «ab»+«c» não é «a»+«bc».
        let junto = assinar_cancelamento(&eu, Lado::Envio, "ab", "c");
        assert!(!junto.confere(&eu.public(), Lado::Envio, "a", "bc"));
        // Lixo não rebenta.
        assert!(!Cancelamento { assinatura: "zz".into() }.confere(&eu.public(), Lado::Envio, "raiz", "5e55"));
    }
}

#[cfg(test)]
mod testes_limites {
    use super::*;
    use pombo_correio_core::{
        chunk::{CHUNK_SIZE, ChunkHash, MAIS_BLOCOS, Manifest},
        crypto::{TransferKey, seal_manifest},
        identity::Identity,
    };

    /// O maior manifesto que o core aceita cabe na oferta, com folga para um
    /// nome de 255 bytes: os dois limites não se desalinham (CORE-9).
    #[test]
    fn a_oferta_com_mais_blocos_cabe_no_limite() {
        // Bytes de três algarismos: o pior caso, se a forma for de números.
        let chunks: Vec<ChunkHash> = (0..MAIS_BLOCOS)
            .map(|i| {
                let mut h = [200u8; 32];
                h[..4].copy_from_slice(&i.to_le_bytes());
                ChunkHash(h)
            })
            .collect();
        let mut manifesto = Manifest::from_bytes("é".repeat(127) + "x", b"x");
        manifesto.size = MAIS_BLOCOS as u64 * CHUNK_SIZE as u64;
        manifesto.chunks = chunks;
        manifesto.root = pombo_correio_core::chunk::merkle_root(&manifesto.chunks);
        manifesto.validate().unwrap();
        assert_eq!(manifesto.name.len(), 255);
        let eu = Identity::generate("e");
        let chave = TransferKey::generate();
        let manifesto_selado = seal_manifest(&chave, &serde_json::to_vec(&manifesto).unwrap());
        let oferta = Oferta {
            versao: VERSAO,
            de: eu.public(),
            envelope: Envelope::seal(&chave, &Identity::generate("d").public()).unwrap(),
            assinatura: eu.sign(&manifesto_selado),
            manifesto_selado,
            porta_resposta: 53318,
        };
        let tamanho = serde_json::to_vec(&oferta).unwrap().len();
        assert!(tamanho < LIMITE_DA_OFERTA, "a oferta tem {tamanho} bytes; o limite é {LIMITE_DA_OFERTA}");
    }
}
