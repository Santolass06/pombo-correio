use x_wing::{
    Ciphertext, DecapsulationKeyRejectNonContrib, Decapsulator, Encapsulate, EncapsulationKey, KeyExport, SharedKey,
    TryDecapsulate,
};
use x25519_dalek::{PublicKey as XPublicKey, StaticSecret};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::{Error, Result};

pub const PUBLIC_LEN: usize = 1216;
pub const CIPHERTEXT_LEN: usize = 1120;
pub const KEM_ID: &str = "XWING-MLKEM768";

const X25519_AT: usize = PUBLIC_LEN - 32;

const P: [u8; 32] = [
    0xed, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f,
];

fn below_p(u: &[u8; 32]) -> bool {
    u.iter().rev().lt(P.iter().rev())
}

fn refused(why: &str) -> Error {
    Error::InvalidKey(format!("the X-Wing encryption key is not usable ({why})"))
}

#[derive(Clone)]
pub struct XWingPublic {
    bytes: Box<[u8; PUBLIC_LEN]>,
    key: EncapsulationKey,
    hash: [u8; 32],
}

impl XWingPublic {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        const MLKEM_VECTOR: usize = 3 * 384;
        let bytes: Box<[u8; PUBLIC_LEN]> = Box::new(bytes.try_into().map_err(|_| refused("wrong length"))?);
        let key = EncapsulationKey::try_from(&bytes[..]).map_err(|_| refused("invalid ML-KEM half"))?;
        if bytes[..MLKEM_VECTOR].iter().all(|&b| b == 0) {
            return Err(refused("an ML-KEM half no key generation makes (all zero)"));
        }
        let u: [u8; 32] = bytes[X25519_AT..].try_into().expect("the last 32 bytes");
        if !below_p(&u) {
            return Err(refused("non-canonical X25519"));
        }
        let probe = StaticSecret::random_from_rng(&mut rand::rng());
        if !probe.diffie_hellman(&XPublicKey::from(u)).was_contributory() {
            return Err(refused("low-order X25519"));
        }
        let hash = blake3::derive_key("pombo-xwing-public", &bytes[..]);
        Ok(Self { bytes, key, hash })
    }

    pub fn bytes(&self) -> &[u8; PUBLIC_LEN] {
        &self.bytes
    }

    pub fn hash(&self) -> &[u8; 32] {
        &self.hash
    }

    pub(crate) fn encapsulate(&self) -> (XWingCiphertext, Secret) {
        let (ct, shared) = self.key.encapsulate();
        (XWingCiphertext(Box::new(ciphertext_bytes(&ct))), Secret::from(shared))
    }

    #[cfg(test)]
    fn encapsulate_with<R: rand::rand_core::CryptoRng + ?Sized>(&self, rng: &mut R) -> ([u8; CIPHERTEXT_LEN], Secret) {
        let (ct, shared) = self.key.encapsulate_with_rng(rng);
        (ciphertext_bytes(&ct), Secret::from(shared))
    }
}

impl serde::Serialize for XWingPublic {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        crate::b64::serialize(&self.bytes[..], s)
    }
}

impl<'de> serde::Deserialize<'de> for XWingPublic {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let bytes = crate::b64::deserialize_exact::<D, PUBLIC_LEN>(d)?;
        Self::parse(&bytes[..]).map_err(serde::de::Error::custom)
    }
}

impl PartialEq for XWingPublic {
    fn eq(&self, other: &Self) -> bool {
        self.bytes == other.bytes
    }
}

impl Eq for XWingPublic {}

impl std::fmt::Debug for XWingPublic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "XWingPublic({})", hex::encode(&self.hash[..8]))
    }
}

fn ciphertext_bytes(ct: &Ciphertext) -> [u8; CIPHERTEXT_LEN] {
    ct.as_slice().try_into().expect("an X-Wing ciphertext has 1120 bytes")
}

#[derive(Clone, PartialEq, Eq)]
pub struct XWingCiphertext(Box<[u8; CIPHERTEXT_LEN]>);

impl XWingCiphertext {
    pub fn bytes(&self) -> &[u8; CIPHERTEXT_LEN] {
        &self.0
    }

    #[cfg(test)]
    pub(crate) fn bytes_mut(&mut self) -> &mut [u8; CIPHERTEXT_LEN] {
        &mut self.0
    }
}

impl std::fmt::Debug for XWingCiphertext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "XWingCiphertext({}…)", hex::encode(&self.0[..8]))
    }
}

impl serde::Serialize for XWingCiphertext {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        crate::b64::serialize(&self.0[..], s)
    }
}

