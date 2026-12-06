use pombo_correio_core::{crypto::Envelope, identity::PublicIdentity};
use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 3;

pub const ROUTE_IDENTITY: &str = "/identity";
pub const ROUTE_TRANSFER: &str = "/transfer";
pub const ROUTE_CHUNKS: &str = "/transfer/{id}/chunks";
pub const ROUTE_CANCEL: &str = "/cancel/{id}";
pub const ROUTE_INVITATION: &str = "/family/invitation";
pub const ROUTE_EXCHANGE: &str = "/family/exchange";

pub fn route_for(route: &str, id: &str) -> String {
    route.replace("{id}", id)
}

pub const OFFER_LIMIT: usize = 64 << 20;

#[derive(Debug, Serialize, Deserialize)]
pub struct Offer {
    #[serde(default)]
    pub version: u32,
    pub from: PublicIdentity,
    pub envelope: Envelope,
    pub sealed_manifest: Vec<u8>,
    #[serde(with = "sig")]
    pub signature: [u8; 64],
    #[serde(default)]
    pub reply_port: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Acceptance {
    #[serde(default)]
    pub version: u32,
    pub id: String,
    pub have: u32,
    #[serde(default)]
    pub session: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rejection {
    DifferentVersion,
    InvalidSignature,
    NotForMe,
    InvalidManifest,
    NotYetAccepted,
    Busy,
    Full,
    Unknown,
    Cancelled,
    NotSaved,
    Changed,
    Mismatch,
    OutOfOrder,
    Dropped,
    WentSilent,
    Internal,
    Revoked,
    AlreadyInFamily,
    NotMember,
    #[serde(other)]
    UnknownCode,
}

impl Rejection {
    pub const ALL: [Rejection; 19] = [Rejection::DifferentVersion, Rejection::InvalidSignature, Rejection::NotForMe, Rejection::InvalidManifest, Rejection::NotYetAccepted, Rejection::Busy, Rejection::Full, Rejection::Unknown, Rejection::Cancelled, Rejection::NotSaved, Rejection::Changed, Rejection::Mismatch, Rejection::OutOfOrder, Rejection::Dropped, Rejection::WentSilent, Rejection::Internal, Rejection::Revoked, Rejection::AlreadyInFamily, Rejection::NotMember];

    pub const fn position(self) -> Option<usize> {
        Some(match self {
            Rejection::DifferentVersion => 0,
            Rejection::InvalidSignature => 1,
            Rejection::NotForMe => 2,
            Rejection::InvalidManifest => 3,
            Rejection::NotYetAccepted => 4,
            Rejection::Busy => 5,
            Rejection::Full => 6,
            Rejection::Unknown => 7,
            Rejection::Cancelled => 8,
            Rejection::NotSaved => 9,
            Rejection::Changed => 10,
            Rejection::Mismatch => 11,
            Rejection::OutOfOrder => 12,
            Rejection::Dropped => 13,
            Rejection::WentSilent => 14,
            Rejection::Internal => 15,
            Rejection::Revoked => 16,
            Rejection::AlreadyInFamily => 17,
            Rejection::NotMember => 18,
            Rejection::UnknownCode => return None,
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct RejectionBody {
    pub code: Rejection,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ExchangeRefusal {
    pub code: Rejection,
    #[serde(with = "sig")]
    pub signature: [u8; 64],
}

fn refusal_message(to: &PublicIdentity, sealed: &[u8]) -> Vec<u8> {
    let mut m = b"pombo-exchange-refusal-v1\0".to_vec();
    m.extend_from_slice(&to.fingerprint());
    m.extend_from_slice(sealed);
    m
}

impl ExchangeRefusal {
    pub fn sign(me: &pombo_correio_core::identity::Identity, to: &PublicIdentity, sealed: &[u8]) -> Self {
        Self { code: Rejection::NotMember, signature: me.sign(&refusal_message(to, sealed)) }
    }

    pub fn verify(&self, from: &PublicIdentity, me: &PublicIdentity, sealed: &[u8]) -> bool {
        self.code == Rejection::NotMember && from.verify(&refusal_message(me, sealed), &self.signature).is_ok()
    }
}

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

mod hexa {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&hex::encode(v))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        hex::decode(String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Invitation,
    Exchange,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeliveredList {
    pub list: String,
    pub from: PublicIdentity,
    #[serde(with = "sig")]
    pub signature: [u8; 64],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin: Option<AdminSignature>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncryptedList {
    pub from: PublicIdentity,
    pub envelope: Envelope,
    #[serde(with = "hexa")]
    pub sealed: Vec<u8>,
    #[serde(with = "sig")]
    pub signature: [u8; 64],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin: Option<AdminSignature>,
}

impl EncryptedList {
    pub fn open(self, me: &pombo_correio_core::identity::Identity) -> Option<DeliveredList> {
        let key = self.envelope.open(me).ok()?;
        let list = String::from_utf8(pombo_correio_core::crypto::open_list(&key, &self.sealed).ok()?).ok()?;
        Some(DeliveredList { list, from: self.from, signature: self.signature, admin: self.admin })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdminSignature {
    #[serde(with = "sig")]
    pub key: [u8; 32],
    #[serde(with = "sig")]
    pub signature: [u8; 64],
}

fn admin_message(list: &str, from: &PublicIdentity, to: &PublicIdentity) -> Vec<u8> {
    let mut m = b"pombo-invitation-admin-v1\0".to_vec();
    m.extend_from_slice(&to.fingerprint());
    m.extend_from_slice(&from.fingerprint());
    m.extend_from_slice(list.as_bytes());
    m
}

fn list_message(purpose: Purpose, list: &str, to: &PublicIdentity) -> Vec<u8> {
    let mut m = match purpose {
        Purpose::Invitation => b"pombo-invitation-v1\0".to_vec(),
        Purpose::Exchange => b"pombo-exchange-v1\0".to_vec(),
    };
    m.extend_from_slice(&to.fingerprint());
    m.extend_from_slice(list.as_bytes());
    m
}

impl DeliveredList {
    pub fn sign(me: &pombo_correio_core::identity::Identity, purpose: Purpose, list: String, to: &PublicIdentity) -> Self {
        let signature = me.sign(&list_message(purpose, &list, to));
        Self {
            list,
            from: me.public(),
            signature,
            admin: None,
        }
    }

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
        assert!(!e.verify(Purpose::Exchange, &n.public()), "an invitation does not serve as an exchange");
        assert!(!e.verify(Purpose::Invitation, &other.public()), "nor for another device");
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
            "for another device"
        );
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
            "the key signed another list"
        );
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

fn cancellation_notice(from: Side, id: &str, session: &str) -> Vec<u8> {
    let mut m = b"pombo-cancel-v1\0".to_vec();
    m.push(match from {
        Side::Sending => b's',
        Side::Reception => b'r',
    });
    m.extend_from_slice(id.as_bytes());
    m.push(0);
    m.extend_from_slice(session.as_bytes());
    m
}

pub fn sign_cancellation(me: &pombo_correio_core::identity::Identity, from: Side, id: &str, session: &str) -> Cancellation {
    Cancellation { signature: hex::encode(me.sign(&cancellation_notice(from, id, session))) }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Cancellation {
    pub signature: String,
}

impl Cancellation {
    pub fn verify(&self, peer: &PublicIdentity, from: Side, id: &str, session: &str) -> bool {
        let Ok(Ok(signature)) = hex::decode(&self.signature).map(<[u8; 64]>::try_from) else {
            return false;
        };
        peer.verify(&cancellation_notice(from, id, session), &signature).is_ok()
    }
}

#[cfg(test)]
mod encrypted_list_tests {
    use super::*;
    use pombo_correio_core::identity::Identity;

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
        assert!(!notice.verify(&other.public(), Side::Sending, "raiz", "5e55"));
        assert!(!notice.verify(&me.public(), Side::Sending, "outra", "5e55"));
        assert!(!notice.verify(&me.public(), Side::Sending, "raiz", "5e56"));
        assert!(!notice.verify(&me.public(), Side::Reception, "raiz", "5e55"));
        let together = sign_cancellation(&me, Side::Sending, "ab", "c");
        assert!(!together.verify(&me.public(), Side::Sending, "a", "bc"));
        assert!(!Cancellation { signature: "zz".into() }.verify(&me.public(), Side::Sending, "raiz", "5e55"));
    }
}

#[cfg(test)]
mod rejection_tests {
    use super::*;

    #[test]
    fn all_holds_every_code_once_in_its_place() {
        for (i, r) in Rejection::ALL.iter().enumerate() {
            assert_eq!(r.position(), Some(i), "{r:?} out of place in Rejection::ALL");
        }
    }
}

#[cfg(test)]
mod refusal_tests {
    use super::*;
    use pombo_correio_core::identity::Identity;

    #[test]
    fn a_refusal_counts_only_for_its_recipient_and_its_request() {
        let (member, me, other) = (Identity::generate("membro"), Identity::generate("eu"), Identity::generate("outro"));
        let refusal = ExchangeRefusal::sign(&member, &me.public(), b"pedido");
        assert!(refusal.verify(&member.public(), &me.public(), b"pedido"));
        assert!(!refusal.verify(&other.public(), &me.public(), b"pedido"), "another signer");
        assert!(!refusal.verify(&member.public(), &other.public(), b"pedido"), "replayed to another device");
        assert!(!refusal.verify(&member.public(), &me.public(), b"outro pedido"), "replayed to another request");
        let mut bare = me.public().fingerprint().to_vec();
        bare.extend_from_slice(b"pedido");
        let without_domain = ExchangeRefusal { code: Rejection::NotMember, signature: member.sign(&bare) };
        assert!(!without_domain.verify(&member.public(), &me.public(), b"pedido"), "a signature made for something else");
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

    #[test]
    fn an_offer_with_the_most_chunks_fits_the_limit() {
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
        assert!(size < OFFER_LIMIT, "the offer has {size} bytes; the limit is {OFFER_LIMIT}");
    }
}
