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

use crate::familia::{Chave, ChaveDeFamilia};

/// Crockford base32: sem I, L, O nem U.
const ALFABETO: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// Grupos do código: 13 da chave e 1 de controlo geral.
pub const GRUPOS: usize = 14;
const LETRAS_DA_CHAVE: usize = 52;

/// O que está mal num código escrito à mão.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErroDoCodigo {
    /// Uma letra que não existe no código.
    Letra(char),
    /// Letras a mais ou a menos (contam-se sem espaços nem hífenes).
    Tamanho { letras: usize },
    /// Este grupo (de 1 a 14) não confere: uma letra trocada nele.
    Grupo(usize),
    /// Os grupos conferem um a um, mas a chave não: há mais de um erro.
    Geral,
}

impl std::fmt::Display for ErroDoCodigo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // Escapado: um carácter de controlo colado não chega cru ao terminal.
            ErroDoCodigo::Letra(c) => write!(f, "«{}» não faz parte do código", c.escape_default()),
            ErroDoCodigo::Tamanho { letras } => {
                write!(f, "o código tem {letras} letras e devia ter {}", GRUPOS * 5)
            }
            ErroDoCodigo::Grupo(g) => write!(f, "o grupo {g} não confere: confirma-o letra a letra"),
            ErroDoCodigo::Geral => {
                write!(f, "o código não confere: confirma o grupo {GRUPOS}, ou há mais de uma letra trocada")
            }
        }
    }
}

impl std::error::Error for ErroDoCodigo {}

fn letra_de_controlo(indice: usize, letras: &[u8]) -> u8 {
    let mut h = blake3::Hasher::new();
    h.update(b"pombo-raiz-grupo-v1");
    h.update(&[indice as u8]);
    h.update(letras);
    ALFABETO[(h.finalize().as_bytes()[0] % 32) as usize]
}

fn controlo_geral(chave: &[u8; 32]) -> [u8; 5] {
    let mut h = blake3::Hasher::new();
    h.update(b"pombo-raiz-v1");
    h.update(chave);
    let b = h.finalize();
    let bits = u32::from_be_bytes([b.as_bytes()[0], b.as_bytes()[1], b.as_bytes()[2], b.as_bytes()[3]]) >> 7;
    std::array::from_fn(|i| ALFABETO[((bits >> (20 - 5 * i)) & 31) as usize])
}

/// O código para escrever ou imprimir: 14 grupos de 5 letras.
pub fn para_papel(chave: &ChaveDeFamilia) -> Zeroizing<Vec<String>> {
    let bytes = Zeroizing::new(chave.bytes());
    let mut letras = Zeroizing::new(Vec::with_capacity(LETRAS_DA_CHAVE));
    let (mut acumulado, mut bits) = (0u32, 0u32);
    for &b in bytes.iter() {
        acumulado = (acumulado << 8) | u32::from(b);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            letras.push(ALFABETO[((acumulado >> bits) & 31) as usize]);
        }
    }
    // 256 bits não são múltiplo de 5: a última letra leva 1 bit e quatro zeros.
    letras.push(ALFABETO[((acumulado << (5 - bits)) & 31) as usize]);
    let mut grupos: Zeroizing<Vec<String>> = Zeroizing::new(Vec::with_capacity(GRUPOS));
    for (i, quatro) in letras.chunks(4).enumerate() {
        let mut g = quatro.to_vec();
        g.push(letra_de_controlo(i, quatro));
        grupos.push(String::from_utf8(g).expect("o alfabeto é ASCII"));
    }
    grupos.push(String::from_utf8(controlo_geral(&bytes).to_vec()).expect("o alfabeto é ASCII"));
    grupos
}