impl<'de> serde::Deserialize<'de> for XWingCiphertext {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        Ok(Self(crate::b64::deserialize_exact::<D, CIPHERTEXT_LEN>(d)?))
    }
}

pub struct XWingSecret {
    key: DecapsulationKeyRejectNonContrib,
    seed: Zeroizing<[u8; 32]>,
    public: XWingPublic,
}

impl XWingSecret {
    pub fn generate() -> Self {
        let mut seed = Zeroizing::new([0u8; 32]);
        getrandom::fill(seed.as_mut_slice()).expect("the system CSPRNG failed");
        Self::from_seed(&seed).expect("a fresh key is valid")
    }

    pub fn from_seed(seed: &[u8; 32]) -> Result<Self> {
        let key = DecapsulationKeyRejectNonContrib::from(*seed);
        let public = XWingPublic::parse(key.encapsulation_key().to_bytes().as_slice())?;
        Ok(Self { key, seed: Zeroizing::new(*seed), public })
    }

    pub fn public(&self) -> &XWingPublic {
        &self.public
    }

    pub(crate) fn seed(&self) -> &[u8; 32] {
        &self.seed
    }

    pub(crate) fn decapsulate(&self, ciphertext: &XWingCiphertext) -> Result<Secret> {
        let ct = Ciphertext::try_from(&ciphertext.0[..]).map_err(|_| Error::Decrypt)?;
        self.key.try_decapsulate(&ct).map(Secret::from).map_err(|_| Error::Decrypt)
    }
}

impl Clone for XWingSecret {
    fn clone(&self) -> Self {
        Self::from_seed(&self.seed).expect("the seed already made this key")
    }
}

impl std::fmt::Debug for XWingSecret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("XWingSecret(<redacted>)")
    }
}

pub(crate) struct Secret([u8; 32]);

impl From<SharedKey> for Secret {
    fn from(mut shared: SharedKey) -> Self {
        let mut bytes = [0u8; 32];
        bytes.copy_from_slice(shared.as_slice());
        shared.as_mut_slice().zeroize();
        Self(bytes)
    }
}

impl Secret {
    pub(crate) fn bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl ZeroizeOnDrop for Secret {}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::rand_core::{TryCryptoRng, TryRng, utils};

    #[test]
    fn the_hashers_that_see_keys_wipe_their_state_on_drop() {
        fn wiped<T: ZeroizeOnDrop>() {}
        wiped::<shake::Shake256>();
        wiped::<sha3::Sha3_256>();
        wiped::<sha3::Sha3_512>();
        wiped::<sha2::Sha512>();
    }

    struct Replay(Vec<u8>);

    impl TryRng for Replay {
        type Error = std::convert::Infallible;

        fn try_next_u32(&mut self) -> std::result::Result<u32, Self::Error> {
            utils::next_word_via_fill(self)
        }

        fn try_next_u64(&mut self) -> std::result::Result<u64, Self::Error> {
            utils::next_word_via_fill(self)
        }

        fn try_fill_bytes(&mut self, dest: &mut [u8]) -> std::result::Result<(), Self::Error> {
            dest.copy_from_slice(&self.0[..dest.len()]);
            self.0.drain(..dest.len());
            Ok(())
        }
    }

    impl TryCryptoRng for Replay {}

    fn field(v: &serde_json::Value, name: &str) -> Vec<u8> {
        hex::decode(v[name].as_str().unwrap()).unwrap()
    }

