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
    fn novo(nome: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let d = std::env::temp_dir().join(format!(
            "pombo-identidade-{nome}-{}-{nanos}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Self(d)
    }

    fn path(&self, nome: &str) -> PathBuf {
        self.0.join(nome)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
fn modo(caminho: &Path) -> u32 {
    std::fs::metadata(caminho).unwrap().permissions().mode() & 0o777
}

/// O `0600` só era aplicado na criação. Um ficheiro que já existisse
/// com `0644` continuava largo quando o `load_or_create` o encontrava — mesmo
/// sem mudar o nome, e portanto sem sequer o regravar.
#[cfg(unix)]
#[test]
fn ficheiro_existente_com_modo_largo_e_reapertado_para_0600() {
    let dir = Temp::novo("modo");
    let caminho = dir.path("identidade");

    let original = Identity::generate("dispositivo");
    original.save(&caminho).unwrap();
    std::fs::set_permissions(&caminho, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(modo(&caminho), 0o644);

    // Nome igual: não há regravação, por isso o aperto tem de ser explícito.
    let lida = Identity::load_or_create(&caminho, "dispositivo").unwrap();

    assert_eq!(
        modo(&caminho),
        0o600,
        "a identidade existente ficou legível por terceiros"
    );
    assert_eq!(lida.public().fingerprint(), original.public().fingerprint());
}

/// O `save` seguia a ligação simbólica e escrevia o segredo no alvo,
/// herdando as permissões dele.
#[cfg(unix)]
#[test]
fn save_recusa_ligacao_simbolica() {
    use std::os::unix::fs::symlink;

    let dir = Temp::novo("symlink");
    let alvo = dir.path("alvo");
    let ligacao = dir.path("identidade");

    std::fs::write(&alvo, b"conteudo publico").unwrap();
    std::fs::set_permissions(&alvo, std::fs::Permissions::from_mode(0o644)).unwrap();
    symlink(&alvo, &ligacao).unwrap();

    assert!(
        Identity::generate("x").save(&ligacao).is_err(),
        "save atravessou a ligação simbólica"
    );
    assert_eq!(std::fs::read(&alvo).unwrap(), b"conteudo publico");
    assert_eq!(modo(&alvo), 0o644, "o alvo mudou de permissões");

    // Ligação pendente: também não pode criar o alvo.
    let alvo_ausente = dir.path("nao-existe");
    let pendente = dir.path("pendente");
    symlink(&alvo_ausente, &pendente).unwrap();
    assert!(Identity::generate("x").save(&pendente).is_err());
    assert!(
        std::fs::symlink_metadata(&alvo_ausente).is_err(),
        "o save criou o alvo de uma ligação pendente"
    );
}

/// O `load_or_create` carregava a identidade através de uma ligação
/// simbólica e, se o nome mudasse, regravava o alvo.
#[cfg(unix)]
#[test]
fn load_or_create_recusa_ligacao_simbolica() {
    use std::os::unix::fs::symlink;

    let dir = Temp::novo("symlink-load");
    let real = dir.path("real");
    Identity::generate("real").save(&real).unwrap();

    let ligacao = dir.path("identidade");
    symlink(&real, &ligacao).unwrap();

    assert!(
        Identity::load_or_create(&ligacao, "outro").is_err(),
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
fn falha_de_escrita_nao_apaga_a_identidade_antiga() {
    if let Some(caminho) = std::env::var_os("POMBO_TESTE_ESCRITA_IDENTIDADE") {
        let caminho = PathBuf::from(caminho);
        let id = Identity::load(&caminho).expect("carregar a identidade antes de gravar");
        let _ = id.save(&caminho); // sob o limite, falha
        return;
    }

    let dir = Temp::novo("falha");
    let caminho = dir.path("identidade");
    let original = Identity::generate("antiga");
    original.save(&caminho).unwrap();
    let bytes = std::fs::read(&caminho).unwrap();

    let exe = std::env::current_exe().unwrap();
    let saida = std::process::Command::new("sh")
        .arg("-c")
        .arg(
            "ulimit -f 0; trap '' XFSZ; \
             exec \"$0\" --exact falha_de_escrita_nao_apaga_a_identidade_antiga --nocapture",
        )
        .arg(&exe)
        .env("POMBO_TESTE_ESCRITA_IDENTIDADE", &caminho)
        .output()
        .unwrap();

    let stdout = String::from_utf8_lossy(&saida.stdout);
    let stderr = String::from_utf8_lossy(&saida.stderr);
    assert!(
        saida.status.success(),
        "o processo auxiliar não correu o teste ({}):\nstdout={stdout}\nstderr={stderr}",
        saida.status
    );
    assert!(
        stdout.contains("1 passed"),
        "o processo auxiliar não executou o teste exato:\nstdout={stdout}\nstderr={stderr}"
    );

    assert_eq!(
        std::fs::read(&caminho).unwrap(),
        bytes,
        "a identidade antiga foi alterada por uma escrita que falhou"
    );
    let lida = Identity::load(&caminho).expect("a identidade antiga deixou de carregar");
    assert_eq!(lida.public().fingerprint(), original.public().fingerprint());
}

/// Duas chamadas concorrentes sobre um caminho novo geravam chaves
/// diferentes e a última gravação apagava a da outra; algumas ainda liam o
/// ficheiro a meio. Todas têm de acabar com a mesma identidade e sem erros.
#[test]
fn load_or_create_concorrente_da_uma_so_identidade() {
    const N: usize = 64;
    const VOLTAS: usize = 5;

    for volta in 0..VOLTAS {
        let dir = Temp::novo(&format!("corrida-{volta}"));
        let caminho = Arc::new(dir.path("identidade"));
        let barreira = Arc::new(Barrier::new(N));

        let threads: Vec<_> = (0..N)
            .map(|_| {
                let caminho = Arc::clone(&caminho);
                let barreira = Arc::clone(&barreira);
                std::thread::spawn(move || {
                    barreira.wait();
                    Identity::load_or_create(&caminho, "x").map(|id| id.public().fingerprint())
                })
            })
            .collect();

        let resultados: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
        let falhas = resultados.iter().filter(|r| r.is_err()).count();
        assert_eq!(falhas, 0, "volta {volta}: {falhas} chamadas falharam");

        let distintas: std::collections::HashSet<_> =
            resultados.iter().map(|r| r.as_ref().unwrap()).collect();
        assert_eq!(
            distintas.len(),
            1,
            "volta {volta}: {} identidades distintas no mesmo caminho",
            distintas.len()
        );
    }
}

/// Coerência: a identidade continua legível depois de gravar, carregar, mudar
/// o nome e regravar por cima.
#[test]
fn identidade_continua_legivel_apos_o_ciclo() {
    let dir = Temp::novo("ciclo");
    let caminho = dir.path("sub/dir/identidade");

    let primeira = Identity::load_or_create(&caminho, "antigo").unwrap();
    let segunda = Identity::load_or_create(&caminho, "novo").unwrap();
    assert_eq!(
        primeira.public().fingerprint(),
        segunda.public().fingerprint(),
        "o ciclo trocou as chaves"
    );

    let lida = Identity::load(&caminho).unwrap();
    assert_eq!(
        lida.public().fingerprint(),
        primeira.public().fingerprint(),
        "as chaves mudaram entre a gravação e a leitura"
    );
    assert_eq!(lida.label, "novo");

    let terceira = Identity::generate("terceira");
    terceira.save(&caminho).unwrap();

    // Regravar por cima de um ficheiro que ficou largo também o reaparta.
    #[cfg(unix)]
    {
        std::fs::set_permissions(&caminho, std::fs::Permissions::from_mode(0o644)).unwrap();
        terceira.save(&caminho).unwrap();
        assert_eq!(
            modo(&caminho),
            0o600,
            "save sobre um ficheiro existente não o reapartou"
        );
    }

    assert_eq!(
        Identity::load(&caminho).unwrap().public(),
        terceira.public()
    );
}