/// As letras que contam, como se escrevem no código: maiúsculas, `I`/`L` como
/// 1, `O` como 0, sem espaços nem hífenes.
fn normalizar(texto: &str) -> Result<Zeroizing<Vec<u8>>, ErroDoCodigo> {
    let mut letras = Zeroizing::new(Vec::with_capacity(GRUPOS * 5));
    for c in texto.chars() {
        let c = match c.to_ascii_uppercase() {
            ' ' | '-' | '\t' | '\n' | '\r' => continue,
            'I' | 'L' => '1',
            'O' => '0',
            c => c,
        };
        if !c.is_ascii() || !ALFABETO.contains(&(c as u8)) {
            return Err(ErroDoCodigo::Letra(c));
        }
        letras.push(c as u8);
    }
    Ok(letras)
}

fn valor(letra: u8) -> u32 {
    ALFABETO.iter().position(|&a| a == letra).expect("já normalizada") as u32
}

/// Lê um código escrito à mão.
pub fn de_papel(texto: &str) -> Result<ChaveDeFamilia, ErroDoCodigo> {
    let letras = normalizar(texto)?;
    if letras.len() != GRUPOS * 5 {
        return Err(ErroDoCodigo::Tamanho { letras: letras.len() });
    }
    let mut da_chave = Zeroizing::new(Vec::with_capacity(LETRAS_DA_CHAVE));
    for (i, grupo) in letras[..13 * 5].chunks(5).enumerate() {
        if letra_de_controlo(i, &grupo[..4]) != grupo[4] {
            return Err(ErroDoCodigo::Grupo(i + 1));
        }
        da_chave.extend_from_slice(&grupo[..4]);
    }
    let mut bytes = Zeroizing::new([0u8; 32]);
    let (mut acumulado, mut bits, mut n) = (0u32, 0u32, 0);
    for &l in da_chave.iter() {
        acumulado = (acumulado << 5) | valor(l);
        bits += 5;
        if bits >= 8 && n < 32 {
            bits -= 8;
            bytes[n] = (acumulado >> bits) as u8;
            n += 1;
        }
    }
    // Os quatro bits que sobram têm de ser zero, e o controlo geral bater.
    if acumulado & ((1 << bits) - 1) != 0 || controlo_geral(&bytes)[..] != letras[13 * 5..] {
        return Err(ErroDoCodigo::Geral);
    }
    Ok(ChaveDeFamilia::de_bytes(*bytes))
}

/// Se `escrito` é o grupo `indice` (a contar de 1) do código: para confirmar
/// que ficou bem copiado.
pub fn grupo_confere(grupos: &[String], indice: usize, escrito: &str) -> bool {
    let Ok(escrito) = normalizar(escrito) else { return false };
    grupos.get(indice.wrapping_sub(1)).is_some_and(|g| g.as_bytes() == &escrito[..])
}

/// Dois grupos diferentes, ao acaso (a contar de 1), para quem copiou o código
/// provar que o tem.
pub fn grupos_para_confirmar() -> [usize; 2] {
    let sorteio = |n: u8| loop {
        let [b] = ao_acaso::<1>();
        // 252 é múltiplo de 14: sem viés.
        if b < 252 {
            break usize::from(b % n);
        }
    };
    let primeiro = sorteio(14);
    let segundo = (primeiro + 1 + sorteio(13)) % 14;
    [primeiro + 1, segundo + 1]
}

// --- Ficheiro cifrado ---------------------------------------------------------

const FORMATO: &str = "pombo-raiz-v1";
/// O que se usa ao gravar: 64 MiB, 3 passos, 1 via.
const KDF: Kdf = Kdf { memoria_kib: 64 * 1024, passos: 3, vias: 1 };
/// O máximo que se aceita ao ler: um ficheiro hostil não prende o aparelho.
/// No máximo 4 vezes a memória e o trabalho do que se grava: um telemóvel com
/// pouca memória ainda aguenta, e um ficheiro hostil não o prende.
const MAIOR_MEMORIA_KIB: u32 = 4 * KDF.memoria_kib;
const MAIOR_TRABALHO: u64 = 4 * KDF.memoria_kib as u64 * KDF.passos as u64;
const MAIS_VIAS: u32 = 4;
/// Maior ficheiro da raiz que se lê: o verdadeiro tem umas centenas de bytes.
pub const MAIOR_FICHEIRO: usize = 64 * 1024;
/// A chave cifrada com a etiqueta, em hexadecimal: 32 + 16 bytes.
const CIFRADO_HEX: usize = 2 * (32 + 16);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Kdf {
    memoria_kib: u32,
    passos: u32,
    vias: u32,
}

