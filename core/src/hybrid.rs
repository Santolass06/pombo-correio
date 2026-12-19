#![expect(clippy::disallowed_types, reason = "the one module that holds the raw ML-DSA and Ed25519 keys; everything else signs and verifies through it")]

use ed25519_dalek::{Signer as _, SigningKey as EdSigning, VerifyingKey as EdVerifying};
use ml_dsa::{ExpandedSigningKey, MlDsa65, Seed, Signature as MlDsaSignature, VerifyingKey as MlDsaVerifying};
use sha2::{Digest, Sha512};
use zeroize::Zeroizing;

use crate::{Error, Result};

pub const PUBLIC_LEN: usize = 1984;
pub const SIGNATURE_LEN: usize = 3373;
pub const ALGORITHM: &str = "MLDSA65-Ed25519-SHA512";

const MLDSA_PUBLIC: usize = 1952;
const MLDSA_SIGNATURE: usize = 3309;
const PREFIX: &[u8; 32] = b"CompositeAlgorithmSignatures2025";
const LABEL: &[u8] = b"COMPSIG-MLDSA65-Ed25519-SHA512";
const MLDSA_SEED_CONTEXT: &str = "pombo-hybrid-v1 ML-DSA-65 seed";
const ED25519_SEED_CONTEXT: &str = "pombo-hybrid-v1 Ed25519 seed";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Domain {
    Offer,
    Cancellation,
    ExchangeRefusal,
    List,
    ListEnvelope,
    Invitation,
    InvitationAdmin,
    Exchange,
    FamilyEntry,
    Acceptance,
    RotatingKey,
    RelayAnswer,
    CollectorProof,
    RelayRoster,
}

impl Domain {
    pub const ALL: [Domain; 14] = [
        Domain::Offer,
        Domain::Cancellation,
        Domain::ExchangeRefusal,
        Domain::List,
        Domain::ListEnvelope,
        Domain::Invitation,
        Domain::InvitationAdmin,
        Domain::Exchange,
        Domain::FamilyEntry,
        Domain::Acceptance,
        Domain::RotatingKey,
        Domain::RelayAnswer,
        Domain::CollectorProof,
        Domain::RelayRoster,
    ];

    fn context(self) -> &'static [u8] {
        match self {
            Domain::Offer => b"pombo-offer-v3",
            Domain::Cancellation => b"pombo-cancel-v2",
            Domain::ExchangeRefusal => b"pombo-exchange-refusal-v2",
            Domain::List => b"pombo-list-v3",
            Domain::ListEnvelope => b"pombo-list-envelope-v1",
            Domain::Invitation => b"pombo-invitation-v2",
            Domain::InvitationAdmin => b"pombo-invitation-admin-v2",
            Domain::Exchange => b"pombo-exchange-v2",
            Domain::FamilyEntry => b"pombo-entry-v2",
            Domain::Acceptance => b"pombo-acceptance-v1",
            Domain::RotatingKey => b"pombo-rotating-key-v1",
            Domain::RelayAnswer => b"pombo-relay-answer-v1",
            Domain::CollectorProof => b"pombo-collector-proof-v1",
            Domain::RelayRoster => b"pombo-relay-roster-v1",
        }
    }
}

fn refused(why: &str) -> Error {
    Error::InvalidKey(format!("the signing key is not usable ({why})"))
}

fn representative(context: &[u8], message: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(PREFIX.len() + LABEL.len() + 1 + context.len() + 64);
    m.extend_from_slice(PREFIX);
    m.extend_from_slice(LABEL);
    m.push(u8::try_from(context.len()).expect("a signing context has at most 255 bytes"));
    m.extend_from_slice(context);
    m.extend_from_slice(&Sha512::digest(message));
    m
}

struct Parsed {
    bytes: [u8; PUBLIC_LEN],
    mldsa: MlDsaVerifying<MlDsa65>,
    ed: EdVerifying,
    hash: [u8; 32],
}

#[derive(Clone)]
pub struct HybridPublic(std::sync::Arc<Parsed>);

