#![no_main]

use libfuzzer_sys::fuzz_target;
use pombo_correio_core::root::{from_paper, to_paper};

fuzz_target!(|bytes: &[u8]| {
    let Ok(text) = std::str::from_utf8(bytes) else { return };
    if let Ok(key) = from_paper(text) {
        let again = from_paper(&to_paper(&key).join(" ")).ok().map(|k| k.public());
        assert_eq!(again, Some(key.public()));
    }
});
