//! O corpo de `POST /transferencia`, de quem quer que seja na rede: ler,
//! verificar a assinatura e tentar abrir o envelope nunca rebenta.
#![no_main]

use libfuzzer_sys::fuzz_target;
use pombo_correio_core::{crypto::open_manifest, identity::Identity};
use pombo_correio_rede::protocolo::Oferta;

fuzz_target!(|bytes: &[u8]| {
    let Ok(oferta) = serde_json::from_slice::<Oferta>(bytes) else { return };
    let eu = Identity::from_secret_bytes([2; 32], [3; 32], "alvo");
    let _ = oferta.de.safety_number();
    let _ = oferta.de.verify(&oferta.manifesto_selado, &oferta.assinatura);
    if let Ok(chave) = oferta.envelope.open(&eu) {
        let _ = open_manifest(&chave, &oferta.manifesto_selado);
    }
});
