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
pub const VERSION: u32 = 2;

/// Maior pedido de oferta aceite. O manifesto leva um resumo por MiB e viaja
/// como JSON (cerca de 400 bytes por MiB de ficheiro), por isso 64 MiB chegam
/// para ficheiros de mais de 100 GiB.
pub const OFFER_LIMIT: usize = 64 << 20;

/// Proposta de transferência: o envelope com a chave, e o manifesto selado.
///
/// O manifesto vai selado porque traz o nome do ficheiro. O envelope vai em
/// claro — é a chave embrulhada e só o destinatário a consegue abrir.
#[derive(Debug, Serialize, Deserialize)]
pub struct Offer {
    /// Ausente numa app antiga, e então vale zero.
    #[serde(default)]
    #[serde(rename = "versao")]
    pub version: u32,
    #[serde(rename = "de")]
    pub from: PublicIdentity,
    pub envelope: Envelope,
    #[serde(rename = "manifesto_selado")]
    pub sealed_manifest: Vec<u8>,
    /// Assinatura de quem envia sobre o manifesto selado.
    #[serde(with = "sig")]
    #[serde(rename = "assinatura")]
    pub signature: [u8; 64],
    /// Porta do servidor de quem envia, para quem recebe o poder avisar de um
    /// cancelamento. Zero se não tiver servidor (o CLI a enviar), e então não se
    /// avisa — nada mau, o CLI interrompe-se com Ctrl+C.
    #[serde(default)]
    #[serde(rename = "porta_resposta")]
    pub reply_port: u16,
}

/// Resposta a uma oferta.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Acceptance {
    #[serde(default)]
    #[serde(rename = "versao")]
    pub version: u32,
    /// Identifica a transferência. É a raiz de Merkle em hexadecimal, por isso
    /// duas tentativas do mesmo ficheiro reencontram o mesmo trabalho a meio.
    pub id: String,
    /// Blocos que quem recebe já tem verificados. Zero numa transferência nova.
    #[serde(rename = "tenho")]
    pub have: u32,
    /// Distingue esta oferta de outra do mesmo ficheiro; vai no envio dos
    /// blocos. Vazio quando já não há blocos a enviar.
    #[serde(default)]
    #[serde(rename = "sessao")]
    pub session: String,
}

/// Porque é que quem recebe recusou. Viaja como código, e não como texto, para
/// cada lado o mostrar na sua língua (ver [`crate::texts`]).
///
/// Os nomes no fio são para sempre: um código novo acrescenta-se; um antigo
/// nunca muda de nome nem de sentido.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rejection {
    /// Os dois lados falam versões diferentes do formato.
    #[serde(rename = "versao_diferente")]
    DifferentVersion,
    #[serde(rename = "assinatura_invalida")]
    InvalidSignature,
    /// O envelope não abre com a chave de quem recebe.
    #[serde(rename = "nao_e_para_mim")]
    NotForMe,
    #[serde(rename = "manifesto_invalido")]
    InvalidManifest,
    /// Quem recebe ainda não aceitou quem envia.
    #[serde(rename = "por_aceitar")]
    NotYetAccepted,
    /// O mesmo ficheiro já está a ser recebido noutra ligação.
    #[serde(rename = "ocupado")]
    Busy,
    /// Demasiadas transferências a decorrer.
    #[serde(rename = "cheio")]
    Full,
    /// Blocos para uma transferência que não está à espera deles.
    #[serde(rename = "desconhecida")]
    Unknown,
    /// Quem recebe cancelou.
    #[serde(rename = "cancelado")]
    Cancelled,
    /// Quem recebe não conseguiu gravar.
    #[serde(rename = "nao_gravou")]
    NotSaved,
    /// O que já tinha chegado mudou entretanto em disco.
    #[serde(rename = "mudou")]
    Changed,
    /// Chegou um bloco que não confere.
    #[serde(rename = "nao_confere")]
    Mismatch,
    /// Os blocos não começaram onde quem recebe esperava.
    #[serde(rename = "fora_de_ordem")]
    OutOfOrder,
    /// A ligação caiu a meio.
    #[serde(rename = "caiu")]
    Dropped,
    /// Quem envia deixou de mandar.
    #[serde(rename = "calou")]
    WentSilent,
    /// Outra falha de quem recebe.
    #[serde(rename = "interno")]
    Internal,
    /// Quem envia foi revogado pela família de quem recebe.
    #[serde(rename = "revogado")]
    Revoked,
    /// Um convite para a família a um aparelho que já está numa.
    #[serde(rename = "ja_em_familia")]
    AlreadyInFamily,
    /// Um código que esta versão não conhece: veio de uma mais nova.
    #[serde(other)]
    #[serde(rename = "desconhecido")]
    UnknownCode,
}

