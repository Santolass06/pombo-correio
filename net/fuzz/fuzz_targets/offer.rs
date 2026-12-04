//! The body of `POST /transferencia`, from anyone on the network: reading,
//! verifying the signature and trying to open the envelope never crash.
#![no_main]

use libfuzzer_sys::fuzz_target;
use pombo_correio_core::{crypto::open_manifest, identity::Identity};
use pombo_correio_net::protocol::Offer;

fuzz_target!(|bytes: &[u8]| {
    let Ok(offer) = serde_json::from_slice::<Offer>(bytes) else { return };
    let me = Identity::from_secret_bytes([2; 32], [3; 32], "alvo");
    let _ = offer.from.safety_number();
    let _ = offer.from.verify(&offer.sealed_manifest, &offer.signature);
    if let Ok(key) = offer.envelope.open(&me) {
        let _ = open_manifest(&key, &offer.sealed_manifest);
    }
});