    #[test]
    fn the_three_draft_11_vectors_pass() {
        let vectors: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("../tests/vectors/xwing-draft-11.json")).unwrap();
        assert_eq!(vectors.len(), 3);
        for v in &vectors {
            let seed: [u8; 32] = field(v, "seed").try_into().unwrap();
            let secret = XWingSecret::from_seed(&seed).unwrap();
            assert_eq!(secret.public().bytes()[..], field(v, "pk")[..], "public key");
            let (ct, shared) = secret.public().encapsulate_with(&mut Replay(field(v, "eseed")));
            assert_eq!(ct[..], field(v, "ct")[..], "ciphertext");
            let ct = XWingCiphertext(Box::new(ct));
            assert_eq!(shared.bytes()[..], field(v, "ss")[..], "sender's secret");
            assert_eq!(secret.decapsulate(&ct).unwrap().bytes()[..], field(v, "ss")[..], "receiver's secret");
        }
    }

    fn with_x25519(u: [u8; 32]) -> Vec<u8> {
        let mut bytes = XWingSecret::generate().public().bytes().to_vec();
        bytes[X25519_AT..].copy_from_slice(&u);
        bytes
    }

    #[test]
    fn a_public_key_with_a_weak_or_odd_x25519_half_is_refused() {
        assert!(XWingPublic::parse(&with_x25519([0; 32])).is_err(), "low order");
        let mut one = [0; 32];
        one[0] = 1;
        assert!(XWingPublic::parse(&with_x25519(one)).is_err(), "low order");
        let mut high = [9; 32];
        high[31] |= 0x80;
        assert!(XWingPublic::parse(&with_x25519(high)).is_err(), "bit 255");
        assert!(XWingPublic::parse(&with_x25519(P)).is_err(), "not below p");
        let mut p_plus_nine = P;
        p_plus_nine[0] += 9;
        assert!(XWingPublic::parse(&with_x25519(p_plus_nine)).is_err(), "9 written above p");
        let mut partly_zero = XWingSecret::generate().public().bytes().to_vec();
        partly_zero[..3 * 384 - 1].fill(0);
        assert!(XWingPublic::parse(&partly_zero).is_ok(), "only a wholly zero ML-KEM half is refused");
        let mut nine = [0; 32];
        nine[0] = 9;
        assert!(XWingPublic::parse(&with_x25519(nine)).is_ok());
        assert!(XWingPublic::parse(&[0; PUBLIC_LEN - 1]).is_err(), "length");
    }

    #[test]
    fn keys_and_ciphertexts_compare_by_their_bytes_and_print_only_a_prefix() {
        let (a, b) = (XWingSecret::generate(), XWingSecret::generate());
        assert_ne!(a.public(), b.public());
        assert_eq!(format!("{:?}", a.public()), format!("XWingPublic({})", hex::encode(&a.public().hash()[..8])));
        let (ct, _) = a.public().encapsulate();
        assert_eq!(format!("{ct:?}"), format!("XWingCiphertext({}…)", hex::encode(&ct.bytes()[..8])));
    }

    #[test]
    fn the_public_key_travels_as_base64url_and_is_checked_on_arrival() {
        let key = XWingSecret::generate().public().clone();
        let json = serde_json::to_string(&key).unwrap();
        assert_eq!(json.len(), (4 * PUBLIC_LEN).div_ceil(3) + 2);
        assert_eq!(serde_json::from_str::<XWingPublic>(&json).unwrap(), key);
        let short = format!("\"{}\"", &json[1..json.len() - 3]);
        assert!(serde_json::from_str::<XWingPublic>(&short).is_err(), "length");
        let weak = format!("\"{}\"", crate::b64::encode(&with_x25519([0; 32])));
        assert!(serde_json::from_str::<XWingPublic>(&weak).is_err(), "low order");
    }

    #[test]
    fn a_ciphertext_of_the_wrong_length_does_not_parse() {
        let (ct, _) = XWingSecret::generate().public().encapsulate();
        let json = serde_json::to_string(&ct).unwrap();
        assert_eq!(serde_json::from_str::<XWingCiphertext>(&json).unwrap(), ct);
        let short = format!("\"{}\"", &json[3..json.len() - 1]);
        assert!(serde_json::from_str::<XWingCiphertext>(&short).is_err());
        let long = format!("\"AAAA{}", &json[1..]);
        assert!(serde_json::from_str::<XWingCiphertext>(&long).is_err());
    }

    #[test]
    fn a_ciphertext_with_a_low_order_x25519_half_is_refused() {
        let secret = XWingSecret::generate();
        let (mut ct, _) = secret.public().encapsulate();
        ct.bytes_mut()[CIPHERTEXT_LEN - 32..].fill(0);
        assert!(secret.decapsulate(&ct).is_err());
    }

    #[test]
    fn another_key_gets_another_secret_and_secrets_do_not_print() {
        let (me, other) = (XWingSecret::generate(), XWingSecret::generate());
        let (ct, shared) = me.public().encapsulate();
        assert_eq!(me.decapsulate(&ct).unwrap().bytes(), shared.bytes());
        assert_ne!(other.decapsulate(&ct).unwrap().bytes(), shared.bytes(), "implicit rejection gives another key");
        assert_eq!(format!("{shared:?}"), "Secret(<redacted>)");
        assert_eq!(format!("{me:?}"), "XWingSecret(<redacted>)");
        fn wiped_on_drop<T: ZeroizeOnDrop>() {}
        wiped_on_drop::<Secret>();
    }

    mod against_libcrux {
        use super::*;
        use libcrux_ml_kem::mlkem768::{self, MlKem768Ciphertext, MlKem768KeyPair, MlKem768PublicKey};
        use proptest::prelude::*;

        const MLKEM_PUBLIC: usize = 1184;
        const MLKEM_CIPHERTEXT: usize = 1088;
        const LABEL: &[u8; 6] = b"\\.//^\\";

        struct Reference {
            mlkem: MlKem768KeyPair,
            x: StaticSecret,
            public: Vec<u8>,
        }

        fn array<const N: usize>(bytes: &[u8]) -> [u8; N] {
            bytes.try_into().unwrap()
        }

        fn reference(seed: &[u8; 32]) -> Reference {
            let expanded = libcrux_sha3::shake256::<96>(seed);
            let mlkem = mlkem768::generate_key_pair(array(&expanded[..64]));
            let x = StaticSecret::from(array::<32>(&expanded[64..]));
            let mut public = mlkem.public_key().as_slice().to_vec();
            public.extend_from_slice(XPublicKey::from(&x).as_bytes());
            Reference { mlkem, x, public }
        }

        fn combine(ss_m: &[u8], ss_x: &[u8], ct_x: &[u8], pk_x: &[u8]) -> [u8; 32] {
            libcrux_sha3::sha256(&[ss_m, ss_x, ct_x, pk_x, LABEL].concat())
        }

        fn reference_encapsulate(public: &[u8], randomness: &[u8; 64]) -> ([u8; CIPHERTEXT_LEN], [u8; 32]) {
            let pk_m = MlKem768PublicKey::from(array::<MLKEM_PUBLIC>(&public[..MLKEM_PUBLIC]));
            let pk_x = &public[MLKEM_PUBLIC..];
            let (ct_m, ss_m) = mlkem768::encapsulate(&pk_m, array(&randomness[..32]));
            let ephemeral = StaticSecret::from(array::<32>(&randomness[32..]));
            let ct_x = XPublicKey::from(&ephemeral);
            let ss_x = ephemeral.diffie_hellman(&XPublicKey::from(array::<32>(pk_x)));
            let mut ct = [0u8; CIPHERTEXT_LEN];
            ct[..MLKEM_CIPHERTEXT].copy_from_slice(ct_m.as_slice());
            ct[MLKEM_CIPHERTEXT..].copy_from_slice(ct_x.as_bytes());
            (ct, combine(&ss_m, ss_x.as_bytes(), ct_x.as_bytes(), pk_x))
        }

        fn reference_decapsulate(me: &Reference, ct: &[u8; CIPHERTEXT_LEN]) -> [u8; 32] {
            let ct_m = MlKem768Ciphertext::from(array::<MLKEM_CIPHERTEXT>(&ct[..MLKEM_CIPHERTEXT]));
            let ss_m = mlkem768::decapsulate(me.mlkem.private_key(), &ct_m);
            let ct_x = &ct[MLKEM_CIPHERTEXT..];
            let ss_x = me.x.diffie_hellman(&XPublicKey::from(array::<32>(ct_x)));
            combine(&ss_m, ss_x.as_bytes(), ct_x, &me.public[MLKEM_PUBLIC..])
        }

        proptest! {
            #[test]
            fn the_same_seed_gives_the_same_public_key(seed in any::<[u8; 32]>()) {
                let secret = XWingSecret::from_seed(&seed).unwrap();
                prop_assert_eq!(&secret.public().bytes()[..], &reference(&seed).public[..]);
            }

            #[test]
            fn what_x_wing_encapsulates_libcrux_opens(seed in any::<[u8; 32]>()) {
                let secret = XWingSecret::from_seed(&seed).unwrap();
                let (ct, shared) = secret.public().encapsulate();
                prop_assert_eq!(&reference_decapsulate(&reference(&seed), ct.bytes()), shared.bytes());
            }

            #[test]
            fn what_libcrux_encapsulates_x_wing_opens(seed in any::<[u8; 32]>(), randomness in any::<[u8; 64]>()) {
                let (ct, shared) = reference_encapsulate(&reference(&seed).public, &randomness);
                let opened = XWingSecret::from_seed(&seed).unwrap().decapsulate(&XWingCiphertext(Box::new(ct))).unwrap();
                prop_assert_eq!(opened.bytes(), &shared);
            }
        }
    }

    #[test]
    fn an_all_zero_ml_kem_half_is_refused() {
        let mut bytes = *XWingSecret::generate().public().bytes();
        bytes[..3 * 384].fill(0);
        assert!(XWingPublic::parse(&bytes).err().unwrap().to_string().contains("all zero"));
    }
}
