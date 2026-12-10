#![no_main]

use libfuzzer_sys::fuzz_target;
use pombo_correio_core::family::{List, Matured, Rigor, Transport};

fuzz_target!(|bytes: &[u8]| {
    let Ok(transport) = serde_json::from_slice::<Transport>(bytes) else { return };
    for rigor in [Rigor::All, Rigor::WhatCounts] {
        if let Ok((list, _)) = List::import_counting(transport.clone(), rigor) {
            let matured = Matured::new();
            let _ = list.admins(&matured);
            let _ = list.members(&matured);
            assert_eq!(List::import(list.export(), Rigor::All).map(|again| again.export()).ok(), Some(list.export()));
        }
    }
});
