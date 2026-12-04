//! A chave da raiz fora do aparelho: em papel, ou num ficheiro cifrado com uma
//! palavra-passe.
//!
//! **Papel.** Os 32 bytes em Crockford base32 (52 letras), em 13 grupos de 4,
//! cada um com uma quinta letra de controlo, e um 14.º grupo que controla a
//! chave inteira. Uma letra mal copiada diz-se em que grupo está.
//!
//! **Ficheiro.** JSON com a chave pública (para se saber de que família é sem a
//! palavra-passe), os parâmetros do Argon2id, o sal, o nonce e a chave cifrada
//! com XChaCha20-Poly1305; o cabeçalho entra como dados associados.

use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, KeyInit, Payload},
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::family::{Key, FamilyKey};

/// Crockford base32: sem I, L, O nem U.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// Grupos do código: 13 da chave e 1 de controlo geral.
pub const GROUPS: usize = 14;
const KEY_LETTERS: usize = 52;

/// O que está mal num código escrito à mão.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeError {
    /// Uma letra que não existe no código.
    Letter(char),
    /// Letras a mais ou a menos (contam-se sem espaços nem hífenes).
    Size { letters: usize },
    /// Este grupo (de 1 a 14) não confere: uma letra trocada nele.
    Group(usize),
    /// Os grupos conferem um a um, mas a chave não: há mais de um erro.
    Overall,
}

impl std::fmt::Display for CodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // Escapado: um carácter de controlo colado não chega cru ao terminal.
            CodeError::Letter(c) => write!(f, "«{}» não faz parte do código", c.escape_default()),
            CodeError::Size { letters } => {
                write!(f, "o código tem {letters} letras e devia ter {}", GROUPS * 5)
            }
            CodeError::Group(g) => write!(f, "o grupo {g} não confere: confirma-o letra a letra"),
            CodeError::Overall => {
                write!(f, "o código não confere: confirma o grupo {GROUPS}, ou há mais de uma letra trocada")
            }
        }
    }
}

impl std::error::Error for CodeError {}

fn check_letter(index: usize, letters: &[u8]) -> u8 {
    let mut h = blake3::Hasher::new();
    h.update(b"pombo-raiz-grupo-v1");
    h.update(&[index as u8]);
    h.update(letters);
    ALPHABET[(h.finalize().as_bytes()[0] % 32) as usize]
}

fn overall_check(key: &[u8; 32]) -> [u8; 5] {
    let mut h = blake3::Hasher::new();
    h.update(b"pombo-raiz-v1");
    h.update(key);
    let b = h.finalize();
    let bits = u32::from_be_bytes([b.as_bytes()[0], b.as_bytes()[1], b.as_bytes()[2], b.as_bytes()[3]]) >> 7;
    std::array::from_fn(|i| ALPHABET[((bits >> (20 - 5 * i)) & 31) as usize])
}

/// O código para escrever ou imprimir: 14 grupos de 5 letras.
pub fn to_paper(key: &FamilyKey) -> Zeroizing<Vec<String>> {
    let bytes = Zeroizing::new(key.bytes());
    let mut letters = Zeroizing::new(Vec::with_capacity(KEY_LETTERS));
    let (mut accumulated, mut bits) = (0u32, 0u32);
    for &b in bytes.iter() {
        accumulated = (accumulated << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            letters.push(ALPHABET[((accumulated >> bits) & 31) as usize]);
        }
    }
    // 256 bits não são múltiplo de 5: a última letra leva 1 bit e quatro zeros.
    letters.push(ALPHABET[((accumulated << (5 - bits)) & 31) as usize]);
    let mut groups: Zeroizing<Vec<String>> = Zeroizing::new(Vec::with_capacity(GROUPS));
    for (i, four) in letters.chunks(4).enumerate() {
        let mut g = four.to_vec();
        g.push(check_letter(i, four));
        groups.push(String::from_utf8(g).expect("o alfabeto é ASCII"));
    }
    groups.push(String::from_utf8(overall_check(&bytes).to_vec()).expect("o alfabeto é ASCII"));
    groups
}

