use pombo_correio_core::{
    crypto::{Context, Envelope, TransferKey, open_manifest, seal_manifest},
    hybrid::{Domain, HybridPublic, HybridSignature, SIGNATURE_LEN},
    identity::{Identity, PublicIdentity},
    xwing::XWingPublic,
};
use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 7;

const FIRST_INSTALLED: u32 = 7;
pub const SPOKEN: Versions = Versions { oldest: FIRST_INSTALLED, newest: VERSION };
const _: () = assert!(VERSION == FIRST_INSTALLED || SPOKEN.oldest < VERSION, "a new protocol still speaks the one before it: people do not update every device at once");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Versions {
    pub oldest: u32,
    pub newest: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Behind {
    Neither,
    Them,
    Us,
}

impl Versions {
    pub fn behind(self, theirs: Self) -> Behind {
        if theirs.newest < self.oldest {
            Behind::Them
        } else if self.newest < theirs.oldest {
            Behind::Us
        } else {
            Behind::Neither
        }
    }
}

pub const ROUTE_VERSIONS: &str = "/versions";
pub const ROUTE_IDENTITY: &str = "/v7/identity";
pub const ROUTE_KEY: &str = "/v7/key";
pub const ROUTE_TRANSFER: &str = "/transfer";
pub const ROUTE_CHUNKS: &str = "/transfer/{session}/chunks";
pub const ROUTE_ANSWER: &str = "/transfer/{session}/answer";
pub const ROUTE_CANCEL: &str = "/cancel/{session}";
pub const ROUTE_INVITATION: &str = "/family/invitation";
pub const ROUTE_EXCHANGE: &str = "/family/exchange";

pub fn route_for(route: &str, id: &str) -> String {
    let path = route.replace("{id}", id).replace("{session}", id);
    debug_assert!(!path.contains('{'), "{route} has a field route_for does not fill");
    path
}

pub const OFFER_LIMIT: usize = 64 << 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Offer {
    #[serde(default)]
    pub version: u32,
    #[serde(with = "b64")]
    pub to: [u8; 32],
    #[serde(with = "b64")]
    pub nonce: [u8; 16],
    pub envelope: Envelope,
    #[serde(with = "pombo_correio_core::b64::vec")]
    pub sealed: Vec<u8>,
    #[serde(default)]
    pub reply_port: u16,
}

#[derive(Debug, Clone)]
pub struct Opened {
    pub from: PublicIdentity,
    pub manifest: Vec<u8>,
}

fn sender_and_manifest(from: &PublicIdentity, signature: &HybridSignature, manifest: &[u8]) -> Vec<u8> {
    let who = serde_json::to_vec(from).expect("an identity always serializes");
    let mut inner = u32::try_from(who.len()).expect("an identity is small").to_le_bytes().to_vec();
    inner.extend_from_slice(&who);
    inner.extend_from_slice(signature.bytes());
    inner.extend_from_slice(manifest);
    inner
}

fn split_sender(inner: &[u8]) -> Option<(PublicIdentity, HybridSignature, &[u8])> {
    let (len, rest) = inner.split_first_chunk::<4>()?;
    let len = usize::try_from(u32::from_le_bytes(*len)).ok()?;
    let (who, rest) = rest.split_at_checked(len)?;
    let (signature, manifest) = rest.split_at_checked(SIGNATURE_LEN)?;
    Some((serde_json::from_slice(who).ok()?, HybridSignature::from_bytes(signature).ok()?, manifest))
}

impl Offer {
    pub fn signed(me: &Identity, key: &TransferKey, to: &XWingPublic, envelope: Envelope, manifest: &[u8], reply_port: u16) -> Self {
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).expect("the system CSPRNG failed");
        let mut offer = Self { version: VERSION, to: *to.hash(), nonce, envelope, sealed: Vec::new(), reply_port };
        let from = me.public();
        let signature = me.sign(Domain::Offer, &offer.message(&from.fingerprint(), to, manifest));
        offer.sealed = seal_manifest(key, &sender_and_manifest(&from, &signature, manifest));
        offer
    }

    pub fn session(&self) -> String {
        hex::encode(self.nonce)
    }

    fn message(&self, from: &[u8; 32], to: &XWingPublic, manifest: &[u8]) -> Vec<u8> {
        let mut m = self.version.to_le_bytes().to_vec();
        m.extend_from_slice(from);
        m.extend_from_slice(&self.nonce);
        m.extend_from_slice(&self.envelope.transcript(to, Context::File));
        m.extend_from_slice(&self.reply_port.to_le_bytes());
        m.extend_from_slice(&(manifest.len() as u64).to_le_bytes());
        m.extend_from_slice(manifest);
        m
    }

    pub fn is_for(&self, me: &XWingPublic) -> bool {
        &self.to == me.hash()
    }

    pub fn open(&self, key: &TransferKey, me: &XWingPublic) -> Option<Opened> {
        let inner = open_manifest(key, &self.sealed).ok()?;
        let (from, signature, manifest) = split_sender(&inner)?;
        from.verify(Domain::Offer, &self.message(&from.fingerprint(), me, manifest), &signature).ok()?;
        Some(Opened { from, manifest: manifest.to_vec() })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Acceptance {
    #[serde(default)]
    pub version: u32,
    pub have: u32,
    #[serde(default)]
    pub session: String,
    pub signature: HybridSignature,
}

fn acceptance_message(nonce: &[u8; 16], have: u32, session: &str) -> Vec<u8> {
    let mut m = VERSION.to_le_bytes().to_vec();
    m.extend_from_slice(nonce);
    m.extend_from_slice(&have.to_le_bytes());
    m.extend_from_slice(&(session.len() as u64).to_le_bytes());
    m.extend_from_slice(session.as_bytes());
    m
}

impl Acceptance {
    pub fn signed(me: &pombo_correio_core::identity::Identity, offer: &Offer, have: u32, session: String) -> Self {
        let signature = me.sign(Domain::Acceptance, &acceptance_message(&offer.nonce, have, &session));
        Self { version: VERSION, have, session, signature }
    }

    pub fn verify(&self, from: &PublicIdentity, offer: &Offer) -> bool {
        self.version == VERSION
            && from
                .verify(Domain::Acceptance, &acceptance_message(&offer.nonce, self.have, &self.session), &self.signature)
                .is_ok()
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
    NoSpace,
    Asking,
    Declined,
    Suspended,
    #[serde(other)]
    UnknownCode,
}

impl Rejection {
    pub const ALL: [Rejection; 23] = [Rejection::DifferentVersion, Rejection::InvalidSignature, Rejection::NotForMe, Rejection::InvalidManifest, Rejection::NotYetAccepted, Rejection::Busy, Rejection::Full, Rejection::Unknown, Rejection::Cancelled, Rejection::NotSaved, Rejection::Changed, Rejection::Mismatch, Rejection::OutOfOrder, Rejection::Dropped, Rejection::WentSilent, Rejection::Internal, Rejection::Revoked, Rejection::AlreadyInFamily, Rejection::NotMember, Rejection::NoSpace, Rejection::Asking, Rejection::Declined, Rejection::Suspended];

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
            Rejection::NoSpace => 19,
            Rejection::Asking => 20,
            Rejection::Declined => 21,
            Rejection::Suspended => 22,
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
    pub signature: HybridSignature,
}

fn refusal_message(to: &PublicIdentity, sealed: &[u8]) -> Vec<u8> {
    let mut m = to.fingerprint().to_vec();
    m.extend_from_slice(sealed);
    m
}

impl ExchangeRefusal {
    pub fn sign(me: &pombo_correio_core::identity::Identity, to: &PublicIdentity, sealed: &[u8]) -> Self {
        Self { code: Rejection::NotMember, signature: me.sign(Domain::ExchangeRefusal, &refusal_message(to, sealed)) }
    }

    pub fn verify(&self, from: &PublicIdentity, me: &PublicIdentity, sealed: &[u8]) -> bool {
        self.code == Rejection::NotMember && from.verify(Domain::ExchangeRefusal, &refusal_message(me, sealed), &self.signature).is_ok()
    }
}

use pombo_correio_core::b64::array as b64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Invitation,
    Exchange,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeliveredList {
    pub list: String,
    pub from: PublicIdentity,
    pub signature: HybridSignature,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin: Option<AdminSignature>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EncryptedList {
    #[serde(default)]
    pub version: u32,
    pub from: PublicIdentity,
    pub envelope: Envelope,
    #[serde(with = "pombo_correio_core::b64::vec")]
    pub sealed: Vec<u8>,
    pub signature: HybridSignature,
    pub envelope_signature: HybridSignature,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin: Option<AdminSignature>,
}

fn envelope_message(version: u32, from: &PublicIdentity, to: &XWingPublic, envelope: &Envelope, sealed: &[u8]) -> Vec<u8> {
    let mut m = version.to_le_bytes().to_vec();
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
        self.from.verify(Domain::ListEnvelope, &signed, &self.envelope_signature).ok()?;
        let key = self.envelope.open(me, Context::List).ok()?;
        let list = String::from_utf8(pombo_correio_core::crypto::open_list(&key, &self.sealed).ok()?).ok()?;
        Some(DeliveredList { list, from: self.from, signature: self.signature, admin: self.admin })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdminSignature {
    pub key: HybridPublic,
    pub signature: HybridSignature,
}

fn admin_message(list: &str, from: &PublicIdentity, to: &PublicIdentity) -> Vec<u8> {
    let mut m = to.fingerprint().to_vec();
    m.extend_from_slice(&from.fingerprint());
    m.extend_from_slice(list.as_bytes());
    m
}

impl Purpose {
    fn domain(self) -> Domain {
        match self {
            Purpose::Invitation => Domain::Invitation,
            Purpose::Exchange => Domain::Exchange,
        }
    }
}

fn list_message(list: &str, to: &PublicIdentity) -> Vec<u8> {
    let mut m = to.fingerprint().to_vec();
    m.extend_from_slice(list.as_bytes());
    m
}

impl DeliveredList {
    pub fn sign(me: &pombo_correio_core::identity::Identity, purpose: Purpose, list: String, to: &PublicIdentity) -> Self {
        let signature = me.sign(purpose.domain(), &list_message(&list, to));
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
        let signature = key.sign_message(Domain::InvitationAdmin, &admin_message(&e.list, &e.from, to));
        e.admin = Some(AdminSignature {
            key: key.public_key().clone(),
            signature,
        });
        e
    }

    pub fn inviter_key(&self, me: &PublicIdentity) -> Option<[u8; 32]> {
        let a = self.admin.as_ref()?;
        (self.verify(Purpose::Invitation, me)
            && a.key.verify(Domain::InvitationAdmin, &admin_message(&self.list, &self.from, me), &a.signature))
        .then_some(*a.key.hash())
    }

    pub fn encrypt(&self, me: &Identity, to: &PublicIdentity) -> EncryptedList {
        let key = pombo_correio_core::crypto::TransferKey::generate();
        let envelope = Envelope::seal(&key, to, Context::List);
        let sealed = pombo_correio_core::crypto::seal_list(&key, self.list.as_bytes());
        let envelope_signature = me.sign(Domain::ListEnvelope, &envelope_message(VERSION, &self.from, &to.encrypting, &envelope, &sealed));
        EncryptedList {
            version: VERSION,
            from: self.from.clone(),
            envelope,
            sealed,
            signature: self.signature.clone(),
            envelope_signature,
            admin: self.admin.clone(),
        }
    }

    pub fn verify(&self, purpose: Purpose, me: &PublicIdentity) -> bool {
        self.from.verify(purpose.domain(), &list_message(&self.list, me), &self.signature).is_ok()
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
        touched.signature = a.sign(Domain::Invitation, &list_message(&touched.list, &n.public()));
        assert_eq!(
            touched.inviter_key(&n.public()),
            None,
            "the key signed another list"
        );
        let mut swapped = c;
        swapped.from = other.public();
        swapped.signature = other.sign(Domain::Invitation, &list_message(&swapped.list, &n.public()));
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

fn cancellation_notice(from: Side, session: &str) -> Vec<u8> {
    let mut m = vec![match from {
        Side::Sending => b's',
        Side::Reception => b'r',
    }];
    m.extend_from_slice(session.as_bytes());
    m
}

pub fn sign_cancellation(me: &pombo_correio_core::identity::Identity, from: Side, session: &str) -> Cancellation {
    Cancellation { signature: me.sign(Domain::Cancellation, &cancellation_notice(from, session)) }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Cancellation {
    pub signature: HybridSignature,
}

impl Cancellation {
    pub fn verify(&self, peer: &PublicIdentity, from: Side, session: &str) -> bool {
        peer.verify(Domain::Cancellation, &cancellation_notice(from, session), &self.signature).is_ok()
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
        let elsewhere = DeliveredList::sign(&m, Purpose::Exchange, r#"{"root":"m"}"#.into(), &n.public()).encrypt(&m, &n.public());
        let mut repacked = good;
        (repacked.envelope, repacked.sealed) = (elsewhere.envelope, elsewhere.sealed);
        for bad in [swapped, resealed, wrapped, forged, older, repacked] {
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
        let notice = sign_cancellation(&me, Side::Sending, "5e55");
        assert!(notice.verify(&me.public(), Side::Sending, "5e55"));
        assert!(!notice.verify(&other.public(), Side::Sending, "5e55"));
        assert!(!notice.verify(&me.public(), Side::Sending, "5e56"));
        assert!(!notice.verify(&me.public(), Side::Reception, "5e55"));
        assert!(serde_json::from_str::<Cancellation>(r#"{"signature":"zz"}"#).is_err());
        let zero = HybridSignature::from_bytes(&[0; pombo_correio_core::hybrid::SIGNATURE_LEN]).unwrap();
        assert!(!Cancellation { signature: zero }.verify(&me.public(), Side::Sending, "5e55"));
    }
}

#[cfg(test)]
mod version_tests {
    use super::*;

    #[test]
    fn whoever_stops_short_of_the_others_oldest_version_is_behind() {
        let speaks = |oldest, newest| Versions { oldest, newest };
        let us = speaks(7, 8);
        assert_eq!([speaks(5, 6), speaks(6, 7), speaks(7, 8), speaks(8, 9), speaks(9, 9)].map(|them| us.behind(them)), [Behind::Them, Behind::Neither, Behind::Neither, Behind::Neither, Behind::Us]);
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
        let without_domain = ExchangeRefusal { code: Rejection::NotMember, signature: member.sign(Domain::Exchange, &bare) };
        assert!(!without_domain.verify(&member.public(), &me.public(), b"request"), "a signature made for something else");
    }
}

#[cfg(test)]
mod limit_tests {
    use super::*;
    use pombo_correio_core::{
        chunk::{ChunkHash, MAX_CHUNKS, MAX_SIZE, Manifest, chunk_size_for},
        crypto::TransferKey,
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
        manifest.size = MAX_SIZE;
        manifest.chunk_size = chunk_size_for(MAX_SIZE);
        manifest.chunks = chunks;
        manifest.root = pombo_correio_core::chunk::merkle_root(&manifest.chunks);
        manifest.validate().unwrap();
        assert_eq!(manifest.name.len(), 255);
        let me = Identity::generate("e");
        let key = TransferKey::generate();
        let to = Identity::generate("d").public();
        let envelope = Envelope::seal(&key, &to, Context::File);
        let offer = Offer::signed(&me, &key, &to.encrypting, envelope, &serde_json::to_vec(&manifest).unwrap(), 53318);
        let size = serde_json::to_vec(&offer).unwrap().len();
        assert!(size < OFFER_LIMIT, "the offer has {size} bytes; the limit is {OFFER_LIMIT}");
    }
}

#[cfg(test)]
mod offer_v7_tests {
    use super::*;

    const MANIFEST: &[u8] = b"{\"name\":\"report.pdf\"}";

    fn offer() -> (Identity, Identity, TransferKey, Offer) {
        let (me, to) = (Identity::generate("Green tablet of the sender"), Identity::generate("d"));
        let key = TransferKey::generate();
        let envelope = Envelope::seal(&key, &to.public(), Context::File);
        let offer = Offer::signed(&me, &key, &to.public().encrypting, envelope, MANIFEST, 53318);
        (me, to, key, offer)
    }

    #[test]
    fn the_receiver_learns_the_sender_and_the_manifest_only_on_opening() {
        let (me, to, key, offer) = offer();
        let opened = offer.open(&key, &to.public().encrypting).expect("the receiver could not open its offer");
        assert_eq!(opened.from, me.public());
        assert_eq!(opened.manifest, MANIFEST);
        let wire = serde_json::to_string(&offer).unwrap();
        for shown in [
            hex::encode(me.public().fingerprint()),
            pombo_correio_core::b64::encode(&me.public().fingerprint()),
            pombo_correio_core::b64::encode(me.public().verifying.bytes()),
            me.public().label,
        ] {
            assert!(!wire.contains(&shown), "the sender shows in the offer on the wire: {shown}");
        }
        assert!(offer.open(&TransferKey::generate(), &to.public().encrypting).is_none(), "another key opened the offer");
    }

    #[test]
    fn every_field_of_the_offer_is_signed() {
        let (me, to, key, good) = offer();
        let mine = to.public().encrypting;
        assert!(good.is_for(&mine) && good.open(&key, &mine).is_some());
        let mut changes: Vec<Offer> = Vec::new();
        let mut o = good.clone();
        o.version += 1;
        changes.push(o);
        let mut o = good.clone();
        o.nonce[0] ^= 1;
        changes.push(o);
        let mut o = good.clone();
        o.envelope = Envelope::seal(&key, &to.public(), Context::File);
        changes.push(o);
        let mut o = good.clone();
        o.reply_port += 1;
        changes.push(o);
        let mut o = good.clone();
        o.sealed.push(0);
        changes.push(o);
        let posing = Identity::generate("x");
        let mut o = good.clone();
        let inner = open_manifest(&key, &good.sealed).unwrap();
        let (_, signature, manifest) = split_sender(&inner).unwrap();
        o.sealed = seal_manifest(&key, &sender_and_manifest(&posing.public(), &signature, manifest));
        changes.push(o);
        let mut o = good;
        o.sealed = seal_manifest(&key, &sender_and_manifest(&me.public(), &signature, b"{\"name\":\"other.pdf\"}"));
        changes.push(o);
        for (i, bad) in changes.iter().enumerate() {
            assert!(bad.open(&key, &mine).is_none(), "change {i} still opened");
        }
    }

    #[test]
    fn an_offer_for_another_device_is_seen_before_any_opening() {
        let (_, _, key, offer) = offer();
        let other = Identity::generate("o").public().encrypting;
        assert!(!offer.is_for(&other));
        assert!(offer.open(&key, &other).is_none(), "the recipient key is in the signature too");
    }

    #[test]
    fn a_damaged_inside_is_refused_not_read_past_its_end() {
        let me = Identity::generate("e").public();
        let signature = HybridSignature::from_bytes(&[7; SIGNATURE_LEN]).unwrap();
        let whole = sender_and_manifest(&me, &signature, b"m");
        for cut in 0..whole.len() - 1 {
            assert!(split_sender(&whole[..cut]).is_none_or(|(_, _, m)| m.is_empty()), "a cut at {cut} read as whole");
        }
        let mut huge = whole;
        huge[..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(split_sender(&huge).is_none());
    }
}
