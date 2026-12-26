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

#[tokio::test(flavor = "multi_thread")]
async fn guests_come_in_only_where_the_owner_opened_the_door() {
    for open in [false, true] {
        let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("program-guests-{open}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let child = std::process::Command::new(env!("CARGO_BIN_EXE_pombo-relay"))
            .args(["--listen", "127.0.0.1", "--port", "0", "--dir"])
            .arg(&dir)
            .args(open.then_some("--guests"))
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut child = Running(child);
        let mut said = std::io::BufReader::new(child.0.stdout.take().unwrap()).lines().map(Result::unwrap);
        let address = said.next().unwrap().strip_prefix("relay listening on ").unwrap().to_owned();
        let next = said.next().unwrap();
        assert_eq!(next == format!("  Guests: open on {address} (UDP)"), open, "{next}");
        assert_eq!(dir.join(pombo_relay::by_hash::FILE).exists(), open);
    }
}
