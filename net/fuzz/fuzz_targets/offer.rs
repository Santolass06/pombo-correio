#![no_main]

use libfuzzer_sys::fuzz_target;
use pombo_correio_core::{
    crypto::{Context, open_manifest},
    hybrid::Domain,
    identity::Identity,
};
use pombo_correio_net::protocol::Offer;

fuzz_target!(|bytes: &[u8]| {
    let Ok(offer) = serde_json::from_slice::<Offer>(bytes) else { return };
    let me = Identity::from_master(&[2; 32], "target");
    let _ = offer.from.safety_number();
    let _ = offer.from.verify(Domain::Offer, &offer.sealed_manifest, &offer.signature);
    let _ = offer.verify(me.encrypting());
    if let Ok(key) = offer.envelope.open(&me, Context::File) {
        let _ = open_manifest(&key, &offer.sealed_manifest);
    }
});
