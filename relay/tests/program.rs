use std::io::BufRead;

struct Running(std::process::Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_relay_program_says_where_it_listens_and_answers_there_with_its_number() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("program-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let child = std::process::Command::new(env!("CARGO_BIN_EXE_pombo-relay"))
        .args(["--listen", "127.0.0.1", "--port", "0", "--dir"])
        .arg(&dir)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut child = Running(child);
    let mut said = std::io::BufReader::new(child.0.stdout.take().unwrap()).lines();
    let first = said.next().expect("the relay ended without a word").unwrap();
    let address = first.strip_prefix("relay listening on ").unwrap().parse().unwrap();
    let me = pombo_correio_net::send::relay_identity_at(address).await.unwrap();
    assert!(said.next().unwrap().unwrap().ends_with(&me.safety_number()));
}

struct Started {
    _running: Running,
    said: Box<dyn Iterator<Item = String>>,
    dir: std::path::PathBuf,
}

fn started(name: &str, port: u16, more: &[&str]) -> Started {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("program-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let child = std::process::Command::new(env!("CARGO_BIN_EXE_pombo-relay"))
        .args(["--listen", "127.0.0.1", "--port", &port.to_string(), "--dir"])
        .arg(&dir)
        .args(more)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut running = Running(child);
    let said = std::io::BufReader::new(running.0.stdout.take().unwrap()).lines().map(Result::unwrap);
    Started { _running: running, said: Box::new(said), dir }
}

#[test]
fn guests_come_in_only_where_the_owner_opened_the_door() {
    for open in [false, true] {
        let mut relay = started(&format!("guests-{open}"), 0, if open { &["--guests"] } else { &[] });
        assert!(relay.said.next().unwrap().starts_with("relay listening on "));
        let next = relay.said.next().unwrap();
        assert_eq!(next.starts_with("  Guests: open on 127.0.0.1:"), open, "{next}");
        assert_eq!(relay.dir.join(pombo_relay::by_hash::FILE).exists(), open);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_family_is_served_even_when_the_guests_port_is_taken() {
    let taken: Vec<std::net::UdpSocket> = (0..8).map(|_| std::net::UdpSocket::bind("127.0.0.1:0").unwrap()).collect();
    let on_the_same_port = taken.iter().find_map(|udp| {
        let mut relay = started("guests-taken", udp.local_addr().unwrap().port(), &["--guests"]);
        relay.said.next().map(|first| (first, relay))
    });
    let (first, mut relay) = on_the_same_port.unwrap();
    let next = relay.said.next().unwrap();
    assert!(next.starts_with("  Guests: closed"), "{next}");
    let number = relay.said.next().unwrap().trim().strip_prefix("Safety number: ").unwrap().to_owned();
    let address = first.strip_prefix("relay listening on ").unwrap().parse().unwrap();
    assert_eq!(pombo_correio_net::relay_link::identity_at(address).await.unwrap().safety_number(), number);
}