impl HybridPublic {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let bytes: [u8; PUBLIC_LEN] = bytes.try_into().map_err(|_| refused("wrong length"))?;
        if bytes[32..MLDSA_PUBLIC].iter().all(|&b| b == 0) {
            return Err(refused("an ML-DSA key with no high bits (no key generation makes one)"));
        }
        let encoded = ml_dsa::EncodedVerifyingKey::<MlDsa65>::try_from(&bytes[..MLDSA_PUBLIC]).expect("1952 bytes");
        let mldsa = MlDsaVerifying::<MlDsa65>::decode(&encoded);
        if mldsa.encode() != encoded {
            return Err(refused("non-canonical ML-DSA half"));
        }
        let ed_bytes: [u8; 32] = bytes[MLDSA_PUBLIC..].try_into().expect("the last 32 bytes");
        let ed = EdVerifying::from_bytes(&ed_bytes).map_err(|_| refused("invalid Ed25519 half"))?;
        if ed.is_weak() {
            return Err(refused("low-order Ed25519 half"));
        }
        let hash = blake3::derive_key("pombo-hybrid-public", &bytes[..]);
        Ok(Self(std::sync::Arc::new(Parsed { bytes, mldsa, ed, hash })))
    }

    pub fn bytes(&self) -> &[u8; PUBLIC_LEN] {
        &self.0.bytes
    }

    pub fn hash(&self) -> &[u8; 32] {
        &self.0.hash
    }

    pub fn verify(&self, domain: Domain, message: &[u8], signature: &HybridSignature) -> bool {
        self.verify_context(domain.context(), message, signature)
    }

    fn verify_context(&self, context: &[u8], message: &[u8], signature: &HybridSignature) -> bool {
        if context.len() > 255 {
            return false;
        }
        let (mldsa_part, ed_part) = signature.0.split_at(MLDSA_SIGNATURE);
        let encoded = ml_dsa::EncodedSignature::<MlDsa65>::try_from(mldsa_part).expect("3309 bytes");
        let Some(mldsa_signature) = MlDsaSignature::<MlDsa65>::decode(&encoded) else {
            return false;
        };
        let ed_signature = ed25519_dalek::Signature::from_bytes(ed_part.try_into().expect("64 bytes"));
        let m = representative(context, message);
        self.0.mldsa.verify_with_context(&m, LABEL, &mldsa_signature) && self.0.ed.verify_strict(&m, &ed_signature).is_ok()
    }
}

impl PartialEq for HybridPublic {
    fn eq(&self, other: &Self) -> bool {
        self.0.bytes == other.0.bytes
    }
}

impl Eq for HybridPublic {}

impl std::fmt::Debug for HybridPublic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "HybridPublic({})", hex::encode(&self.0.hash[..8]))
    }
}

impl serde::Serialize for HybridPublic {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        crate::b64::serialize(&self.0.bytes[..], s)
    }
}

impl<'de> serde::Deserialize<'de> for HybridPublic {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let bytes = crate::b64::deserialize_exact::<D, PUBLIC_LEN>(d)?;
        Self::parse(&bytes[..]).map_err(serde::de::Error::custom)
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct HybridSignature(Box<[u8; SIGNATURE_LEN]>);

impl HybridSignature {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        Ok(Self(Box::new(bytes.try_into().map_err(|_| Error::BadSignature)?)))
    }

    pub fn bytes(&self) -> &[u8; SIGNATURE_LEN] {
        &self.0
    }

    #[cfg(test)]
    pub(crate) fn damaged(&self) -> Self {
        let mut bytes = self.0.clone();
        bytes[0] ^= 1;
        Self(bytes)
    }
}

impl std::fmt::Debug for HybridSignature {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "HybridSignature({}…)", hex::encode(&self.0[..8]))
    }
}

impl serde::Serialize for HybridSignature {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        crate::b64::serialize(&self.0[..], s)
    }
}

impl<'de> serde::Deserialize<'de> for HybridSignature {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        Ok(Self(crate::b64::deserialize_exact::<D, SIGNATURE_LEN>(d)?))
    }
}

pub struct HybridSecret {
    mldsa: Box<ExpandedSigningKey<MlDsa65>>,
    ed: EdSigning,
    seed: Zeroizing<[u8; 32]>,
    public: HybridPublic,
}

impl HybridSecret {
    pub fn generate() -> Self {
        let mut seed = Zeroizing::new([0u8; 32]);
        getrandom::fill(seed.as_mut_slice()).expect("the system CSPRNG failed");
        Self::from_seed(&seed)
    }

    pub fn from_seed(seed: &[u8; 32]) -> Self {
        let mldsa_seed = Zeroizing::new(blake3::derive_key(MLDSA_SEED_CONTEXT, seed));
        let ed_seed = Zeroizing::new(blake3::derive_key(ED25519_SEED_CONTEXT, seed));
        Self::from_components(&mldsa_seed, &ed_seed, seed)
    }

