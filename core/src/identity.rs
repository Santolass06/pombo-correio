//! Identidade de dispositivo.
//!
//! Cada dispositivo detém dois pares de chaves:
//!
//! - **Ed25519** para *assinar* — prova de quem enviou o quê.
//! - **X25519** para *cifrar* — envelope das chaves de transferência.
//!
//! São separados de propósito: usar a mesma chave para assinatura e acordo de
//! chaves é possível mas frágil, e a conversão Ed25519→X25519 abre um flanco
//! desnecessário quando gerar dois pares custa microssegundos.
//!
//! A impressão digital pública é apresentada ao utilizador em grupos numéricos
//! ao estilo do Signal, e não em hexadecimal — o objetivo é que dois familiares
//! consigam compará-la em voz alta ao telefone.

use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use x25519_dalek::{PublicKey as XPublicKey, StaticSecret};
use zeroize::Zeroizing;

use crate::{Error, Result};

/// O início do ficheiro de identidade no formato com soma (ver «Correções do
/// core antes dos vetores» no PLANO). Sem ela, é o formato de antes.
const MARCA: &[u8; 8] = b"POMBO-ID";
const VERSAO_DO_FICHEIRO: u8 = 2;
/// Marca, versão, as duas chaves.
const CABECA: usize = MARCA.len() + 1 + 64;
const SOMA: usize = 32;

/// A soma que apanha um ficheiro estragado (não um atacante: esse recalcula-a).
fn soma(bytes: &[u8]) -> [u8; SOMA] {
    let mut h = blake3::Hasher::new_derive_key("pombo-identidade-v2");
    h.update(bytes);
    *h.finalize().as_bytes()
}

fn estragada(porque: &str) -> Error {
    Error::InvalidKey(format!("identidade estragada ({porque}); não se substitui por outra"))
}

/// A parte pública de uma identidade — o que se troca ao emparelhar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicIdentity {
    /// Chave de verificação Ed25519.
    pub verifying: [u8; 32],
    /// Chave pública X25519.
    pub encrypting: [u8; 32],
    /// Nome legível escolhido pelo utilizador ("Telemóvel azul").
    pub label: String,
}

impl PublicIdentity {
    /// Impressão digital estável, derivada de **ambas** as chaves.
    ///
    /// Incluir as duas é deliberado: se só cobrisse a de assinatura, um atacante
    /// poderia trocar a chave de cifra mantendo a impressão digital intacta.
    pub fn fingerprint(&self) -> [u8; 32] {
        let mut h = blake3::Hasher::new();
        h.update(b"pombo-id-v1");
        h.update(&self.verifying);
        h.update(&self.encrypting);
        *h.finalize().as_bytes()
    }

