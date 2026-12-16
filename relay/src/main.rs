#![forbid(unsafe_code)]

use std::path::PathBuf;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let mut dir = None;
    let mut port = pombo_correio_net::relayed::DEFAULT_PORT;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dir" => dir = args.next().map(PathBuf::from),
            "--port" => port = args.next().and_then(|p| p.parse().ok()).ok_or_else(|| anyhow::anyhow!("--port needs a number"))?,
            "--help" | "-h" => {
                println!("pombo-relay --dir <folder> [--port {port}]\nKeeps sealed deposits for devices that are away. Listens on loopback only.");
                return Ok(());
            }
            other => anyhow::bail!("unknown argument {other}: see --help"),
        }
    }
    let dir = dir.ok_or_else(|| anyhow::anyhow!("--dir is needed: see --help"))?;
    let (bound, serving) = pombo_relay::bind(dir.clone(), ([127, 0, 0, 1], port).into(), pombo_relay::Limits::default()).await?;
    println!("relay listening on {bound}");
    if let Ok((me, _)) = pombo_correio_core::identity::Identity::load_or_create_reporting(&dir.join("identity"), "relay") {
        println!("  Safety number: {}", me.public().safety_number());
    }
    serving.await?;
    Ok(())
}
