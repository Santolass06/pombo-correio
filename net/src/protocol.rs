//! Types that cross the network.
//!
//! The model is always the same, whether the other side is a device on the
//! LAN, over Tailscale, or the home relay: the receiver exposes a server, the
//! sender pushes. Keeping a single direction avoids two server
//! implementations.

use pombo_correio_core::{crypto::Envelope, identity::PublicIdentity};
use serde::{Deserialize, Serialize};

/// Wire format version. Changes whenever the two sides stop understanding
/// each other; different versions reject each other with a message instead
/// of failing midway. 1 was used by work that was discarded; 2 had Portuguese
/// names on the wire (until S7b).
pub const VERSION: u32 = 3;

/// The receiver's routes, shared by the server and its clients. `{id}` is the
/// transfer.
pub const ROUTE_IDENTITY: &str = "/identity";
pub const ROUTE_TRANSFER: &str = "/transfer";
pub const ROUTE_CHUNKS: &str = "/transfer/{id}/chunks";
pub const ROUTE_CANCEL: &str = "/cancel/{id}";
pub const ROUTE_INVITATION: &str = "/family/invitation";
pub const ROUTE_EXCHANGE: &str = "/family/exchange";

/// A route with the transfer filled in.
pub fn route_for(route: &str, id: &str) -> String {
    route.replace("{id}", id)
}

/// Largest offer request accepted. The manifest carries one hash per MiB and
/// travels as JSON (about 400 bytes per MiB of file), so 64 MiB is enough for
/// files over 100 GiB.
pub const OFFER_LIMIT: usize = 64 << 20;

/// Transfer proposal: the envelope with the key, and the sealed manifest.
///
/// The manifest is sealed because it carries the file name. The envelope goes
/// in the clear: it is the wrapped key and only the recipient can open it.
#[derive(Debug, Serialize, Deserialize)]
pub struct Offer {
    /// Absent in an old app, and then it counts as zero.
    #[serde(default)]
    pub version: u32,
    pub from: PublicIdentity,
    pub envelope: Envelope,
    pub sealed_manifest: Vec<u8>,
    /// Sender's signature over the sealed manifest.
    #[serde(with = "sig")]
    pub signature: [u8; 64],
    /// Port of the sender's server, so the receiver can notify it of a
    /// cancellation. Zero if it has no server (the CLI sending), and then no
    /// notice is sent; no harm, the CLI is interrupted with Ctrl+C.
    #[serde(default)]
    pub reply_port: u16,
}

/// Reply to an offer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Acceptance {
    #[serde(default)]
    pub version: u32,
    /// Identifies the transfer. It is the Merkle root in hexadecimal, so two
    /// attempts of the same file find the same half-done work.
    pub id: String,
    /// Chunks the receiver already has verified. Zero in a new transfer.
    pub have: u32,
    /// Tells this offer apart from another of the same file; it goes with the
    /// chunk upload. Empty when there are no chunks left to send.
    #[serde(default)]
    pub session: String,
}

/// Why the receiver rejected. Travels as a code, not as text, so each side
/// shows it in its own language (see [`crate::texts`]).
///
/// Names on the wire are forever: a new code is added; an old one never
/// changes name or meaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rejection {
    /// The two sides speak different versions of the format.
    DifferentVersion,
    InvalidSignature,
    /// The envelope does not open with the receiver's key.
    NotForMe,
    InvalidManifest,
    /// The receiver has not accepted the sender yet.
    NotYetAccepted,
    /// The same file is already being received on another connection.
    Busy,
    /// Too many transfers running.
    Full,
    /// Chunks for a transfer that is not waiting for them.
    Unknown,
    /// The receiver cancelled.
    Cancelled,
    /// The receiver could not save.
    NotSaved,
    /// What had already arrived changed on disk in the meantime.
    Changed,
    /// A chunk arrived that does not check out.
    Mismatch,
    /// The chunks did not start where the receiver expected.
    OutOfOrder,
    /// The connection dropped midway.
    Dropped,
    /// The sender stopped sending.
    WentSilent,
    /// Another failure on the receiver's side.
    Internal,
    /// The sender was revoked by the receiver's family.
    Revoked,
    /// A family invitation to a device that is already in one.
    AlreadyInFamily,
    /// A family exchange from a device that is not a member in the
    /// receiver's view. Goes signed ([`ExchangeRefusal`]).
    NotMember,
    /// A code this version does not know: it came from a newer one.
    #[serde(other)]
    UnknownCode,
}

/// The body of a rejection reply: just the code. The detail stays with the
/// rejecting side (it may contain paths and local errors); an extra field,
/// from an older or newer version, is ignored.
#[derive(Debug, Serialize, Deserialize)]
pub struct RejectionBody {
    pub code: Rejection,
}

