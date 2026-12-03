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
//!   formato obriga a subir [`VERSAO`] e a gerar a pasta nova com
//!   `POMBO_GERAR_VETORES=1 cargo test -p pombo-correio-rede --test compatibilidade`.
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
use pombo_correio_rede::protocolo::{Aceite, Oferta, VERSAO};

const CONTEUDO: &[u8] = b"conteudo fixo do vetor de compatibilidade\n";
const NOME: &str = "férias à beira-mar.txt";

fn raiz() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/vetores")
}

fn quem_recebe() -> Identity {
    Identity::from_secret_bytes([2; 32], [3; 32], "Telemóvel azul")
}

/// Conteúdo determinístico de `n` bytes: os vetores grandes guardam-se só
/// pelo manifesto, e o conteúdo refaz-se aqui.
fn conteudo(n: usize) -> Vec<u8> {
    (0..n).map(|i| ((i * 31 + 7) % 251) as u8).collect()
}

/// Os manifestos fixos: vazio, múltiplo exato do bloco, e com um último bloco
/// parcial.
const MANIFESTOS: [(&str, usize); 3] =
    [("manifesto-vazio.json", 0), ("manifesto-2mib.json", 2 * CHUNK_SIZE), ("manifesto-2mib-7.json", 2 * CHUNK_SIZE + 7)];

/// Escreve os vetores que faltem, um a um. Nunca substitui um que exista.
fn gerar() {
    let escreve = |caminho: PathBuf, bytes: &[u8]| {
        std::fs::create_dir_all(caminho.parent().unwrap()).unwrap();
        if !caminho.exists() {
            std::fs::write(caminho, bytes).unwrap();
        }
    };

    // O formato de antes, à mão: o `save` de agora já escreve o novo.
    let (s, e) = ([2u8; 32], [3u8; 32]);
    escreve(raiz().join("identidade"), &[&s[..], &e[..], quem_recebe().label.as_bytes()].concat());
    if !raiz().join("identidade-v2").exists() {
        quem_recebe().save(&raiz().join("identidade-v2")).unwrap();
    }

    let pasta = raiz().join(format!("v{VERSAO}"));
    for (ficheiro, n) in MANIFESTOS {
        escreve(pasta.join(ficheiro), &serde_json::to_vec_pretty(&Manifest::from_bytes(NOME, &conteudo(n))).unwrap());
    }
    // Com a chave da oferta já escrita, se houver: abre-se com a chave de teste
    // de quem recebe.
    let chave = match std::fs::read(pasta.join("oferta.json")) {
        Ok(bytes) => serde_json::from_slice::<Oferta>(&bytes).unwrap().envelope.open(&quem_recebe()).unwrap(),
        Err(_) => TransferKey::generate(),
    };
    escreve(pasta.join("bloco-2-de-2mib-7"), &seal_chunk(&chave, 2, &conteudo(2 * CHUNK_SIZE + 7)[2 * CHUNK_SIZE..]));
    if pasta.join("oferta.json").exists() {
        return;
    }
    let emissor = Identity::from_secret_bytes([4; 32], [5; 32], "Portátil");
    let manifesto = Manifest::from_bytes(NOME, CONTEUDO);
    let selado = seal_manifest(&chave, &serde_json::to_vec(&manifesto).unwrap());
    let oferta = Oferta {
        versao: VERSAO,
        de: emissor.public(),
        envelope: Envelope::seal(&chave, &quem_recebe().public()).unwrap(),
        assinatura: emissor.sign(&selado),
        manifesto_selado: selado,
        porta_resposta: 53318,
    };
    let aceite = Aceite {
        versao: VERSAO,
        id: hex::encode(manifesto.root),
        tenho: 0,
        sessao: hex::encode(&oferta.assinatura[..16]),
    };
    escreve(pasta.join("oferta.json"), &serde_json::to_vec_pretty(&oferta).unwrap());
    escreve(pasta.join("aceite.json"), &serde_json::to_vec_pretty(&aceite).unwrap());
    escreve(pasta.join("bloco-0"), &seal_chunk(&chave, 0, CONTEUDO));
}

#[test]
fn o_que_ja_foi_escrito_continua_a_abrir() {
    if std::env::var_os("POMBO_GERAR_VETORES").is_some() {
        gerar();
    }

    // A identidade em disco, nos dois formatos, e o número de segurança que se
    // lê em voz alta.
    let eu = Identity::load(&raiz().join("identidade")).expect("a identidade deixou de se ler");
    assert_eq!(eu.label, "Telemóvel azul");
    assert_eq!(eu.public(), quem_recebe().public());
    assert_eq!(eu.public().safety_number(), NUMERO_DE_SEGURANCA);
    let v2 = std::fs::read(raiz().join("identidade-v2")).expect("falta o vetor identidade-v2");
    assert!(v2.starts_with(b"POMBO-ID"));
    let lida = Identity::load(&raiz().join("identidade-v2")).expect("a identidade v2 deixou de se ler");
    assert_eq!((lida.public(), lida.label), (quem_recebe().public(), eu.label.clone()));

    let pasta = raiz().join(format!("v{VERSAO}"));
    let le = |nome: &str| {
        std::fs::read(pasta.join(nome))
            .unwrap_or_else(|e| panic!("falta o vetor v{VERSAO}/{nome}: {e}"))
    };
    let json = |bytes: &[u8]| serde_json::from_slice::<serde_json::Value>(bytes).unwrap();

    let oferta: Oferta = serde_json::from_slice(&le("oferta.json")).unwrap();
    assert_eq!(oferta.versao, VERSAO);
    oferta.de.verify(&oferta.manifesto_selado, &oferta.assinatura).unwrap();
    // O que se envia tem os mesmos campos e a mesma forma.
    assert_eq!(serde_json::to_value(&oferta).unwrap(), json(&le("oferta.json")));

    let chave = oferta.envelope.open(&eu).unwrap();
    let manifesto: Manifest =
        serde_json::from_slice(&open_manifest(&chave, &oferta.manifesto_selado).unwrap()).unwrap();
    manifesto.validate().unwrap();
    assert_eq!(manifesto.name, NOME);
    assert_eq!(manifesto, Manifest::from_bytes(NOME, CONTEUDO), "mudou o resumo dos blocos");
    assert_eq!(open_chunk(&chave, 0, &le("bloco-0")).unwrap(), CONTEUDO);

    let aceite: Aceite = serde_json::from_slice(&le("aceite.json")).unwrap();
    assert_eq!(serde_json::to_value(&aceite).unwrap(), json(&le("aceite.json")));
    assert_eq!(aceite.id, hex::encode(manifesto.root));
    assert_eq!(aceite.sessao, hex::encode(&oferta.assinatura[..16]), "a sessão é o início da assinatura");

    // Vazio, múltiplo exato e com resto: o resumo dos blocos, a raiz e o
    // tamanho de cada bloco não mudam.
    for (ficheiro, n) in MANIFESTOS {
        let escrito: Manifest = serde_json::from_slice(&le(ficheiro)).unwrap();
        escrito.validate().unwrap();
        assert_eq!(escrito, Manifest::from_bytes(NOME, &conteudo(n)), "mudou o manifesto de {ficheiro}");
        assert_eq!(serde_json::to_value(&escrito).unwrap(), json(&le(ficheiro)));
    }
    let resto = conteudo(2 * CHUNK_SIZE + 7);
    assert_eq!(open_chunk(&chave, 2, &le("bloco-2-de-2mib-7")).unwrap(), &resto[2 * CHUNK_SIZE..]);
}

const NUMERO_DE_SEGURANCA: &str = "39523 50173 18110 10981 56032 57379";