    fn from_components(mldsa_seed: &[u8; 32], ed_seed: &[u8; 32], seed: &[u8; 32]) -> Self {
        let mldsa = Box::new(ExpandedSigningKey::<MlDsa65>::from_seed(&Seed::from(*mldsa_seed)));
        let ed = EdSigning::from_bytes(ed_seed);
        let mut bytes = Vec::with_capacity(PUBLIC_LEN);
        bytes.extend_from_slice(&mldsa.verifying_key().encode());
        bytes.extend_from_slice(ed.verifying_key().as_bytes());
        let public = HybridPublic::parse(&bytes).expect("a key made here is valid");
        Self { mldsa, ed, seed: Zeroizing::new(*seed), public }
    }

    pub fn seed(&self) -> &[u8; 32] {
        &self.seed
    }

    pub fn public(&self) -> &HybridPublic {
        &self.public
    }

    pub fn sign(&self, domain: Domain, message: &[u8]) -> HybridSignature {
        self.sign_context(domain.context(), message)
    }

    fn sign_context(&self, context: &[u8], message: &[u8]) -> HybridSignature {
        let m = representative(context, message);
        let mldsa = self
            .mldsa
            .sign_randomized(&m, LABEL, &mut getrandom::SysRng)
            .expect("the context is short and the system CSPRNG works");
        self.join(&mldsa, &m)
    }

    #[cfg(test)]
    fn sign_deterministic(&self, context: &[u8], message: &[u8]) -> HybridSignature {
        let m = representative(context, message);
        let mldsa = self.mldsa.sign_deterministic(&m, LABEL).expect("the context is short");
        self.join(&mldsa, &m)
    }

    fn join(&self, mldsa: &MlDsaSignature<MlDsa65>, m: &[u8]) -> HybridSignature {
        let mut bytes = Box::new([0u8; SIGNATURE_LEN]);
        bytes[..MLDSA_SIGNATURE].copy_from_slice(&mldsa.encode());
        bytes[MLDSA_SIGNATURE..].copy_from_slice(&self.ed.sign(m).to_bytes());
        HybridSignature(bytes)
    }
}

impl Clone for HybridSecret {
    fn clone(&self) -> Self {
        Self::from_seed(&self.seed)
    }
}

