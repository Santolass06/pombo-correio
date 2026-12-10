use pombo_correio_core::{
    crypto::{Context, Envelope},
    identity::{Identity, PublicIdentity},
    xwing::XWingPublic,
};
use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 4;

pub const ROUTE_IDENTITY: &str = "/v4/identity";
pub const ROUTE_TRANSFER: &str = "/transfer";
pub const ROUTE_CHUNKS: &str = "/transfer/{id}/chunks";
pub const ROUTE_CANCEL: &str = "/cancel/{id}";
pub const ROUTE_INVITATION: &str = "/family/invitation";
pub const ROUTE_EXCHANGE: &str = "/family/exchange";

pub fn route_for(route: &str, id: &str) -> String {
    route.replace("{id}", id)
}

pub const OFFER_LIMIT: usize = 64 << 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Offer {
    #[serde(default)]
    pub version: u32,
    pub from: PublicIdentity,
    #[serde(with = "sig")]
    pub to: [u8; 32],
    pub envelope: Envelope,
    pub sealed_manifest: Vec<u8>,
    #[serde(with = "sig")]
    pub signature: [u8; 64],
    #[serde(default)]
    pub reply_port: u16,
}

impl Offer {
    pub fn signed(me: &Identity, to: &XWingPublic, envelope: Envelope, sealed_manifest: Vec<u8>, reply_port: u16) -> Self {
        let mut offer = Self {
            version: VERSION,
            from: me.public(),
            to: *to.hash(),
            envelope,
            sealed_manifest,
            signature: [0; 64],
            reply_port,
        };
        offer.signature = me.sign(&offer.message(to));
        offer
    }

    fn message(&self, to: &XWingPublic) -> Vec<u8> {
        let mut m = b"pombo-offer-v2\0".to_vec();
        m.extend_from_slice(&self.version.to_le_bytes());
        m.extend_from_slice(&self.from.fingerprint());
        m.extend_from_slice(&self.envelope.transcript(to, Context::File));
        m.extend_from_slice(&self.reply_port.to_le_bytes());
        m.extend_from_slice(&(self.sealed_manifest.len() as u64).to_le_bytes());
        m.extend_from_slice(&self.sealed_manifest);
        m
    }

    pub fn is_for(&self, me: &XWingPublic) -> bool {
        &self.to == me.hash()
    }