/// O que fica à vista, e que a cifra protege como dados associados.
#[derive(Serialize, Deserialize)]
struct Cabecalho {
    formato: String,
    #[serde(with = "crate::familia::hexa")]
    raiz: Chave,
    kdf: Kdf,
    #[serde(with = "crate::familia::hexa")]
    sal: [u8; 16],
}

#[derive(Serialize, Deserialize)]
struct Ficheiro {
    #[serde(flatten)]
    cabecalho: Cabecalho,
    #[serde(with = "crate::familia::hexa")]
    nonce: [u8; 24],
    /// A chave cifrada, com a etiqueta, em hexadecimal.
    cifrado: String,
}

/// O que correu mal ao abrir um ficheiro da raiz.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErroDoFicheiro {
    /// Não é um ficheiro da raiz, ou é de uma versão que esta não conhece.
    Formato,
    /// Pede mais memória ou tempo do que se aceita.
    Exagerado,
    /// Este aparelho não tem memória para abrir o ficheiro agora.
    SemMemoria,
    /// A palavra-passe não é esta, ou o ficheiro foi mexido: a cifra não os
    /// distingue.
    PalavraPasse,
}

impl std::fmt::Display for ErroDoFicheiro {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ErroDoFicheiro::Formato => "não é um ficheiro da raiz que esta versão saiba ler",
            ErroDoFicheiro::Exagerado => "o ficheiro pede mais memória ou tempo do que se aceita",
            ErroDoFicheiro::SemMemoria => "não há memória livre para abrir o ficheiro; fecha outras apps e tenta de novo",
            ErroDoFicheiro::PalavraPasse => "palavra-passe errada, ou o ficheiro foi alterado",
        })
    }
}

impl std::error::Error for ErroDoFicheiro {}

fn ao_acaso<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("o CSPRNG do sistema falhou");
    b
}

fn derivar(palavra_passe: &str, sal: &[u8; 16], kdf: Kdf) -> Result<Zeroizing<[u8; 32]>, ErroDoFicheiro> {
    let parametros =
        argon2::Params::new(kdf.memoria_kib, kdf.passos, kdf.vias, Some(32)).map_err(|_| ErroDoFicheiro::Formato)?;
    let mut chave = Zeroizing::new([0u8; 32]);
    argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, parametros)
        .hash_password_into(palavra_passe.as_bytes(), sal, &mut chave[..])
        .map_err(|e| if e == argon2::Error::OutOfMemory { ErroDoFicheiro::SemMemoria } else { ErroDoFicheiro::Formato })?;
    Ok(chave)
}

/// O ficheiro cifrado da raiz, pronto a gravar. Quem chama confirma antes que a
/// palavra-passe é [`aceitavel`].
pub fn cifrar(raiz: &ChaveDeFamilia, palavra_passe: &str) -> Vec<u8> {
    let cabecalho = Cabecalho { formato: FORMATO.into(), raiz: raiz.publica(), kdf: KDF, sal: ao_acaso() };
    let chave = derivar(palavra_passe, &cabecalho.sal, KDF).expect("os parâmetros fixos são válidos");
    let nonce: [u8; 24] = ao_acaso();
    let segredo = Zeroizing::new(raiz.bytes());
    let aad = serde_json::to_vec(&cabecalho).expect("serializa sempre");
    let cifrado = XChaCha20Poly1305::new((&*chave).into())
        .encrypt(&XNonce::from(nonce), Payload { msg: &segredo[..], aad: &aad })
        .expect("cifrar não falha");
    let ficheiro = Ficheiro { cabecalho, nonce, cifrado: hex::encode(cifrado) };
    serde_json::to_vec_pretty(&ficheiro).expect("serializa sempre")
}