impl std::fmt::Debug for HybridSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HybridSecret(<redacted>)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;

    #[test]
    fn a_context_of_255_bytes_signs_and_a_longer_one_never_verifies() {
        let key = HybridSecret::generate();
        let longest = [7u8; 255];
        assert!(key.public().verify_context(&longest, b"m", &key.sign_context(&longest, b"m")));
        assert!(!key.public().verify_context(&[7u8; 256], b"m", &key.sign_context(&longest, b"m")));
    }

    #[test]
    fn keys_and_signatures_print_only_a_prefix() {
        let key = HybridSecret::generate();
        let signature = key.sign(Domain::Offer, b"m");
        assert_eq!(format!("{:?}", key.public()), format!("HybridPublic({})", hex::encode(&key.public().hash()[..8])));
        assert!(format!("{signature:?}").starts_with("HybridSignature("));
    }

    struct Rfc {
        m: Vec<u8>,
        ctx: Vec<u8>,
        pk: Vec<u8>,
        sk: Vec<u8>,
        s: Vec<u8>,
        s_with_context: Vec<u8>,
    }

    fn rfc() -> Rfc {
        let v: serde_json::Value =
            serde_json::from_str(include_str!("../tests/vectors/rfc10073-mldsa65-ed25519.json")).unwrap();
        assert_eq!(v["tcId"], "id-MLDSA65-Ed25519-SHA512");
        let field = |name: &str| STANDARD.decode(v[name].as_str().unwrap()).unwrap();
        Rfc { m: field("m"), ctx: field("ctx"), pk: field("pk"), sk: field("sk"), s: field("s"), s_with_context: field("sWithContext") }
    }

    fn rfc_secret(v: &Rfc) -> HybridSecret {
        HybridSecret::from_components(&v.sk[..32].try_into().unwrap(), &v.sk[32..].try_into().unwrap(), &[0; 32])
    }

    #[test]
    fn the_rfc_10073_vector_verifies_and_its_key_gives_its_public_key() {
        let v = rfc();
        let public = HybridPublic::parse(&v.pk).unwrap();
        assert!(public.verify_context(b"", &v.m, &HybridSignature::from_bytes(&v.s).unwrap()));
        assert!(public.verify_context(&v.ctx, &v.m, &HybridSignature::from_bytes(&v.s_with_context).unwrap()));
        assert!(!public.verify_context(b"", &v.m, &HybridSignature::from_bytes(&v.s_with_context).unwrap()));
        let secret = rfc_secret(&v);
        assert_eq!(secret.public(), &public);
        assert!(public.verify_context(&v.ctx, &v.m, &secret.sign_context(&v.ctx, &v.m)));
    }

    #[test]
    fn hedged_signatures_differ_and_deterministic_ones_repeat() {
        let secret = HybridSecret::from_seed(&[7; 32]);
        let (a, b) = (secret.sign_context(b"ctx", b"m"), secret.sign_context(b"ctx", b"m"));
        assert_ne!(a, b);
        assert!(secret.public().verify_context(b"ctx", b"m", &a) && secret.public().verify_context(b"ctx", b"m", &b));
        assert_eq!(secret.sign_deterministic(b"ctx", b"m"), secret.sign_deterministic(b"ctx", b"m"));
    }

    #[test]
    fn a_damaged_signature_or_another_message_context_or_key_fails() {
        let secret = HybridSecret::from_seed(&[1; 32]);
        let public = secret.public();
        let good = secret.sign_context(b"ctx", b"message");
        assert!(public.verify_context(b"ctx", b"message", &good));
        assert!(!public.verify_context(b"ctx", b"messagf", &good));
        assert!(!public.verify_context(b"ctY", b"message", &good));
        assert!(!HybridSecret::from_seed(&[2; 32]).public().verify_context(b"ctx", b"message", &good));
        for at in [0, MLDSA_SIGNATURE / 2, MLDSA_SIGNATURE - 1, MLDSA_SIGNATURE, SIGNATURE_LEN - 1] {
            let mut bad = good.clone();
            bad.0[at] ^= 1;
            assert!(!public.verify_context(b"ctx", b"message", &bad), "byte {at} flipped");
        }
        let mut zeroed = good.clone();
        zeroed.0[MLDSA_SIGNATURE..].fill(0);
        assert!(!public.verify_context(b"ctx", b"message", &zeroed));
        let mut zeroed = good.clone();
        zeroed.0[..MLDSA_SIGNATURE].fill(0);
        assert!(!public.verify_context(b"ctx", b"message", &zeroed));
        assert!(HybridSignature::from_bytes(&good.0[..SIGNATURE_LEN - 1]).is_err());
        assert!(!public.verify_context(&[0; 256], b"message", &good));
    }

    #[test]
    fn a_half_from_another_key_fails() {
        let (me, other) = (HybridSecret::from_seed(&[3; 32]), HybridSecret::from_seed(&[4; 32]));
        let (mine, theirs) = (me.sign_context(b"c", b"m"), other.sign_context(b"c", b"m"));
        let mut mixed = mine.clone();
        mixed.0[MLDSA_SIGNATURE..].copy_from_slice(&theirs.0[MLDSA_SIGNATURE..]);
        assert!(!me.public().verify_context(b"c", b"m", &mixed));
        let mut mixed = mine;
        mixed.0[..MLDSA_SIGNATURE].copy_from_slice(&theirs.0[..MLDSA_SIGNATURE]);
        assert!(!me.public().verify_context(b"c", b"m", &mixed));
    }

    #[test]
    fn one_message_has_many_valid_signatures_so_nothing_may_key_on_signature_bytes() {
        let me = HybridSecret::from_seed(&[5; 32]);
        let (a, b) = (me.sign_context(b"c", b"m"), me.sign_context(b"c", b"m"));
        assert_ne!(a.0[..16], b.0[..16]);
        assert!(me.public().verify_context(b"c", b"m", &a) && me.public().verify_context(b"c", b"m", &b));
    }

    #[test]
    fn the_ml_dsa_half_alone_does_not_verify_as_plain_ml_dsa() {
        let me = HybridSecret::from_seed(&[6; 32]);
        let s = me.sign_context(b"c", b"m");
        let encoded = ml_dsa::EncodedSignature::<MlDsa65>::try_from(&s.0[..MLDSA_SIGNATURE]).unwrap();
        let alone = MlDsaSignature::<MlDsa65>::decode(&encoded).unwrap();
        assert!(!me.public.0.mldsa.verify_with_context(&representative(b"c", b"m"), b"", &alone));
        assert!(!me.public.0.mldsa.verify_with_context(b"m", b"", &alone));
    }

    #[test]
    fn one_seed_gives_two_unrelated_component_seeds_and_the_same_key_every_time() {
        let seed = [9; 32];
        let (a, b) = (HybridSecret::from_seed(&seed), HybridSecret::from_seed(&seed));
        assert_eq!(a.public(), b.public());
        let mldsa_seed = blake3::derive_key(MLDSA_SEED_CONTEXT, &seed);
        let ed_seed = blake3::derive_key(ED25519_SEED_CONTEXT, &seed);
        assert!(mldsa_seed != ed_seed && mldsa_seed != seed && ed_seed != seed);
        assert_eq!(a.ed.to_bytes(), ed_seed);
        assert_ne!(HybridSecret::from_seed(&[8; 32]).public(), a.public());
        assert_eq!(format!("{a:?}"), "HybridSecret(<redacted>)");
    }

    #[test]
    fn a_degenerate_mldsa_key_is_refused() {
        let good = HybridSecret::from_seed(&[10; 32]).public().bytes().to_vec();
        let mut no_high_bits = good.clone();
        no_high_bits[32..MLDSA_PUBLIC].fill(0);
        assert!(
            HybridPublic::parse(&no_high_bits).is_err(),
            "accepted an ML-DSA key with no high bits"
        );
        let mut zero_half = good;
        zero_half[..MLDSA_PUBLIC].fill(0);
        assert!(HybridPublic::parse(&zero_half).is_err(), "accepted an all-zero ML-DSA half");
    }

    #[test]
    fn a_public_key_of_the_wrong_length_or_a_weak_ed25519_half_is_refused() {
        let good = HybridSecret::from_seed(&[10; 32]).public().bytes().to_vec();
        assert!(HybridPublic::parse(&good[..PUBLIC_LEN - 1]).is_err());
        let mut weak = good.clone();
        weak[MLDSA_PUBLIC..].copy_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(HybridPublic::parse(&weak).is_err());
        let json = serde_json::to_string(&HybridPublic::parse(&good).unwrap()).unwrap();
        assert_eq!(serde_json::from_str::<HybridPublic>(&json).unwrap().bytes()[..], good[..]);
        assert!(serde_json::from_str::<HybridPublic>(&json.replacen('"', "\"A", 1)).is_err());
    }

    #[test]
    fn a_signature_counts_only_in_its_own_domain() {
        let me = HybridSecret::from_seed(&[11; 32]);
        let contexts: std::collections::HashSet<_> = Domain::ALL.iter().map(|d| d.context()).collect();
        assert_eq!(contexts.len(), Domain::ALL.len());
        for signed in Domain::ALL {
            let s = me.sign(signed, b"the same bytes");
            for checked in Domain::ALL {
                assert_eq!(me.public().verify(checked, b"the same bytes", &s), signed == checked, "{signed:?} as {checked:?}");
            }
        }
    }

    mod against_libcrux {
        use super::*;
        use libcrux_ml_dsa::ml_dsa_65;
        use proptest::prelude::*;

        proptest! {
            #![proptest_config(ProptestConfig::with_cases(32))]

            #[test]
            fn the_same_seed_gives_the_same_key_and_the_same_deterministic_signature(
                seed in any::<[u8; 32]>(), message in proptest::collection::vec(any::<u8>(), 0..300),
            ) {
                let ours = ExpandedSigningKey::<MlDsa65>::from_seed(&Seed::from(seed));
                let theirs = ml_dsa_65::generate_key_pair(seed);
                prop_assert_eq!(&ours.verifying_key().encode()[..], theirs.verification_key.as_slice());
                let a = ours.sign_deterministic(&message, LABEL).unwrap().encode();
                let b = ml_dsa_65::sign(&theirs.signing_key, &message, LABEL, [0; 32]).unwrap();
                prop_assert_eq!(&a[..], b.as_slice());
            }

            #[test]
            fn each_verifies_what_the_other_signs_with_randomness(
                seed in any::<[u8; 32]>(), randomness in any::<[u8; 32]>(), message in proptest::collection::vec(any::<u8>(), 0..300),
            ) {
                let ours = ExpandedSigningKey::<MlDsa65>::from_seed(&Seed::from(seed));
                let theirs = ml_dsa_65::generate_key_pair(seed);
                let signed = ml_dsa_65::sign(&theirs.signing_key, &message, LABEL, randomness).unwrap();
                let encoded = ml_dsa::EncodedSignature::<MlDsa65>::try_from(signed.as_slice()).unwrap();
                prop_assert!(ours.verifying_key().verify_with_context(&message, LABEL, &MlDsaSignature::decode(&encoded).unwrap()));
                let mine = ours.sign_randomized(&message, LABEL, &mut getrandom::SysRng).unwrap().encode();
                let mine = libcrux_ml_dsa::MLDSASignature::new(mine[..].try_into().unwrap());
                prop_assert!(ml_dsa_65::verify(&theirs.verification_key, &message, LABEL, &mine).is_ok());
            }
        }
    }
}
