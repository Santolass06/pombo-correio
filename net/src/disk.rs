use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
};

pub(crate) const LIMIT: u64 = 1 << 20;

fn beside(path: &Path) -> PathBuf {
    let mut new = path.as_os_str().to_owned();
    new.push(".new");
    new.into()
}

fn link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink())
}

pub(crate) fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if link(path) {
        return Err(std::io::Error::other("o registo é uma ligação simbólica"));
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let new = beside(path);
    match std::fs::remove_file(&new) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let written = options.open(&new).and_then(|mut f| {
        f.write_all(bytes)?;
        f.sync_all()
    });
    if let Err(e) = written.and_then(|()| std::fs::rename(&new, path)) {
        let _ = std::fs::remove_file(&new);
        return Err(e);
    }
    Ok(())
}

pub(crate) fn save_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let already_exists = || std::io::Error::from(std::io::ErrorKind::AlreadyExists);
    if std::fs::symlink_metadata(path).is_ok() {
        return Err(already_exists());
    }
    let new = beside(path);
    match std::fs::remove_file(&new) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let written = options.open(&new).and_then(|mut f| {
        f.write_all(bytes)?;
        f.sync_all()
    });
    let published = written.and_then(|()| match std::fs::hard_link(&new, path) {
        Ok(()) => std::fs::remove_file(&new),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(e),
        Err(_) if std::fs::symlink_metadata(path).is_ok() => Err(already_exists()),
        Err(_) => std::fs::rename(&new, path),
    });
    if let Err(e) = published {
        let _ = std::fs::remove_file(&new);
        return Err(e);
    }
    sync_dir(path);
    Ok(())
}

pub(crate) fn sync_dir(path: &Path) {
    #[cfg(unix)]
    if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        #[expect(clippy::disallowed_methods, reason = "a pasta abre-se só para o fsync")]
        let _ = std::fs::File::open(dir).and_then(|d| d.sync_all());
    }
    #[cfg(not(unix))]
    let _ = path;
}

pub(crate) fn read(path: &Path) -> Option<Vec<u8>> {
    read_with_limit(path, LIMIT)
}

pub(crate) fn read_with_limit(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let file = pombo_correio_core::regular::open(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

pub(crate) type Log = std::collections::HashMap<String, String>;

pub(crate) fn read_record_map(path: &Path) -> Log {
    read(path).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub(crate) fn append(
    path: Option<&Path>,
    log: &mut Log,
    key: String,
    name: String,
) -> anyhow::Result<()> {
    use anyhow::Context;
    let mut new = log.clone();
    new.insert(key, name);
    if let Some(path) = path {
        write_whole(path, &serde_json::to_vec_pretty(&new)?)
            .with_context(|| format!("não consegui gravar {}", path.display()))?;
    }
    *log = new;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pombo-disco-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn saves_owner_only_and_reads_back() {
        let d = dir("dono");
        let f = d.join("r.json");
        write_whole(&f, b"{}").unwrap();
        write_whole(&f, b"{\"a\":1}").unwrap();
        assert_eq!(read(&f).unwrap(), b"{\"a\":1}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn if_saving_fails_memory_stays_as_it_was() {
        let d = dir("falha");
        let f = d.join("r.json");
        std::fs::create_dir_all(f.join("dentro")).unwrap();
        let mut log = Log::new();
        assert!(append(Some(&f), &mut log, "a".into(), "A".into()).is_err());
        assert!(log.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn an_old_world_readable_log_becomes_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let d = dir("antigo");
        let f = d.join("r.json");
        std::fs::write(&f, b"{}").unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(read(&f).unwrap(), b"{}");
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn save_new_never_overwrites() {
        let d = dir("novo");
        let f = d.join("raiz.pombo");
        std::fs::write(beside(&f), b"meio").unwrap();
        save_new(&f, b"primeiro").unwrap();
        assert!(!beside(&f).exists(), "the file alongside was left");
        assert_eq!(save_new(&f, b"segundo").unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&f).unwrap(), b"primeiro");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
            let target = d.join("alvo");
            std::os::unix::fs::symlink(&target, d.join("ligacao")).unwrap();
            assert!(save_new(&d.join("ligacao"), b"x").is_err());
            assert!(!target.exists());
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn too_big_reads_as_nothing() {
        let d = dir("grande");
        let f = d.join("r.json");
        std::fs::write(&f, vec![b' '; LIMIT as usize + 1]).unwrap();
        assert!(read(&f).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_reads_as_nothing_without_hanging() {
        let d = dir("fifo");
        let f = d.join("family.json");
        assert!(std::process::Command::new("mkfifo").arg(&f).status().unwrap().success());
        assert!(read(&f).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn does_not_follow_symlinks() {
        let d = dir("ligacao");
        let target = d.join("alvo");
        std::fs::write(&target, b"intacto").unwrap();

        let f = d.join("r.json");
        std::os::unix::fs::symlink(&target, beside(&f)).unwrap();
        write_whole(&f, b"{}").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"intacto");

        let g = d.join("g.json");
        std::os::unix::fs::symlink(&target, &g).unwrap();
        assert!(write_whole(&g, b"{}").is_err());
        assert!(read(&g).is_none());
        assert_eq!(std::fs::read(&target).unwrap(), b"intacto");
        let _ = std::fs::remove_dir_all(&d);
    }
}
