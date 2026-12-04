//! A identidade em disco: permissões, ligações simbólicas, escritas que falham
//! e arranques em simultâneo.

#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;
use std::sync::{Arc, Barrier};
use std::time::{SystemTime, UNIX_EPOCH};

use pombo_correio_core::identity::Identity;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

/// Diretório único, apagado no fim.
struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let d = std::env::temp_dir().join(format!(
            "pombo-identidade-{name}-{}-{nanos}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Self(d)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// O `0600` só era aplicado na criação. Um ficheiro que já existisse
/// com `0644` continuava largo quando o `load_or_create` o encontrava — mesmo
/// sem mudar o nome, e portanto sem sequer o regravar.
#[cfg(unix)]
#[test]
fn existing_file_with_loose_mode_is_tightened_to_0600() {
    let dir = Temp::new("modo");
    let path = dir.path("identidade");

    let original = Identity::generate("dispositivo");
    original.save(&path).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(mode(&path), 0o644);

    // Nome igual: não há regravação, por isso o aperto tem de ser explícito.
    let read_back = Identity::load_or_create(&path, "dispositivo").unwrap();

    assert_eq!(
        mode(&path),
        0o600,
        "a identidade existente ficou legível por terceiros"
    );
    assert_eq!(read_back.public().fingerprint(), original.public().fingerprint());
}

/// O `save` seguia a ligação simbólica e escrevia o segredo no alvo,
/// herdando as permissões dele.
#[cfg(unix)]
#[test]
fn save_rejects_symlink() {
    use std::os::unix::fs::symlink;

    let dir = Temp::new("symlink");
    let target = dir.path("alvo");
    let link = dir.path("identidade");

    std::fs::write(&target, b"conteudo publico").unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644)).unwrap();
    symlink(&target, &link).unwrap();

    assert!(
        Identity::generate("x").save(&link).is_err(),
        "save atravessou a ligação simbólica"
    );
    assert_eq!(std::fs::read(&target).unwrap(), b"conteudo publico");
    assert_eq!(mode(&target), 0o644, "o alvo mudou de permissões");

    // Ligação pendente: também não pode criar o alvo.
    let missing_target = dir.path("nao-existe");
    let pending = dir.path("pendente");
    symlink(&missing_target, &pending).unwrap();
    assert!(Identity::generate("x").save(&pending).is_err());
    assert!(
        std::fs::symlink_metadata(&missing_target).is_err(),
        "o save criou o alvo de uma ligação pendente"
    );
}

/// O `load_or_create` carregava a identidade através de uma ligação
/// simbólica e, se o nome mudasse, regravava o alvo.
#[cfg(unix)]
#[test]
fn load_or_create_rejects_symlink() {
    use std::os::unix::fs::symlink;

    let dir = Temp::new("symlink-load");
    let real = dir.path("real");
    Identity::generate("real").save(&real).unwrap();

    let link = dir.path("identidade");
    symlink(&real, &link).unwrap();

    assert!(
        Identity::load_or_create(&link, "outro").is_err(),
        "load_or_create atravessou a ligação simbólica"
    );
    assert_eq!(
        Identity::load(&real).unwrap().label,
        "real",
        "o alvo foi regravado através da ligação"
    );
}

