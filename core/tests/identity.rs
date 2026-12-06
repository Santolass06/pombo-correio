//! The identity on disk: permissions, symbolic links, failing writes and
//! simultaneous starts.
#![allow(clippy::disallowed_methods, reason = "os testes releem os ficheiros que eles próprios escreveram")]

#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;
use std::sync::{Arc, Barrier};
use std::time::{SystemTime, UNIX_EPOCH};

use pombo_correio_core::identity::Identity;

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

/// Unique directory, deleted at the end.
struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let d = std::env::temp_dir().join(format!(
            "pombo-identity-{name}-{}-{nanos}",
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

/// The `0600` was only applied at creation. A file that already existed with
/// `0644` stayed loose when `load_or_create` found it, even without a name
/// change, and therefore without even saving it again.
#[cfg(unix)]
#[test]
fn existing_file_with_loose_mode_is_tightened_to_0600() {
    let dir = Temp::new("modo");
    let path = dir.path("identity");

    let original = Identity::generate("dispositivo");
    original.save(&path).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(mode(&path), 0o644);

    // Same name: there is no re-save, so the tightening must be explicit.
    let read_back = Identity::load_or_create(&path, "dispositivo").unwrap();

    assert_eq!(
        mode(&path),
        0o600,
        "the existing identity stayed readable by others"
    );
    assert_eq!(read_back.public().fingerprint(), original.public().fingerprint());
}

/// `save` followed the symbolic link and wrote the secret to the target,
/// inheriting its permissions.
#[cfg(unix)]
#[test]
fn save_rejects_symlink() {
    use std::os::unix::fs::symlink;

    let dir = Temp::new("symlink");
    let target = dir.path("alvo");
    let link = dir.path("identity");

    std::fs::write(&target, b"public content").unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o644)).unwrap();
    symlink(&target, &link).unwrap();

    assert!(
        Identity::generate("x").save(&link).is_err(),
        "save went through the symbolic link"
    );
    assert_eq!(std::fs::read(&target).unwrap(), b"public content");
    assert_eq!(mode(&target), 0o644, "the target changed permissions");

    // Dangling link: it must not create the target either.
    let missing_target = dir.path("nao-existe");
    let pending = dir.path("pendente");
    symlink(&missing_target, &pending).unwrap();
    assert!(Identity::generate("x").save(&pending).is_err());
    assert!(
        std::fs::symlink_metadata(&missing_target).is_err(),
        "save created the target of a dangling link"
    );
}

/// `load_or_create` loaded the identity through a symbolic link and, if the
/// name changed, saved over the target.
#[cfg(unix)]
#[test]
fn load_or_create_rejects_symlink() {
    use std::os::unix::fs::symlink;

    let dir = Temp::new("symlink-load");
    let real = dir.path("real");
    Identity::generate("real").save(&real).unwrap();

    let link = dir.path("identity");
    symlink(&real, &link).unwrap();

    assert!(
        Identity::load_or_create(&link, "outro").is_err(),
        "load_or_create went through the symbolic link"
    );
    assert_eq!(
        Identity::load(&real).unwrap().label,
        "real",
        "the target was saved over through the link"
    );
}

/// `save` truncated the file before writing. A write failure in that window
/// left the old identity destroyed. The file limit (`RLIMIT_FSIZE=0`) is
/// applied to the test binary itself, which runs only this test in a helper
/// process. `SIGXFSZ` is ignored so the write returns `EFBIG` instead of
/// killing the process midway.
#[cfg(unix)]
#[test]
fn write_failure_does_not_erase_the_old_identity() {
    if let Some(path) = std::env::var_os("POMBO_TEST_IDENTITY_WRITE") {
        let path = PathBuf::from(path);
        let id = Identity::load(&path).expect("load the identity before saving");
        let _ = id.save(&path); // under the limit, fails
        return;
    }

    let dir = Temp::new("falha");
    let path = dir.path("identity");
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
        .env("POMBO_TEST_IDENTITY_WRITE", &path)
        .output()
        .unwrap();

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "the helper process did not run the test ({}):\nstdout={stdout}\nstderr={stderr}",
        output.status
    );
    assert!(
        stdout.contains("1 passed"),
        "the helper process did not run the exact test:\nstdout={stdout}\nstderr={stderr}"
    );

    assert_eq!(
        std::fs::read(&path).unwrap(),
        bytes,
        "the old identity was changed by a failed write"
    );
    let read_back = Identity::load(&path).expect("the old identity no longer loads");
    assert_eq!(read_back.public().fingerprint(), original.public().fingerprint());
}

/// Two concurrent calls on a new path generated different keys and the last
/// save erased the other's; some still read the file half-written. All must
/// end with the same identity and no errors.
#[test]
fn concurrent_load_or_create_gives_one_identity() {
    const N: usize = 64;
    const ROUNDS: usize = 5;

    for round in 0..ROUNDS {
        let dir = Temp::new(&format!("corrida-{round}"));
        let path = Arc::new(dir.path("identity"));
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
        assert_eq!(failures, 0, "round {round}: {failures} calls failed");

        let distinct: std::collections::HashSet<_> =
            results.iter().map(|r| r.as_ref().unwrap()).collect();
        assert_eq!(
            distinct.len(),
            1,
            "round {round}: {} distinct identities at the same path",
            distinct.len()
        );
    }
}

/// Consistency: the identity stays readable after saving, loading, renaming
/// and saving over it.
#[test]
fn identity_stays_readable_after_the_cycle() {
    let dir = Temp::new("ciclo");
    let path = dir.path("sub/dir/identity");

    let first = Identity::load_or_create(&path, "antigo").unwrap();
    let second = Identity::load_or_create(&path, "novo").unwrap();
    assert_eq!(
        first.public().fingerprint(),
        second.public().fingerprint(),
        "the cycle swapped the keys"
    );

    let read_back = Identity::load(&path).unwrap();
    assert_eq!(
        read_back.public().fingerprint(),
        first.public().fingerprint(),
        "the keys changed between saving and reading"
    );
    assert_eq!(read_back.label, "novo");

    let third = Identity::generate("terceira");
    third.save(&path).unwrap();

    // Saving over a file that became loose also tightens it again.
    #[cfg(unix)]
    {
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        third.save(&path).unwrap();
        assert_eq!(
            mode(&path),
            0o600,
            "save over an existing file did not tighten it again"
        );
    }

    assert_eq!(
        Identity::load(&path).unwrap().public(),
        third.public()
    );
}
