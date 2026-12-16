use pombo_correio_core::chunk::Manifest;
use pombo_correio_core::crypto::{TransferKey, open_chunk, seal_chunk};
use std::time::Instant;

fn rate(bytes: usize, start: Instant) -> f64 {
    bytes as f64 / 1e6 / start.elapsed().as_secs_f64()
}

fn main() {
    let size: usize = 256 << 20;
    let data: Vec<u8> = (0..size).map(|i| i.wrapping_mul(2_654_435_761).to_le_bytes()[3]).collect();
    let key = TransferKey::generate();

    let start = Instant::now();
    let manifest = Manifest::from_reader("x", size as u64, &data[..]).unwrap();
    println!("hashing into the manifest (sender, before the offer): {:.0} MB/s", rate(size, start));

    let start = Instant::now();
    let sealed: Vec<Vec<u8>> = data.chunks(manifest.chunk_size as usize).enumerate().map(|(i, c)| seal_chunk(&key, u32::try_from(i).unwrap(), c)).collect();
    println!("sealing every chunk (sender): {:.0} MB/s", rate(size, start));

    let start = Instant::now();
    for (i, s) in sealed.iter().enumerate() {
        let plain = open_chunk(&key, u32::try_from(i).unwrap(), s).unwrap();
        manifest.verify_chunk(u32::try_from(i).unwrap(), &plain).unwrap();
    }
    println!("opening and verifying every chunk (receiver): {:.0} MB/s", rate(size, start));
}