/// O `save` truncava o ficheiro antes de escrever. Uma falha de
/// escrita nessa janela deixava a identidade antiga destruída. O limite de
/// ficheiro (`RLIMIT_FSIZE=0`) é aplicado ao próprio binário de testes, que
/// corre só este teste num processo auxiliar. `SIGXFSZ` é ignorado para a
/// escrita devolver `EFBIG` em vez de matar o processo a meio.
#[cfg(unix)]
#[test]
fn write_failure_does_not_erase_the_old_identity() {
    if let Some(path) = std::env::var_os("POMBO_TESTE_ESCRITA_IDENTIDADE") {
        let path = PathBuf::from(path);
        let id = Identity::load(&path).expect("carregar a identidade antes de gravar");
        let _ = id.save(&path); // sob o limite, falha
        return;
    }

    let dir = Temp::new("falha");
    let path = dir.path("identidade");
    let original = Identity::generate("antiga");
    original.save(&path).unwrap();
    let bytes = std::fs::read(&path).unwrap();

    let exe = std::env::current_exe().unwrap();
    let output = std::process::Command::new("sh")
        .arg("-c")
        .arg(
            "ulimit -f 0; trap '' XFSZ; \
             exec \"$0\" --exact write_failure_does_not_erase_the_old_identity --nocapture",
        )
        .arg(&exe)
        .env("POMBO_TESTE_ESCRITA_IDENTIDADE", &path)
        .output()
        .unwrap();

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "o processo auxiliar não correu o teste ({}):\nstdout={stdout}\nstderr={stderr}",
        output.status
    );
    assert!(
        stdout.contains("1 passed"),
        "o processo auxiliar não executou o teste exato:\nstdout={stdout}\nstderr={stderr}"
    );

    assert_eq!(
        std::fs::read(&path).unwrap(),
        bytes,
        "a identidade antiga foi alterada por uma escrita que falhou"
    );
    let read_back = Identity::load(&path).expect("a identidade antiga deixou de carregar");
    assert_eq!(read_back.public().fingerprint(), original.public().fingerprint());
}

/// Duas chamadas concorrentes sobre um caminho novo geravam chaves
/// diferentes e a última gravação apagava a da outra; algumas ainda liam o
/// ficheiro a meio. Todas têm de acabar com a mesma identidade e sem erros.
#[test]
fn concurrent_load_or_create_gives_one_identity() {
    const N: usize = 64;
    const ROUNDS: usize = 5;

    for round in 0..ROUNDS {
        let dir = Temp::new(&format!("corrida-{round}"));
        let path = Arc::new(dir.path("identidade"));
        let barrier = Arc::new(Barrier::new(N));

        let threads: Vec<_> = (0..N)
            .map(|_| {
                let path = Arc::clone(&path);
                let barrier = Arc::clone(&barrier);
                std::thread::spawn(move || {
                    barrier.wait();
                    Identity::load_or_create(&path, "x").map(|id| id.public().fingerprint())
                })
            })
            .collect();

        let results: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
        let failures = results.iter().filter(|r| r.is_err()).count();
        assert_eq!(failures, 0, "volta {round}: {failures} chamadas falharam");

        let distinct: std::collections::HashSet<_> =
            results.iter().map(|r| r.as_ref().unwrap()).collect();
        assert_eq!(
            distinct.len(),
            1,
            "volta {round}: {} identidades distintas no mesmo caminho",
            distinct.len()
        );
    }
}

/// Coerência: a identidade continua legível depois de gravar, carregar, mudar
/// o nome e regravar por cima.
#[test]
fn identity_stays_readable_after_the_cycle() {
    let dir = Temp::new("ciclo");
    let path = dir.path("sub/dir/identidade");

    let first = Identity::load_or_create(&path, "antigo").unwrap();
    let second = Identity::load_or_create(&path, "novo").unwrap();
    assert_eq!(
        first.public().fingerprint(),
        second.public().fingerprint(),
        "o ciclo trocou as chaves"
    );

    let read_back = Identity::load(&path).unwrap();
    assert_eq!(
        read_back.public().fingerprint(),
        first.public().fingerprint(),
        "as chaves mudaram entre a gravação e a leitura"
    );
    assert_eq!(read_back.label, "novo");

    let third = Identity::generate("terceira");
    third.save(&path).unwrap();

    // Regravar por cima de um ficheiro que ficou largo também o reaparta.
    #[cfg(unix)]
    {
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        third.save(&path).unwrap();
        assert_eq!(
            mode(&path),
            0o600,
            "save sobre um ficheiro existente não o reapartou"
        );
    }

    assert_eq!(
        Identity::load(&path).unwrap().public(),
        third.public()
    );
}
