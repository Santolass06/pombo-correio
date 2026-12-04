//! The root key outside the device: on paper, or in a file encrypted with a
//! password.
//!
//! **Paper.** The 32 bytes in Crockford base32 (52 letters), in 13 groups of
//! 4, each with a fifth check letter, and a 14th group that checks the whole
//! key. A miscopied letter is reported with the group it is in.
//!
//! **File.** JSON with the public key (to know which family it belongs to
//! without the password), the Argon2id parameters, the salt, the nonce and the
//! key encrypted with XChaCha20-Poly1305; the header goes in as associated
//! data.

use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, KeyInit, Payload},
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::family::{Key, FamilyKey};

/// Crockford base32: no I, L, O or U.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// Groups of the code: 13 for the key and 1 overall check.
pub const GROUPS: usize = 14;
const KEY_LETTERS: usize = 52;

/// What is wrong with a hand-written code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeError {
    /// A letter that does not exist in the code.
    Letter(char),
    /// Too many or too few letters (counted without spaces or hyphens).
    Size { letters: usize },
    /// This group (1 to 14) does not check: one letter swapped in it.
    Group(usize),
    /// The groups check one by one, but the key does not: more than one error.
    Overall,
}

impl std::fmt::Display for CodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // Escaped: a pasted control character does not reach the terminal raw.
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

/// The code to write down or print: 14 groups of 5 letters.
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
    // 256 bits are not a multiple of 5: the last letter carries 1 bit and four
    // zeros.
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

/// The letters that count, as written in the code: uppercase, `I`/`L` as 1,
/// `O` as 0, no spaces or hyphens.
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

/// Reads a hand-written code.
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
    // The four leftover bits must be zero, and the overall check must match.
    if accumulated & ((1 << bits) - 1) != 0 || overall_check(&bytes)[..] != letters[13 * 5..] {
        return Err(CodeError::Overall);
    }
    Ok(FamilyKey::from_bytes(*bytes))
}

/// Whether `written` is group `index` (counting from 1) of the code: to
/// confirm it was copied correctly.
pub fn group_matches(groups: &[String], index: usize, written: &str) -> bool {
    let Ok(written) = normalize(written) else { return false };
    groups.get(index.wrapping_sub(1)).is_some_and(|g| g.as_bytes() == &written[..])
}

/// Two different groups, at random (counting from 1), for whoever copied the
/// code to prove they have it.
pub fn groups_to_confirm() -> [usize; 2] {
    let draw = |n: u8| loop {
        let [b] = at_random::<1>();
        // 252 is a multiple of 14: no bias.
        if b < 252 {
            break usize::from(b % n);
        }
    };
    let first = draw(14);
    let second = (first + 1 + draw(13)) % 14;
    [first + 1, second + 1]
}

// --- Encrypted file -----------------------------------------------------------

const FORMAT: &str = "pombo-raiz-v1";
/// What is used when saving: 64 MiB, 3 passes, 1 lane.
const KDF: Kdf = Kdf { memory_kib: 64 * 1024, steps: 3, lanes: 1 };
/// The most accepted when reading: a hostile file does not hang the device.
/// At most 4 times the memory and work of what is saved: a phone with little
/// memory still copes, and a hostile file does not hang it.
const MAX_MEMORY_KIB: u32 = 4 * KDF.memory_kib;
const MAX_WORK: u64 = 4 * KDF.memory_kib as u64 * KDF.steps as u64;
const MAX_LANES: u32 = 4;
/// Largest root file that is read: the real one has a few hundred bytes.
pub const MAX_FILE: usize = 64 * 1024;
/// The encrypted key with the tag, in hexadecimal: 32 + 16 bytes.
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

/// What stays visible, and the cipher protects as associated data.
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
    /// The encrypted key, with the tag, in hexadecimal.
    #[serde(rename = "cifrado")]
    encrypted: String,
}

