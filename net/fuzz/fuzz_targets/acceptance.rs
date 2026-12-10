#![no_main]

use libfuzzer_sys::fuzz_target;
use pombo_correio_net::protocol::{Acceptance, Offer};

fuzz_target!(|bytes: &[u8]| {
    let Ok(accepted) = serde_json::from_slice::<Acceptance>(bytes) else { return };
    let offer: Offer = serde_json::from_slice(include_bytes!("../../tests/vectors/v5/offer.json")).unwrap();
    let _ = accepted.verify(&offer.from, &offer);
});