/// As letras que contam, como se escrevem no código: maiúsculas, `I`/`L` como
/// 1, `O` como 0, sem espaços nem hífenes.
fn normalize(text: &str) -> Result<Zeroizing<Vec<u8>>, CodeError> {
    let mut letters = Zeroizing::new(Vec::with_capacity(GROUPS * 5));
    for c in text.chars() {
        let c = match c.to_ascii_uppercase() {
            ' ' | '-' | '\t' | '\n' | '\r' => continue,
            'I' | 'L' => '1',
            'O' => '0',
            c => c,
        };
        if !c.is_ascii() || !ALPHABET.contains(&(c as u8)) {
            return Err(CodeError::Letter(c));
        }
        letters.push(c as u8);
    }
    Ok(letters)
}

fn value_of(letter: u8) -> u32 {
    ALPHABET.iter().position(|&a| a == letter).expect("já normalizada") as u32
}

/// Lê um código escrito à mão.
pub fn from_paper(text: &str) -> Result<FamilyKey, CodeError> {
    let letters = normalize(text)?;
    if letters.len() != GROUPS * 5 {
        return Err(CodeError::Size { letters: letters.len() });
    }
    let mut of_key = Zeroizing::new(Vec::with_capacity(KEY_LETTERS));
    for (i, group) in letters[..13 * 5].chunks(5).enumerate() {
        if check_letter(i, &group[..4]) != group[4] {
            return Err(CodeError::Group(i + 1));
        }
        of_key.extend_from_slice(&group[..4]);
    }
    let mut bytes = Zeroizing::new([0u8; 32]);
    let (mut accumulated, mut bits, mut n) = (0u32, 0u32, 0);
    for &l in of_key.iter() {
        accumulated = (accumulated << 5) | value_of(l);
        bits += 5;
        if bits >= 8 && n < 32 {
            bits -= 8;
            bytes[n] = (accumulated >> bits) as u8;
            n += 1;
        }
    }
    // Os quatro bits que sobram têm de ser zero, e o controlo geral bater.
    if accumulated & ((1 << bits) - 1) != 0 || overall_check(&bytes)[..] != letters[13 * 5..] {
        return Err(CodeError::Overall);
    }
    Ok(FamilyKey::from_bytes(*bytes))
}

/// Se `escrito` é o grupo `indice` (a contar de 1) do código: para confirmar
/// que ficou bem copiado.
pub fn group_matches(groups: &[String], index: usize, written: &str) -> bool {
    let Ok(written) = normalize(written) else { return false };
    groups.get(index.wrapping_sub(1)).is_some_and(|g| g.as_bytes() == &written[..])
}

/// Dois grupos diferentes, ao acaso (a contar de 1), para quem copiou o código
/// provar que o tem.
pub fn groups_to_confirm() -> [usize; 2] {
    let draw = |n: u8| loop {
        let [b] = at_random::<1>();
        // 252 é múltiplo de 14: sem viés.
        if b < 252 {
            break usize::from(b % n);
        }
    };
    let first = draw(14);
    let second = (first + 1 + draw(13)) % 14;
    [first + 1, second + 1]
}

// --- Ficheiro cifrado ---------------------------------------------------------

const FORMAT: &str = "pombo-raiz-v1";
/// O que se usa ao gravar: 64 MiB, 3 passos, 1 via.
const KDF: Kdf = Kdf { memory_kib: 64 * 1024, steps: 3, lanes: 1 };
/// O máximo que se aceita ao ler: um ficheiro hostil não prende o aparelho.
/// No máximo 4 vezes a memória e o trabalho do que se grava: um telemóvel com
/// pouca memória ainda aguenta, e um ficheiro hostil não o prende.
const MAX_MEMORY_KIB: u32 = 4 * KDF.memory_kib;
const MAX_WORK: u64 = 4 * KDF.memory_kib as u64 * KDF.steps as u64;
const MAX_LANES: u32 = 4;
/// Maior ficheiro da raiz que se lê: o verdadeiro tem umas centenas de bytes.
pub const MAX_FILE: usize = 64 * 1024;
/// A chave cifrada com a etiqueta, em hexadecimal: 32 + 16 bytes.
const ENCRYPTED_HEX: usize = 2 * (32 + 16);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Kdf {
    #[serde(rename = "memoria_kib")]
    memory_kib: u32,
    #[serde(rename = "passos")]
    steps: u32,
    #[serde(rename = "vias")]
    lanes: u32,
}

/// O que fica à vista, e que a cifra protege como dados associados.
#[derive(Serialize, Deserialize)]
struct Header {
    #[serde(rename = "formato")]
    format: String,
    #[serde(with = "crate::family::hexa")]
    #[serde(rename = "raiz")]
    root: Key,
    kdf: Kdf,
    #[serde(with = "crate::family::hexa")]
    #[serde(rename = "sal")]
    salt: [u8; 16],
}

