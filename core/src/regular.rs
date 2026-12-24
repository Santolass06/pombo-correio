use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
};

fn not_regular(path: &Path) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        format!("{} is not a regular file (link, folder or FIFO)", path.display()),
    )
}

pub fn open(path: &Path) -> std::io::Result<File> {
    if !std::fs::symlink_metadata(path)?.is_file() {
        return Err(not_regular(path));
    }
    #[allow(clippy::disallowed_methods)]
    let file = File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(not_regular(path));
    }
    Ok(file)
}

pub fn open_with(path: &Path, options: &OpenOptions) -> std::io::Result<File> {
    match std::fs::symlink_metadata(path) {
        Ok(m) if !m.is_file() => return Err(not_regular(path)),
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    #[expect(clippy::disallowed_methods, reason = "this is the one gateway: the type was checked above and again below")]
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(not_regular(path));
    }
    Ok(file)
}

pub fn beside(path: &Path) -> PathBuf {
    let mut new = path.as_os_str().to_owned();
    new.push(".new");
    new.into()
}

fn write_afresh(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let _ = std::fs::remove_file(path);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = open_with(path, &options)?;
    file.write_all(bytes)?;
    file.sync_all()
}

pub fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if std::fs::symlink_metadata(path).is_ok_and(|m| !m.is_file()) {
        return Err(not_regular(path));
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let new = beside(path);
    let written = write_afresh(&new, bytes);
    if let Err(e) = written.and_then(|()| std::fs::rename(&new, path)) {
        let _ = std::fs::remove_file(&new);
        return Err(e);
    }
    sync_dir(path);
    Ok(())
}

pub fn save_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let already_exists = || std::io::Error::from(std::io::ErrorKind::AlreadyExists);
    if std::fs::symlink_metadata(path).is_ok() {
        return Err(already_exists());
    }
    let new = beside(path);
    let written = write_afresh(&new, bytes);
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

pub fn set_aside(path: &Path, suffix: &str) -> std::io::Result<PathBuf> {
    for n in 0..1000 {
        let mut to = path.as_os_str().to_owned();
        to.push(suffix);
        if n > 0 {
            to.push(format!("-{n}"));
        }
        let to = PathBuf::from(to);
        match std::fs::symlink_metadata(&to) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::rename(path, &to)?;
                sync_dir(&to);
                return Ok(to);
            }
            Err(e) => return Err(e),
            Ok(_) => {}
        }
    }
    Err(std::io::Error::other(format!("{} has too many set-aside copies already", path.display())))
}

pub fn sync_dir(path: &Path) {
    #[cfg(unix)]
    if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        #[expect(clippy::disallowed_methods, reason = "a folder is opened only to fsync it")]
        let _ = std::fs::File::open(dir).and_then(|d| d.sync_all());
    }
    #[cfg(not(unix))]
    let _ = path;
}

pub fn read(path: &Path, limit: u64) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("{} is over {limit} bytes", path.display()),
        ));
    }
    Ok(bytes)
}

pub fn read_text(path: &Path, limit: u64) -> std::io::Result<String> {
    String::from_utf8(read(path, limit)?).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("pombo-regular-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn only_a_regular_file_within_the_limit_is_read() {
        let d = dir("kinds");
        let file = d.join("f");
        std::fs::write(&file, b"abc").unwrap();
        assert_eq!(read(&file, 3).unwrap(), b"abc");
        assert!(read(&file, 2).is_err());
        assert_eq!(read_text(&file, 3).unwrap(), "abc");
        std::fs::write(d.join("binary"), [0xff, 0xfe]).unwrap();
        assert!(read_text(&d.join("binary"), 10).is_err(), "invalid UTF-8 read as text");
        assert!(read(&d, 10).is_err());
        assert!(read(&d.join("nothing"), 10).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&file, d.join("link")).unwrap();
            assert!(read(&d.join("link"), 10).is_err());
            assert!(std::process::Command::new("mkfifo").arg(d.join("fifo")).status().unwrap().success());
            assert!(read(&d.join("fifo"), 10).is_err(), "a FIFO was opened");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn open_with_refuses_what_is_not_a_regular_file_without_blocking() {
        let d = dir("open-with");
        assert!(std::process::Command::new("mkfifo").arg(d.join("fifo")).status().unwrap().success());
        std::os::unix::fs::symlink(d.join("target"), d.join("link")).unwrap();
        let mut write = OpenOptions::new();
        write.write(true).create(true).truncate(false);
        let (tx, rx) = std::sync::mpsc::channel();
        let (inside, options) = (d.clone(), write.clone());
        std::thread::spawn(move || {
            for name in ["fifo", "link", "."] {
                let _ = tx.send((name, open_with(&inside.join(name), &options).map(drop).map_err(|e| e.kind())));
            }
        });
        for _ in 0..3 {
            let (name, opened) = rx.recv_timeout(std::time::Duration::from_secs(30)).expect("open_with blocked");
            assert_eq!(opened, Err(std::io::ErrorKind::InvalidInput), "{name}");
        }
        assert!(!d.join("target").exists(), "a link was followed");
        assert!(open_with(&d.join("new"), &write).is_ok());
    }

    #[test]
    fn set_aside_never_replaces_an_earlier_copy() {
        let d = dir("set-aside");
        let f = d.join("family.json");
        for content in [b"one", b"two"] {
            std::fs::write(&f, content).unwrap();
            set_aside(&f, ".old").unwrap();
        }
        assert_eq!(read(&d.join("family.json.old"), 10).unwrap(), b"one");
        assert_eq!(read(&d.join("family.json.old-1"), 10).unwrap(), b"two");
        assert!(!f.exists());
    }

    #[cfg(unix)]
    #[test]
    fn write_whole_refuses_a_name_that_is_not_a_regular_file() {
        let d = dir("write-whole-kinds");
        assert!(std::process::Command::new("mkfifo").arg(d.join("fifo")).status().unwrap().success());
        std::fs::create_dir(d.join("folder")).unwrap();
        std::os::unix::fs::symlink(d.join("target"), d.join("link")).unwrap();
        for name in ["fifo", "folder", "link"] {
            assert!(write_whole(&d.join(name), b"x").is_err(), "{name} was written");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_record_is_not_written_while_what_stands_beside_it_cannot_be_cleared() {
        let d = dir("blocked-beside");
        let f = d.join("record");
        write_whole(&f, b"one").unwrap();
        std::fs::create_dir(beside(&f)).unwrap();
        assert!(write_whole(&f, b"two").is_err());
        assert_eq!(read(&f, 10).unwrap(), b"one");
        std::fs::create_dir(beside(&d.join("other"))).unwrap();
        assert!(save_new(&d.join("other"), b"two").is_err());
        assert!(!d.join("other").exists());
        std::fs::remove_dir(beside(&f)).unwrap();
        std::fs::write(beside(&f), b"left by a write cut short").unwrap();
        write_whole(&f, b"two").unwrap();
        assert_eq!(read(&f, 10).unwrap(), b"two");
    }

    #[test]
    fn write_whole_replaces_and_leaves_nothing_beside() {
        let d = dir("write-whole");
        let f = d.join("sub/record");
        write_whole(&f, b"one").unwrap();
        write_whole(&f, b"two").unwrap();
        assert_eq!(read(&f, 10).unwrap(), b"two");
        assert!(!beside(&f).exists());
    }
}
