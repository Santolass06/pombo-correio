//! Os registos de confiança em disco (`destinos.json`, `aceites.json`): gravados
//! como a identidade — de uma só vez, só para o dono, sem seguir ligações
//! simbólicas — e lidos com limite.

use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
};

/// Maior registo que se lê. Um aparelho por linha de umas cem letras dá para
/// milhares de aparelhos; um ficheiro maior é lixo ou um ataque, e lê-se como
/// vazio (volta a perguntar, nunca deixa passar).
pub(crate) const LIMITE: u64 = 1 << 20;

fn ao_lado(caminho: &Path) -> PathBuf {
    let mut novo = caminho.as_os_str().to_owned();
    novo.push(".novo");
    novo.into()
}

fn ligacao(caminho: &Path) -> bool {
    std::fs::symlink_metadata(caminho).is_ok_and(|m| m.is_symlink())
}

/// Grava `bytes` em `caminho` de uma só vez: escreve ao lado, sincroniza e
/// troca. Uma escrita interrompida deixa o ficheiro antigo intacto. Em Unix o
/// ficheiro nasce `0600`. Recusa uma ligação simbólica no lugar do registo; a
/// do lado, que alguém tenha posto, apaga-se (apagar uma ligação não toca no
/// ficheiro para onde aponta) e o ficheiro novo só se cria se não existir.
pub(crate) fn gravar_inteiro(caminho: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if ligacao(caminho) {
        return Err(std::io::Error::other("o registo é uma ligação simbólica"));
    }
    if let Some(dir) = caminho.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let novo = ao_lado(caminho);
    match std::fs::remove_file(&novo) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut opcoes = std::fs::OpenOptions::new();
    opcoes.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opcoes.mode(0o600);
    }
    let escrito = opcoes.open(&novo).and_then(|mut f| {
        f.write_all(bytes)?;
        f.sync_all()
    });
    if let Err(e) = escrito.and_then(|()| std::fs::rename(&novo, caminho)) {
        let _ = std::fs::remove_file(&novo);
        return Err(e);
    }
    Ok(())
}

/// Grava `bytes` num ficheiro que **ainda não existe** (nunca por cima de
/// outro, nem através de uma ligação simbólica), `0600` em Unix. Para o que se
/// leva do aparelho, como o ficheiro da raiz: escrever por cima podia apagar a
/// única cópia de uma chave.
///
/// Escreve-se ao lado, sincroniza-se e só então se publica com o nome final:
/// um processo morto a meio deixa, no máximo, o ficheiro do lado — nunca um
/// ficheiro vazio ou a meio com o nome do backup.
pub(crate) fn gravar_novo(caminho: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let ja_existe = || std::io::Error::from(std::io::ErrorKind::AlreadyExists);
    if std::fs::symlink_metadata(caminho).is_ok() {
        return Err(ja_existe());
    }
    let novo = ao_lado(caminho);
    match std::fs::remove_file(&novo) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let mut opcoes = std::fs::OpenOptions::new();
    opcoes.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opcoes.mode(0o600);
    }
    let escrito = opcoes.open(&novo).and_then(|mut f| {
        f.write_all(bytes)?;
        f.sync_all()
    });
    // Uma ligação física falha se o nome já existir: publica sem sobrepor.
    // Onde o sistema de ficheiros não as tem (FAT, numa pen), muda-se o nome,
    // depois de ver que está livre.
    let publicado = escrito.and_then(|()| match std::fs::hard_link(&novo, caminho) {
        Ok(()) => std::fs::remove_file(&novo),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(e),
        Err(_) if std::fs::symlink_metadata(caminho).is_ok() => Err(ja_existe()),
        Err(_) => std::fs::rename(&novo, caminho),
    });
    if let Err(e) = publicado {
        let _ = std::fs::remove_file(&novo);
        return Err(e);
    }
    sincronizar_pasta(caminho);
    Ok(())
}

/// Sincroniza a pasta, para a entrada nova não se perder num corte de energia.
/// Só em Unix; noutros sistemas a pasta não se abre assim.
pub(crate) fn sincronizar_pasta(caminho: &Path) {
    #[cfg(unix)]
    if let Some(pasta) = caminho.parent().filter(|p| !p.as_os_str().is_empty()) {
        let _ = std::fs::File::open(pasta).and_then(|d| d.sync_all());
    }
    #[cfg(not(unix))]
    let _ = caminho;
}

/// Lê um registo. Em falta, ilegível, ligação simbólica ou maior do que
/// [`LIMITE`]: `None`, que quem chama trata como vazio. Em Unix, um registo de
/// uma versão antiga, legível por todos, fica só para o dono (como a
/// identidade ao carregar).
pub(crate) fn ler(caminho: &Path) -> Option<Vec<u8>> {
    ler_com_limite(caminho, LIMITE)
}