/// Lê e confere tudo o que se confere sem palavra-passe, antes de gastar
/// memória ou tempo.
fn ler(bytes: &[u8]) -> Result<Ficheiro, ErroDoFicheiro> {
    if bytes.len() > MAIOR_FICHEIRO {
        return Err(ErroDoFicheiro::Formato);
    }
    let f: Ficheiro = serde_json::from_slice(bytes).map_err(|_| ErroDoFicheiro::Formato)?;
    if f.cabecalho.formato != FORMATO || f.cifrado.len() != CIFRADO_HEX {
        return Err(ErroDoFicheiro::Formato);
    }
    let k = f.cabecalho.kdf;
    if k.memoria_kib > MAIOR_MEMORIA_KIB
        || u64::from(k.memoria_kib) * u64::from(k.passos) > MAIOR_TRABALHO
        || k.vias > MAIS_VIAS
    {
        return Err(ErroDoFicheiro::Exagerado);
    }
    Ok(f)
}

/// De que família é o ficheiro: a chave pública da raiz, sem palavra-passe.
pub fn raiz_do_ficheiro(bytes: &[u8]) -> Result<Chave, ErroDoFicheiro> {
    Ok(ler(bytes)?.cabecalho.raiz)
}

/// Abre o ficheiro com a palavra-passe.
pub fn decifrar(bytes: &[u8], palavra_passe: &str) -> Result<ChaveDeFamilia, ErroDoFicheiro> {
    let f = ler(bytes)?;
    let chave = derivar(palavra_passe, &f.cabecalho.sal, f.cabecalho.kdf)?;
    let aad = serde_json::to_vec(&f.cabecalho).expect("serializa sempre");
    let cifrado = hex::decode(&f.cifrado).map_err(|_| ErroDoFicheiro::Formato)?;
    let segredo = Zeroizing::new(
        XChaCha20Poly1305::new((&*chave).into())
            .decrypt(&XNonce::from(f.nonce), Payload { msg: &cifrado, aad: &aad })
            .map_err(|_| ErroDoFicheiro::PalavraPasse)?,
    );
    let bytes: [u8; 32] = segredo[..].try_into().map_err(|_| ErroDoFicheiro::Formato)?;
    let raiz = ChaveDeFamilia::de_bytes(bytes);
    // A chave pública à vista tem de ser a desta chave; senão o ficheiro mente
    // sobre a família a que pertence.
    if raiz.publica() != f.cabecalho.raiz {
        return Err(ErroDoFicheiro::PalavraPasse);
    }
    Ok(raiz)
}

// --- Palavras-passe -----------------------------------------------------------

const PALAVRAS: &str = include_str!("palavras/eff_large.txt");
/// Quantas palavras tem a sugestão.
pub const PALAVRAS_SUGERIDAS: usize = 6;
/// Mínimo de caracteres de uma palavra-passe escolhida à mão.
pub const MINIMO_DE_CARACTERES: usize = 16;
/// Mínimo da estimativa, em bits.
pub const MINIMO_DE_BITS: f64 = 60.0;

fn lista() -> impl Iterator<Item = &'static str> {
    PALAVRAS.lines()
}

/// Palavras-passe de toda a gente: dentro de uma, contam como um carácter.
const COMUNS: &[&str] = &[
    "password", "passw0rd", "qwerty", "azerty", "letmein", "welcome", "iloveyou", "admin", "senha",
    "palavrapasse", "segredo", "pombo", "correio", "familia",
];

/// Os caracteres que contam numa palavra-passe escolhida à mão: as palavras
/// comuns valem um, uma repetição inteira vale a parte que se repete, e numa
/// sequência («1234», «abc», «aaaa») só conta o primeiro.
fn efetivos(palavra_passe: &str) -> usize {
    let mut reduzida = palavra_passe.to_lowercase();
    for comum in COMUNS {
        reduzida = reduzida.replace(comum, "\u{1}");
    }
    let letras: Vec<char> = reduzida.chars().collect();
    let unidade = (1..=letras.len() / 2)
        .find(|&n| letras.len().is_multiple_of(n) && letras.chunks(n).all(|c| c == &letras[..n]))
        .map_or(&letras[..], |n| &letras[..n]);
    let em_sequencia = |a: char, b: char| (i64::from(u32::from(b)) - i64::from(u32::from(a))).abs() <= 1;
    let contados = unidade.iter().enumerate().filter(|&(i, &c)| i == 0 || !em_sequencia(unidade[i - 1], c)).count();
    let distintos: std::collections::HashSet<char> = unidade.iter().copied().collect();
    contados.min(2 * distintos.len())
}