    /// Impressão digital em seis grupos de cinco dígitos, para leitura em voz alta.
    pub fn safety_number(&self) -> String {
        let fp = self.fingerprint();
        fp.chunks(4)
            .take(6)
            .map(|w| {
                let n = u32::from_be_bytes([w[0], w[1], w[2], w[3]]);
                format!("{:05}", n % 100_000)
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn verifying_key(&self) -> Result<VerifyingKey> {
        VerifyingKey::from_bytes(&self.verifying)
            .map_err(|e| Error::InvalidKey(format!("Ed25519: {e}")))
    }

    pub fn encrypting_key(&self) -> XPublicKey {
        XPublicKey::from(self.encrypting)
    }

    /// Verifica uma assinatura produzida por este dispositivo. Estrita, como a
    /// da lista da família: a branda aceita, de uma chave de ordem baixa,
    /// assinaturas que «conferem» com qualquer mensagem.
    pub fn verify(&self, msg: &[u8], sig: &[u8; 64]) -> Result<()> {
        let vk = self.verifying_key()?;
        vk.verify_strict(msg, &Signature::from_bytes(sig))
            .map_err(|_| Error::BadSignature)
    }
}

fn ao_lado(caminho: &std::path::Path, sufixo: &str) -> std::path::PathBuf {
    let mut nome = caminho.as_os_str().to_owned();
    nome.push(sufixo);
    nome.into()
}

/// Uma ligação simbólica no lugar da identidade levaria o segredo para outro
/// sítio, ou traria de lá outra identidade.
fn recusar_ligacao(caminho: &std::path::Path) -> Result<()> {
    if std::fs::symlink_metadata(caminho).is_ok_and(|m| m.is_symlink()) {
        return Err(Error::Io(std::io::Error::other(
            "o ficheiro de identidade é uma ligação simbólica",
        )));
    }
    Ok(())
}

/// Tranca até o ficheiro devolvido ser largado. Onde o sistema não saiba
/// trancar, segue-se sem trinco.
fn trancar(caminho: &std::path::Path) -> Result<std::fs::File> {
    let ficheiro = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(caminho)?;
    match ficheiro.lock() {
        Err(e) if e.kind() != std::io::ErrorKind::Unsupported => Err(e.into()),
        _ => Ok(ficheiro),
    }
}

/// Identidade completa, com as partes secretas. Nunca sai do dispositivo.
/// Copiá-la não espalha segredos soltos: cada chave apaga-se ao largar.
#[derive(Clone)]
pub struct Identity {
    signing: SigningKey,
    secret: StaticSecret,
    pub label: String,
}

impl Identity {
    /// Gera uma identidade nova a partir do CSPRNG do sistema.
    pub fn generate(label: impl Into<String>) -> Self {
        let mut rng = rand::rng();
        Self {
            signing: SigningKey::generate(&mut rng),
            secret: StaticSecret::random_from_rng(&mut rng),
            label: label.into(),
        }
    }

    /// Reconstrói a partir do material guardado em disco.
    pub fn from_secret_bytes(signing: [u8; 32], secret: [u8; 32], label: impl Into<String>) -> Self {
        Self {
            signing: SigningKey::from_bytes(&signing),
            secret: StaticSecret::from(secret),
            label: label.into(),
        }
    }

    /// Material secreto, só para gravar: apaga-se ao largar. Para outra
    /// cópia da identidade, `clone`.
    fn secret_bytes(&self) -> (Zeroizing<[u8; 32]>, Zeroizing<[u8; 32]>) {
        (Zeroizing::new(self.signing.to_bytes()), Zeroizing::new(self.secret.to_bytes()))
    }

    pub fn public(&self) -> PublicIdentity {
        PublicIdentity {
            verifying: self.signing.verifying_key().to_bytes(),
            encrypting: XPublicKey::from(&self.secret).to_bytes(),
            label: self.label.clone(),
        }
    }

    pub fn sign(&self, msg: &[u8]) -> [u8; 64] {
        self.signing.sign(msg).to_bytes()
    }

    /// Grava a identidade em disco.
    ///
    /// Formato: `"POMBO-ID"`, a versão (`2`), 32 bytes de assinatura, 32 de
    /// cifra, o nome, e uma soma de 32 bytes de tudo o que vem antes. Sem
    /// serializador: são campos de tamanho fixo e um resto.
    ///
    /// Escreve-se ao lado e troca-se no fim: uma escrita que falhe a meio deixa
    /// a identidade antiga intacta. Em Unix o ficheiro nasce `0600`, antes de
    /// levar o segredo.
    pub fn save(&self, path: &std::path::Path) -> Result<()> {
        recusar_ligacao(path)?;
        let (s, e) = self.secret_bytes();
        let mut bytes = Zeroizing::new(Vec::with_capacity(CABECA + self.label.len() + SOMA));
        bytes.extend_from_slice(MARCA);
        bytes.push(VERSAO_DO_FICHEIRO);
        bytes.extend_from_slice(&*s);
        bytes.extend_from_slice(&*e);
        bytes.extend_from_slice(self.label.as_bytes());
        let conferencia = soma(&bytes);
        bytes.extend_from_slice(&conferencia);

        let novo = ao_lado(path, ".novo");
        // Sobra de uma gravação interrompida.
        match std::fs::remove_file(&novo) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }

        use std::io::Write;
        let escrito = opts.open(&novo).and_then(|mut f| {
            f.write_all(&bytes)?;
            f.sync_all()
        });
        if let Err(e) = escrito.and_then(|()| std::fs::rename(&novo, path)) {
            let _ = std::fs::remove_file(&novo);
            return Err(e.into());
        }
        Ok(())
    }

    /// Lê a identidade gravada por [`Identity::save`] (ou no formato de antes,
    /// sem marca nem soma).
    pub fn load(path: &std::path::Path) -> Result<Self> {
        Ok(Self::ler(path)?.0)
    }

    /// A identidade, e se veio no formato de antes (para a regravar).
    fn ler(path: &std::path::Path) -> Result<(Self, bool)> {
        let bytes = Zeroizing::new(std::fs::read(path)?);
        let (chaves, nome, antiga) = if let Some(resto) = bytes.strip_prefix(MARCA.as_slice()) {
            if bytes.len() < CABECA + SOMA {
                return Err(estragada("curta demais"));
            }
            if resto[0] != VERSAO_DO_FICHEIRO {
                return Err(Error::InvalidKey(format!("ficheiro de identidade da versão {}, que esta não lê", resto[0])));
            }
            let (corpo, conferencia) = bytes.split_at(bytes.len() - SOMA);
            if soma(corpo) != conferencia {
                return Err(estragada("a soma não bate"));
            }
            (&corpo[MARCA.len() + 1..CABECA], &corpo[CABECA..], false)
        } else {
            if bytes.len() < 64 {
                return Err(Error::InvalidKey(format!(
                    "ficheiro de identidade tem {} bytes, precisa de pelo menos 64",
                    bytes.len()
                )));
            }
            (&bytes[..64], &bytes[64..], true)
        };

        let signing: [u8; 32] = chaves[..32].try_into().expect("fatia de 32");
        let secret: [u8; 32] = chaves[32..].try_into().expect("fatia de 32");
        let label = String::from_utf8(nome.to_vec())
            .map_err(|_| Error::InvalidKey("o nome não é UTF-8 válido".into()))?;

        Ok((Self::from_secret_bytes(signing, secret, label), antiga))
    }

    /// Lê a identidade se existir; gera-a e grava-a se não existir.
    ///
    /// Se já existir mas o nome tiver mudado — por exemplo, o utilizador
    /// renomeou o dispositivo nas definições —, atualiza-o e regrava. As chaves
    /// não mudam, por isso a impressão digital mantém-se e o dispositivo
    /// continua conhecido dos outros; só passa a mostrar o nome novo.
    pub fn load_or_create(path: &std::path::Path, label: impl Into<String>) -> Result<Self> {
        let label = label.into();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // Um de cada vez: dois arranques ao mesmo tempo geravam duas
        // identidades, e a segunda apagava a primeira.
        let _trinco = trancar(&ao_lado(path, ".trinco"))?;
        recusar_ligacao(path)?;
        match Self::ler(path) {
            Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                let id = Self::generate(label);
                id.save(path)?;
                Ok(id)
            }
            Ok((mut id, antiga)) => {
                // Uma cópia ou uma versão antiga podem tê-lo deixado legível.
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
                }
                // O formato de antes passa ao de agora (com soma).
                if id.label != label || antiga {
                    id.label = label;
                    id.save(path)?;
                }
                Ok(id)
            }
            Err(e) => Err(e),
        }
    }

