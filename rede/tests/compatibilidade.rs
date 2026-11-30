//! O que já foi escrito ou enviado tem de continuar a abrir.
//!
//! Os ficheiros em `vetores/` foram gerados uma vez e não se voltam a gerar. Se
//! este teste falhar, uma alteração deixou de entender o que uma versão
//! instalada escreve:
//!
//! - **`vetores/identidade`** vale para sempre: perder a leitura é perder a
//!   identidade de todos os aparelhos.
//! - **`vetores/v<N>/`** vale para a versão `N` do formato de fio. Mudar o
//!   formato obriga a subir [`VERSAO`] e a gerar a pasta nova com
//!   `POMBO_GERAR_VETORES=1 cargo test -p pombo-correio-rede --test compatibilidade`.
//!   A `v2` só fica **congelada na primeira instalação real** (depois do S7); até
//!   lá, uma correção que mexa no formato apaga a pasta e gera-a de novo.
//!
//! As chaves são de teste, de bytes conhecidos: não protegem nada.

use std::path::PathBuf;

use pombo_correio_core::{
    chunk::Manifest,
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

/// Escreve os vetores que faltem. Nunca substitui um que exista.
fn gerar() {
    let escreve = |caminho: PathBuf, bytes: &[u8]| {
        std::fs::create_dir_all(caminho.parent().unwrap()).unwrap();
        if !caminho.exists() {
            std::fs::write(caminho, bytes).unwrap();
        }
    };

    if !raiz().join("identidade").exists() {
        std::fs::create_dir_all(raiz()).unwrap();
        quem_recebe().save(&raiz().join("identidade")).unwrap();
    }

    let pasta = raiz().join(format!("v{VERSAO}"));
    if pasta.exists() {
        return;
    }
    let emissor = Identity::from_secret_bytes([4; 32], [5; 32], "Portátil");
    let chave = TransferKey::generate();
    let manifesto = Manifest::from_bytes(NOME, CONTEUDO);
    let selado = seal_manifest(&chave, &serde_json::to_vec(&manifesto).unwrap());
    let oferta = Oferta {
        versao: VERSAO,
        de: emissor.public(),
        envelope: Envelope::seal(&chave, &quem_recebe().public()),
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

    // A identidade em disco, e o número de segurança que se lê em voz alta.
    let eu = Identity::load(&raiz().join("identidade")).expect("a identidade deixou de se ler");
    assert_eq!(eu.label, "Telemóvel azul");
    assert_eq!(eu.public(), quem_recebe().public());
    assert_eq!(eu.public().safety_number(), NUMERO_DE_SEGURANCA);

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
}

const NUMERO_DE_SEGURANCA: &str = "39523 50173 18110 10981 56032 57379";
