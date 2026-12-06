//! The trust records on disk (`destinations.json`, `trusted.json`): saved like the
//! identity (all at once, owner-only, without following symbolic links) and
//! read with a limit.

use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
};

/// Largest record that is read. One device per line of about a hundred
/// letters allows thousands of devices; a larger file is garbage or an
/// attack, and reads as empty (asks again, never lets anything through).
pub(crate) const LIMIT: u64 = 1 << 20;

fn beside(path: &Path) -> PathBuf {
    let mut new = path.as_os_str().to_owned();
    new.push(".new");
    new.into()
}

fn link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink())
}

/// Saves `bytes` to `path` all at once: writes alongside, syncs and swaps. An
/// interrupted write leaves the old file intact. On Unix the file is born
/// `0600`. Rejects a symbolic link in place of the record; one alongside,
/// which someone may have put there, is deleted (deleting a link does not
/// touch the file it points to) and the new file is only created if it does
/// not exist.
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

/// Saves `bytes` to a file that **does not exist yet** (never over another,
/// nor through a symbolic link), `0600` on Unix. For what is taken off the
/// device, like the root file: writing over could erase the only copy of a
/// key.
///
/// It is written alongside, synced, and only then published under the final
/// name: a process killed midway leaves, at most, the file alongside, never
/// an empty or half-written file under the backup's name.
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
    // A hard link fails if the name already exists: publishes without
    // overwriting. Where the file system has none (FAT, on a USB stick), it is
    // renamed, after checking the name is free.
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

/// Syncs the folder, so the new entry is not lost in a power cut. Unix only;
/// on other systems the folder cannot be opened like this.
pub(crate) fn sync_dir(path: &Path) {
    #[cfg(unix)]
    if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        let _ = std::fs::File::open(dir).and_then(|d| d.sync_all());
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Reads a record. Missing, unreadable, a symbolic link or larger than
/// [`LIMIT`]: `None`, which the caller treats as empty. On Unix, a record
/// from an old version, world-readable, becomes owner-only (like the identity
/// when loading).
pub(crate) fn read(path: &Path) -> Option<Vec<u8>> {
    read_with_limit(path, LIMIT)
}

/// Like [`read`], with another limit.
pub(crate) fn read_with_limit(path: &Path, limit: u64) -> Option<Vec<u8>> {
    // Only a regular file: neither a symbolic link, nor a FIFO, which would hang
    // whoever opened it waiting for a writer.
    if !std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
        return None;
    }
    let file = std::fs::File::open(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit).then_some(bytes)
}

/// A fingerprint → name record, as `destinations.json` and `trusted.json` store
/// it.
pub(crate) type Log = std::collections::HashMap<String, String>;

/// Reads a record; any problem gives an empty one.
pub(crate) fn read_record_map(path: &Path) -> Log {
    read(path).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Adds `key → name` to the record, saving **first** and only then changing
/// memory: if saving fails, memory stays as the disk is, and the device is
/// asked again instead of passing only for this session.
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
        // A folder in place of the file: the final swap fails.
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
        // A file alongside left by a killed process does not get in the way.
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

        // A link put in place of the file alongside: it is deleted, and the target
        // stays as it was.
        let f = d.join("r.json");
        std::os::unix::fs::symlink(&target, beside(&f)).unwrap();
        write_whole(&f, b"{}").unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"intacto");

        // In place of the record itself: refuses to save and reads as nothing.
        let g = d.join("g.json");
        std::os::unix::fs::symlink(&target, &g).unwrap();
        assert!(write_whole(&g, b"{}").is_err());
        assert!(read(&g).is_none());
        assert_eq!(std::fs::read(&target).unwrap(), b"intacto");
        let _ = std::fs::remove_dir_all(&d);
    }
}
