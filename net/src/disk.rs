use std::{io::Read, path::Path};

pub(crate) const LIMIT: u64 = 1 << 20;

pub(crate) use pombo_correio_core::regular::{save_new, sync_dir, write_whole};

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

pub fn free_space(folder: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        let s = rustix::fs::statvfs(folder).ok()?;
        s.f_bavail.checked_mul(s.f_frsize)
    }
    #[cfg(windows)]
    {
        free_space_on_windows(folder)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = folder;
        None
    }
}

#[cfg(windows)]
#[expect(unsafe_code, reason = "Windows gives the free space only through GetDiskFreeSpaceExW")]
fn free_space_on_windows(folder: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = folder.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut available = 0u64;
    // SAFETY: `wide` is NUL-terminated and outlives the call, `available` is a valid u64, the two other outputs may be null.
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &raw mut available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(available)
}

pub(crate) type Log = std::collections::HashMap<String, String>;

fn read_if_whole(path: &Path) -> Option<Log> {
    read(path).and_then(|b| serde_json::from_slice(&b).ok())
}

pub(crate) fn read_record_map(path: &Path) -> Log {
    read_if_whole(path).unwrap_or_default()
}

pub(crate) fn refresh(path: &Path, log: &mut Log) {
    if let Some(saved) = read_if_whole(path) {
        *log = saved;
    }
}

fn number_of(key: &str) -> Option<String> {
    let fingerprint = <[u8; 32]>::try_from(hex::decode(key).ok()?).ok()?;
    Some(pombo_correio_core::identity::safety_number_of(&fingerprint))
}

pub(crate) fn others_called(path: Option<&Path>, log: &mut Log, name: &str, number: &str) -> Vec<String> {
    if let Some(path) = path {
        refresh(path, log);
    }
    log.iter()
        .filter(|(_, label)| crate::displayable(label) == crate::displayable(name))
        .filter_map(|(key, _)| number_of(key))
        .filter(|n| crate::digits(n) != crate::digits(number))
        .collect()
}

pub(crate) fn forget(path: Option<&Path>, log: &mut Log, number: &str) -> anyhow::Result<bool> {
    let mut forgotten = false;
    change(path, log, |new| {
        let had = new.len();
        new.retain(|key, _| number_of(key).is_none_or(|n| crate::digits(&n) != crate::digits(number)));
        forgotten = new.len() < had;
    })?;
    Ok(forgotten)
}

pub(crate) fn append(
    path: Option<&Path>,
    log: &mut Log,
    key: String,
    name: String,
) -> anyhow::Result<()> {
    change(path, log, |new| drop(new.insert(key, name)))
}

fn change(path: Option<&Path>, log: &mut Log, make: impl FnOnce(&mut Log)) -> anyhow::Result<()> {
    use anyhow::Context;
    if let Some(path) = path {
        refresh(path, log);
    }
    let mut new = log.clone();
    make(&mut new);
    if let Some(path) = path {
        write_whole(path, &serde_json::to_vec_pretty(&new)?)
            .with_context(|| format!("could not save {}", path.display()))?;
    }
    *log = new;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_free_space_of_a_real_folder_is_known_and_of_a_missing_one_is_not() {
        let here = free_space(&std::env::temp_dir()).expect("no free space for the temporary folder");
        assert!(here > 0);
        assert_eq!(free_space(Path::new("/this/folder/does/not/exist")), None);
    }
    use pombo_correio_core::regular::beside;
    use std::path::PathBuf;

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
        let d = dir("failure");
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
        let d = dir("new");
        let f = d.join("root.pombo");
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
        let d = dir("large");
        let f = d.join("r.json");
        std::fs::write(&f, vec![b' '; usize::try_from(LIMIT).unwrap() + 1]).unwrap();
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