/// What went wrong opening a root file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileError {
    /// Not a root file, or from a version this one does not know.
    Format,
    /// Asks for more memory or time than is accepted.
    Excessive,
    /// This device does not have the memory to open the file right now.
    OutOfMemory,
    /// Not this password, or the file was tampered with: the cipher cannot tell
    /// them apart.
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
    getrandom::fill(&mut b).expect("the system CSPRNG failed");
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

/// The encrypted root file, ready to save. The caller first checks that the
/// password is [`acceptable`].
pub fn encrypt(root: &FamilyKey, password: &str) -> Vec<u8> {
    let header = Header { format: FORMAT.into(), root: root.public(), kdf: KDF, salt: at_random() };
    let key = derive(password, &header.salt, KDF).expect("the fixed parameters are valid");
    let nonce: [u8; 24] = at_random();
    let secret_value = Zeroizing::new(root.bytes());
    let aad = serde_json::to_vec(&header).expect("always serializes");
    let encrypted = XChaCha20Poly1305::new((&*key).into())
        .encrypt(&XNonce::from(nonce), Payload { msg: &secret_value[..], aad: &aad })
        .expect("encrypting does not fail");
    let file = File { header, nonce, encrypted: hex::encode(encrypted) };
    serde_json::to_vec_pretty(&file).expect("always serializes")
}

/// Reads and checks everything that can be checked without a password, before
/// spending memory or time.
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

/// Which family the file belongs to: the root public key, without a password.
pub fn root_from_file(bytes: &[u8]) -> Result<Key, FileError> {
    Ok(read(bytes)?.header.root)
}

/// Opens the file with the password.
pub fn decrypt(bytes: &[u8], password: &str) -> Result<FamilyKey, FileError> {
    let f = read(bytes)?;
    let key = derive(password, &f.header.salt, f.header.kdf)?;
    let aad = serde_json::to_vec(&f.header).expect("always serializes");
    let encrypted = hex::decode(&f.encrypted).map_err(|_| FileError::Format)?;
    let secret_value = Zeroizing::new(
        XChaCha20Poly1305::new((&*key).into())
            .decrypt(&XNonce::from(f.nonce), Payload { msg: &encrypted, aad: &aad })
            .map_err(|_| FileError::Password)?,
    );
    let bytes: [u8; 32] = secret_value[..].try_into().map_err(|_| FileError::Format)?;
    let root = FamilyKey::from_bytes(bytes);
    // The visible public key must be this key's; otherwise the file lies about
    // the family it belongs to.
    if root.public() != f.header.root {
        return Err(FileError::Password);
    }
    Ok(root)
}

// --- Passwords ----------------------------------------------------------------

const WORDS: &str = include_str!("words/eff_large.txt");
/// How many words the suggestion has.
pub const SUGGESTED_WORDS: usize = 6;
/// Minimum characters of a hand-picked password.
pub const MIN_CHARACTERS: usize = 16;
/// Minimum of the estimate, in bits.
pub const MIN_BITS: f64 = 60.0;

fn list() -> impl Iterator<Item = &'static str> {
    WORDS.lines()
}

/// Everybody's passwords: inside one, they count as one character.
const COMMON: &[&str] = &[
    "password", "passw0rd", "qwerty", "azerty", "letmein", "welcome", "iloveyou", "admin", "senha",
    "palavrapasse", "segredo", "pombo", "correio", "familia",
];

/// The characters that count in a hand-picked password: common words count as
/// one, a whole repetition counts as the repeated part, and in a sequence
/// ("1234", "abc", "aaaa") only the first counts.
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