/// O corpo de uma resposta de recusa: só o código. O pormenor fica em quem
/// recusa (pode ter caminhos e erros locais); um campo a mais, de uma versão
/// antiga ou nova, ignora-se.
#[derive(Debug, Serialize, Deserialize)]
pub struct RejectionBody {
    #[serde(rename = "codigo")]
    pub code: Rejection,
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
pub enum Purpose {
    /// Um administrador convida um aparelho para a família.
    Invitation,
    /// Dois membros trocam listas depois de uma transferência.
    Exchange,
}

/// Uma lista da família entregue por um aparelho, assinado pela identidade
/// dele, já decifrada (no fio vai como [`EncryptedList`]): o corpo de
/// `POST /familia/convite` e de `/familia/troca`, e a resposta da troca. A lista vale por si (cada ato é assinado); a assinatura
/// diz **quem** a entrega, para quem recebe saber se é de um membro.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeliveredList {
    /// A lista (`ListaTransporte` em JSON), tal como foi assinada.
    #[serde(rename = "lista")]
    pub list: String,
    #[serde(rename = "de")]
    pub from: PublicIdentity,
    #[serde(with = "sig")]
    #[serde(rename = "assinatura")]
    pub signature: [u8; 64],
    /// Num convite, a chave de administração de quem convida e a assinatura
    /// dela: prova que quem entrega administra a família (ver
    /// [`DeliveredList::inviter_key`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin: Option<AdminSignature>,
}

/// O que viaja: a [`DeliveredList`] com a lista cifrada para quem a recebe
/// (o envelope das transferências, domínio `pombo-lista-v1`). As assinaturas
/// são sobre a lista em claro: quem recebe decifra e depois confere. Um
/// impostor com a identidade pública de um membro recebe bytes que não abre.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncryptedList {
    #[serde(rename = "de")]
    pub from: PublicIdentity,
    pub envelope: Envelope,
    #[serde(with = "hexa")]
    #[serde(rename = "selada")]
    pub sealed: Vec<u8>,
    #[serde(with = "sig")]
    #[serde(rename = "assinatura")]
    pub signature: [u8; 64],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin: Option<AdminSignature>,
}

