//! Ida e volta real: dois processos, um socket, um ficheiro.
//!
//! Cobre o que os testes de unidade não alcançam — o enquadramento do fluxo no
//! recetor, que é a parte do protocolo mais fácil de partir sem dar por isso.

use std::io::{BufRead, BufReader, Write};

/// Diretório temporário que se limpa sozinho.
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

/// Mata o processo quando o teste acaba, mesmo se falhar a meio.
struct Process(std::process::Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Arranca o recetor e espera até saber em que porta ficou.
///
/// Pedir a porta 0 deixa o sistema escolher uma livre; adivinhar um número
/// fixo tornaria o teste dependente do que mais estivesse a correr na máquina.
/// `aceitar`: as pastas dos aparelhos que este aceita de antemão.
fn start_receiver(data_dir: &std::path::Path, accept: &[&std::path::Path]) -> (Process, u16) {
    start(std::process::Command::new(env!("CARGO_BIN_EXE_pombo")), data_dir, accept)
}

/// `comando` é o que corre o programa; leva a seguir os argumentos do recetor.
fn start(mut command: std::process::Command, data_dir: &std::path::Path, accept: &[&std::path::Path]) -> (Process, u16) {
    command.args(["--dados", data_dir.to_str().unwrap(), "receber", "--porta", "0"]);
    for who in accept {
        command.args(["--aceitar", &number_of(who)]);
    }
    let mut child = command
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("arrancar o recetor");

    let output = BufReader::new(child.stdout.take().unwrap());
    let (sends, receives) = std::sync::mpsc::channel();

    // O tubo tem de continuar a ser drenado depois de encontrada a porta. Se o
    // leitor fosse largado aqui, o `println!` seguinte do recetor apanhava
    // EPIPE e rebentava o processo a meio da transferência.
    std::thread::spawn(move || {
        let mut announced = false;
        for line in output.lines().map_while(Result::ok) {
            if !announced && let Some((_, p)) = line.rsplit_once("porta ") {
                announced = true;
                let _ = sends.send(p.trim().parse::<u16>().expect("porta numérica"));
            }
        }
    });

    let port = receives
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("o recetor não anunciou a porta");

    (Process(child), port)
}

/// O número de segurança que o aparelho com estes dados mostra.
fn number_of(data_dir: &std::path::Path) -> String {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_pombo"))
        .args(["--dados", data_dir.to_str().unwrap(), "identidade"])
        .output()
        .expect("correr pombo identidade");
    let text = String::from_utf8(output.stdout).unwrap();
    let (_, number) = text.split_once("Número de segurança: ").expect("sem número");
    number.trim().to_string()
}

/// Envia como quem já comparou o número do recetor.
fn send(data_dir: &std::path::Path, file: &std::path::Path, port: u16, receiver: &std::path::Path) -> std::process::Output {
    send_with(data_dir, file, port, &["--confirmar", &number_of(receiver)])
}

fn send_with(data_dir: &std::path::Path, file: &std::path::Path, port: u16, extra: &[&str]) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_pombo"))
        .args([
            "--dados",
            data_dir.to_str().unwrap(),
            "enviar",
            file.to_str().unwrap(),
            &format!("127.0.0.1:{port}"),
        ])
        .args(extra)
        .output()
        .expect("correr o emissor")
}

#[test]
fn a_sender_not_accepted_does_not_deliver_and_the_exit_code_says_why() {
    let sender = Temp::new("emissor5");
    let receiver = Temp::new("recetor5");
    let source_path = sender.join("nota.txt");
    std::fs::write(&source_path, b"ola").unwrap();

    // Sem aceitar ninguém: recusa.
    let guard = start_receiver(&receiver.0, &[]);
    let output = send(&sender.0, &source_path, guard.1, &receiver.0);
    assert_eq!(output.status.code(), Some(4), "{}", String::from_utf8_lossy(&output.stdout));
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains(&number_of(&sender.0)), "não mostrou o número deste aparelho: {text}");
    assert!(!receiver.join("recebidos/nota.txt").exists());
    drop(guard);

    // Arrancado a aceitá-lo, passa; e fica aceite para a vez seguinte.
    let guard = start_receiver(&receiver.0, &[&sender.0]);
    assert!(send(&sender.0, &source_path, guard.1, &receiver.0).status.success());
    drop(guard);
    let guard = start_receiver(&receiver.0, &[]);
    let second = sender.join("outra.txt");
    std::fs::write(&second, b"outra").unwrap();
    assert!(send(&sender.0, &second, guard.1, &receiver.0).status.success());
    assert_eq!(std::fs::read(receiver.join("recebidos/outra.txt")).unwrap(), b"outra");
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
    assert!(text.contains(&format!("--confirmar \"{number}\"")), "não mostrou como confirmar: {text}");
    assert!(!receiver.join("recebidos/nota.txt").exists());

    assert!(send(&sender.0, &source_path, port, &receiver.0).status.success());
    // Fica confirmado: a seguir já não é preciso.
    assert!(send_with(&sender.0, &source_path, port, &[]).status.success());
    assert_eq!(std::fs::read(receiver.join("recebidos/nota.txt")).unwrap(), b"segredo");
}

