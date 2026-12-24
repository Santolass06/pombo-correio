use chacha20poly1305::{
    XChaCha20Poly1305, XNonce,
    aead::{Aead, KeyInit, Payload},
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::family::{Key, FamilyKey};

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
pub const GROUPS: usize = 14;
const KEY_LETTERS: usize = 52;

const RUNS: usize = 3;
const LETTERS: usize = KEY_LETTERS + RUNS * crate::rs32::PARITY;
const _: () = assert!(LETTERS == GROUPS * 5 && KEY_LETTERS.div_ceil(RUNS) + crate::rs32::PARITY <= crate::rs32::MAX_WORD);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeError {
    Letter(char),
    Size { letters: usize },
    TooManyWrong,
}

impl std::fmt::Display for CodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CodeError::Letter(c) => write!(f, "«{}» is not part of the code", c.escape_default()),
            CodeError::Size { letters } => {
                write!(f, "the code has {letters} letters and should have {LETTERS}")
            }
            CodeError::TooManyWrong => write!(
                f,
                "too many letters are wrong to put back (a smudged group, or up to six letters in a row, are): check it letter by letter"
            ),
        }
    }
}

impl std::error::Error for CodeError {}

fn runs(letters: &[u8]) -> [Zeroizing<Vec<u8>>; RUNS] {
    std::array::from_fn(|w| Zeroizing::new(letters.iter().skip(w).step_by(RUNS).copied().collect()))
}

pub fn to_paper(key: &FamilyKey) -> Zeroizing<Vec<String>> {
    let bytes = Zeroizing::new(key.bytes());
    let mut values = Zeroizing::new(Vec::with_capacity(LETTERS));
    let (mut accumulated, mut bits) = (0u32, 0u32);
    for &b in bytes.iter() {
        accumulated = (accumulated << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            values.push(((accumulated >> bits) & 31) as u8);
        }
    }
    values.push(((accumulated << (5 - bits)) & 31) as u8);
    let parities = runs(&values).map(|w| crate::rs32::parity(&w));
    let mut taken = [0; RUNS];
    for i in KEY_LETTERS..LETTERS {
        let w = i % RUNS;
        values.push(parities[w][taken[w]]);
        taken[w] += 1;
    }
    let mut groups: Zeroizing<Vec<String>> = Zeroizing::new(Vec::with_capacity(GROUPS));
    for five in values.chunks(5) {
        groups.push(five.iter().map(|&v| char::from(ALPHABET[usize::from(v)])).collect());
    }
    groups
}