/// Uma palavra-passe de [`PALAVRAS_SUGERIDAS`] palavras ao acaso da lista da
/// EFF, separadas por hífenes (cerca de 77 bits).
pub fn sugerir() -> Zeroizing<String> {
    // Sem as quatro com hífen («t-shirt»): partiam a frase em mais palavras.
    let palavras: Vec<&str> = lista().filter(|p| !p.contains('-')).collect();
    let n = palavras.len() as u32;
    // Sem viés: só se aceitam sorteios abaixo do maior múltiplo de `n`.
    let limite = (u32::from(u16::MAX) + 1) / n * n;
    let mut escolhidas = Vec::with_capacity(PALAVRAS_SUGERIDAS);
    while escolhidas.len() < PALAVRAS_SUGERIDAS {
        let sorteio = u32::from(u16::from_be_bytes(ao_acaso()));
        if sorteio < limite {
            escolhidas.push(palavras[(sorteio % n) as usize]);
        }
    }
    Zeroizing::new(escolhidas.join("-"))
}

/// Estimativa grosseira da força, em bits. Uma frase só de palavras da lista
/// conta 12,9 bits por palavra; o resto conta pelo conjunto de caracteres que
/// usa, e as repetições, sequências e palavras comuns descontam. Trava as fracas óbvias; não é um medidor.
pub fn bits_estimados(palavra_passe: &str) -> f64 {
    let por_palavra = (lista().count() as f64).log2();
    let partes: Vec<&str> = palavra_passe.split([' ', '-']).filter(|p| !p.is_empty()).collect();
    let palavras: std::collections::HashSet<&str> = lista().collect();
    if partes.len() >= 2 && partes.iter().all(|p| palavras.contains(p.to_lowercase().as_str())) {
        let distintas: std::collections::HashSet<String> = partes.iter().map(|p| p.to_lowercase()).collect();
        return distintas.len() as f64 * por_palavra;
    }
    let mut conjunto = 0u32;
    let tem = |f: fn(&char) -> bool| palavra_passe.chars().any(|c| f(&c));
    if tem(char::is_ascii_lowercase) {
        conjunto += 26;
    }
    if tem(char::is_ascii_uppercase) {
        conjunto += 26;
    }
    if tem(char::is_ascii_digit) {
        conjunto += 10;
    }
    if tem(|c| !c.is_ascii_alphanumeric()) {
        conjunto += 33;
    }
    efetivos(palavra_passe) as f64 * f64::from(conjunto.max(1)).log2()
}