    pub fn verify(&self, me: &XWingPublic) -> bool {
        self.from.verify(&self.message(me), &self.signature).is_ok()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Acceptance {
    #[serde(default)]
    pub version: u32,
    pub id: String,
    pub have: u32,
    #[serde(default)]
    pub session: String,
    #[serde(with = "sig")]
    pub signature: [u8; 64],
}

fn acceptance_message(offer: &Offer, id: &str, have: u32, session: &str) -> Vec<u8> {
    let mut m = b"pombo-acceptance-v1\0".to_vec();
    m.extend_from_slice(&VERSION.to_le_bytes());
    m.extend_from_slice(&offer.signature);
    m.extend_from_slice(&(id.len() as u64).to_le_bytes());
    m.extend_from_slice(id.as_bytes());
    m.extend_from_slice(&have.to_le_bytes());
    m.extend_from_slice(&(session.len() as u64).to_le_bytes());
    m.extend_from_slice(session.as_bytes());
    m
}

impl Acceptance {
    pub fn signed(me: &Identity, offer: &Offer, id: String, have: u32, session: String) -> Self {
        let signature = me.sign(&acceptance_message(offer, &id, have, &session));
        Self { version: VERSION, id, have, session, signature }
    }

    pub fn verify(&self, from: &PublicIdentity, offer: &Offer) -> bool {
        self.version == VERSION && from.verify(&acceptance_message(offer, &self.id, self.have, &self.session), &self.signature).is_ok()
    }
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
            .map_err(|_| serde::de::Error::custom(format!("does not have {N} bytes")))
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
    #[serde(default)]
    pub version: u32,
    pub from: PublicIdentity,
    pub envelope: Envelope,
    #[serde(with = "hexa")]
    pub sealed: Vec<u8>,
    #[serde(with = "sig")]
    pub signature: [u8; 64],
    #[serde(with = "sig")]
    pub envelope_signature: [u8; 64],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin: Option<AdminSignature>,
}

fn envelope_message(version: u32, from: &PublicIdentity, to: &XWingPublic, envelope: &Envelope, sealed: &[u8]) -> Vec<u8> {
    let mut m = b"pombo-list-v2\0".to_vec();
    m.extend_from_slice(&version.to_le_bytes());
    m.extend_from_slice(&from.fingerprint());
    m.extend_from_slice(&envelope.transcript(to, Context::List));
    m.extend_from_slice(&(sealed.len() as u64).to_le_bytes());
    m.extend_from_slice(sealed);
    m
}

impl EncryptedList {
    pub fn open(self, me: &Identity) -> Option<DeliveredList> {
        if self.version != VERSION {
            return None;
        }
        let signed = envelope_message(self.version, &self.from, me.encrypting(), &self.envelope, &self.sealed);
        self.from.verify(&signed, &self.envelope_signature).ok()?;
        let key = self.envelope.open(me, Context::List).ok()?;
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

    pub fn encrypt(&self, me: &Identity, to: &PublicIdentity) -> EncryptedList {
        let key = pombo_correio_core::crypto::TransferKey::generate();
        let envelope = Envelope::seal(&key, to, Context::List);
        let sealed = pombo_correio_core::crypto::seal_list(&key, self.list.as_bytes());
        let envelope_signature = me.sign(&envelope_message(VERSION, &self.from, &to.encrypting, &envelope, &sealed));
        EncryptedList {
            version: VERSION,
            from: self.from.clone(),
            envelope,
            sealed,
            signature: self.signature,
            envelope_signature,
            admin: self.admin.clone(),
        }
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
        let list = r#"{"root":"family-secret"}"#.to_string();
        let e = DeliveredList::sign(&a, Purpose::Exchange, list.clone(), &n.public());
        let wire = serde_json::to_string(&e.encrypt(&a, &n.public())).unwrap();
        assert!(!wire.contains("family-secret"));
        let arrived: EncryptedList = serde_json::from_str(&wire).unwrap();
        assert!(arrived.clone().open(&impostor).is_none());
        let opened = arrived.open(&n).unwrap();
        assert_eq!(opened.list, list);
        assert!(opened.verify(Purpose::Exchange, &n.public()));
    }

    #[test]
    fn the_envelope_of_the_list_is_signed_by_the_sender() {
        let (a, n, m) = (Identity::generate("a"), Identity::generate("n"), Identity::generate("m"));
        let e = DeliveredList::sign(&a, Purpose::Exchange, "{}".into(), &n.public());
        let good = e.encrypt(&a, &n.public());
        assert!(good.clone().open(&n).is_some());
        let mut swapped = good.clone();
        swapped.envelope = e.encrypt(&m, &n.public()).envelope;
        let mut resealed = good.clone();
        resealed.sealed.push(0);
        let mut wrapped = good.clone();
        wrapped.envelope.nonce[0] ^= 1;
        let forged = e.encrypt(&m, &n.public());
        let mut older = good.clone();
        older.version -= 1;
        for bad in [swapped, resealed, wrapped, forged, older] {
            assert!(bad.open(&n).is_none());
        }
    }
}

#[cfg(test)]
mod cancellation_tests {
    use super::*;
    use pombo_correio_core::identity::Identity;

    #[test]
    fn only_verifies_who_signed_this_transfer_from_this_side() {
        let (me, other) = (Identity::generate("sender"), Identity::generate("other"));
        let notice = sign_cancellation(&me, Side::Sending, "root", "5e55");
        assert!(notice.verify(&me.public(), Side::Sending, "root", "5e55"));
        assert!(!notice.verify(&other.public(), Side::Sending, "root", "5e55"));
        assert!(!notice.verify(&me.public(), Side::Sending, "another", "5e55"));
        assert!(!notice.verify(&me.public(), Side::Sending, "root", "5e56"));
        assert!(!notice.verify(&me.public(), Side::Reception, "root", "5e55"));
        let together = sign_cancellation(&me, Side::Sending, "ab", "c");
        assert!(!together.verify(&me.public(), Side::Sending, "a", "bc"));
        assert!(!Cancellation { signature: "zz".into() }.verify(&me.public(), Side::Sending, "root", "5e55"));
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
        let (member, me, other) = (Identity::generate("member"), Identity::generate("me"), Identity::generate("other"));
        let refusal = ExchangeRefusal::sign(&member, &me.public(), b"request");
        assert!(refusal.verify(&member.public(), &me.public(), b"request"));
        assert!(!refusal.verify(&other.public(), &me.public(), b"request"), "another signer");
        assert!(!refusal.verify(&member.public(), &other.public(), b"request"), "replayed to another device");
        assert!(!refusal.verify(&member.public(), &me.public(), b"another request"), "replayed to another request");
        let mut bare = me.public().fingerprint().to_vec();
        bare.extend_from_slice(b"request");
        let without_domain = ExchangeRefusal { code: Rejection::NotMember, signature: member.sign(&bare) };
        assert!(!without_domain.verify(&member.public(), &me.public(), b"request"), "a signature made for something else");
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
        let to = Identity::generate("d").public();
        let envelope = Envelope::seal(&key, &to, Context::File);
        let offer = Offer::signed(&me, &to.encrypting, envelope, sealed_manifest, 53318);
        let size = serde_json::to_vec(&offer).unwrap().len();
        assert!(size < OFFER_LIMIT, "the offer has {size} bytes; the limit is {OFFER_LIMIT}");
    }
}

#[cfg(test)]
mod offer_v2_tests {
    use super::*;
    use pombo_correio_core::crypto::TransferKey;

    fn offer() -> (Identity, Identity, Offer) {
        let (me, to) = (Identity::generate("e"), Identity::generate("d"));
        let envelope = Envelope::seal(&TransferKey::generate(), &to.public(), Context::File);
        let offer = Offer::signed(&me, &to.public().encrypting, envelope, b"sealed manifest".to_vec(), 53318);
        (me, to, offer)
    }

    #[test]
    fn every_field_of_the_offer_is_signed() {
        let (_, to, good) = offer();
        let mine = to.public().encrypting;
        assert!(good.is_for(&mine) && good.verify(&mine));
        let mut changes: Vec<Offer> = Vec::new();
        let mut o = good.clone();
        o.version += 1;
        changes.push(o);
        let mut o = good.clone();
        o.from = Identity::generate("x").public();
        changes.push(o);
        let mut o = good.clone();
        o.envelope = Envelope::seal(&TransferKey::generate(), &to.public(), Context::File);
        changes.push(o);
        let mut o = good.clone();
        o.envelope.nonce[0] ^= 1;
        changes.push(o);
        let mut o = good.clone();
        o.envelope.sealed[0] ^= 1;
        changes.push(o);
        let mut o = good.clone();
        o.sealed_manifest.push(0);
        changes.push(o);
        let mut o = good.clone();
        o.reply_port += 1;
        changes.push(o);
        for (i, bad) in changes.iter().enumerate() {
            assert!(!bad.verify(&mine), "change {i} still verified");
        }
    }

    #[test]
    fn an_offer_for_another_device_is_seen_before_any_opening() {
        let (_, _, offer) = offer();
        let other = Identity::generate("o").public().encrypting;
        assert!(!offer.is_for(&other));
        assert!(!offer.verify(&other), "the recipient key is in the signature too");
    }
}