/// Como [`ler`], com outro limite.
pub(crate) fn ler_com_limite(caminho: &Path, limite: u64) -> Option<Vec<u8>> {
    // Só um ficheiro normal: nem ligação simbólica, nem um FIFO, que prendia
    // quem o abrisse à espera de alguém a escrever.
    if !std::fs::symlink_metadata(caminho).is_ok_and(|m| m.is_file()) {
        return None;
    }
    let ficheiro = std::fs::File::open(caminho).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = ficheiro.set_permissions(std::fs::Permissions::from_mode(0o600));
    }
    let mut bytes = Vec::new();
    ficheiro.take(limite + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limite).then_some(bytes)
}

/// Um registo de impressão digital → nome, como o guardam `destinos.json` e
/// `aceites.json`.
pub(crate) type Registo = std::collections::HashMap<String, String>;

/// Lê um registo; qualquer problema dá um vazio.
pub(crate) fn ler_registo(caminho: &Path) -> Registo {
    ler(caminho).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Acrescenta `chave → nome` ao registo, gravando **primeiro** e só depois
/// mudando a memória: se a gravação falhar, a memória fica como o disco, e o
/// aparelho volta a ser perguntado em vez de passar só nesta sessão.
pub(crate) fn acrescentar(
    caminho: Option<&Path>,
    registo: &mut Registo,
    chave: String,
    nome: String,
) -> anyhow::Result<()> {
    use anyhow::Context;
    let mut novo = registo.clone();
    novo.insert(chave, nome);
    if let Some(caminho) = caminho {
        gravar_inteiro(caminho, &serde_json::to_vec_pretty(&novo)?)
            .with_context(|| format!("não consegui gravar {}", caminho.display()))?;
    }
    *registo = novo;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pasta(nome: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pombo-disco-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn grava_so_para_o_dono_e_le_de_volta() {
        let d = pasta("dono");
        let f = d.join("r.json");
        gravar_inteiro(&f, b"{}").unwrap();
        gravar_inteiro(&f, b"{\"a\":1}").unwrap();
        assert_eq!(ler(&f).unwrap(), b"{\"a\":1}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn se_a_gravacao_falhar_a_memoria_fica_como_estava() {
        let d = pasta("falha");
        // Uma pasta no lugar do ficheiro: a troca final falha.
        let f = d.join("r.json");
        std::fs::create_dir_all(f.join("dentro")).unwrap();
        let mut registo = Registo::new();
        assert!(acrescentar(Some(&f), &mut registo, "a".into(), "A".into()).is_err());
        assert!(registo.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn um_registo_antigo_legivel_por_todos_fica_so_para_o_dono() {
        use std::os::unix::fs::PermissionsExt;
        let d = pasta("antigo");
        let f = d.join("r.json");
        std::fs::write(&f, b"{}").unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(ler(&f).unwrap(), b"{}");
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn gravar_novo_nunca_escreve_por_cima() {
        let d = pasta("novo");
        let f = d.join("raiz.pombo");
        // Um ficheiro do lado deixado por um processo morto não atrapalha.
        std::fs::write(ao_lado(&f), b"meio").unwrap();
        gravar_novo(&f, b"primeiro").unwrap();
        assert!(!ao_lado(&f).exists(), "ficou o ficheiro do lado");
        assert_eq!(gravar_novo(&f, b"segundo").unwrap_err().kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&f).unwrap(), b"primeiro");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
            let alvo = d.join("alvo");
            std::os::unix::fs::symlink(&alvo, d.join("ligacao")).unwrap();
            assert!(gravar_novo(&d.join("ligacao"), b"x").is_err());
            assert!(!alvo.exists());
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn grande_demais_le_se_como_nada() {
        let d = pasta("grande");
        let f = d.join("r.json");
        std::fs::write(&f, vec![b' '; LIMITE as usize + 1]).unwrap();
        assert!(ler(&f).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn um_fifo_le_se_como_nada_sem_prender() {
        let d = pasta("fifo");
        let f = d.join("familia.json");
        assert!(std::process::Command::new("mkfifo").arg(&f).status().unwrap().success());
        assert!(ler(&f).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[cfg(unix)]
    #[test]
    fn nao_segue_ligacoes_simbolicas() {
        let d = pasta("ligacao");
        let alvo = d.join("alvo");
        std::fs::write(&alvo, b"intacto").unwrap();

        // Uma ligação posta no lugar do ficheiro do lado: apaga-se, e o alvo
        // fica como estava.
        let f = d.join("r.json");
        std::os::unix::fs::symlink(&alvo, ao_lado(&f)).unwrap();
        gravar_inteiro(&f, b"{}").unwrap();
        assert_eq!(std::fs::read(&alvo).unwrap(), b"intacto");

        // No lugar do próprio registo: recusa gravar e lê-se como nada.
        let g = d.join("g.json");
        std::os::unix::fs::symlink(&alvo, &g).unwrap();
        assert!(gravar_inteiro(&g, b"{}").is_err());
        assert!(ler(&g).is_none());
        assert_eq!(std::fs::read(&alvo).unwrap(), b"intacto");
        let _ = std::fs::remove_dir_all(&d);
    }
}