/// Se uma palavra-passe escolhida à mão serve para o ficheiro da raiz; senão,
/// porquê.
pub fn aceitavel(palavra_passe: &str) -> Result<(), String> {
    if palavra_passe.chars().count() < MINIMO_DE_CARACTERES {
        return Err(format!("tem de ter pelo menos {MINIMO_DE_CARACTERES} caracteres"));
    }
    if bits_estimados(palavra_passe) < MINIMO_DE_BITS {
        return Err("é fácil de adivinhar: usa mais palavras, ou a sugerida".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn o_papel_volta_a_mesma_chave_de_qualquer_maneira_que_se_escreva() {
        for _ in 0..50 {
            let raiz = ChaveDeFamilia::gerar();
            let grupos = para_papel(&raiz);
            assert_eq!(grupos.len(), GRUPOS);
            assert!(grupos.iter().all(|g| g.len() == 5));
            let escrito = grupos.join(" ");
            assert_eq!(de_papel(&escrito).unwrap().publica(), raiz.publica());
            // Minúsculas, hífenes, O por 0 e L por 1.
            let solto = escrito.to_lowercase().replace(' ', "-").replace('0', "o").replace('1', "l");
            assert_eq!(de_papel(&solto).unwrap().publica(), raiz.publica());
        }
    }

    #[test]
    fn uma_letra_trocada_diz_o_grupo_e_o_resto_e_apanhado() {
        let raiz = ChaveDeFamilia::gerar();
        let grupos = para_papel(&raiz);
        let mut apanhados_no_grupo = 0;
        for g in 0..13 {
            for posicao in 0..5 {
                let mut errado: Vec<String> = grupos.to_vec();
                let mut letras = errado[g].clone().into_bytes();
                letras[posicao] = if letras[posicao] == b'A' { b'B' } else { b'A' };
                errado[g] = String::from_utf8(letras).unwrap();
                match de_papel(&errado.join(" ")) {
                    Err(ErroDoCodigo::Grupo(n)) => {
                        assert_eq!(n, g + 1);
                        apanhados_no_grupo += 1;
                    }
                    Err(ErroDoCodigo::Geral) => {}
                    outro => panic!("passou um código errado: {outro:?}"),
                }
            }
        }
        // Com 31 em 32 por grupo, quase todos dizem o grupo.
        assert!(apanhados_no_grupo >= 55, "só {apanhados_no_grupo} de 65 disseram o grupo");
        assert_eq!(de_papel("ABCDE").err(), Some(ErroDoCodigo::Tamanho { letras: 5 }));
        assert_eq!(ErroDoCodigo::Tamanho { letras: 5 }.to_string(), "o código tem 5 letras e devia ter 70");
        assert!(!ErroDoCodigo::Letra('\u{1b}').to_string().contains('\u{1b}'));
        // Uma letra trocada no grupo de controlo geral apanha-se sempre.
        let mut ultimo: Vec<String> = grupos.to_vec();
        let mut letras = ultimo[13].clone().into_bytes();
        letras[2] = if letras[2] == b'A' { b'B' } else { b'A' };
        ultimo[13] = String::from_utf8(letras).unwrap();
        assert_eq!(de_papel(&ultimo.join(" ")).err(), Some(ErroDoCodigo::Geral));
        let mut com_u = grupos.join(" ");
        com_u.replace_range(0..1, "U");
        assert_eq!(de_papel(&com_u).err(), Some(ErroDoCodigo::Letra('U')));
    }

    #[test]
    fn so_confere_o_grupo_certo() {
        let grupos = para_papel(&ChaveDeFamilia::gerar());
        assert!(grupo_confere(&grupos, 3, &grupos[2].to_lowercase()));
        assert!(!grupo_confere(&grupos, 3, &grupos[3]));
        assert!(!grupo_confere(&grupos, 0, &grupos[0]));
        assert!(!grupo_confere(&grupos, 15, &grupos[0]));
    }

    #[test]
    fn os_grupos_a_confirmar_sao_dois_diferentes_e_validos() {
        let mut vistos = std::collections::HashSet::new();
        for _ in 0..500 {
            let [a, b] = grupos_para_confirmar();
            assert_ne!(a, b);
            assert!((1..=GRUPOS).contains(&a) && (1..=GRUPOS).contains(&b));
            vistos.insert(a);
        }
        assert_eq!(vistos.len(), GRUPOS, "há grupos que nunca saem");
    }

    #[test]
    fn o_ficheiro_so_abre_com_a_palavra_passe_e_diz_de_que_familia_e() {
        let raiz = ChaveDeFamilia::gerar();
        let ficheiro = cifrar(&raiz, "uma-frase-qualquer-de-teste");
        assert_eq!(raiz_do_ficheiro(&ficheiro).unwrap(), raiz.publica());
        assert_eq!(decifrar(&ficheiro, "uma-frase-qualquer-de-teste").unwrap().publica(), raiz.publica());
        assert_eq!(decifrar(&ficheiro, "outra").err(), Some(ErroDoFicheiro::PalavraPasse));
        // A chave segreda não aparece em claro no ficheiro.
        assert!(!String::from_utf8_lossy(&ficheiro).contains(&hex::encode(raiz.bytes())));
    }

    #[test]
    fn mexer_no_cabecalho_estraga_e_parametros_exagerados_recusam_se() {
        let raiz = ChaveDeFamilia::gerar();
        let ficheiro = cifrar(&raiz, "uma-frase-qualquer-de-teste");
        let mut f: serde_json::Value = serde_json::from_slice(&ficheiro).unwrap();
        // Baixar os passos (para adivinhar mais depressa) estraga a decifragem.
        f["kdf"]["passos"] = 2.into();
        let mexido = serde_json::to_vec(&f).unwrap();
        assert_eq!(decifrar(&mexido, "uma-frase-qualquer-de-teste").err(), Some(ErroDoFicheiro::PalavraPasse));
        // Trocar a família à vista também.
        let mut f: serde_json::Value = serde_json::from_slice(&ficheiro).unwrap();
        f["raiz"] = hex::encode(ChaveDeFamilia::gerar().publica()).into();
        let mexido = serde_json::to_vec(&f).unwrap();
        assert_eq!(decifrar(&mexido, "uma-frase-qualquer-de-teste").err(), Some(ErroDoFicheiro::PalavraPasse));
        // Pedir 4 GiB não chega a correr.
        let mut f: serde_json::Value = serde_json::from_slice(&ficheiro).unwrap();
        f["kdf"]["memoria_kib"] = (4u64 * 1024 * 1024).into();
        let exagerado = serde_json::to_vec(&f).unwrap();
        assert_eq!(decifrar(&exagerado, "x").err(), Some(ErroDoFicheiro::Exagerado));
        // Mais passos com a mesma memória também é trabalho a mais.
        let mut f: serde_json::Value = serde_json::from_slice(&ficheiro).unwrap();
        f["kdf"]["passos"] = (4 * KDF.passos + 1).into();
        assert_eq!(decifrar(&serde_json::to_vec(&f).unwrap(), "x").err(), Some(ErroDoFicheiro::Exagerado));
        // Um `cifrado` com o tamanho errado nem chega ao Argon2; um ficheiro
        // grande demais nem se lê.
        let mut f: serde_json::Value = serde_json::from_slice(&ficheiro).unwrap();
        f["cifrado"] = "00".repeat(100).into();
        assert_eq!(decifrar(&serde_json::to_vec(&f).unwrap(), "x").err(), Some(ErroDoFicheiro::Formato));
        assert_eq!(raiz_do_ficheiro(&vec![b' '; MAIOR_FICHEIRO + 1]).err(), Some(ErroDoFicheiro::Formato));
        assert_eq!(decifrar(b"lixo", "x").err(), Some(ErroDoFicheiro::Formato));
    }

    #[test]
    fn a_sugestao_tem_seis_palavras_da_lista_e_passa() {
        assert_eq!(lista().count(), 7776);
        let palavras: std::collections::HashSet<&str> = lista().collect();
        // Muitas vezes: uma palavra com hífen saía 1 vez em 324.
        for _ in 0..3000 {
            let p = sugerir();
            let partes: Vec<&str> = p.split('-').collect();
            assert_eq!(partes.len(), PALAVRAS_SUGERIDAS, "{}", *p);
            assert!(partes.iter().all(|w| palavras.contains(w)));
        }
        let p = sugerir();
        aceitavel(&p).unwrap();
        assert_ne!(*sugerir(), *p, "duas sugestões iguais");
    }

    #[test]
    fn recusa_as_fracas_obvias() {
        for fraca in [
            "curta",
            "aaaaaaaaaaaaaaaaaaaa",
            "abababababababababab",
            "1234567890123456",
            "zoom-zoom-zoom-zoom-zoom",
            "passwordpassword",
            "Password12345678!",
            "qwertyuiopasdfgh",
        ] {
            assert!(aceitavel(fraca).is_err(), "aceitou {fraca:?}");
        }
        for forte in ["Tr0ca-de-Chav3s!Lenta", "abacus zoology mantis drizzle pouch"] {
            aceitavel(forte).unwrap_or_else(|e| panic!("recusou {forte:?}: {e}"));
        }
    }
}