#[derive(Serialize, Deserialize)]
struct File {
    #[serde(flatten)]
    #[serde(rename = "cabecalho")]
    header: Header,
    #[serde(with = "crate::family::hexa")]
    nonce: [u8; 24],
    /// A chave cifrada, com a etiqueta, em hexadecimal.
    #[serde(rename = "cifrado")]
    encrypted: String,
}

/// O que correu mal ao abrir um ficheiro da raiz.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileError {
    /// Não é um ficheiro da raiz, ou é de uma versão que esta não conhece.
    Format,
    /// Pede mais memória ou tempo do que se aceita.
    Excessive,
    /// Este aparelho não tem memória para abrir o ficheiro agora.
    OutOfMemory,
    /// A palavra-passe não é esta, ou o ficheiro foi mexido: a cifra não os
    /// distingue.
    Password,
}

impl std::fmt::Display for FileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            FileError::Format => "não é um ficheiro da raiz que esta versão saiba ler",
            FileError::Excessive => "o ficheiro pede mais memória ou tempo do que se aceita",
            FileError::OutOfMemory => "não há memória livre para abrir o ficheiro; fecha outras apps e tenta de novo",
            FileError::Password => "palavra-passe errada, ou o ficheiro foi alterado",
        })
    }
}

impl std::error::Error for FileError {}

fn at_random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("o CSPRNG do sistema falhou");
    b
}

fn derive(password: &str, salt: &[u8; 16], kdf: Kdf) -> Result<Zeroizing<[u8; 32]>, FileError> {
    let parameters =
        argon2::Params::new(kdf.memory_kib, kdf.steps, kdf.lanes, Some(32)).map_err(|_| FileError::Format)?;
    let mut key = Zeroizing::new([0u8; 32]);
    argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, parameters)
        .hash_password_into(password.as_bytes(), salt, &mut key[..])
        .map_err(|e| if e == argon2::Error::OutOfMemory { FileError::OutOfMemory } else { FileError::Format })?;
    Ok(key)
}

/// O ficheiro cifrado da raiz, pronto a gravar. Quem chama confirma antes que a
/// palavra-passe é [`aceitavel`].
pub fn encrypt(root: &FamilyKey, password: &str) -> Vec<u8> {
    let header = Header { format: FORMAT.into(), root: root.public(), kdf: KDF, salt: at_random() };
    let key = derive(password, &header.salt, KDF).expect("os parâmetros fixos são válidos");
    let nonce: [u8; 24] = at_random();
    let secret_value = Zeroizing::new(root.bytes());
    let aad = serde_json::to_vec(&header).expect("serializa sempre");
    let encrypted = XChaCha20Poly1305::new((&*key).into())
        .encrypt(&XNonce::from(nonce), Payload { msg: &secret_value[..], aad: &aad })
        .expect("cifrar não falha");
    let file = File { header, nonce, encrypted: hex::encode(encrypted) };
    serde_json::to_vec_pretty(&file).expect("serializa sempre")
}

/// Lê e confere tudo o que se confere sem palavra-passe, antes de gastar
/// memória ou tempo.
fn read(bytes: &[u8]) -> Result<File, FileError> {
    if bytes.len() > MAX_FILE {
        return Err(FileError::Format);
    }
    let f: File = serde_json::from_slice(bytes).map_err(|_| FileError::Format)?;
    if f.header.format != FORMAT || f.encrypted.len() != ENCRYPTED_HEX {
        return Err(FileError::Format);
    }
    let k = f.header.kdf;
    if k.memory_kib > MAX_MEMORY_KIB
        || u64::from(k.memory_kib) * u64::from(k.steps) > MAX_WORK
        || k.lanes > MAX_LANES
    {
        return Err(FileError::Excessive);
    }
    Ok(f)
}

/// De que família é o ficheiro: a chave pública da raiz, sem palavra-passe.
pub fn root_from_file(bytes: &[u8]) -> Result<Key, FileError> {
    Ok(read(bytes)?.header.root)
}

