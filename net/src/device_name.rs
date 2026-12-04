//! O nome com que este dispositivo se apresenta.

use std::process::Command;

/// Quando o sistema não diz o nome.
const SEM_NOME: &str = "dispositivo";

/// O maior nome, em bytes: o mDNS não aceita etiquetas de 64 ou mais (a
/// biblioteca entra em pânico na thread dela, e o aparelho deixa de ser
/// descoberto sem ninguém saber).
pub const MAIOR_NOME: usize = 63;

/// O nome sem espaços à volta e cortado a [`MAIOR_NOME`] bytes, sem partir
/// um carácter.
pub fn limitar(nome: &str) -> String {
    let nome = nome.trim();
    let mut fim = nome.len().min(MAIOR_NOME);
    while !nome.is_char_boundary(fim) {
        fim -= 1;
    }
    nome[..fim].trim_end().to_string()
}

/// A primeira fonte que diga alguma coisa. As outras já não se consultam.
fn escolher(fontes: impl IntoIterator<Item = Option<String>>) -> String {
    fontes
        .into_iter()
        .flatten()
        .map(|s| limitar(&s))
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
    fn um_nome_comprido_corta_se_sem_partir_caracteres() {
        let longo = "á".repeat(40); // 80 bytes
        let cortado = limitar(&longo);
        assert!(cortado.len() <= MAIOR_NOME);
        assert_eq!(cortado, "á".repeat(31));
        assert_eq!(limitar("  Tablet da sala \n"), "Tablet da sala");
        assert_eq!(escolher([Some("x".repeat(100))]).len(), MAIOR_NOME);
    }

    #[test]
    fn este_sistema_diz_o_nome() {
        assert_ne!(do_sistema(), SEM_NOME);
    }
}
