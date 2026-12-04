//! Ida e volta real: dois processos, um socket, um ficheiro.
//!
//! Cobre o que os testes de unidade não alcançam — o enquadramento do fluxo no
//! recetor, que é a parte do protocolo mais fácil de partir sem dar por isso.

use std::io::{BufRead, BufReader, Write};

/// Diretório temporário que se limpa sozinho.
struct Temp(std::path::PathBuf);

impl Temp {
    fn novo(nome: &str) -> Self {
        let d = std::env::temp_dir().join(format!("pombo-e2e-{nome}-{}", std::process::id()));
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
struct Processo(std::process::Child);

impl Drop for Processo {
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
fn arrancar_recetor(dados: &std::path::Path, aceitar: &[&std::path::Path]) -> (Processo, u16) {
    arrancar(std::process::Command::new(env!("CARGO_BIN_EXE_pombo")), dados, aceitar)
}

/// `comando` é o que corre o programa; leva a seguir os argumentos do recetor.
fn arrancar(mut comando: std::process::Command, dados: &std::path::Path, aceitar: &[&std::path::Path]) -> (Processo, u16) {
    comando.args(["--dados", dados.to_str().unwrap(), "receber", "--porta", "0"]);
    for quem in aceitar {
        comando.args(["--aceitar", &numero_de(quem)]);
    }
    let mut filho = comando
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("arrancar o recetor");

    let saida = BufReader::new(filho.stdout.take().unwrap());
    let (envia, recebe) = std::sync::mpsc::channel();

    // O tubo tem de continuar a ser drenado depois de encontrada a porta. Se o
    // leitor fosse largado aqui, o `println!` seguinte do recetor apanhava
    // EPIPE e rebentava o processo a meio da transferência.
    std::thread::spawn(move || {
        let mut anunciada = false;
        for linha in saida.lines().map_while(Result::ok) {
            if !anunciada && let Some((_, p)) = linha.rsplit_once("porta ") {
                anunciada = true;
                let _ = envia.send(p.trim().parse::<u16>().expect("porta numérica"));
            }
        }
    });

    let porta = recebe
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("o recetor não anunciou a porta");

    (Processo(filho), porta)
}

/// O número de segurança que o aparelho com estes dados mostra.
fn numero_de(dados: &std::path::Path) -> String {
    let saida = std::process::Command::new(env!("CARGO_BIN_EXE_pombo"))
        .args(["--dados", dados.to_str().unwrap(), "identidade"])
        .output()
        .expect("correr pombo identidade");
    let texto = String::from_utf8(saida.stdout).unwrap();
    let (_, numero) = texto.split_once("Número de segurança: ").expect("sem número");
    numero.trim().to_string()
}

/// Envia como quem já comparou o número do recetor.
fn enviar(dados: &std::path::Path, ficheiro: &std::path::Path, porta: u16, recetor: &std::path::Path) -> std::process::Output {
    enviar_com(dados, ficheiro, porta, &["--confirmar", &numero_de(recetor)])
}

fn enviar_com(dados: &std::path::Path, ficheiro: &std::path::Path, porta: u16, extra: &[&str]) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_pombo"))
        .args([
            "--dados",
            dados.to_str().unwrap(),
            "enviar",
            ficheiro.to_str().unwrap(),
            &format!("127.0.0.1:{porta}"),
        ])
        .args(extra)
        .output()
        .expect("correr o emissor")
}

#[test]
fn quem_nao_foi_aceite_nao_entrega_e_o_codigo_diz_porque() {
    let emissor = Temp::novo("emissor5");
    let recetor = Temp::novo("recetor5");
    let origem = emissor.join("nota.txt");
    std::fs::write(&origem, b"ola").unwrap();

    // Sem aceitar ninguém: recusa.
    let guarda = arrancar_recetor(&recetor.0, &[]);
    let saida = enviar(&emissor.0, &origem, guarda.1, &recetor.0);
    assert_eq!(saida.status.code(), Some(4), "{}", String::from_utf8_lossy(&saida.stdout));
    let texto = String::from_utf8_lossy(&saida.stdout);
    assert!(texto.contains(&numero_de(&emissor.0)), "não mostrou o número deste aparelho: {texto}");
    assert!(!recetor.join("recebidos/nota.txt").exists());
    drop(guarda);

    // Arrancado a aceitá-lo, passa; e fica aceite para a vez seguinte.
    let guarda = arrancar_recetor(&recetor.0, &[&emissor.0]);
    assert!(enviar(&emissor.0, &origem, guarda.1, &recetor.0).status.success());
    drop(guarda);
    let guarda = arrancar_recetor(&recetor.0, &[]);
    let segundo = emissor.join("outra.txt");
    std::fs::write(&segundo, b"outra").unwrap();
    assert!(enviar(&emissor.0, &segundo, guarda.1, &recetor.0).status.success());
    assert_eq!(std::fs::read(recetor.join("recebidos/outra.txt")).unwrap(), b"outra");
}

#[test]
fn destino_por_confirmar_nao_recebe_e_o_codigo_diz_porque() {
    let emissor = Temp::novo("emissor4");
    let recetor = Temp::novo("recetor4");
    let origem = emissor.join("nota.txt");
    std::fs::write(&origem, b"segredo").unwrap();
    let (_guarda, porta) = arrancar_recetor(&recetor.0, &[&emissor.0]);
    let numero = numero_de(&recetor.0);

    let saida = enviar_com(&emissor.0, &origem, porta, &[]);
    assert_eq!(saida.status.code(), Some(3));
    let texto = String::from_utf8_lossy(&saida.stdout);
    assert!(texto.contains(&format!("--confirmar \"{numero}\"")), "não mostrou como confirmar: {texto}");
    assert!(!recetor.join("recebidos/nota.txt").exists());

    assert!(enviar(&emissor.0, &origem, porta, &recetor.0).status.success());
    // Fica confirmado: a seguir já não é preciso.
    assert!(enviar_com(&emissor.0, &origem, porta, &[]).status.success());
    assert_eq!(std::fs::read(recetor.join("recebidos/nota.txt")).unwrap(), b"segredo");
}

#[test]
fn ficheiro_atravessa_a_rede_byte_a_byte() {
    let emissor = Temp::novo("emissor");
    let recetor = Temp::novo("recetor");

    // Tamanho escolhido para dar vários blocos e um último bloco incompleto:
    // é onde o enquadramento do fluxo se parte.
    let tamanho = pombo_correio_core::chunk::CHUNK_SIZE * 3 + 12_345;
    let conteudo: Vec<u8> = (0..tamanho).map(|i| (i % 251) as u8).collect();

    let origem = emissor.join("ferias.bin");
    std::fs::File::create(&origem)
        .unwrap()
        .write_all(&conteudo)
        .unwrap();

    let (_guarda, porta) = arrancar_recetor(&recetor.0, &[&emissor.0]);
    let saida = enviar(&emissor.0, &origem, porta, &recetor.0);
    assert!(
        saida.status.success(),
        "envio falhou: {}",
        String::from_utf8_lossy(&saida.stderr)
    );

    let chegou = std::fs::read(recetor.join("recebidos/ferias.bin")).expect("ficheiro recebido");
    assert_eq!(chegou.len(), conteudo.len(), "tamanho diferente");
    assert!(chegou == conteudo, "conteúdo diferente");
}

#[test]
fn reenviar_o_mesmo_ficheiro_nao_o_duplica() {
    // A segunda tentativa encontra a transferência já completa e não escreve
    // nada de novo — é o caso degenerado da retoma.
    let emissor = Temp::novo("emissor2");
    let recetor = Temp::novo("recetor2");

    let origem = emissor.join("nota.txt");
    std::fs::write(&origem, b"conteudo pequeno").unwrap();

    let (_guarda, porta) = arrancar_recetor(&recetor.0, &[&emissor.0]);
    assert!(enviar(&emissor.0, &origem, porta, &recetor.0).status.success());
    assert!(enviar(&emissor.0, &origem, porta, &recetor.0).status.success());

    assert_eq!(
        std::fs::read(recetor.join("recebidos/nota.txt")).unwrap(),
        b"conteudo pequeno"
    );
}

/// Só em Linux: o recetor corre com um limite ao tamanho dos ficheiros, que
/// falha a escrita a meio como um disco sem espaço.
#[cfg(target_os = "linux")]
#[test]
fn disco_cheio_no_destino_sai_com_codigo_de_erro() {
    use pombo_correio_core::chunk::CHUNK_SIZE;

    let emissor = Temp::novo("emissor3");
    let recetor = Temp::novo("recetor3");
    let origem = emissor.join("a.bin");
    std::fs::write(&origem, vec![5u8; 3 * CHUNK_SIZE]).unwrap();

    // Blocos de 512 ou 1024 bytes, conforme a `sh`: 1 ou 2 MiB, menos do que o
    // ficheiro. Sem o `trap`, o sistema matava o processo em vez de falhar.
    let mut limitado = std::process::Command::new("sh");
    limitado.args(["-c", r#"ulimit -f 2048; trap '' XFSZ; exec "$0" "$@""#, env!("CARGO_BIN_EXE_pombo")]);
    let (_guarda, porta) = arrancar(limitado, &recetor.0, &[&emissor.0]);

    let saida = enviar(&emissor.0, &origem, porta, &recetor.0);
    let texto = String::from_utf8_lossy(&saida.stdout);
    assert!(texto.contains("não conseguiu gravar"), "não falhou por falta de espaço: {texto}");
    assert_eq!(saida.status.code(), Some(1), "um script daria o envio por bom");
}

/// Compares `text` with `snapshots/<name>`, or writes it when
/// `POMBO_UPDATE_SNAPSHOTS` is set (see `rede/tests/snapshots.rs`, S7b).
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
    let sender = Temp::novo("snap-sender");
    let receiver = Temp::novo("snap-receiver");
    let source = sender.join("file.bin");
    std::fs::write(&source, b"snapshot").unwrap();
    let (_guard, port) = arrancar_recetor(&receiver.0, &[&sender.0]);
    let out = enviar(&sender.0, &source, port, &receiver.0);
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