/// Abre o ficheiro com a palavra-passe.
pub fn decrypt(bytes: &[u8], password: &str) -> Result<FamilyKey, FileError> {
    let f = read(bytes)?;
    let key = derive(password, &f.header.salt, f.header.kdf)?;
    let aad = serde_json::to_vec(&f.header).expect("serializa sempre");
    let encrypted = hex::decode(&f.encrypted).map_err(|_| FileError::Format)?;
    let secret_value = Zeroizing::new(
        XChaCha20Poly1305::new((&*key).into())
            .decrypt(&XNonce::from(f.nonce), Payload { msg: &encrypted, aad: &aad })
            .map_err(|_| FileError::Password)?,
    );
    let bytes: [u8; 32] = secret_value[..].try_into().map_err(|_| FileError::Format)?;
    let root = FamilyKey::from_bytes(bytes);
    // A chave pública à vista tem de ser a desta chave; senão o ficheiro mente
    // sobre a família a que pertence.
    if root.public() != f.header.root {
        return Err(FileError::Password);
    }
    Ok(root)
}

// --- Palavras-passe -----------------------------------------------------------

const WORDS: &str = include_str!("words/eff_large.txt");
/// Quantas palavras tem a sugestão.
pub const SUGGESTED_WORDS: usize = 6;
/// Mínimo de caracteres de uma palavra-passe escolhida à mão.
pub const MIN_CHARACTERS: usize = 16;
/// Mínimo da estimativa, em bits.
pub const MIN_BITS: f64 = 60.0;

fn list() -> impl Iterator<Item = &'static str> {
    WORDS.lines()
}

/// Palavras-passe de toda a gente: dentro de uma, contam como um carácter.
const COMMON: &[&str] = &[
    "password", "passw0rd", "qwerty", "azerty", "letmein", "welcome", "iloveyou", "admin", "senha",
    "palavrapasse", "segredo", "pombo", "correio", "familia",
];

/// Os caracteres que contam numa palavra-passe escolhida à mão: as palavras
/// comuns valem um, uma repetição inteira vale a parte que se repete, e numa
/// sequência («1234», «abc», «aaaa») só conta o primeiro.
fn effective(password: &str) -> usize {
    let mut reduced = password.to_lowercase();
    for common in COMMON {
        reduced = reduced.replace(common, "\u{1}");
    }
    let letters: Vec<char> = reduced.chars().collect();
    let unit = (1..=letters.len() / 2)
        .find(|&n| letters.len().is_multiple_of(n) && letters.chunks(n).all(|c| c == &letters[..n]))
        .map_or(&letters[..], |n| &letters[..n]);
    let in_sequence = |a: char, b: char| (i64::from(u32::from(b)) - i64::from(u32::from(a))).abs() <= 1;
    let counted = unit.iter().enumerate().filter(|&(i, &c)| i == 0 || !in_sequence(unit[i - 1], c)).count();
    let distinct: std::collections::HashSet<char> = unit.iter().copied().collect();
    counted.min(2 * distinct.len())
}

/// Uma palavra-passe de [`PALAVRAS_SUGERIDAS`] palavras ao acaso da lista da
/// EFF, separadas por hífenes (cerca de 77 bits).
pub fn suggest() -> Zeroizing<String> {
    // Sem as quatro com hífen («t-shirt»): partiam a frase em mais palavras.
    let words: Vec<&str> = list().filter(|p| !p.contains('-')).collect();
    let n = words.len() as u32;
    // Sem viés: só se aceitam sorteios abaixo do maior múltiplo de `n`.
    let limit = (u32::from(u16::MAX) + 1) / n * n;
    let mut chosen = Vec::with_capacity(SUGGESTED_WORDS);
    while chosen.len() < SUGGESTED_WORDS {
        let draw = u32::from(u16::from_be_bytes(at_random()));
        if draw < limit {
            chosen.push(words[(draw % n) as usize]);
        }
    }
    Zeroizing::new(chosen.join("-"))
}

/// Estimativa grosseira da força, em bits. Uma frase só de palavras da lista
/// conta 12,9 bits por palavra; o resto conta pelo conjunto de caracteres que
/// usa, e as repetições, sequências e palavras comuns descontam. Trava as fracas óbvias; não é um medidor.
pub fn estimated_bits(password: &str) -> f64 {
    let by_word = (list().count() as f64).log2();
    let parts: Vec<&str> = password.split([' ', '-']).filter(|p| !p.is_empty()).collect();
    let words: std::collections::HashSet<&str> = list().collect();
    if parts.len() >= 2 && parts.iter().all(|p| words.contains(p.to_lowercase().as_str())) {
        let distinct: std::collections::HashSet<String> = parts.iter().map(|p| p.to_lowercase()).collect();
        return distinct.len() as f64 * by_word;
    }
    let mut set = 0u32;
    let has = |f: fn(&char) -> bool| password.chars().any(|c| f(&c));
    if has(char::is_ascii_lowercase) {
        set += 26;
    }
    if has(char::is_ascii_uppercase) {
        set += 26;
    }
    if has(char::is_ascii_digit) {
        set += 10;
    }
    if has(|c| !c.is_ascii_alphanumeric()) {
        set += 33;
    }
    effective(password) as f64 * f64::from(set.max(1)).log2()
}

