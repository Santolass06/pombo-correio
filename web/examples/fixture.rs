use pombo_correio_core::{
    b64::encode,
    chunk::Manifest,
    crypto::seal_chunk,
    guest::{ByHash, Link, Pin, seal_for_guest},
};

fn main() {
    let sizes = [0usize, 1, 262_144, 700_001];
    let cases = sizes.into_iter().flat_map(|size| [None, Some("042 137")].map(|pin| (size, pin)));
    let made = cases.map(|(size, typed)| {
        let mut state = 7u32;
        let data: Vec<u8> = std::iter::repeat_with(|| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            state.to_be_bytes()[0]
        })
        .take(size)
        .collect();
        let doors = ByHash { addresses: vec!["192.0.2.7:53912".parse().unwrap()], hashes: vec![[5; 32]] };
        let link = Link::new([4; 16], typed.is_some(), Some(doors), Some("relay.example.org".into())).unwrap();
        let pin = typed.and_then(Pin::parse);
        let key = link.file_key(pin.as_ref());
        let manifest = Manifest::from_bytes("naïve photo.jpg", &data);
        let chunks = (0u32..).zip(data.chunks(manifest.chunk_size as usize)).map(|(i, c)| encode(&seal_chunk(&key, i, c)));
        serde_json::json!({
            "link": link.encode(),
            "pin": typed.unwrap_or_default(),
            "claim": encode(&link.claim(pin.as_ref())[..]),
            "manifest": encode(&seal_for_guest(&key, &manifest).unwrap()),
            "chunks": chunks.collect::<Vec<_>>(),
            "plain": encode(&data),
        })
    });
    println!("{}", serde_json::Value::from(made.collect::<Vec<_>>()));
}
