#![forbid(unsafe_code)]

use std::path::PathBuf;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let mut dir = None;
    let mut port = pombo_correio_net::relayed::DEFAULT_PORT;
    let mut families = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dir" => dir = args.next().map(PathBuf::from),
            "--port" => port = args.next().and_then(|p| p.parse().ok()).ok_or_else(|| anyhow::anyhow!("--port needs a number"))?,
            "--family" => {
                let root = args.next().and_then(|r| hex::decode(r.trim()).ok()).and_then(|r| <[u8; 32]>::try_from(r).ok());
                families.push(root.ok_or_else(|| anyhow::anyhow!("--family needs the family's code: 64 hexadecimal digits, shown on an admin's device"))?);
            }
            "--help" | "-h" => {
                println!("pombo-relay --dir <folder> [--port {port}] [--family <code>]...\nKeeps sealed deposits for devices that are away. Listens on loopback only.\n--family admits a family by the code an admin's device shows; it is remembered.");
                return Ok(());
            }
            other => anyhow::bail!("unknown argument {other}: see --help"),
        }
    }
    let dir = dir.ok_or_else(|| anyhow::anyhow!("--dir is needed: see --help"))?;
    for root in families {
        if pombo_relay::admit_family(&dir, root)? {
            println!("family {} admitted: an admin's device hands over its members the next time it reaches the relay", &hex::encode(root)[..16]);
        }
    }
    let (bound, serving) = pombo_relay::bind(dir.clone(), ([127, 0, 0, 1], port).into(), pombo_relay::Limits::default()).await?;
    println!("relay listening on {bound}");
    if let Ok((me, _)) = pombo_correio_core::identity::Identity::load_or_create_reporting(&dir.join("identity"), "relay") {
        println!("  Safety number: {}", me.public().safety_number());
    }
    serving.await?;
    Ok(())
}
