//! O que já foi escrito ou enviado tem de continuar a abrir.
//!
//! Os ficheiros em `vetores/` foram gerados uma vez e não se voltam a gerar. Se
//! este teste falhar, uma alteração deixou de entender o que uma versão
//! instalada escreve:
//!
//! - **`vetores/identidade`** (o formato de antes, sem soma) e
//!   **`vetores/identidade-v2`** (com marca e soma) valem para sempre: perder a
//!   leitura é perder a identidade de todos os aparelhos.
//! - **`vetores/v<N>/`** vale para a versão `N` do formato de fio. Mudar o
//!   formato obriga a subir [`VERSION`] e a gerar a pasta nova com
//!   `POMBO_GENERATE_VECTORS=1 cargo test -p pombo-correio-net --test compatibility`.
//!   A `v2` só fica **congelada na primeira instalação real** (depois do S7); até
//!   lá, uma correção que mexa no formato apaga a pasta e gera-a de novo.
//!
//! As chaves são de teste, de bytes conhecidos: não protegem nada.

use std::path::PathBuf;

use pombo_correio_core::{
    chunk::{CHUNK_SIZE, Manifest},
    crypto::{Envelope, TransferKey, open_chunk, open_manifest, seal_chunk, seal_manifest},
    identity::Identity,
};
use pombo_correio_net::protocol::{Acceptance, Offer, VERSION};

const CONTENT: &[u8] = b"conteudo fixo do vetor de compatibilidade\n";
const NAME: &str = "férias à beira-mar.txt";

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/vectors")
}

fn receiver() -> Identity {
    Identity::from_secret_bytes([2; 32], [3; 32], "Telemóvel azul")
}

/// Conteúdo determinístico de `n` bytes: os vetores grandes guardam-se só
/// pelo manifesto, e o conteúdo refaz-se aqui.
fn content(n: usize) -> Vec<u8> {
    (0..n).map(|i| ((i * 31 + 7) % 251) as u8).collect()
}

/// Os manifestos fixos: vazio, múltiplo exato do bloco, e com um último bloco
/// parcial.
const MANIFESTS: [(&str, usize); 3] =
    [("manifest-empty.json", 0), ("manifest-2mib.json", 2 * CHUNK_SIZE), ("manifest-2mib-7.json", 2 * CHUNK_SIZE + 7)];

/// Escreve os vetores que faltem, um a um. Nunca substitui um que exista.
fn generate() {
    let writes = |path: PathBuf, bytes: &[u8]| {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        if !path.exists() {
            std::fs::write(path, bytes).unwrap();
        }
    };

    // O formato de antes, à mão: o `save` de agora já escreve o novo.
    let (s, e) = ([2u8; 32], [3u8; 32]);
    writes(root().join("identity"), &[&s[..], &e[..], receiver().label.as_bytes()].concat());
    if !root().join("identity-v2").exists() {
        receiver().save(&root().join("identity-v2")).unwrap();
    }

    let dir = root().join(format!("v{VERSION}"));
    for (file, n) in MANIFESTS {
        writes(dir.join(file), &serde_json::to_vec_pretty(&Manifest::from_bytes(NAME, &content(n))).unwrap());
    }
    // Com a chave da oferta já escrita, se houver: abre-se com a chave de teste
    // de quem recebe.
    let key = match std::fs::read(dir.join("offer.json")) {
        Ok(bytes) => serde_json::from_slice::<Offer>(&bytes).unwrap().envelope.open(&receiver()).unwrap(),
        Err(_) => TransferKey::generate(),
    };
    writes(dir.join("chunk-2-of-2mib-7"), &seal_chunk(&key, 2, &content(2 * CHUNK_SIZE + 7)[2 * CHUNK_SIZE..]));
    if dir.join("offer.json").exists() {
        return;
    }
    let sender = Identity::from_secret_bytes([4; 32], [5; 32], "Portátil");
    let manifest = Manifest::from_bytes(NAME, CONTENT);
    let sealed = seal_manifest(&key, &serde_json::to_vec(&manifest).unwrap());
    let offer = Offer {
        version: VERSION,
        from: sender.public(),
        envelope: Envelope::seal(&key, &receiver().public()).unwrap(),
        signature: sender.sign(&sealed),
        sealed_manifest: sealed,
        reply_port: 53318,
    };
    let accepted = Acceptance {
        version: VERSION,
        id: hex::encode(manifest.root),
        have: 0,
        session: hex::encode(&offer.signature[..16]),
    };
    writes(dir.join("offer.json"), &serde_json::to_vec_pretty(&offer).unwrap());
    writes(dir.join("acceptance.json"), &serde_json::to_vec_pretty(&accepted).unwrap());
    writes(dir.join("chunk-0"), &seal_chunk(&key, 0, CONTENT));
}

