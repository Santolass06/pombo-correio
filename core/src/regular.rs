use std::{fs::File, io::Read, path::Path};

fn not_regular(path: &Path) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::InvalidInput,
        format!("{} não é um ficheiro normal (ligação, pasta ou FIFO)", path.display()),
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

pub fn read(path: &Path, limit: u64) -> std::io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!("{} passa de {limit} bytes", path.display()),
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
        let d = dir("tipos");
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
}
