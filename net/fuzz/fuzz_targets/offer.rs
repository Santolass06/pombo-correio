#![no_main]

use libfuzzer_sys::fuzz_target;
use pombo_correio_core::{crypto::Context, identity::Identity};
use pombo_correio_net::protocol::Offer;

fuzz_target!(|bytes: &[u8]| {
    let Ok(offer) = serde_json::from_slice::<Offer>(bytes) else { return };
    let me = Identity::from_master(&[2; 32], "target");
    let _ = offer.is_for(me.encrypting());
    if let Ok(key) = offer.envelope.open(&me, Context::File)
        && let Some(opened) = offer.open(&key, me.encrypting())
    {
        let _ = opened.from.safety_number();
    }
});