    /// Segredo partilhado Diffie-Hellman com outro dispositivo.
    ///
    /// O resultado bruto nunca deve ser usado como chave — passa sempre por
    /// [`Identity::shared_key`], que aplica derivação.
    ///
    /// Recusa uma chave de ordem baixa: o segredo seria público (zero), e quem
    /// visse a troca derivava a chave.
    fn dh(&self, peer: &XPublicKey) -> Result<Zeroizing<[u8; 32]>> {
        let partilhado = self.secret.diffie_hellman(peer);
        if !partilhado.was_contributory() {
            return Err(Error::InvalidKey("chave X25519 de ordem baixa".into()));
        }
        Ok(Zeroizing::new(partilhado.to_bytes()))
    }

    /// Diffie-Hellman com uma chave pública avulsa.
    ///
    /// Usado pelo envelope, onde o outro lado é uma chave efémera que não
    /// pertence a nenhuma identidade conhecida.
    pub(crate) fn dh_with(&self, peer: &XPublicKey) -> Result<Zeroizing<[u8; 32]>> {
        self.dh(peer)
    }

    /// Chave simétrica derivada, ligada a um contexto específico.
    ///
    /// O `context` separa domínios: a chave que embrulha uma transferência não
    /// pode ser reutilizável noutro ponto do protocolo.
    pub fn shared_key(&self, peer: &PublicIdentity, context: &str) -> Result<[u8; 32]> {
        let shared = self.dh(&peer.encrypting_key())?;

        // Ordenar as duas chaves públicas torna a derivação simétrica: ambos os
        // lados chegam ao mesmo valor sem negociar quem é "o primeiro".
        let (mine, theirs) = (self.public().encrypting, peer.encrypting);
        let (a, b) = if mine <= theirs { (mine, theirs) } else { (theirs, mine) };

        let mut h = blake3::Hasher::new_derive_key("pombo-dh-v1");
        h.update(&*shared);
        h.update(context.as_bytes());
        h.update(&a);
        h.update(&b);
        Ok(*h.finalize().as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assinatura_valida_e_deteta_adulteracao() {
        let id = Identity::generate("portátil");
        let pubk = id.public();
        let sig = id.sign("olá".as_bytes());

        assert!(pubk.verify("olá".as_bytes(), &sig).is_ok());
        assert!(
            pubk.verify("ola".as_bytes(), &sig).is_err(),
            "aceitou mensagem alterada"
        );
    }

    /// O ponto neutro como chave, R neutro e s = 0: a verificação branda
    /// aceita isto para qualquer mensagem.
    #[test]
    fn so_vale_a_verificacao_estrita() {
        let mut neutro = [0u8; 32];
        neutro[0] = 1;
        let falsa = PublicIdentity { verifying: neutro, encrypting: [0; 32], label: "neutro".into() };
        let mut assinatura = [0u8; 64];
        assinatura[0] = 1;
        assert!(falsa.verify(b"qualquer coisa", &assinatura).is_err());
    }

    #[test]
    fn outra_identidade_nao_valida_a_assinatura() {
        let a = Identity::generate("a");
        let b = Identity::generate("b");
        assert!(b.public().verify(b"x", &a.sign(b"x")).is_err());
    }

    #[test]
    fn dh_converge_dos_dois_lados() {
        let a = Identity::generate("a");
        let b = Identity::generate("b");

        assert_eq!(
            a.shared_key(&b.public(), "transfer").unwrap(),
            b.shared_key(&a.public(), "transfer").unwrap(),
            "os dois lados têm de derivar a mesma chave"
        );
    }

    #[test]
    fn identidade_estragada_nao_e_substituida_por_outra() {
        // Criar uma nova por cima apagaria as chaves: o aparelho passava a ser
        // outro, sem ninguém perceber porquê.
        let dir = std::env::temp_dir().join(format!("pombo-estragada-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ficheiro = dir.join("identidade");
        std::fs::write(&ficheiro, b"curto demais").unwrap();
        assert!(Identity::load_or_create(&ficheiro, "x").is_err());
        assert_eq!(std::fs::read(&ficheiro).unwrap(), b"curto demais");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_chave_partilhada_nao_muda_entre_versoes() {
        let a = Identity::from_secret_bytes([1; 32], [2; 32], "a");
        let b = Identity::from_secret_bytes([3; 32], [4; 32], "b");
        assert_eq!(hex::encode(a.shared_key(&b.public(), "teste").unwrap()), "bc0817c399e02126fb484b9689e5eb5097507a6ffd68d29f67a94d09aa50b304");
    }

    #[test]
    fn contextos_diferentes_dao_chaves_diferentes() {
        let a = Identity::generate("a");
        let b = Identity::generate("b");
        assert_ne!(
            a.shared_key(&b.public(), "transfer").unwrap(),
            a.shared_key(&b.public(), "pairing").unwrap(),
        );
    }

    #[test]
    fn persistencia_preserva_a_identidade() {
        let id = Identity::generate("pi");
        let (s, e) = id.secret_bytes();
        let restored = Identity::from_secret_bytes(*s, *e, "pi");
        assert_eq!(id.public(), restored.public());
    }

    #[test]
    fn safety_number_tem_forma_legivel() {
        let n = Identity::generate("x").public().safety_number();
        let groups: Vec<_> = n.split(' ').collect();
        assert_eq!(groups.len(), 6);
        assert!(groups.iter().all(|g| g.len() == 5 && g.chars().all(|c| c.is_ascii_digit())));
    }

    /// Diretório temporário que se apaga sozinho no fim do teste.
    struct Temp(std::path::PathBuf);

    impl Temp {
        fn novo(nome: &str) -> Self {
            let d = std::env::temp_dir().join(format!("pombo-teste-{nome}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Self(d)
        }
        fn join(&self, n: &str) -> std::path::PathBuf {
            self.0.join(n)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn identidade_sobrevive_a_ida_ao_disco() {
        let dir = Temp::novo("disco");
        let path = dir.join("id");

        let original = Identity::generate("PC da sala");
        original.save(&path).unwrap();

        let lida = Identity::load(&path).unwrap();
        assert_eq!(original.public(), lida.public());
        assert_eq!(lida.label, "PC da sala");
    }

    #[test]
    fn nome_com_acentos_sobrevive() {
        // O nome vai em bruto no fim do ficheiro; se o corte fosse por bytes
        // mal contados, um acento partia a leitura.
        let dir = Temp::novo("acentos");
        let path = dir.join("id");

        Identity::generate("Telemóvel azul").save(&path).unwrap();
        assert_eq!(Identity::load(&path).unwrap().label, "Telemóvel azul");
    }

    #[cfg(unix)]
    #[test]
    fn ficheiro_de_identidade_fica_0600() {
        use std::os::unix::fs::PermissionsExt;

        let dir = Temp::novo("perms");
        let path = dir.join("id");
        Identity::generate("x").save(&path).unwrap();

        let modo = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(modo, 0o600, "material secreto legível por terceiros");
    }

    #[test]
    fn load_or_create_reusa_as_chaves_e_atualiza_o_nome() {
        let dir = Temp::novo("criar");
        let path = dir.join("sub/dir/id");

        let primeira = Identity::load_or_create(&path, "antigo").unwrap();
        // Segunda chamada com nome diferente — como quem renomeou o dispositivo.
        let segunda = Identity::load_or_create(&path, "novo nome").unwrap();

        // As chaves não mudam: o dispositivo continua o mesmo para os outros.
        assert_eq!(primeira.public().fingerprint(), segunda.public().fingerprint());
        // Mas o nome atualiza, e fica gravado.
        assert_eq!(segunda.label, "novo nome");
        assert_eq!(Identity::load(&path).unwrap().label, "novo nome");
    }

    #[test]
    fn ficheiro_truncado_e_recusado() {
        let dir = Temp::novo("truncado");
        let path = dir.join("id");
        std::fs::write(&path, b"demasiado curto").unwrap();

        assert!(matches!(Identity::load(&path), Err(Error::InvalidKey(_))));
    }

    #[test]
    fn ficheiro_inexistente_da_erro_de_io() {
        // load_or_create depende de distinguir este caso dos outros erros.
        let dir = Temp::novo("ausente");
        assert!(matches!(
            Identity::load(&dir.join("nao-existe")),
            Err(Error::Io(_))
        ));
    }

    /// Um bit trocado nas chaves, ou 64 bytes quaisquer, já não se leem como
    /// outra identidade; e quem lê não grava outra por cima (CORE-5).
    #[test]
    fn uma_identidade_estragada_nao_se_le_como_outra() {
        let dir = Temp::novo("soma");
        let path = dir.join("id");
        Identity::generate("x").save(&path).unwrap();
        let bom = std::fs::read(&path).unwrap();
        assert!(bom.starts_with(MARCA));
        for posicao in [CABECA - 64, CABECA - 33, CABECA - 1, bom.len() - 1] {
            let mut mau = bom.clone();
            mau[posicao] ^= 0x40;
            std::fs::write(&path, &mau).unwrap();
            assert!(Identity::load(&path).is_err(), "o byte {posicao} trocado leu-se");
            assert!(Identity::load_or_create(&path, "x").is_err());
            assert_eq!(std::fs::read(&path).unwrap(), mau, "gravou por cima");
        }
        // A marca com lixo a seguir, ou uma versão que não se conhece.
        let mut lixo = MARCA.to_vec();
        lixo.extend_from_slice(&[0xAA; 100]);
        std::fs::write(&path, &lixo).unwrap();
        assert!(Identity::load(&path).is_err());
    }

    /// O formato de antes (64 bytes e o nome) lê-se, e o `load_or_create`
    /// passa-o ao de agora sem mudar a identidade.
    #[test]
    fn o_formato_de_antes_le_se_e_passa_ao_novo() {
        let dir = Temp::novo("antigo");
        let path = dir.join("id");
        let id = Identity::generate("Telemóvel");
        let (s, e) = id.secret_bytes();
        let mut antigo = s.to_vec();
        antigo.extend_from_slice(&*e);
        antigo.extend_from_slice("Telemóvel".as_bytes());
        std::fs::write(&path, &antigo).unwrap();
        assert_eq!(Identity::load(&path).unwrap().public(), id.public());
        let aberta = Identity::load_or_create(&path, "Telemóvel").unwrap();
        assert_eq!(aberta.public(), id.public());
        assert!(std::fs::read(&path).unwrap().starts_with(MARCA), "não passou ao formato novo");
        assert_eq!(Identity::load(&path).unwrap().public(), id.public());
    }

    /// Uma chave X25519 de ordem baixa não dá segredo (CORE-7).
    #[test]
    fn uma_chave_de_ordem_baixa_nao_da_segredo() {
        let a = Identity::generate("a");
        let mut falsa = Identity::generate("b").public();
        falsa.encrypting = [0; 32];
        assert!(a.shared_key(&falsa, "x").is_err());
        let mut um = [0u8; 32];
        um[0] = 1;
        falsa.encrypting = um;
        assert!(a.shared_key(&falsa, "x").is_err());
    }

    #[test]
    fn fingerprint_cobre_a_chave_de_cifra() {
        // Trocar só a chave de cifra tem de mudar a impressão digital, senão o
        // emparelhamento verificado em voz alta não protege contra substituição.
        let mut p = Identity::generate("x").public();
        let before = p.fingerprint();
        p.encrypting = Identity::generate("y").public().encrypting;
        assert_ne!(before, p.fingerprint());
    }
}
