//! O nome com que este dispositivo se apresenta.

use std::process::Command;

/// Quando o sistema não diz o nome.
const NO_NAME: &str = "dispositivo";

/// O maior nome, em bytes: o mDNS não aceita etiquetas de 64 ou mais (a
/// biblioteca entra em pânico na thread dela, e o aparelho deixa de ser
/// descoberto sem ninguém saber).
pub const MAX_NAME: usize = 63;

/// O nome sem espaços à volta e cortado a [`MAIOR_NOME`] bytes, sem partir
/// um carácter.
pub fn limit_to(name: &str) -> String {
    let name = name.trim();
    let mut end = name.len().min(MAX_NAME);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    name[..end].trim_end().to_string()
}

/// A primeira fonte que diga alguma coisa. As outras já não se consultam.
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

/// O nome que o sistema dá a esta máquina. O Android não o expõe a código
/// nativo; a app lê-o à parte.
pub fn from_system() -> String {
    let sources: &[fn() -> Option<String>] = if cfg!(windows) {
        &[|| std::env::var("COMPUTERNAME").ok()]
    } else if cfg!(target_os = "macos") {
        // Não há `/etc/hostname`; o primeiro é o nome que está nas Definições.
        &[
            || command("/usr/sbin/scutil", &["--get", "ComputerName"]),
            || command("/bin/hostname", &["-s"]),
        ]
    } else if cfg!(target_os = "android") {
        &[|| command("getprop", &["ro.product.model"])]
    } else {
        &[
            || std::fs::read_to_string("/etc/hostname").ok(),
            || std::fs::read_to_string("/proc/sys/kernel/hostname").ok(),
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

    /// Corre na integração contínua de cada sistema: onde a leitura do nome falhe,
    /// todos os aparelhos dele se chamam o mesmo e o envio pelo nome não os
    /// distingue.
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
