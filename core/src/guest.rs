use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::{
    Error, Result,
    chunk::Manifest,
    crypto::{TransferKey, open_chunk, open_manifest, random_bytes, seal_manifest},
};

pub const LARGEST: u64 = 2 << 30;
pub const MOST_ADDRESSES: usize = 4;
pub const MOST_HASHES: usize = 2;
pub const PIN_DIGITS: usize = 6;

const VERSION: u8 = 1;
const CHECK: usize = 4;

#[derive(Clone, PartialEq, Eq)]
pub struct Pin(Zeroizing<[u8; PIN_DIGITS]>);

impl Pin {
    pub fn parse(typed: &str) -> Option<Self> {
        let digits: Vec<u8> = typed.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
        let digits: [u8; PIN_DIGITS] = digits.try_into().ok()?;
        digits.iter().all(u8::is_ascii_digit).then(|| Self(Zeroizing::new(digits)))
    }

    pub fn generate() -> Self {
        let mut rest = u64::from_le_bytes(crate::crypto::random_bytes());
        Self(Zeroizing::new(std::array::from_fn(|_| {
            let digit = b"0123456789"[(rest % 10) as usize];
            rest /= 10;
            digit
        })))
    }

    pub fn shown(&self) -> Zeroizing<String> {
        Zeroizing::new(self.0.iter().copied().map(char::from).collect())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ByHash {
    pub addresses: Vec<SocketAddr>,
    pub hashes: Vec<[u8; 32]>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Link {
    pub deposit: [u8; 16],
    pub has_pin: bool,
    pub by_hash: Option<ByHash>,
    pub by_name: Option<String>,
    key: [u8; 32],
}

impl Drop for Link {
    fn drop(&mut self) {
        self.key.zeroize();
    }
}

impl ZeroizeOnDrop for Link {}

impl std::fmt::Debug for Link {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Link(..)")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadLink {
    Incomplete,
    Newer,
}

fn check_of(body: &[u8]) -> [u8; CHECK] {
    let whole = blake3::derive_key("pombo-guest-link-check-v1", body);
    whole[..CHECK].try_into().expect("the hash is longer than the check")
}

struct Reading<'a>(&'a [u8]);

impl Reading<'_> {
    fn bytes(&mut self, n: usize) -> Option<&[u8]> {
        let (taken, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(taken)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.bytes(N)?.try_into().ok()
    }

    fn byte(&mut self) -> Option<u8> {
        self.array::<1>().map(|[b]| b)
    }

    fn flag(&mut self) -> Option<bool> {
        match self.byte()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    fn count(&mut self, most: usize) -> Option<usize> {
        Some(usize::from(self.byte()?)).filter(|n| *n <= most)
    }

    fn address(&mut self) -> Option<SocketAddr> {
        let ip = match self.byte()? {
            4 => IpAddr::from(Ipv4Addr::from(self.array::<4>()?)),
            6 => IpAddr::from(Ipv6Addr::from(self.array::<16>()?)),
            _ => return None,
        };
        Some(SocketAddr::new(ip, u16::from_be_bytes(self.array()?)))
    }
}

impl Link {
    pub fn new(deposit: [u8; 16], has_pin: bool, by_hash: Option<ByHash>, by_name: Option<String>) -> Option<Self> {
        let hash_fits = by_hash.as_ref().is_none_or(|d| {
            (1..=MOST_ADDRESSES).contains(&d.addresses.len()) && (1..=MOST_HASHES).contains(&d.hashes.len())
        });
        let name_fits = by_name.as_ref().is_none_or(|n| a_host(n));
        (hash_fits && name_fits && (by_hash.is_some() || by_name.is_some()))
            .then(|| Self { deposit, has_pin, by_hash, by_name, key: random_bytes() })
    }

    pub fn encode(&self) -> String {
        let mut b = Zeroizing::new(vec![VERSION, u8::from(self.has_pin)]);
        b.extend_from_slice(&self.deposit);
        b.extend_from_slice(&self.key);
        let (addresses, hashes) = self.by_hash.as_ref().map_or((&[][..], &[][..]), |d| (&d.addresses[..], &d.hashes[..]));
        b.push(u8::try_from(addresses.len()).expect("at most four addresses"));
        for a in addresses {
            match a.ip() {
                IpAddr::V4(ip) => {
                    b.push(4);
                    b.extend_from_slice(&ip.octets());
                }
                IpAddr::V6(ip) => {
                    b.push(6);
                    b.extend_from_slice(&ip.octets());
                }
            }
            b.extend_from_slice(&a.port().to_be_bytes());
        }
        b.push(u8::try_from(hashes.len()).expect("at most two hashes"));
        b.extend(hashes.iter().flatten());
        let name = self.by_name.as_deref().unwrap_or_default();
        b.push(u8::try_from(name.len()).expect("a host has at most 255 bytes"));
        b.extend_from_slice(name.as_bytes());
        let check = check_of(&b);
        b.extend_from_slice(&check);
        crate::b64::encode(&b)
    }

    pub fn decode(text: &str) -> std::result::Result<Self, BadLink> {
        let bytes = Zeroizing::new(crate::b64::decode(text.trim()).ok_or(BadLink::Incomplete)?);
        let (body, check) = bytes.split_last_chunk::<CHECK>().ok_or(BadLink::Incomplete)?;
        if check_of(body) != *check {
            return Err(BadLink::Incomplete);
        }
        let (version, rest) = body.split_first().ok_or(BadLink::Incomplete)?;
        if *version != VERSION {
            return Err(BadLink::Newer);
        }
        Self::read(&mut Reading(rest)).ok_or(BadLink::Incomplete)
    }

    fn read(r: &mut Reading) -> Option<Self> {
        let has_pin = r.flag()?;
        let deposit = r.array()?;
        let key = Zeroizing::new(r.array()?);
        let addresses: Vec<SocketAddr> = (0..r.count(MOST_ADDRESSES)?).map(|_| r.address()).collect::<Option<_>>()?;
        let hashes: Vec<[u8; 32]> = (0..r.count(MOST_HASHES)?).map(|_| r.array()).collect::<Option<_>>()?;
        let len = usize::from(r.byte()?);
        let name = std::str::from_utf8(r.bytes(len)?).ok()?.to_owned();
        let by_hash = (!addresses.is_empty() || !hashes.is_empty()).then_some(ByHash { addresses, hashes });
        let by_name = (!name.is_empty()).then_some(name);
        let mut link = Self::new(deposit, has_pin, by_hash, by_name).filter(|_| r.0.is_empty())?;
        link.key = *key;
        Some(link)
    }

    fn derive(&self, context: &str, pin: Option<&Pin>) -> [u8; 32] {
        let mut h = blake3::Hasher::new_derive_key(context);
        h.update(&self.key);
        h.update(&self.deposit);
        if let Some(pin) = pin {
            h.update(&*pin.0);
        }
        *h.finalize().as_bytes()
    }

    pub fn file_key(&self, pin: Option<&Pin>) -> TransferKey {
        TransferKey::from_secret(self.derive("pombo-guest-file-v1", pin))
    }

    pub fn claim(&self, pin: Option<&Pin>) -> Zeroizing<[u8; 32]> {
        Zeroizing::new(self.derive("pombo-guest-claim-v1", pin))
    }
}

fn a_host(text: &str) -> bool {
    (1..=255).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_alphanumeric() || b".-:[]".contains(&b))
}

pub fn claim_hash(claim: &[u8; 32]) -> [u8; 32] {
    blake3::derive_key("pombo-guest-claim-hash-v1", claim)
}

pub fn seal_for_guest(key: &TransferKey, manifest: &Manifest) -> Result<Vec<u8>> {
    if manifest.size > LARGEST {
        return Err(Error::BadManifest(format!("a guest receives at most {} GiB", LARGEST >> 30)));
    }
    let plain = serde_json::to_vec(manifest).expect("a manifest is always JSON");
    Ok(seal_manifest(key, &plain))
}

pub struct Collecting {
    key: TransferKey,
    manifest: Manifest,
}

impl Collecting {
    pub fn open(key: TransferKey, sealed: &[u8]) -> Result<Self> {
        let plain = open_manifest(&key, sealed)?;
        let manifest: Manifest = serde_json::from_slice(&plain).map_err(|e| Error::BadManifest(e.to_string()))?;
        if manifest.size > LARGEST {
            return Err(Error::BadManifest(format!("a guest receives at most {} GiB", LARGEST >> 30)));
        }
        manifest.validate()?;
        Ok(Self { key, manifest })
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn chunk(&self, index: u32, sealed: &[u8]) -> Result<Vec<u8>> {
        let plain = open_chunk(&self.key, index, sealed)?;
        self.manifest.verify_chunk(index, &plain)?;
        Ok(plain)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::{chunk::hash_chunk, crypto::seal_chunk};

    #[test]
    fn a_made_pin_reads_back_as_it_is_shown_and_they_are_not_all_the_same() {
        let made: Vec<Pin> = (0..20).map(|_| Pin::generate()).collect();
        assert!(made.iter().all(|pin| Pin::parse(&pin.shown()).as_ref() == Some(pin)));
        assert!(made.iter().any(|pin| *pin != made[0]));
    }

    fn by_hash(addresses: usize, hashes: usize) -> ByHash {
        let one: SocketAddr = "192.0.2.7:53912".parse().unwrap();
        ByHash { addresses: vec![one; addresses], hashes: vec![[9; 32]; hashes] }
    }

    fn a_link(pin: bool) -> Link {
        Link::new([3; 16], pin, Some(by_hash(1, 1)), None).unwrap()
    }

    prop_compose! {
        fn any_link()(
            deposit: [u8; 16], pin: bool,
            hash in proptest::option::of((
                proptest::collection::vec((any::<IpAddr>(), any::<u16>()).prop_map(SocketAddr::from), 1..=MOST_ADDRESSES),
                proptest::collection::vec(any::<[u8; 32]>(), 1..=MOST_HASHES),
            )),
            name in "[a-z0-9.-]{1,255}", named: bool,
        ) -> Link {
            let by_name = (named || hash.is_none()).then_some(name);
            Link::new(deposit, pin, hash.map(|(addresses, hashes)| ByHash { addresses, hashes }), by_name).unwrap()
        }
    }

    proptest! {
        #[test]
        fn a_link_reads_back_the_same_and_a_cut_or_changed_one_is_incomplete(link in any_link(), at: prop::sample::Index, other in 1u8..64) {
            let text = link.encode();
            prop_assert_eq!(&Link::decode(&format!(" {text}\n")).unwrap(), &link);
            let at = at.index(text.len());
            prop_assert_eq!(Link::decode(&text[..at]), Err(BadLink::Incomplete));
            let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
            let mut changed = text.into_bytes();
            let was = alphabet.iter().position(|c| *c == changed[at]).unwrap();
            changed[at] = alphabet[(was + usize::from(other)) % 64];
            prop_assert_eq!(Link::decode(std::str::from_utf8(&changed).unwrap()), Err(BadLink::Incomplete));
        }

        #[test]
        fn no_text_makes_reading_a_link_panic(bytes: Vec<u8>) {
            let mut body = bytes;
            body.insert(0, VERSION);
            body.extend(check_of(&body));
            if let Ok(link) = Link::decode(&crate::b64::encode(&body)) {
                prop_assert_eq!(crate::b64::decode(&link.encode()).unwrap(), body);
            }
        }
    }

    #[test]
    fn a_link_of_a_later_version_says_so() {
        let mut body = crate::b64::decode(&a_link(false).encode()).unwrap();
        body.truncate(body.len() - CHECK);
        body[0] = VERSION + 1;
        body.extend(check_of(&body));
        assert_eq!(Link::decode(&crate::b64::encode(&body)), Err(BadLink::Newer));
    }

    #[test]
    fn a_link_has_a_door_and_no_more_than_fits() {
        let new = |hash, name: Option<&str>| Link::new([0; 16], false, hash, name.map(str::to_owned)).is_some();
        assert!(!new(None, None));
        assert!(new(Some(by_hash(MOST_ADDRESSES, MOST_HASHES)), Some("relay.example.org:8443")));
        assert!(new(None, Some("[2001:db8::7]")));
        for (addresses, hashes) in [(0, 1), (1, 0), (MOST_ADDRESSES + 1, 1), (1, MOST_HASHES + 1)] {
            assert!(!new(Some(by_hash(addresses, hashes)), None), "{addresses} {hashes}");
        }
        for name in ["", "a/b", "a@b", "a b", "a#b", "a?b", "é", &"a".repeat(256)] {
            assert!(!new(None, Some(name)), "{name}");
        }
        assert!(new(None, Some(&"a".repeat(255))));
    }

    #[test]
    fn a_link_with_every_door_still_fits_a_qr_a_phone_reads() {
        let longest: SocketAddr = "[2001:db8:1111:2222:3333:4444:5555:6666]:53912".parse().unwrap();
        let doors = ByHash { addresses: vec![longest; 2], hashes: vec![[9; 32]; MOST_HASHES] };
        let link = Link::new([3; 16], true, Some(doors), Some("relay.example.org".into())).unwrap();
        assert!(link.encode().len() < 300, "{}", link.encode().len());
    }

    #[test]
    fn two_links_for_the_same_deposit_share_no_key_and_nothing_shows_it() {
        let (one, two) = (a_link(false), a_link(false));
        assert_ne!(one.claim(None), two.claim(None));
        assert_eq!(format!("{one:?}"), "Link(..)");
    }

    #[test]
    fn the_pin_is_six_digits_however_it_is_spaced() {
        assert!(Pin::parse("123456") == Pin::parse(" 123 456\n"));
        assert!(Pin::parse("123456").is_some());
        for bad in ["", "12345", "1234567", "12345a", "１２３４５６"] {
            assert!(Pin::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn the_claim_opens_nothing_and_another_pin_gives_another_claim_and_another_key() {
        let link = a_link(true);
        let manifest = Manifest::from_bytes("photo.jpg", b"some photo");
        let (right, wrong) = (Pin::parse("123456").unwrap(), Pin::parse("123457").unwrap());
        let sealed = seal_for_guest(&link.file_key(Some(&right)), &manifest).unwrap();
        assert_eq!(Collecting::open(link.file_key(Some(&right)), &sealed).unwrap().manifest(), &manifest);
        for key in [link.file_key(Some(&wrong)), link.file_key(None), TransferKey::from_secret(*link.claim(Some(&right)))] {
            assert!(matches!(Collecting::open(key, &sealed), Err(Error::Decrypt)));
        }
        let claims = [link.claim(Some(&right)), link.claim(Some(&wrong)), link.claim(None)];
        assert!(claims[0] != claims[1] && claims[1] != claims[2] && claims[0] != claims[2]);
        assert_ne!(claim_hash(&claims[0]), *claims[0]);
    }

    #[test]
    fn a_guest_takes_only_the_chunks_the_manifest_names() {
        let data: Vec<u8> = (0..150_000u32).flat_map(u32::to_le_bytes).collect();
        let link = a_link(false);
        let key = link.file_key(None);
        let manifest = Manifest::from_bytes("a.bin", &data);
        let collecting = Collecting::open(link.file_key(None), &seal_for_guest(&key, &manifest).unwrap()).unwrap();
        let pieces: Vec<&[u8]> = data.chunks(manifest.chunk_size as usize).collect();
        for (i, piece) in (0u32..).zip(&pieces) {
            assert_eq!(collecting.chunk(i, &seal_chunk(&key, i, piece)).unwrap(), *piece);
        }
        assert!(matches!(collecting.chunk(0, &seal_chunk(&key, 1, pieces[1])), Err(Error::Decrypt)));
        assert!(matches!(collecting.chunk(0, &seal_chunk(&key, 0, pieces[1])), Err(Error::ChunkMismatch { index: 0 })));
        assert!(collecting.chunk(3, &seal_chunk(&key, 3, pieces[0])).is_err());
    }

    #[test]
    fn more_than_a_guest_receives_is_refused_on_both_sides() {
        let count = |size: u64| usize::try_from(size.div_ceil(u64::from(crate::chunk::chunk_size_for(size)))).unwrap();
        let of = |size: u64| {
            let chunks = vec![hash_chunk(0, b""); count(size)];
            Manifest { name: "a".into(), size, chunk_size: crate::chunk::chunk_size_for(size), root: crate::chunk::merkle_root(&chunks), chunks, modified: None }
        };
        let link = a_link(false);
        let sealed = seal_for_guest(&link.file_key(None), &of(LARGEST)).unwrap();
        assert!(Collecting::open(link.file_key(None), &sealed).is_ok());
        assert!(seal_for_guest(&link.file_key(None), &of(LARGEST + 1)).is_err());
        let forced = seal_manifest(&link.file_key(None), &serde_json::to_vec(&of(LARGEST + 1)).unwrap());
        assert!(Collecting::open(link.file_key(None), &forced).is_err());
        let mut lying = of(10);
        lying.root = [0; 32];
        let forced = seal_manifest(&link.file_key(None), &serde_json::to_vec(&lying).unwrap());
        assert!(matches!(Collecting::open(link.file_key(None), &forced), Err(Error::RootMismatch)));
    }
}