/// A password of [`SUGGESTED_WORDS`] random words from the EFF list,
/// separated by hyphens (about 77 bits).
pub fn suggest() -> Zeroizing<String> {
    // Without the four with a hyphen ("t-shirt"): they would split the phrase
    // into more words.
    let words: Vec<&str> = list().filter(|p| !p.contains('-')).collect();
    let n = words.len() as u32;
    // No bias: only draws below the largest multiple of `n` are accepted.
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

/// Rough strength estimate, in bits. A phrase made only of list words counts
/// 12.9 bits per word; the rest counts by the character set it uses, and
/// repetitions, sequences and common words are discounted. Stops the obvious
/// weak ones; it is not a meter.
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

/// Whether a hand-picked password works for the root file; if not, why.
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
            // Lowercase, hyphens, O for 0 and L for 1.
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
                    other => panic!("a wrong code passed: {other:?}"),
                }
            }
        }
        // With 31 in 32 per group, almost all name the group.
        assert!(caught_in_group >= 55, "só {caught_in_group} de 65 disseram o grupo");
        assert_eq!(from_paper("ABCDE").err(), Some(CodeError::Size { letters: 5 }));
        assert_eq!(CodeError::Size { letters: 5 }.to_string(), "o código tem 5 letras e devia ter 70");
        assert!(!CodeError::Letter('\u{1b}').to_string().contains('\u{1b}'));
        // A swapped letter in the overall check group is always caught.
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
        assert_eq!(seen_devices.len(), GROUPS, "some groups never come out");
    }

    #[test]
    fn the_file_only_opens_with_the_password_and_says_which_family() {
        let root = FamilyKey::generate();
        let file = encrypt(&root, "uma-frase-qualquer-de-teste");
        assert_eq!(root_from_file(&file).unwrap(), root.public());
        assert_eq!(decrypt(&file, "uma-frase-qualquer-de-teste").unwrap().public(), root.public());
        assert_eq!(decrypt(&file, "outra").err(), Some(FileError::Password));
        // The secret key does not appear in the clear in the file.
        assert!(!String::from_utf8_lossy(&file).contains(&hex::encode(root.bytes())));
    }

    #[test]
    fn touching_the_header_breaks_and_excessive_parameters_are_rejected() {
        let root = FamilyKey::generate();
        let file = encrypt(&root, "uma-frase-qualquer-de-teste");
        let mut f: serde_json::Value = serde_json::from_slice(&file).unwrap();
        // Lowering the passes (to guess faster) breaks decryption.
        f["kdf"]["passos"] = 2.into();
        let touched = serde_json::to_vec(&f).unwrap();
        assert_eq!(decrypt(&touched, "uma-frase-qualquer-de-teste").err(), Some(FileError::Password));
        // So does swapping the visible family.
        let mut f: serde_json::Value = serde_json::from_slice(&file).unwrap();
        f["raiz"] = hex::encode(FamilyKey::generate().public()).into();
        let touched = serde_json::to_vec(&f).unwrap();
        assert_eq!(decrypt(&touched, "uma-frase-qualquer-de-teste").err(), Some(FileError::Password));
        // Asking for 4 GiB never gets to run.
        let mut f: serde_json::Value = serde_json::from_slice(&file).unwrap();
        f["kdf"]["memoria_kib"] = (4u64 * 1024 * 1024).into();
        let excessive = serde_json::to_vec(&f).unwrap();
        assert_eq!(decrypt(&excessive, "x").err(), Some(FileError::Excessive));
        // More passes with the same memory is also too much work.
        let mut f: serde_json::Value = serde_json::from_slice(&file).unwrap();
        f["kdf"]["passos"] = (4 * KDF.steps + 1).into();
        assert_eq!(decrypt(&serde_json::to_vec(&f).unwrap(), "x").err(), Some(FileError::Excessive));
        // An `encrypted` of the wrong size never reaches Argon2; a file that is too
        // large is not even read.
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
        // Many times: a word with a hyphen came out 1 time in 324.
        for _ in 0..3000 {
            let p = suggest();
            let parts: Vec<&str> = p.split('-').collect();
            assert_eq!(parts.len(), SUGGESTED_WORDS, "{}", *p);
            assert!(parts.iter().all(|w| words.contains(w)));
        }
        let p = suggest();
        acceptable(&p).unwrap();
        assert_ne!(*suggest(), *p, "two equal suggestions");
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
