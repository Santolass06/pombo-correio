#![allow(clippy::disallowed_methods, reason = "tests read back the files they wrote themselves")]

use std::io::{BufRead, BufReader, Write};

mod common;

use common::PATIENCE;

struct Temp(std::path::PathBuf);

impl Temp {
    fn new(name: &str) -> Self {
        let d = std::env::temp_dir().join(format!("pombo-e2e-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Self(d)
    }
    fn join(&self, n: &str) -> std::path::PathBuf {
        self.0.join(n)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Process(std::process::Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start_receiver(data_dir: &std::path::Path, accept: &[&std::path::Path]) -> (Process, u16) {
    start(std::process::Command::new(env!("CARGO_BIN_EXE_pombo")), data_dir, accept)
}

fn start(command: std::process::Command, data_dir: &std::path::Path, accept: &[&std::path::Path]) -> (Process, u16) {
    start_with(command, data_dir, accept, &[])
}

fn start_with(mut command: std::process::Command, data_dir: &std::path::Path, accept: &[&std::path::Path], extra: &[&str]) -> (Process, u16) {
    command.args(["--data", data_dir.to_str().unwrap(), "receive", "--port", "0"]);
    for who in accept {
        command.args(["--accept", &number_of(who)]);
    }
    command.args(extra);
    let mut child = command
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("start the receiver");

    let output = BufReader::new(child.stdout.take().unwrap());
    let (sends, receives) = std::sync::mpsc::channel();

    std::thread::spawn(move || {
        let mut announced = false;
        for line in output.lines().map_while(Result::ok) {
            if !announced && let Some((_, p)) = line.rsplit_once("port ") {
                announced = true;
                let _ = sends.send(p.trim().parse::<u16>().expect("numeric port"));
            }
        }
    });

    let port = receives
        .recv_timeout(PATIENCE)
        .expect("the receiver did not announce the port");

    (Process(child), port)
}

fn number_of(data_dir: &std::path::Path) -> String {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_pombo"))
        .args(["--data", data_dir.to_str().unwrap(), "identity"])
        .output()
        .expect("run pombo identity");
    let text = String::from_utf8(output.stdout).unwrap();
    let (_, number) = text.split_once("Safety number: ").expect("no number");
    number.trim().to_string()
}

fn send(data_dir: &std::path::Path, file: &std::path::Path, port: u16, receiver: &std::path::Path) -> std::process::Output {
    send_with(data_dir, file, port, &["--confirm", &number_of(receiver)])
}

fn send_with(data_dir: &std::path::Path, file: &std::path::Path, port: u16, extra: &[&str]) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_pombo"))
        .args([
            "--data",
            data_dir.to_str().unwrap(),
            "send",
            file.to_str().unwrap(),
            &format!("127.0.0.1:{port}"),
        ])
        .args(extra)
        .output()
        .expect("run the sender")
}

fn delivered(output: &std::process::Output) {
    let said = [&output.stdout, &output.stderr].map(|s| String::from_utf8_lossy(s));
    assert!(output.status.success(), "{}: {}{}", output.status, said[0], said[1]);
}

#[test]
fn a_sender_not_accepted_does_not_deliver_and_the_exit_code_says_why() {
    let sender = Temp::new("emissor5");
    let receiver = Temp::new("recetor5");
    let source_path = sender.join("nota.txt");
    std::fs::write(&source_path, b"ola").unwrap();

    let guard = start_receiver(&receiver.0, &[]);
    let output = send(&sender.0, &source_path, guard.1, &receiver.0);
    assert_eq!(output.status.code(), Some(4), "{}", String::from_utf8_lossy(&output.stdout));
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains(&number_of(&sender.0)), "did not show this device's number: {text}");
    assert!(!receiver.join("received/nota.txt").exists());
    drop(guard);

    let guard = start_receiver(&receiver.0, &[&sender.0]);
    delivered(&send(&sender.0, &source_path, guard.1, &receiver.0));
    drop(guard);
    let guard = start_receiver(&receiver.0, &[]);
    let second = sender.join("another.txt");
    std::fs::write(&second, b"another").unwrap();
    delivered(&send(&sender.0, &second, guard.1, &receiver.0));
    assert_eq!(std::fs::read(receiver.join("received/another.txt")).unwrap(), b"another");
}

#[test]
fn unconfirmed_destination_receives_nothing_and_the_exit_code_says_why() {
    let sender = Temp::new("emissor4");
    let receiver = Temp::new("recetor4");
    let source_path = sender.join("nota.txt");
    std::fs::write(&source_path, b"segredo").unwrap();
    let (_guard, port) = start_receiver(&receiver.0, &[&sender.0]);
    let number = number_of(&receiver.0);

    let output = send_with(&sender.0, &source_path, port, &[]);
    assert_eq!(output.status.code(), Some(3));
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains(&format!("--confirm \"{number}\"")), "did not show how to confirm: {text}");
    assert!(!receiver.join("received/nota.txt").exists());

    delivered(&send(&sender.0, &source_path, port, &receiver.0));
    delivered(&send_with(&sender.0, &source_path, port, &[]));
    assert_eq!(std::fs::read(receiver.join("received/nota.txt")).unwrap(), b"segredo");
}

#[test]
fn a_reinstalled_destination_takes_the_place_of_its_old_key_when_told_so() {
    let (sender, old, new) = (Temp::new("replaces-sender"), Temp::new("replaces-old"), Temp::new("replaces-new"));
    let file = sender.join("note.txt");
    std::fs::write(&file, b"note").unwrap();
    let (_old_guard, old_port) = start_receiver(&old.0, &[&sender.0]);
    let (_new_guard, new_port) = start_receiver(&new.0, &[&sender.0]);
    delivered(&send(&sender.0, &file, old_port, &old.0));

    let output = send_with(&sender.0, &file, new_port, &[]);
    assert_eq!(output.status.code(), Some(3));
    let said = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(said.contains(&format!("--replaces \"{}\"", number_of(&old.0))), "did not say how to replace the old one: {said}");

    let (confirm, unknown) = (number_of(&new.0), number_of(&sender.0));
    assert!(!send_with(&sender.0, &file, new_port, &["--confirm", &confirm, "--replaces", &unknown]).status.success());
    delivered(&send_with(&sender.0, &file, new_port, &["--confirm", &confirm, "--replaces", &number_of(&old.0)]));
    delivered(&send_with(&sender.0, &file, new_port, &[]));
    assert_eq!(send_with(&sender.0, &file, old_port, &[]).status.code(), Some(3), "the old key is still a confirmed destination");
}

#[test]
fn file_crosses_the_network_byte_for_byte() {
    let sender = Temp::new("sender");
    let receiver = Temp::new("receiver");

    let size = pombo_correio_core::chunk::SMALL_FILE_CHUNK * 3 + 12_345;
    let content: Vec<u8> = (0..size).map(|i| u8::try_from(i % 251).unwrap()).collect();

    let source_path = sender.join("holidays.bin");
    std::fs::File::create(&source_path)
        .unwrap()
        .write_all(&content)
        .unwrap();

    let (_guard, port) = start_receiver(&receiver.0, &[&sender.0]);
    let output = send(&sender.0, &source_path, port, &receiver.0);
    assert!(
        output.status.success(),
        "send failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let arrived = std::fs::read(receiver.join("received/holidays.bin")).expect("received file");
    assert_eq!(arrived.len(), content.len(), "different size");
    assert!(arrived == content, "different content");
}

#[test]
fn resending_the_same_file_does_not_duplicate_it() {
    let sender = Temp::new("sender2");
    let receiver = Temp::new("receiver2");

    let source_path = sender.join("nota.txt");
    std::fs::write(&source_path, b"small content").unwrap();

    let (_guard, port) = start_receiver(&receiver.0, &[&sender.0]);
    delivered(&send(&sender.0, &source_path, port, &receiver.0));
    delivered(&send(&sender.0, &source_path, port, &receiver.0));

    assert_eq!(
        std::fs::read(receiver.join("received/nota.txt")).unwrap(),
        b"small content"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn every_command_runs_in_half_the_stack_windows_gives_the_main_thread() {
    let small = || {
        let mut c = std::process::Command::new("sh");
        c.args(["-c", r#"ulimit -s 512; exec "$0" "$@""#, env!("CARGO_BIN_EXE_pombo")]);
        c
    };
    let (sender, receiver) = (Temp::new("sender-stack"), Temp::new("receiver-stack"));
    let source_path = sender.join("a.bin");
    std::fs::write(&source_path, vec![7u8; 3_000_000]).unwrap();
    for args in [&["--help"][..], &["identity"], &["identity"], &["family", "status"]] {
        let output = small().arg("--data").arg(&sender.0).args(args).output().unwrap();
        assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
    }
    let (_guard, port) = start(small(), &receiver.0, &[&sender.0]);
    let output = small()
        .arg("--data")
        .arg(&sender.0)
        .arg("send")
        .arg(&source_path)
        .args([&format!("127.0.0.1:{port}"), "--confirm", &number_of(&receiver.0)])
        .output()
        .unwrap();
    assert!(output.status.success(), "send: {}", String::from_utf8_lossy(&output.stderr));
}

#[cfg(target_os = "linux")]
#[test]
fn full_disk_at_destination_exits_with_error_code() {
    const PAST_THE_ULIMIT_BELOW: usize = 3 << 20;

    let sender = Temp::new("sender3");
    let receiver = Temp::new("receiver3");
    let source_path = sender.join("a.bin");
    std::fs::write(&source_path, vec![5u8; PAST_THE_ULIMIT_BELOW]).unwrap();

    let mut limited = std::process::Command::new("sh");
    limited.args(["-c", r#"ulimit -f 2048; trap '' XFSZ; exec "$0" "$@""#, env!("CARGO_BIN_EXE_pombo")]);
    let (_guard, port) = start(limited, &receiver.0, &[&sender.0]);

    let output = send(&sender.0, &source_path, port, &receiver.0);
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("could not save"), "did not fail for lack of space: {text}");
    assert_eq!(output.status.code(), Some(1), "a script would take the send as good");
}

fn check_snapshot(name: &str, text: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots").join(name);
    if std::env::var_os("POMBO_UPDATE_SNAPSHOTS").is_some() {
        std::fs::write(&path, text).unwrap();
        return;
    }
    let saved = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("missing snapshot {}", path.display()));
    assert_eq!(saved, text, "snapshot {name} changed");
}

#[test]
fn help_snapshot() {
    let help = |args: &[&str]| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_pombo")).args(args).arg("--help").output().unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap()
    };
    let commands = |text: &str| -> Vec<String> {
        text.lines()
            .skip_while(|l| !l.starts_with("Commands:"))
            .skip(1)
            .take_while(|l| l.starts_with("  "))
            .filter_map(|l| l.split_whitespace().next().map(str::to_string))
            .filter(|c| c != "help")
            .collect()
    };
    let mut all = String::new();
    let mut queue: Vec<Vec<String>> = vec![vec![]];
    while let Some(path) = queue.pop() {
        let args: Vec<&str> = path.iter().map(String::as_str).collect();
        let text = help(&args);
        all += &format!("==== pombo {}\n{text}\n", path.join(" "));
        for c in commands(&text).into_iter().rev() {
            queue.push([path.clone(), vec![c]].concat());
        }
    }
    check_snapshot("help.txt", &all);
}

#[test]
fn data_dir_snapshot() {
    let sender = Temp::new("snap-sender");
    let receiver = Temp::new("snap-receiver");
    let source = sender.join("file.bin");
    std::fs::write(&source, b"snapshot").unwrap();
    let (_guard, port) = start_receiver(&receiver.0, &[&sender.0]);
    let out = send(&sender.0, &source, port, &receiver.0);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    fn names(root: &std::path::Path, dir: &std::path::Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            let rel = p.strip_prefix(root).unwrap();
            out.push(rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"));
            if p.is_dir() {
                names(root, &p, out);
            }
        }
    }
    let mut text = String::new();
    for (label, t) in [("sender", &sender), ("receiver", &receiver)] {
        let mut v = Vec::new();
        names(&t.0, &t.0, &mut v);
        v.retain(|n| n != "file.bin");
        v.sort();
        text += &format!("{label}:\n{}\n", v.join("\n"));
    }
    check_snapshot("data_dir.txt", &text);
}

#[test]
fn a_file_for_a_device_that_is_off_waits_at_the_relay_and_arrives_when_it_comes_back() {
    let sender = Temp::new("relay-sender");
    let receiver = Temp::new("relay-receiver");
    let relay_dir = Temp::new("relay-relay");
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let limits = pombo_relay::Limits { keep_free: 0, ..pombo_relay::Limits::default() };
    let status = |dir: &std::path::Path| std::process::Command::new(env!("CARGO_BIN_EXE_pombo")).args(["--data", dir.to_str().unwrap(), "family", "status"]).output().unwrap();
    let receivers = pombo_correio_net::data_dir::DataDir::new(&receiver.0);
    let (receiver_me, _) = receivers.open("receiver").unwrap();
    let family = pombo_correio_net::family::Family::load(receivers.family());
    family.create(pombo_correio_net::family::Founding::new(&receiver_me.public()).unwrap(), &receivers.admin_key()).unwrap();
    let (sender_me, _) = pombo_correio_net::data_dir::DataDir::new(&sender.0).open("sender").unwrap();
    let admin = pombo_correio_net::family::load_admin_key(&receivers.admin_key(), &family.list().unwrap().root()).unwrap();
    let enroll = pombo_correio_core::family::Action::Enroll { fingerprint: sender_me.public().fingerprint(), name: "sender".into() };
    family.sign(&admin, enroll).unwrap();
    let shown = String::from_utf8(status(&receiver.0).stdout).unwrap();
    let code = shown.lines().find_map(|l| l.trim().strip_prefix("For a relay: pombo-relay --family ")).unwrap_or_else(|| panic!("the family's code was not shown: {shown}"));
    pombo_relay::admit_family(&relay_dir.join("relay"), hex::decode(code).unwrap().try_into().unwrap()).unwrap();
    let (relay, serving) = runtime.block_on(pombo_relay::bind(relay_dir.join("relay"), ([127, 0, 0, 1], 0).into(), limits)).unwrap();
    runtime.spawn(serving);
    let relay = relay.to_string();
    let (relay_me, _) = pombo_correio_core::identity::Identity::load_or_create_reporting(&relay_dir.join("relay/identity"), "relay").unwrap();
    let relay_number = relay_me.public().safety_number();
    let keys = relay_dir.join("relay/keys.json");

    let first = sender.join("first.txt");
    std::fs::write(&first, b"while it was on").unwrap();
    let (on, port) = start_with(std::process::Command::new(env!("CARGO_BIN_EXE_pombo")), &receiver.0, &[&sender.0], &["--relay", &relay, "--relay-confirm", &relay_number]);
    delivered(&send(&sender.0, &first, port, &receiver.0));
    common::eventually("the receiver to publish its key at the relay", || std::fs::read_to_string(&keys).is_ok_and(|k| k.contains("signature")));
    drop(on);

    let second: Vec<u8> = (0..600_000u32).map(|i| u8::try_from(i % 239).unwrap()).collect();
    let second_path = sender.join("holidays.mp4");
    std::fs::write(&second_path, &second).unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_pombo"))
        .args(["--data", sender.0.to_str().unwrap(), "send", second_path.to_str().unwrap(), &number_of(&receiver.0), "--relay", &relay, "--relay-confirm", &relay_number])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{text}");
    assert!(text.contains("kept at the relay"), "{text}");
    assert!(!receiver.join("received/holidays.mp4").exists());

    let _back = start_with(std::process::Command::new(env!("CARGO_BIN_EXE_pombo")), &receiver.0, &[], &["--relay", &relay]);
    let arrived = receiver.join("received/holidays.mp4");
    common::eventually("the file to arrive from the relay", || std::fs::read(&arrived).ok().as_deref() == Some(second.as_slice()));

    let stranger = Temp::new("relay-stranger");
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_pombo"))
        .args(["--data", stranger.0.to_str().unwrap(), "send", second_path.to_str().unwrap(), &number_of(&receiver.0), "--relay", &relay, "--relay-confirm", &relay_number])
        .output()
        .unwrap();
    assert!(!output.status.success(), "a device that never confirmed the receiver left a file at the relay");
}

#[test]
fn a_link_is_made_listed_and_cancelled_in_the_terminal() {
    let maker = Temp::new("link-maker");
    let relay_dir = Temp::new("link-relay");
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let limits = pombo_relay::Limits { keep_free: 0, ..pombo_relay::Limits::default() };
    let dirs = pombo_correio_net::data_dir::DataDir::new(&maker.0);
    let (me, _) = dirs.open("maker").unwrap();
    let family = pombo_correio_net::family::Family::load(dirs.family());
    family.create(pombo_correio_net::family::Founding::new(&me.public()).unwrap(), &dirs.admin_key()).unwrap();
    let pombo = |args: &[&str]| {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_pombo")).args(["--data", maker.0.to_str().unwrap(), "link"]).args(args).output().unwrap();
        (output.status.success(), String::from_utf8_lossy(&output.stdout).into_owned(), String::from_utf8_lossy(&output.stderr).into_owned())
    };
    let file = maker.join("holidays.mp4");
    std::fs::write(&file, vec![5; 700_000]).unwrap();
    let make = ["make", file.to_str().unwrap(), "--pin"];
    let (done, _, why) = pombo(&make);
    assert!(!done && why.contains("pombo family relay"), "{why}");

    let place = relay_dir.join("relay");
    pombo_relay::admit_family(&place, family.list().unwrap().root()).unwrap();
    let (address, guests, serving) = runtime.block_on(pombo_relay::open(place, ([127, 0, 0, 1], 0).into(), limits)).unwrap();
    runtime.spawn(serving);
    let found = runtime.block_on(pombo_correio_net::relay_link::who_is_at(&address.to_string())).unwrap();
    family.use_relay(Some(&found), &dirs.admin_key()).unwrap();
    let admins = start_with(std::process::Command::new(env!("CARGO_BIN_EXE_pombo")), &maker.0, &[], &[]);
    common::eventually("the admin's device to hand the family over", || !pombo(&make).2.contains("does not know"));
    drop(admins);
    let (done, _, why) = pombo(&make);
    assert!(!done && why.contains("--guests"), "{why}");
    let (door, by_hash) = runtime.block_on(guests.by_hash(([127, 0, 0, 1], 0).into())).unwrap();
    runtime.spawn(by_hash);
    guests.reached_at(vec![door.address]);

    let (done, said, why) = pombo(&make);
    assert!(done, "{said}{why}");
    let link = said.lines().find(|l| l.starts_with(pombo_correio_net::guests::PAGE)).unwrap();
    let pin = said.lines().find_map(|l| l.strip_prefix("PIN: ")).unwrap();
    assert!(pombo_correio_core::guest::Pin::parse(pin).is_some(), "{said}");
    let (_, listed, _) = pombo(&["list"]);
    assert!(listed.contains(link) && listed.contains("holidays.mp4") && listed.contains("not opened yet") && !listed.contains(pin), "{listed}");
    let number = listed.split_whitespace().next().unwrap();
    let (done, _, why) = pombo(&["cancel", number]);
    assert!(done, "{why}");
    assert!(pombo(&["list"]).1.starts_with("No link"));
    assert!(!pombo(&["cancel", number]).0);
}