/// The refusal of `POST /family/exchange` (403): "you are not a member in my
/// view". Signed by whoever refuses over the `sealed` the requester just sent:
/// the envelope carries a fresh ephemeral key each time, so a refusal cannot
/// be replayed, and nobody who merely copied a member's public identity can
/// make one. Only a verified refusal counts towards "no member recognizes this
/// device".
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

    /// Whether `from` refused `me`'s request whose list went as `sealed`.
    pub fn verify(&self, from: &PublicIdentity, me: &PublicIdentity, sealed: &[u8]) -> bool {
        self.code == Rejection::NotMember && from.verify(&refusal_message(me, sealed), &self.signature).is_ok()
    }
}

/// `serde` does not handle large arrays by default: hexadecimal at the
/// boundary (64-byte signatures, 32-byte keys).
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

/// Bytes in hexadecimal: the sealed list can be 16 MiB, and as JSON numbers
/// it would be four times that.
mod hexa {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(v: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&hex::encode(v))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        hex::decode(String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

/// What a signed list is for: the signature's domain, so one cannot serve
/// for another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// An admin invites a device to the family.
    Invitation,
    /// Two members exchange lists after a transfer.
    Exchange,
}

/// A family list delivered by a device, signed by its identity, already
/// decrypted (on the wire it goes as [`EncryptedList`]): the body of
/// `POST /family/invitation` and of `/family/exchange`, and the exchange's reply.
/// The list stands on its own (each entry is signed); the signature says
/// **who** delivers it, so the receiver knows whether it comes from a member.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeliveredList {
    /// The list (`Transport` as JSON), exactly as it was signed.
    pub list: String,
    pub from: PublicIdentity,
    #[serde(with = "sig")]
    pub signature: [u8; 64],
    /// In an invitation, the inviter's admin key and its signature: proves that
    /// whoever delivers it administers the family (see
    /// [`DeliveredList::inviter_key`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin: Option<AdminSignature>,
}

/// What travels: the [`DeliveredList`] with the list encrypted for its
/// recipient (the transfer envelope, domain `pombo-list-v1`). The
/// signatures are over the plaintext list: the recipient decrypts and then
/// verifies. An impostor with a member's public identity receives bytes it
/// cannot open.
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
    /// Decrypts with `me`'s key. `None` if it is not for `me`, or does not open.
    /// The signatures still have to be verified (by the caller).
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
    /// `me` delivers `list` to `to`.
    pub fn sign(me: &pombo_correio_core::identity::Identity, purpose: Purpose, list: String, to: &PublicIdentity) -> Self {
        let signature = me.sign(&list_message(purpose, &list, to));
        Self {
            list,
            from: me.public(),
            signature,
            admin: None,
        }
    }

    /// An invitation from `me` to `to`, also signed by `me`'s admin key.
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

    /// In an invitation for `me` that checks out, the admin key that signed it.
    /// Whether it is in office in the list is still to be checked (by the
    /// caller).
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

    /// Encrypts the list for `to` (whom it was already signed for), to go on the
    /// wire.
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

    /// Whether `from` signed this list for `me`, with this purpose.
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
        // Without the key's signature, or with another list, there is no
        // invitation.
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
        // One device's key does not work for another's delivery.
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

/// The two sides of a transfer.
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

/// What the canceller signs: the side the notice comes from, the transfer and
/// the session. With the side, a notice from one direction does not work in
/// the other.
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

/// Signs the notice that `me`, from this `side`, cancels this transfer.
pub fn sign_cancellation(me: &pombo_correio_core::identity::Identity, from: Side, id: &str, session: &str) -> Cancellation {
    Cancellation { signature: hex::encode(me.sign(&cancellation_notice(from, id, session))) }
}

/// The body of `POST /cancel/{id}?session=…`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Cancellation {
    /// Ed25519, in hexadecimal.
    pub signature: String,
}

impl Cancellation {
    /// Whether `peer`, on side `from`, signed the cancellation of this transfer.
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

    /// Only the recipient opens it; nothing of the list goes on the wire in the
    /// clear (P3).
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
        // Another device, another transfer, another session, the other direction.
        assert!(!notice.verify(&other.public(), Side::Sending, "raiz", "5e55"));
        assert!(!notice.verify(&me.public(), Side::Sending, "outra", "5e55"));
        assert!(!notice.verify(&me.public(), Side::Sending, "raiz", "5e56"));
        assert!(!notice.verify(&me.public(), Side::Reception, "raiz", "5e55"));
        // Field boundaries count: "ab"+"c" is not "a"+"bc".
        let together = sign_cancellation(&me, Side::Sending, "ab", "c");
        assert!(!together.verify(&me.public(), Side::Sending, "a", "bc"));
        // Garbage does not crash.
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

    /// The largest manifest the core accepts fits in the offer, with room for a
    /// 255-byte name: the two limits do not drift apart (CORE-9).
    #[test]
    fn an_offer_with_the_most_chunks_fits_the_limit() {
        // Three-digit bytes: the worst case, if the form is numbers.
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