impl EncryptedList {
    /// Decifra com a chave de `eu`. `None` se não for para `eu`, ou se não
    /// abrir. Falta conferir as assinaturas (quem chama).
    pub fn open(self, me: &pombo_correio_core::identity::Identity) -> Option<DeliveredList> {
        let key = self.envelope.open(me).ok()?;
        let list = String::from_utf8(pombo_correio_core::crypto::open_list(&key, &self.sealed).ok()?).ok()?;
        Some(DeliveredList { list, from: self.from, signature: self.signature, admin: self.admin })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdminSignature {
    #[serde(with = "sig")]
    #[serde(rename = "chave")]
    pub key: [u8; 32],
    #[serde(with = "sig")]
    #[serde(rename = "assinatura")]
    pub signature: [u8; 64],
}

fn admin_message(list: &str, from: &PublicIdentity, to: &PublicIdentity) -> Vec<u8> {
    let mut m = b"pombo-convite-admin-v1\0".to_vec();
    m.extend_from_slice(&to.fingerprint());
    m.extend_from_slice(&from.fingerprint());
    m.extend_from_slice(list.as_bytes());
    m
}

fn list_message(purpose: Purpose, list: &str, to: &PublicIdentity) -> Vec<u8> {
    let mut m = match purpose {
        Purpose::Invitation => b"pombo-convite-v1\0".to_vec(),
        Purpose::Exchange => b"pombo-troca-v1\0".to_vec(),
    };
    m.extend_from_slice(&to.fingerprint());
    m.extend_from_slice(list.as_bytes());
    m
}

impl DeliveredList {
    /// `eu` entrega `lista` a `para`.
    pub fn sign(me: &pombo_correio_core::identity::Identity, purpose: Purpose, list: String, to: &PublicIdentity) -> Self {
        let signature = me.sign(&list_message(purpose, &list, to));
        Self {
            list,
            from: me.public(),
            signature,
            admin: None,
        }
    }

    /// Um convite de `eu` para `para`, assinado também pela chave de
    /// administração de `eu`.
    pub fn invitation(
        me: &pombo_correio_core::identity::Identity,
        key: &pombo_correio_core::family::FamilyKey,
        list: String,
        to: &PublicIdentity,
    ) -> Self {
        let mut e = Self::sign(me, Purpose::Invitation, list, to);
        let signature = key.sign_message(&admin_message(&e.list, &e.from, to));
        e.admin = Some(AdminSignature {
            key: key.public(),
            signature,
        });
        e
    }

    /// Num convite para `eu` que confere, a chave de administração que o
    /// assinou. Falta ver se está em funções na lista (quem chama).
    pub fn inviter_key(&self, me: &PublicIdentity) -> Option<[u8; 32]> {
        let a = self.admin.as_ref()?;
        (self.verify(Purpose::Invitation, me)
            && pombo_correio_core::family::verify_message(
                &a.key,
                &admin_message(&self.list, &self.from, me),
                &a.signature,
            ))
        .then_some(a.key)
    }

    /// Cifra a lista para `para` (a quem já foi assinada), para ir no fio.
    pub fn encrypt(&self, to: &PublicIdentity) -> pombo_correio_core::Result<EncryptedList> {
        let key = pombo_correio_core::crypto::TransferKey::generate();
        Ok(EncryptedList {
            from: self.from.clone(),
            envelope: Envelope::seal(&key, to)?,
            sealed: pombo_correio_core::crypto::seal_list(&key, self.list.as_bytes()),
            signature: self.signature,
            admin: self.admin.clone(),
        })
    }

    /// Se `de` assinou esta lista para `eu`, com este propósito.
    pub fn verify(&self, purpose: Purpose, me: &PublicIdentity) -> bool {
        self.from.verify(&list_message(purpose, &self.list, me), &self.signature).is_ok()
    }
}

#[cfg(test)]
mod delivered_list_tests {
    use super::*;
    use pombo_correio_core::identity::Identity;

    #[test]
    fn only_verifies_for_whom_and_for_what() {
        let (a, n, other) = (Identity::generate("A"), Identity::generate("N"), Identity::generate("O"));
        let e = DeliveredList::sign(&a, Purpose::Invitation, "{}".into(), &n.public());
        assert!(e.verify(Purpose::Invitation, &n.public()));
        assert!(!e.verify(Purpose::Exchange, &n.public()), "um convite não serve de troca");
        assert!(!e.verify(Purpose::Invitation, &other.public()), "nem para outro aparelho");
        let mut touched = e.clone();
        touched.list = "{ }".into();
        assert!(!touched.verify(Purpose::Invitation, &n.public()));
        let mut other_from = e;
        other_from.from = other.public();
        assert!(!other_from.verify(Purpose::Invitation, &n.public()));
    }

    #[test]
    fn the_invitation_carries_the_admin_key() {
        use pombo_correio_core::family::FamilyKey;
        let (a, n, other) = (
            Identity::generate("A"),
            Identity::generate("N"),
            Identity::generate("O"),
        );
        let key = FamilyKey::generate();
        let c = DeliveredList::invitation(&a, &key, "{}".into(), &n.public());
        assert_eq!(c.inviter_key(&n.public()), Some(key.public()));
        assert_eq!(
            c.inviter_key(&other.public()),
            None,
            "para outro aparelho"
        );
        // Sem a assinatura da chave, ou com outra lista, não há convite.
        assert_eq!(
            DeliveredList::sign(&a, Purpose::Invitation, "{}".into(), &n.public())
                .inviter_key(&n.public()),
            None
        );
        let mut touched = c.clone();
        touched.list = "{ }".into();
        touched.signature = a.sign(&list_message(
            Purpose::Invitation,
            &touched.list,
            &n.public(),
        ));
        assert_eq!(
            touched.inviter_key(&n.public()),
            None,
            "a chave assinou outra lista"
        );
        // A chave de um não serve para a entrega de outro.
        let mut swapped = c;
        swapped.from = other.public();
        swapped.signature = other.sign(&list_message(
            Purpose::Invitation,
            &swapped.list,
            &n.public(),
        ));
        assert_eq!(swapped.inviter_key(&n.public()), None);
    }
}

/// Os dois lados de uma transferência.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Sending,
    Reception,
}

impl Side {
    pub fn other(self) -> Self {
        match self {
            Side::Sending => Side::Reception,
            Side::Reception => Side::Sending,
        }
    }
}

/// O que quem cancela assina: o lado de onde vem o aviso, a transferência e a
/// sessão. Com o lado, um aviso de um sentido não serve no outro.
fn cancellation_notice(from: Side, id: &str, session: &str) -> Vec<u8> {
    let mut m = b"pombo-cancelar-v1\0".to_vec();
    m.push(match from {
        Side::Sending => b'e',
        Side::Reception => b'r',
    });
    m.extend_from_slice(id.as_bytes());
    m.push(0);
    m.extend_from_slice(session.as_bytes());
    m
}

/// Assina o aviso de que `eu`, deste `lado`, cancela esta transferência.
pub fn sign_cancellation(me: &pombo_correio_core::identity::Identity, from: Side, id: &str, session: &str) -> Cancellation {
    Cancellation { signature: hex::encode(me.sign(&cancellation_notice(from, id, session))) }
}

/// O corpo de `POST /cancelar/{id}?sessao=…`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Cancellation {
    /// Ed25519, em hexadecimal.
    #[serde(rename = "assinatura")]
    pub signature: String,
}