/// Se uma palavra-passe escolhida à mão serve para o ficheiro da raiz; senão,
/// porquê.
pub fn acceptable(password: &str) -> Result<(), String> {
    if password.chars().count() < MIN_CHARACTERS {
        return Err(format!("tem de ter pelo menos {MIN_CHARACTERS} caracteres"));
    }
    if estimated_bits(password) < MIN_BITS {
        return Err("é fácil de adivinhar: usa mais palavras, ou a sugerida".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_paper_gives_back_the_same_key_however_it_is_typed() {
        for _ in 0..50 {
            let root = FamilyKey::generate();
            let groups = to_paper(&root);
            assert_eq!(groups.len(), GROUPS);
            assert!(groups.iter().all(|g| g.len() == 5));
            let written = groups.join(" ");
            assert_eq!(from_paper(&written).unwrap().public(), root.public());
            // Minúsculas, hífenes, O por 0 e L por 1.
            let loose = written.to_lowercase().replace(' ', "-").replace('0', "o").replace('1', "l");
            assert_eq!(from_paper(&loose).unwrap().public(), root.public());
        }
    }

    #[test]
    fn a_swapped_letter_names_the_group_and_the_rest_is_caught() {
        let root = FamilyKey::generate();
        let groups = to_paper(&root);
        let mut caught_in_group = 0;
        for g in 0..13 {
            for position in 0..5 {
                let mut wrong: Vec<String> = groups.to_vec();
                let mut letters = wrong[g].clone().into_bytes();
                letters[position] = if letters[position] == b'A' { b'B' } else { b'A' };
                wrong[g] = String::from_utf8(letters).unwrap();
                match from_paper(&wrong.join(" ")) {
                    Err(CodeError::Group(n)) => {
                        assert_eq!(n, g + 1);
                        caught_in_group += 1;
                    }
                    Err(CodeError::Overall) => {}
                    other => panic!("passou um código errado: {other:?}"),
                }
            }
        }
        // Com 31 em 32 por grupo, quase todos dizem o grupo.
        assert!(caught_in_group >= 55, "só {caught_in_group} de 65 disseram o grupo");
        assert_eq!(from_paper("ABCDE").err(), Some(CodeError::Size { letters: 5 }));
        assert_eq!(CodeError::Size { letters: 5 }.to_string(), "o código tem 5 letras e devia ter 70");
        assert!(!CodeError::Letter('\u{1b}').to_string().contains('\u{1b}'));
        // Uma letra trocada no grupo de controlo geral apanha-se sempre.
        let mut last: Vec<String> = groups.to_vec();
        let mut letters = last[13].clone().into_bytes();
        letters[2] = if letters[2] == b'A' { b'B' } else { b'A' };
        last[13] = String::from_utf8(letters).unwrap();
        assert_eq!(from_paper(&last.join(" ")).err(), Some(CodeError::Overall));
        let mut with_u = groups.join(" ");
        with_u.replace_range(0..1, "U");
        assert_eq!(from_paper(&with_u).err(), Some(CodeError::Letter('U')));
    }

    #[test]
    fn only_the_right_group_matches() {
        let groups = to_paper(&FamilyKey::generate());
        assert!(group_matches(&groups, 3, &groups[2].to_lowercase()));
        assert!(!group_matches(&groups, 3, &groups[3]));
        assert!(!group_matches(&groups, 0, &groups[0]));
        assert!(!group_matches(&groups, 15, &groups[0]));
    }

    #[test]
    fn the_groups_to_confirm_are_two_different_valid_ones() {
        let mut seen_devices = std::collections::HashSet::new();
        for _ in 0..500 {
            let [a, b] = groups_to_confirm();
            assert_ne!(a, b);
            assert!((1..=GROUPS).contains(&a) && (1..=GROUPS).contains(&b));
            seen_devices.insert(a);
        }
        assert_eq!(seen_devices.len(), GROUPS, "há grupos que nunca saem");
    }

    #[test]
    fn the_file_only_opens_with_the_password_and_says_which_family() {
        let root = FamilyKey::generate();
        let file = encrypt(&root, "uma-frase-qualquer-de-teste");
        assert_eq!(root_from_file(&file).unwrap(), root.public());
        assert_eq!(decrypt(&file, "uma-frase-qualquer-de-teste").unwrap().public(), root.public());
        assert_eq!(decrypt(&file, "outra").err(), Some(FileError::Password));
        // A chave segreda não aparece em claro no ficheiro.
        assert!(!String::from_utf8_lossy(&file).contains(&hex::encode(root.bytes())));
    }

    #[test]
    fn touching_the_header_breaks_and_excessive_parameters_are_rejected() {
        let root = FamilyKey::generate();
        let file = encrypt(&root, "uma-frase-qualquer-de-teste");
        let mut f: serde_json::Value = serde_json::from_slice(&file).unwrap();
        // Baixar os passos (para adivinhar mais depressa) estraga a decifragem.
        f["kdf"]["passos"] = 2.into();
        let touched = serde_json::to_vec(&f).unwrap();
        assert_eq!(decrypt(&touched, "uma-frase-qualquer-de-teste").err(), Some(FileError::Password));
        // Trocar a família à vista também.
        let mut f: serde_json::Value = serde_json::from_slice(&file).unwrap();
        f["raiz"] = hex::encode(FamilyKey::generate().public()).into();
        let touched = serde_json::to_vec(&f).unwrap();
        assert_eq!(decrypt(&touched, "uma-frase-qualquer-de-teste").err(), Some(FileError::Password));
        // Pedir 4 GiB não chega a correr.
        let mut f: serde_json::Value = serde_json::from_slice(&file).unwrap();
        f["kdf"]["memoria_kib"] = (4u64 * 1024 * 1024).into();
        let excessive = serde_json::to_vec(&f).unwrap();
        assert_eq!(decrypt(&excessive, "x").err(), Some(FileError::Excessive));
        // Mais passos com a mesma memória também é trabalho a mais.
        let mut f: serde_json::Value = serde_json::from_slice(&file).unwrap();
        f["kdf"]["passos"] = (4 * KDF.steps + 1).into();
        assert_eq!(decrypt(&serde_json::to_vec(&f).unwrap(), "x").err(), Some(FileError::Excessive));
        // Um `cifrado` com o tamanho errado nem chega ao Argon2; um ficheiro
        // grande demais nem se lê.
        let mut f: serde_json::Value = serde_json::from_slice(&file).unwrap();
        f["cifrado"] = "00".repeat(100).into();
        assert_eq!(decrypt(&serde_json::to_vec(&f).unwrap(), "x").err(), Some(FileError::Format));
        assert_eq!(root_from_file(&vec![b' '; MAX_FILE + 1]).err(), Some(FileError::Format));
        assert_eq!(decrypt(b"lixo", "x").err(), Some(FileError::Format));
    }

    #[test]
    fn the_suggestion_has_six_words_from_the_list_and_passes() {
        assert_eq!(list().count(), 7776);
        let words: std::collections::HashSet<&str> = list().collect();
        // Muitas vezes: uma palavra com hífen saía 1 vez em 324.
        for _ in 0..3000 {
            let p = suggest();
            let parts: Vec<&str> = p.split('-').collect();
            assert_eq!(parts.len(), SUGGESTED_WORDS, "{}", *p);
            assert!(parts.iter().all(|w| words.contains(w)));
        }
        let p = suggest();
        acceptable(&p).unwrap();
        assert_ne!(*suggest(), *p, "duas sugestões iguais");
    }

    #[test]
    fn rejects_obvious_weak_ones() {
        for weak in [
            "curta",
            "aaaaaaaaaaaaaaaaaaaa",
            "abababababababababab",
            "1234567890123456",
            "zoom-zoom-zoom-zoom-zoom",
            "passwordpassword",
            "Password12345678!",
            "qwertyuiopasdfgh",
        ] {
            assert!(acceptable(weak).is_err(), "aceitou {weak:?}");
        }
        for strong in ["Tr0ca-de-Chav3s!Lenta", "abacus zoology mantis drizzle pouch"] {
            acceptable(strong).unwrap_or_else(|e| panic!("recusou {strong:?}: {e}"));
        }
    }
}
