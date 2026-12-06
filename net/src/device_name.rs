//! The name this device introduces itself with.

use std::process::Command;

/// When the system does not say the name.
const NO_NAME: &str = "dispositivo";

/// The longest name, in bytes: mDNS does not accept labels of 64 or more
/// (the library panics in its own thread, and the device stops being
/// discovered without anyone knowing).
pub const MAX_NAME: usize = 63;

/// The name without surrounding spaces and cut to [`MAX_NAME`] bytes,
/// without breaking a character.
pub fn limit_to(name: &str) -> String {
    let name = name.trim();
    let mut end = name.len().min(MAX_NAME);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    name[..end].trim_end().to_string()
}

/// The first source that says something. The others are not consulted.
fn choose(sources: impl IntoIterator<Item = Option<String>>) -> String {
    sources
        .into_iter()
        .flatten()
        .map(|s| limit_to(&s))
        .find(|s| !s.is_empty())
        .unwrap_or_else(|| NO_NAME.into())
}

fn command(program: &str, arguments: &[&str]) -> Option<String> {
    let output = Command::new(program).args(arguments).output().ok()?;
    output.status.success().then(|| String::from_utf8(output.stdout).ok()).flatten()
}

/// The name the system gives this machine. Android does not expose it to
/// native code; the app reads it separately.
pub fn from_system() -> String {
    let sources: &[fn() -> Option<String>] = if cfg!(windows) {
        &[|| std::env::var("COMPUTERNAME").ok()]
    } else if cfg!(target_os = "macos") {
        // There is no `/etc/hostname`; the first is the name in Settings.
        &[
            || command("/usr/sbin/scutil", &["--get", "ComputerName"]),
            || command("/bin/hostname", &["-s"]),
        ]
    } else if cfg!(target_os = "android") {
        &[|| command("getprop", &["ro.product.model"])]
    } else {
        &[
            || pombo_correio_core::regular::read_text(std::path::Path::new("/etc/hostname"), 4096).ok(),
            || pombo_correio_core::regular::read_text(std::path::Path::new("/proc/sys/kernel/hostname"), 4096).ok(),
        ]
    };
    choose(sources.iter().map(|f| f()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_source_that_says_something_wins() {
        let s = |t: &str| Some(t.to_string());
        assert_eq!(choose([None, s("  \n"), s("azul\n"), s("verde")]), "azul");
        assert_eq!(choose([None, s("")]), NO_NAME);
    }

    /// Runs in each system's continuous integration: where reading the name
    /// fails, all its devices get the same name and sending by name cannot tell
    /// them apart.
    #[test]
    fn a_long_name_is_cut_without_breaking_characters() {
        let long = "á".repeat(40); // 80 bytes
        let cut = limit_to(&long);
        assert!(cut.len() <= MAX_NAME);
        assert_eq!(cut, "á".repeat(31));
        assert_eq!(limit_to("  Tablet da sala \n"), "Tablet da sala");
        assert_eq!(choose([Some("x".repeat(100))]).len(), MAX_NAME);
    }

    #[test]
    fn this_system_says_its_name() {
        assert_ne!(from_system(), NO_NAME);
    }
}