impl Cancellation {
    /// Se foi `par`, do lado `de`, quem assinou o cancelamento desta
    /// transferência.
    pub fn verify(&self, par: &PublicIdentity, from: Side, id: &str, session: &str) -> bool {
        let Ok(Ok(signature)) = hex::decode(&self.signature).map(<[u8; 64]>::try_from) else {
            return false;
        };
        par.verify(&cancellation_notice(from, id, session), &signature).is_ok()
    }
}

#[cfg(test)]
mod encrypted_list_tests {
    use super::*;
    use pombo_correio_core::identity::Identity;

    /// Só o destinatário abre; no fio não vai nada da lista em claro (P3).
    #[test]
    fn only_the_recipient_opens_the_list() {
        let (a, n, impostor) = (Identity::generate("a"), Identity::generate("n"), Identity::generate("i"));
        let list = r#"{"raiz":"segredo-da-familia"}"#.to_string();
        let e = DeliveredList::sign(&a, Purpose::Exchange, list.clone(), &n.public());
        let wire = serde_json::to_string(&e.encrypt(&n.public()).unwrap()).unwrap();
        assert!(!wire.contains("segredo-da-familia"));
        let arrived: EncryptedList = serde_json::from_str(&wire).unwrap();
        assert!(arrived.clone().open(&impostor).is_none());
        let opened = arrived.open(&n).unwrap();
        assert_eq!(opened.list, list);
        assert!(opened.verify(Purpose::Exchange, &n.public()));
    }
}

#[cfg(test)]
mod cancellation_tests {
    use super::*;
    use pombo_correio_core::identity::Identity;

    #[test]
    fn only_verifies_who_signed_this_transfer_from_this_side() {
        let (me, other) = (Identity::generate("emissor"), Identity::generate("outro"));
        let notice = sign_cancellation(&me, Side::Sending, "raiz", "5e55");
        assert!(notice.verify(&me.public(), Side::Sending, "raiz", "5e55"));
        // Outro aparelho, outra transferência, outra sessão, o outro sentido.
        assert!(!notice.verify(&other.public(), Side::Sending, "raiz", "5e55"));
        assert!(!notice.verify(&me.public(), Side::Sending, "outra", "5e55"));
        assert!(!notice.verify(&me.public(), Side::Sending, "raiz", "5e56"));
        assert!(!notice.verify(&me.public(), Side::Reception, "raiz", "5e55"));
        // As fronteiras entre campos contam: «ab»+«c» não é «a»+«bc».
        let together = sign_cancellation(&me, Side::Sending, "ab", "c");
        assert!(!together.verify(&me.public(), Side::Sending, "a", "bc"));
        // Lixo não rebenta.
        assert!(!Cancellation { signature: "zz".into() }.verify(&me.public(), Side::Sending, "raiz", "5e55"));
    }
}

#[cfg(test)]
mod limit_tests {
    use super::*;
    use pombo_correio_core::{
        chunk::{CHUNK_SIZE, ChunkHash, MAX_CHUNKS, Manifest},
        crypto::{TransferKey, seal_manifest},
        identity::Identity,
    };

    /// O maior manifesto que o core aceita cabe na oferta, com folga para um
    /// nome de 255 bytes: os dois limites não se desalinham (CORE-9).
    #[test]
    fn an_offer_with_the_most_chunks_fits_the_limit() {
        // Bytes de três algarismos: o pior caso, se a forma for de números.
        let chunks: Vec<ChunkHash> = (0..MAX_CHUNKS)
            .map(|i| {
                let mut h = [200u8; 32];
                h[..4].copy_from_slice(&i.to_le_bytes());
                ChunkHash(h)
            })
            .collect();
        let mut manifest = Manifest::from_bytes("é".repeat(127) + "x", b"x");
        manifest.size = MAX_CHUNKS as u64 * CHUNK_SIZE as u64;
        manifest.chunks = chunks;
        manifest.root = pombo_correio_core::chunk::merkle_root(&manifest.chunks);
        manifest.validate().unwrap();
        assert_eq!(manifest.name.len(), 255);
        let me = Identity::generate("e");
        let key = TransferKey::generate();
        let sealed_manifest = seal_manifest(&key, &serde_json::to_vec(&manifest).unwrap());
        let offer = Offer {
            version: VERSION,
            from: me.public(),
            envelope: Envelope::seal(&key, &Identity::generate("d").public()).unwrap(),
            signature: me.sign(&sealed_manifest),
            sealed_manifest,
            reply_port: 53318,
        };
        let size = serde_json::to_vec(&offer).unwrap().len();
        assert!(size < OFFER_LIMIT, "a oferta tem {size} bytes; o limite é {OFFER_LIMIT}");
    }
}
