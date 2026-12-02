//! Escritas em disco que não podem ficar a meio.

use std::{io::Write, path::Path};

/// Grava `bytes` em `caminho` de uma só vez: escreve ao lado, sincroniza e
/// troca. Uma escrita interrompida deixa o ficheiro antigo intacto, em vez de um
/// registo cortado que, ao ler, se perdia inteiro.
pub(crate) fn gravar_inteiro(caminho: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = caminho.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut novo = caminho.as_os_str().to_owned();
    novo.push(".novo");
    let novo = std::path::PathBuf::from(novo);
    let escrito = std::fs::File::create(&novo).and_then(|mut f| {
        f.write_all(bytes)?;
        f.sync_all()
    });
    if let Err(e) = escrito.and_then(|()| std::fs::rename(&novo, caminho)) {
        let _ = std::fs::remove_file(&novo);
        return Err(e);
    }
    Ok(())
}