#[test]
fn what_was_already_written_still_opens() {
    if std::env::var_os("POMBO_GENERATE_VECTORS").is_some() {
        generate();
    }

    // A identidade em disco, nos dois formatos, e o número de segurança que se
    // lê em voz alta.
    let me = Identity::load(&root().join("identity")).expect("a identidade deixou de se ler");
    assert_eq!(me.label, "Telemóvel azul");
    assert_eq!(me.public(), receiver().public());
    assert_eq!(me.public().safety_number(), SAFETY_NUMBER);
    let v2 = std::fs::read(root().join("identity-v2")).expect("falta o vetor identidade-v2");
    assert!(v2.starts_with(b"POMBO-ID"));
    let read_back = Identity::load(&root().join("identity-v2")).expect("a identidade v2 deixou de se ler");
    assert_eq!((read_back.public(), read_back.label), (receiver().public(), me.label.clone()));

    let dir = root().join(format!("v{VERSION}"));
    let read_file = |name: &str| {
        std::fs::read(dir.join(name))
            .unwrap_or_else(|e| panic!("falta o vetor v{VERSION}/{name}: {e}"))
    };
    let json = |bytes: &[u8]| serde_json::from_slice::<serde_json::Value>(bytes).unwrap();

    let offer: Offer = serde_json::from_slice(&read_file("offer.json")).unwrap();
    assert_eq!(offer.version, VERSION);
    offer.from.verify(&offer.sealed_manifest, &offer.signature).unwrap();
    // O que se envia tem os mesmos campos e a mesma forma.
    assert_eq!(serde_json::to_value(&offer).unwrap(), json(&read_file("offer.json")));

    let key = offer.envelope.open(&me).unwrap();
    let manifest: Manifest =
        serde_json::from_slice(&open_manifest(&key, &offer.sealed_manifest).unwrap()).unwrap();
    manifest.validate().unwrap();
    assert_eq!(manifest.name, NAME);
    assert_eq!(manifest, Manifest::from_bytes(NAME, CONTENT), "mudou o resumo dos blocos");
    assert_eq!(open_chunk(&key, 0, &read_file("chunk-0")).unwrap(), CONTENT);

    let accepted: Acceptance = serde_json::from_slice(&read_file("acceptance.json")).unwrap();
    assert_eq!(serde_json::to_value(&accepted).unwrap(), json(&read_file("acceptance.json")));
    assert_eq!(accepted.id, hex::encode(manifest.root));
    assert_eq!(accepted.session, hex::encode(&offer.signature[..16]), "a sessão é o início da assinatura");

    // Vazio, múltiplo exato e com resto: o resumo dos blocos, a raiz e o
    // tamanho de cada bloco não mudam.
    for (file, n) in MANIFESTS {
        let written: Manifest = serde_json::from_slice(&read_file(file)).unwrap();
        written.validate().unwrap();
        assert_eq!(written, Manifest::from_bytes(NAME, &content(n)), "mudou o manifesto de {file}");
        assert_eq!(serde_json::to_value(&written).unwrap(), json(&read_file(file)));
    }
    let rest = content(2 * CHUNK_SIZE + 7);
    assert_eq!(open_chunk(&key, 2, &read_file("chunk-2-of-2mib-7")).unwrap(), &rest[2 * CHUNK_SIZE..]);
}

const SAFETY_NUMBER: &str = "39523 50173 18110 10981 56032 57379";
