//! O nome com que este dispositivo se apresenta.

use std::process::Command;

/// Quando o sistema não diz o nome.
const SEM_NOME: &str = "dispositivo";

/// A primeira fonte que diga alguma coisa. As outras já não se consultam.
fn escolher(fontes: impl IntoIterator<Item = Option<String>>) -> String {
    fontes
        .into_iter()
        .flatten()
        .map(|s| s.trim().to_string())
        .find(|s| !s.is_empty())
        .unwrap_or_else(|| SEM_NOME.into())
}

fn comando(programa: &str, argumentos: &[&str]) -> Option<String> {
    let saida = Command::new(programa).args(argumentos).output().ok()?;
    saida.status.success().then(|| String::from_utf8(saida.stdout).ok()).flatten()
}

/// O nome que o sistema dá a esta máquina. O Android não o expõe a código
/// nativo; a app lê-o à parte.
pub fn do_sistema() -> String {
    let fontes: &[fn() -> Option<String>] = if cfg!(windows) {
        &[|| std::env::var("COMPUTERNAME").ok()]
    } else if cfg!(target_os = "macos") {
        // Não há `/etc/hostname`; o primeiro é o nome que está nas Definições.
        &[
            || comando("/usr/sbin/scutil", &["--get", "ComputerName"]),
            || comando("/bin/hostname", &["-s"]),
        ]
    } else if cfg!(target_os = "android") {
        &[|| comando("getprop", &["ro.product.model"])]
    } else {
        &[
            || std::fs::read_to_string("/etc/hostname").ok(),
            || std::fs::read_to_string("/proc/sys/kernel/hostname").ok(),
        ]
    };
    escolher(fontes.iter().map(|f| f()))
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn ganha_a_primeira_fonte_que_diga_alguma_coisa() {
        let s = |t: &str| Some(t.to_string());
        assert_eq!(escolher([None, s("  \n"), s("azul\n"), s("verde")]), "azul");
        assert_eq!(escolher([None, s("")]), SEM_NOME);
    }

    /// Corre na integração contínua de cada sistema: onde a leitura do nome falhe,
    /// todos os aparelhos dele se chamam o mesmo e o envio pelo nome não os
    /// distingue.
    #[test]
    fn este_sistema_diz_o_nome() {
        assert_ne!(do_sistema(), SEM_NOME);
    }
}