#[test]
fn file_crosses_the_network_byte_for_byte() {
    let sender = Temp::new("emissor");
    let receiver = Temp::new("recetor");

    // Tamanho escolhido para dar vários blocos e um último bloco incompleto:
    // é onde o enquadramento do fluxo se parte.
    let size = pombo_correio_core::chunk::CHUNK_SIZE * 3 + 12_345;
    let content: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();

    let source_path = sender.join("ferias.bin");
    std::fs::File::create(&source_path)
        .unwrap()
        .write_all(&content)
        .unwrap();

    let (_guard, port) = start_receiver(&receiver.0, &[&sender.0]);
    let output = send(&sender.0, &source_path, port, &receiver.0);
    assert!(
        output.status.success(),
        "envio falhou: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let arrived = std::fs::read(receiver.join("recebidos/ferias.bin")).expect("ficheiro recebido");
    assert_eq!(arrived.len(), content.len(), "tamanho diferente");
    assert!(arrived == content, "conteúdo diferente");
}

#[test]
fn resending_the_same_file_does_not_duplicate_it() {
    // A segunda tentativa encontra a transferência já completa e não escreve
    // nada de novo — é o caso degenerado da retoma.
    let sender = Temp::new("emissor2");
    let receiver = Temp::new("recetor2");

    let source_path = sender.join("nota.txt");
    std::fs::write(&source_path, b"conteudo pequeno").unwrap();

    let (_guard, port) = start_receiver(&receiver.0, &[&sender.0]);
    assert!(send(&sender.0, &source_path, port, &receiver.0).status.success());
    assert!(send(&sender.0, &source_path, port, &receiver.0).status.success());

    assert_eq!(
        std::fs::read(receiver.join("recebidos/nota.txt")).unwrap(),
        b"conteudo pequeno"
    );
}

/// Só em Linux: o recetor corre com um limite ao tamanho dos ficheiros, que
/// falha a escrita a meio como um disco sem espaço.
#[cfg(target_os = "linux")]
#[test]
fn full_disk_at_destination_exits_with_error_code() {
    use pombo_correio_core::chunk::CHUNK_SIZE;

    let sender = Temp::new("emissor3");
    let receiver = Temp::new("recetor3");
    let source_path = sender.join("a.bin");
    std::fs::write(&source_path, vec![5u8; 3 * CHUNK_SIZE]).unwrap();

    // Blocos de 512 ou 1024 bytes, conforme a `sh`: 1 ou 2 MiB, menos do que o
    // ficheiro. Sem o `trap`, o sistema matava o processo em vez de falhar.
    let mut limited = std::process::Command::new("sh");
    limited.args(["-c", r#"ulimit -f 2048; trap '' XFSZ; exec "$0" "$@""#, env!("CARGO_BIN_EXE_pombo")]);
    let (_guard, port) = start(limited, &receiver.0, &[&sender.0]);

    let output = send(&sender.0, &source_path, port, &receiver.0);
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("não conseguiu gravar"), "não falhou por falta de espaço: {text}");
    assert_eq!(output.status.code(), Some(1), "um script daria o envio por bom");
}

/// Compares `text` with `snapshots/<name>`, or writes it when
/// `POMBO_UPDATE_SNAPSHOTS` is set (see `net/tests/snapshots.rs`, S7b).
fn check_snapshot(name: &str, text: &str) {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots").join(name);
    if std::env::var_os("POMBO_UPDATE_SNAPSHOTS").is_some() {
        std::fs::write(&path, text).unwrap();
        return;
    }
    let saved = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("missing snapshot {}", path.display()));
    assert_eq!(saved, text, "snapshot {name} changed");
}

/// The help of every command: the command and flag names, and the text a
/// person reads (which stays in Portuguese until S16).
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

/// The names both data folders end up with after a transfer.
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
            out.push(p.strip_prefix(root).unwrap().display().to_string());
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
