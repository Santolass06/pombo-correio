#![no_main]

use libfuzzer_sys::fuzz_target;
use pombo_correio_core::root::root_from_file;

fuzz_target!(|bytes: &[u8]| {
    let _ = root_from_file(bytes);
});