fn normalize(text: &str) -> Result<Zeroizing<Vec<u8>>, CodeError> {
    let mut letters = Zeroizing::new(Vec::with_capacity(LETTERS));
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

fn value_of(letter: u8) -> u8 {
    u8::try_from(ALPHABET.iter().position(|&a| a == letter).expect("already normalised")).expect("the alphabet has 32 letters")
}

pub fn from_paper(text: &str) -> Result<FamilyKey, CodeError> {
    let letters = normalize(text)?;
    if letters.len() != LETTERS {
        return Err(CodeError::Size { letters: letters.len() });
    }
    let values: Zeroizing<Vec<u8>> = Zeroizing::new(letters.iter().map(|&l| value_of(l)).collect());
    let mut corrected = runs(&values);
    for w in &mut corrected {
        crate::rs32::correct(w).map_err(|_| CodeError::TooManyWrong)?;
    }
    let key_letters: Zeroizing<Vec<u8>> =
        Zeroizing::new((0..KEY_LETTERS).map(|i| corrected[i % RUNS][i / RUNS]).collect());
    let mut bytes = Zeroizing::new([0u8; 32]);
    let (mut accumulated, mut bits, mut n) = (0u32, 0u32, 0);
    for &v in key_letters.iter() {
        accumulated = (accumulated << 5) | u32::from(v);
        bits += 5;
        if bits >= 8 && n < 32 {
            bits -= 8;
            bytes[n] = (accumulated >> bits).to_le_bytes()[0];
            n += 1;
        }
    }
    if accumulated & ((1 << bits) - 1) != 0 {
        return Err(CodeError::TooManyWrong);
    }
    Ok(FamilyKey::from_bytes(*bytes))
}

pub fn group_matches(groups: &[String], index: usize, written: &str) -> bool {
    let Ok(written) = normalize(written) else { return false };
    groups.get(index.wrapping_sub(1)).is_some_and(|g| g.as_bytes() == &written[..])
}

fn unbiased(draw: u32, range: u32, n: u32) -> Option<u32> {
    let limit = range / n * n;
    (draw < limit).then_some(draw % n)
}

pub fn groups_to_confirm() -> [usize; 2] {
    let draw = |n: u8| loop {
        let [b] = at_random::<1>();
        if let Some(i) = unbiased(u32::from(b), 256, u32::from(n)) {
            break usize::from(u8::try_from(i).expect("below n, a u8"));
        }
    };
    let first = draw(14);
    let second = (first + 1 + draw(13)) % 14;
    [first + 1, second + 1]
}

const FORMAT: &str = "pombo-root-v2";
const KDF: Kdf = Kdf { memory_kib: 64 * 1024, steps: 3, lanes: 1 };
const MIN_MEMORY_KIB: u32 = 64 * 1024;
const MIN_STEPS: u32 = 3;
const MAX_MEMORY_KIB: u32 = 4 * KDF.memory_kib;
const MAX_WORK: u64 = 4 * KDF.memory_kib as u64 * KDF.steps as u64;
const MAX_LANES: u32 = 4;
pub const MAX_FILE: usize = 64 * 1024;
const ENCRYPTED_B64: usize = (4 * (32 + 16usize)).div_ceil(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Kdf {
    memory_kib: u32,
    steps: u32,
    lanes: u32,
}

#[derive(Serialize, Deserialize)]
struct Header {
    format: String,
    #[serde(with = "crate::family::b64")]
    root: Key,
    kdf: Kdf,
    #[serde(with = "crate::family::b64")]
    salt: [u8; 16],
}

#[derive(Serialize, Deserialize)]
struct File {
    #[serde(flatten)]
    header: Header,
    #[serde(with = "crate::family::b64")]
    nonce: [u8; 24],
    encrypted: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileError {
    Format,
    Excessive,
    OutOfMemory,
    Password,
}

impl std::fmt::Display for FileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            FileError::Format => "not a root file this version can read",
            FileError::Excessive => "the file asks for more memory or time than is accepted",
            FileError::OutOfMemory => "there is not enough free memory to open the file; close other apps and try again",
            FileError::Password => "wrong password, or the file was changed",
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

pub fn encrypt(root: &FamilyKey, password: &str) -> Vec<u8> {
    let header = Header { format: FORMAT.into(), root: root.public(), kdf: KDF, salt: at_random() };
    let key = derive(password, &header.salt, KDF).expect("the fixed parameters are valid");
    let nonce: [u8; 24] = at_random();
    let secret_value = Zeroizing::new(root.bytes());
    let aad = serde_json::to_vec(&header).expect("always serializes");
    let encrypted = XChaCha20Poly1305::new((&*key).into())
        .encrypt(&XNonce::from(nonce), Payload { msg: &secret_value[..], aad: &aad })
        .expect("encrypting does not fail");
    let file = File { header, nonce, encrypted: crate::b64::encode(&encrypted) };
    serde_json::to_vec_pretty(&file).expect("always serializes")
}

fn read(bytes: &[u8]) -> Result<File, FileError> {
    if bytes.len() > MAX_FILE {
        return Err(FileError::Format);
    }
    let f: File = serde_json::from_slice(bytes).map_err(|_| FileError::Format)?;
    if f.header.format != FORMAT || f.encrypted.len() != ENCRYPTED_B64 {
        return Err(FileError::Format);
    }
    let k = f.header.kdf;
    if k.memory_kib < MIN_MEMORY_KIB || k.steps < MIN_STEPS {
        return Err(FileError::Format);
    }
    if k.memory_kib > MAX_MEMORY_KIB
        || u64::from(k.memory_kib) * u64::from(k.steps) > MAX_WORK
        || k.lanes > MAX_LANES
    {
        return Err(FileError::Excessive);
    }
    Ok(f)
}

pub fn root_from_file(bytes: &[u8]) -> Result<Key, FileError> {
    Ok(read(bytes)?.header.root)
}

pub fn decrypt(bytes: &[u8], password: &str) -> Result<FamilyKey, FileError> {
    let f = read(bytes)?;
    let key = derive(password, &f.header.salt, f.header.kdf)?;
    let aad = serde_json::to_vec(&f.header).expect("always serializes");
    let encrypted = crate::b64::decode(&f.encrypted).ok_or(FileError::Format)?;
    let secret_value = Zeroizing::new(
        XChaCha20Poly1305::new((&*key).into())
            .decrypt(&XNonce::from(f.nonce), Payload { msg: &encrypted, aad: &aad })
            .map_err(|_| FileError::Password)?,
    );
    let bytes: [u8; 32] = secret_value[..].try_into().map_err(|_| FileError::Format)?;
    let root = FamilyKey::from_bytes(bytes);
    if root.public() != f.header.root {
        return Err(FileError::Password);
    }
    Ok(root)
}

const WORDS: &str = include_str!("words/eff_large.txt");
pub const SUGGESTED_WORDS: usize = 6;
pub const MIN_CHARACTERS: usize = 16;
pub const MIN_BITS: f64 = 60.0;

fn list() -> impl Iterator<Item = &'static str> {
    WORDS.lines()
}

const COMMON: &[&str] = &[
    "password", "passw0rd", "qwerty", "azerty", "letmein", "welcome", "iloveyou", "admin", "senha",
    "palavrapasse", "segredo", "pombo", "correio", "familia",
];

const KEYBOARD: [&str; 4] = ["1234567890", "qwertyuiop", "asdfghjkl", "zxcvbnm,."];

fn neighbours(a: char, b: char) -> bool {
    let place = |c: char| KEYBOARD.iter().enumerate().find_map(|(row, keys)| Some((row, keys.find(c)?)));
    let (Some((row, column)), Some((other_row, other_column))) = (place(a), place(b)) else { return false };
    row.abs_diff(other_row) <= 1 && column.abs_diff(other_column) <= 1
}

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
    let steps = |i: usize| i > 0 && i < unit.len() && neighbours(unit[i - 1], unit[i]);
    let walks = |i: usize| steps(i) && (steps(i - 1) || steps(i + 1));
    let counted = (0..unit.len()).filter(|&i| i == 0 || !(in_sequence(unit[i - 1], unit[i]) || walks(i))).count();
    let distinct: std::collections::HashSet<char> = unit.iter().copied().collect();
    counted.min(2 * distinct.len())
}

pub fn suggest() -> Zeroizing<String> {
    let words: Vec<&str> = list().filter(|p| !p.contains('-')).collect();
    let n = u32::try_from(words.len()).expect("the word list is far shorter than 2^32");
    let mut chosen = Vec::with_capacity(SUGGESTED_WORDS);
    while chosen.len() < SUGGESTED_WORDS {
        if let Some(i) = unbiased(u32::from(u16::from_be_bytes(at_random())), 1 << 16, n) {
            chosen.push(words[usize::try_from(i).expect("below the list's length")]);
        }
    }
    Zeroizing::new(chosen.join("-"))
}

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

fn strong_enough(bits: f64) -> bool {
    bits >= MIN_BITS
}

pub fn acceptable(password: &str) -> Result<(), String> {
    if password.chars().count() < MIN_CHARACTERS {
        return Err(format!("it needs at least {MIN_CHARACTERS} characters"));
    }
    if !strong_enough(estimated_bits(password)) {
        return Err("it is easy to guess: use more words, or the suggested one".into());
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
            let loose = written.to_lowercase().replace(' ', "-").replace('0', "o").replace('1', "l");
            assert_eq!(from_paper(&loose).unwrap().public(), root.public());
        }
    }

    fn smudged(groups: &[String], places: &[usize]) -> String {
        let mut letters = groups.concat().into_bytes();
        for &p in places {
            letters[p] = if letters[p] == b'A' { b'B' } else { b'A' };
        }
        String::from_utf8(letters).unwrap()
    }

    #[test]
    fn a_smudged_group_is_put_back_and_more_is_refused_not_guessed() {
        for _ in 0..20 {
            let root = FamilyKey::generate();
            let groups = to_paper(&root);
            for g in 0..GROUPS {
                let whole_group: Vec<usize> = (g * 5..g * 5 + 5).collect();
                assert_eq!(from_paper(&smudged(&groups, &whole_group)).unwrap().public(), root.public());
            }
            for start in 0..LETTERS - 6 {
                let six: Vec<usize> = (start..start + 6).collect();
                assert_eq!(from_paper(&smudged(&groups, &six)).unwrap().public(), root.public());
            }
            for start in 0..LETTERS - 12 {
                let twelve: Vec<usize> = (start..start + 12).collect();
                assert_eq!(from_paper(&smudged(&groups, &twelve)).err(), Some(CodeError::TooManyWrong));
            }
        }
        assert_eq!(from_paper("ABCDE").err(), Some(CodeError::Size { letters: 5 }));
        assert_eq!(CodeError::Size { letters: 5 }.to_string(), "the code has 5 letters and should have 70");
        assert!(!CodeError::Letter('\u{1b}').to_string().contains('\u{1b}'));
        let mut with_u = to_paper(&FamilyKey::generate()).join(" ");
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
        let file = encrypt(&root, "any-test-phrase-at-all");
        assert_eq!(root_from_file(&file).unwrap(), root.public());
        assert_eq!(decrypt(&file, "any-test-phrase-at-all").unwrap().public(), root.public());
        assert_eq!(decrypt(&file, "another").err(), Some(FileError::Password));
        assert!(!String::from_utf8_lossy(&file).contains(&crate::b64::encode(&root.bytes())));
    }

    #[test]
    fn each_way_a_root_file_does_not_open_reads_as_its_own_sentence() {
        for (error, said) in [
            (FileError::Format, "not a root file"),
            (FileError::Excessive, "more memory or time than is accepted"),
            (FileError::OutOfMemory, "not enough free memory"),
            (FileError::Password, "wrong password"),
        ] {
            assert!(error.to_string().contains(said), "{error:?}: {error}");
        }
    }

    #[test]
    fn touching_the_header_breaks_and_excessive_parameters_are_rejected() {
        let root = FamilyKey::generate();
        let file = encrypt(&root, "any-test-phrase-at-all");
        let mut f: serde_json::Value = serde_json::from_slice(&file).unwrap();
        f["kdf"]["steps"] = 4.into();
        let touched = serde_json::to_vec(&f).unwrap();
        assert_eq!(decrypt(&touched, "any-test-phrase-at-all").err(), Some(FileError::Password));
        let mut f: serde_json::Value = serde_json::from_slice(&file).unwrap();
        f["root"] = crate::b64::encode(&FamilyKey::generate().public()).into();
        let touched = serde_json::to_vec(&f).unwrap();
        assert_eq!(decrypt(&touched, "any-test-phrase-at-all").err(), Some(FileError::Password));
        let mut f: serde_json::Value = serde_json::from_slice(&file).unwrap();
        f["kdf"]["memory_kib"] = (4u64 * 1024 * 1024).into();
        let excessive = serde_json::to_vec(&f).unwrap();
        assert_eq!(decrypt(&excessive, "x").err(), Some(FileError::Excessive));
        let mut f: serde_json::Value = serde_json::from_slice(&file).unwrap();
        f["kdf"]["steps"] = (4 * KDF.steps + 1).into();
        assert_eq!(decrypt(&serde_json::to_vec(&f).unwrap(), "x").err(), Some(FileError::Excessive));
        let mut f: serde_json::Value = serde_json::from_slice(&file).unwrap();
        f["encrypted"] = "00".repeat(100).into();
        assert_eq!(decrypt(&serde_json::to_vec(&f).unwrap(), "x").err(), Some(FileError::Format));
        assert_eq!(root_from_file(&vec![b' '; 65_537]).err(), Some(FileError::Format));
        let mut padded = file.clone();
        padded.resize(65_536, b' ');
        assert_eq!(root_from_file(&padded), Ok(root.public()), "a file of exactly the limit is refused");
        let with = |field: &str, value: u64| {
            let mut f: serde_json::Value = serde_json::from_slice(&file).unwrap();
            f["kdf"][field] = value.into();
            root_from_file(&serde_json::to_vec(&f).unwrap())
        };
        assert_eq!(with("memory_kib", 4 * 64 * 1024), Ok(root.public()), "four times the memory, the most accepted");
        assert_eq!(with("memory_kib", 4 * 64 * 1024 + 1), Err(FileError::Excessive));
        assert_eq!(with("memory_kib", 64 * 1024 - 1), Err(FileError::Format));
        assert_eq!(with("steps", 4 * 3), Ok(root.public()), "four times the steps, the most accepted");
        assert_eq!(with("lanes", 4), Ok(root.public()));
        assert_eq!(with("lanes", 5), Err(FileError::Excessive));
        assert_eq!(decrypt(b"junk", "x").err(), Some(FileError::Format));
    }

    #[test]
    fn the_file_is_written_and_read_only_with_the_production_cost() {
        let file = encrypt(&FamilyKey::generate(), "any-test-phrase-at-all");
        let f: serde_json::Value = serde_json::from_slice(&file).unwrap();
        assert_eq!(f["kdf"]["memory_kib"], 64 * 1024);
        assert_eq!(f["kdf"]["steps"], 3);
        assert_eq!(f["kdf"]["lanes"], 1);
        for (field, weak) in [("memory_kib", 8 * 1024), ("steps", 1)] {
            let mut w = f.clone();
            w["kdf"][field] = weak.into();
            assert_eq!(decrypt(&serde_json::to_vec(&w).unwrap(), "x").err(), Some(FileError::Format), "{field} {weak}");
        }
    }

    #[test]
    fn the_suggestion_has_six_words_from_the_list_and_passes() {
        assert_eq!(list().count(), 7776);
        let words: std::collections::HashSet<&str> = list().collect();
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
    fn a_draw_is_kept_only_below_the_last_whole_multiple() {
        assert_eq!(unbiased(251, 256, 14), Some(251 % 14));
        assert_eq!(unbiased(252, 256, 14), None, "the draws past 252 would favour the first groups");
        assert_eq!(unbiased(62_207, 1 << 16, 7776), Some(62_207 % 7776));
        assert_eq!(unbiased(62_208, 1 << 16, 7776), None, "the draws past 62208 would favour the first words");
    }

    #[test]
    fn the_strength_counts_words_or_characters_exactly() {
        let by_word = 7776f64.log2();
        let (one, two) = (list().next().unwrap(), list().nth(1).unwrap());
        assert!((estimated_bits(&format!("{one}-{two}")) - 2.0 * by_word).abs() < 1e-9);
        assert!((estimated_bits(&format!("{one} {one}")) - by_word).abs() < 1e-9, "a repeated word counted twice");
        assert!((estimated_bits("qzmxkw") - 6.0 * 26f64.log2()).abs() < 1e-9);
        assert!((estimated_bits("QZMXKW") - 6.0 * 26f64.log2()).abs() < 1e-9);
        assert!((estimated_bits("358146") - 6.0 * 10f64.log2()).abs() < 1e-9);
        assert!((estimated_bits("Qzmxk7!") - 7.0 * 95f64.log2()).abs() < 1e-9);
        assert_eq!(effective("zqzqzqzq"), 2, "a repetition counted in full");
        assert_eq!(effective("zqzqzqzqx"), 6, "more than twice the distinct letters counted");
        assert_eq!(effective("abcdzq"), 3, "a run counted letter by letter");
        assert_eq!(effective("1q2wpz"), 3, "a walk on the keyboard counted key by key");
        assert_eq!(effective("rtpzfv"), 6, "two neighbouring keys are not yet a walk");
    }

    #[test]
    fn sixteen_characters_are_enough_if_they_are_strong() {
        assert!(acceptable("Qzmxk7!Wpv9#Lrt$").is_ok());
        assert!(acceptable("Qzmxk7!Wpv9#Lrt").is_err());
    }

    #[test]
    fn rejects_obvious_weak_ones() {
        for weak in [
            "short",
            "aaaaaaaaaaaaaaaaaaaa",
            "abababababababababab",
            "1234567890123456",
            "zoom-zoom-zoom-zoom-zoom",
            "passwordpassword",
            "Password12345678!",
            "qwertyuiopasdfgh",
            "1q2w3e4r5t6y7u8i",
            "1qaz2wsx3edc4rfv",
            "zxcvbnm,asdfghjkl",
        ] {
            assert!(acceptable(weak).is_err(), "accepted {weak:?}");
        }
        for strong in ["Tr0ca-de-Chav3s!Lenta", "abacus zoology mantis drizzle pouch"] {
            acceptable(strong).unwrap_or_else(|e| panic!("refused {strong:?}: {e}"));
        }
    }
}
