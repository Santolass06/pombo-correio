use pombo_correio_core::guest::{BadLink, Collecting, Link, Pin};

#[cfg(target_arch = "wasm32")]
mod exports;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Answer {
    Done = 0,
    Incomplete = 1,
    Newer = 2,
    NotAPin = 3,
    Damaged = 4,
    OutOfOrder = 5,
}

#[derive(Default)]
pub struct Page {
    link: Option<Link>,
    pin: Option<Pin>,
    collecting: Option<Collecting>,
    out: Vec<u8>,
}

impl Page {
    pub const fn new() -> Self {
        Self { link: None, pin: None, collecting: None, out: Vec::new() }
    }

    pub fn out(&self) -> &[u8] {
        &self.out
    }

    fn give(&mut self, out: Vec<u8>) -> Answer {
        self.out = out;
        Answer::Done
    }

    pub fn open_link(&mut self, text: &[u8]) -> Answer {
        *self = Self::new();
        let link = match std::str::from_utf8(text).map_or(Err(BadLink::Incomplete), Link::decode) {
            Ok(link) => link,
            Err(BadLink::Incomplete) => return Answer::Incomplete,
            Err(BadLink::Newer) => return Answer::Newer,
        };
        let shown = serde_json::json!({
            "deposit": pombo_correio_core::b64::encode(&link.deposit),
            "hasPin": link.has_pin,
            "addresses": link.by_hash.iter().flat_map(|d| &d.addresses).collect::<Vec<_>>(),
            "hashes": link.by_hash.iter().flat_map(|d| &d.hashes).collect::<Vec<_>>(),
            "name": link.by_name,
        });
        self.link = Some(link);
        self.give(shown.to_string().into_bytes())
    }

    pub fn claim(&mut self, typed: &[u8]) -> Answer {
        let Some(link) = &self.link else { return Answer::OutOfOrder };
        self.pin = std::str::from_utf8(typed).ok().and_then(Pin::parse);
        if link.has_pin != self.pin.is_some() {
            return Answer::NotAPin;
        }
        let claim = link.claim(self.pin.as_ref()).to_vec();
        self.give(claim)
    }

    pub fn manifest(&mut self, sealed: &[u8]) -> Answer {
        let Some(link) = &self.link else { return Answer::OutOfOrder };
        let Ok(collecting) = Collecting::open(link.file_key(self.pin.as_ref()), sealed) else { return Answer::Damaged };
        let m = collecting.manifest();
        let shown = serde_json::json!({ "name": m.name, "size": m.size, "chunkSize": m.chunk_size, "chunks": m.expected_chunks() });
        self.collecting = Some(collecting);
        self.give(shown.to_string().into_bytes())
    }

    pub fn chunk(&mut self, index: u32, sealed: &[u8]) -> Answer {
        let Some(collecting) = &self.collecting else { return Answer::OutOfOrder };
        match collecting.chunk(index, sealed) {
            Ok(plain) => self.give(plain),
            Err(_) => Answer::Damaged,
        }
    }
}

#[cfg(test)]
mod tests {
    use pombo_correio_core::{chunk::Manifest, crypto::seal_chunk, guest::seal_for_guest};

    use super::*;

    fn link(pin: bool) -> Link {
        Link::new([1; 16], pin, None, Some("relay.example.org".into())).unwrap()
    }

    #[test]
    fn a_page_goes_from_the_link_to_the_file_only_in_order() {
        let (link, pin) = (link(true), Pin::parse("123456"));
        let key = link.file_key(pin.as_ref());
        let manifest = seal_for_guest(&key, &Manifest::from_bytes("a.txt", b"hello")).unwrap();
        let piece = seal_chunk(&key, 0, b"hello");
        let mut page = Page::new();
        assert_eq!(page.claim(b"123456"), Answer::OutOfOrder);
        assert_eq!(page.manifest(&manifest), Answer::OutOfOrder);
        assert_eq!(page.open_link(link.encode().as_bytes()), Answer::Done);
        let shown: serde_json::Value = serde_json::from_slice(page.out()).unwrap();
        assert_eq!((&shown["hasPin"], &shown["name"]), (&true.into(), &"relay.example.org".into()));
        assert_eq!(page.chunk(0, &piece), Answer::OutOfOrder);
        for typed in [&b""[..], b"12345", b"\xff"] {
            assert_eq!(page.claim(typed), Answer::NotAPin);
        }
        assert_eq!(page.claim(b"123 457"), Answer::Done);
        assert_eq!(page.manifest(&manifest), Answer::Damaged);
        assert_eq!(page.claim(b"123 456"), Answer::Done);
        assert_eq!(page.out(), &link.claim(pin.as_ref())[..]);
        assert_eq!(page.manifest(&manifest), Answer::Done);
        assert_eq!(page.chunk(1, &piece), Answer::Damaged);
        assert_eq!(page.chunk(0, &piece), Answer::Done);
        assert_eq!(page.out(), b"hello");
        assert_eq!(page.open_link(b"other"), Answer::Incomplete);
        assert_eq!(page.chunk(0, &piece), Answer::OutOfOrder);
    }

    #[test]
    fn a_pin_typed_for_a_link_without_one_is_refused() {
        let mut page = Page::new();
        assert_eq!(page.open_link(link(false).encode().as_bytes()), Answer::Done);
        assert_eq!(page.claim(b"123456"), Answer::NotAPin);
        assert_eq!(page.claim(b""), Answer::Done);
    }
}
