//! Destinos confirmados: para quem este aparelho aceita cifrar.
//!
//! Quem envia cifra para a identidade que o endereço devolver. Sem esta lista,
//! quem respondesse nesse endereço ficava com o ficheiro. Com ela, um destino
//! só recebe depois de alguém ter comparado o número de segurança dele com o
//! que o outro aparelho mostra.
//!
//! Guarda-se a impressão digital **completa**, nunca a curta do anúncio mDNS,
//! que qualquer um pode copiar para o seu.
//!
//! A conferência faz-se dentro do envio, sobre a identidade para a qual se vai
//! cifrar (ver [`crate::enviar`]). Pedi-la à parte e enviar depois deixaria
//! trocar a identidade pelo meio.

use std::{collections::HashMap, path::PathBuf, sync::Mutex};

use anyhow::{Context, Result};
use pombo_correio_core::identity::PublicIdentity;

/// O envio parou antes de abrir transferência nenhuma: falta comparar o número
/// de segurança do destino.
#[derive(Debug, Clone)]
pub struct PorConfirmar {
    /// A identidade que o destino apresentou neste envio.
    pub quem: PublicIdentity,
    /// Já se confirmou um aparelho com este nome, mas com outra chave: a app
    /// foi reinstalada, ou alguém se faz passar por ele.
    pub mudou: bool,
}

impl std::fmt::Display for PorConfirmar {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.mudou {
            write!(f, "o destino mudou de chave desde que foi confirmado; ")?;
        } else {
            write!(f, "destino ainda não confirmado; ")?;
        }
        write!(f, "compara o número de segurança {}", self.quem.safety_number())
    }
}

impl std::error::Error for PorConfirmar {}

/// Só os algarismos contam: o número pode chegar com espaços, hífenes ou sem
/// nada pelo meio, conforme quem o escreveu.
fn algarismos(numero: &str) -> String {
    numero.chars().filter(char::is_ascii_digit).collect()
}

pub struct Destinos {
    /// `None`: só em memória, para testes.
    caminho: Option<PathBuf>,
    /// Impressão digital em hexadecimal → nome com que foi confirmado.
    mapa: Mutex<HashMap<String, String>>,
}

impl Destinos {
    /// Lê a lista. Um ficheiro em falta ou ilegível é uma lista vazia: o pior
    /// que acontece é voltar a pedir a confirmação, nunca enviar sem ela.
    pub fn carregar(caminho: PathBuf) -> Self {
        let mapa = std::fs::read(&caminho)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self { caminho: Some(caminho), mapa: Mutex::new(mapa) }
    }

    /// Uma lista que não fica em disco.
    pub fn em_memoria() -> Self {
        Self { caminho: None, mapa: Default::default() }
    }

    /// Deixa seguir o envio para `quem` se já foi confirmado, ou se `confirmar`
    /// é o número de segurança **desta** identidade; nesse caso fica guardado.
    ///
    /// Caso contrário devolve [`PorConfirmar`] (embrulhado no `anyhow`, de onde
    /// se tira com `downcast_ref`). Um aparelho conhecido com outra chave nunca
    /// se substitui sozinho: só com o número novo confirmado.
    pub fn conferir(&self, quem: &PublicIdentity, confirmar: Option<&str>) -> Result<()> {
        let chave = hex::encode(quem.fingerprint());
        let mut mapa = self.mapa.lock().unwrap();
        if mapa.contains_key(&chave) {
            return Ok(());
        }
        let bate = confirmar.is_some_and(|n| algarismos(n) == algarismos(&quem.safety_number()));
        if !bate {
            let mudou = mapa.values().any(|nome| *nome == quem.label);
            return Err(PorConfirmar { quem: quem.clone(), mudou }.into());
        }
        mapa.insert(chave, quem.label.clone());
        if let Some(caminho) = &self.caminho {
            crate::disco::gravar_inteiro(caminho, &serde_json::to_vec_pretty(&*mapa)?)
                .with_context(|| format!("não consegui gravar {}", caminho.display()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pombo_correio_core::identity::Identity;

    fn por_confirmar(r: Result<()>) -> PorConfirmar {
        r.unwrap_err().downcast::<PorConfirmar>().expect("devia pedir confirmação")
    }

    #[test]
    fn so_segue_com_o_numero_desta_identidade() {
        let d = Destinos::em_memoria();
        let tablet = Identity::generate("Tablet").public();

        let p = por_confirmar(d.conferir(&tablet, None));
        assert!(!p.mudou);
        assert_eq!(p.quem, tablet);

        // O número de outro aparelho não serve.
        let outro = Identity::generate("Outro").public();
        por_confirmar(d.conferir(&tablet, Some(&outro.safety_number())));

        // O certo, escrito de qualquer maneira, serve e fica.
        let escrito = tablet.safety_number().replace(' ', "-");
        d.conferir(&tablet, Some(&escrito)).unwrap();
        d.conferir(&tablet, None).unwrap();
    }

    #[test]
    fn mesmo_nome_com_outra_chave_avisa_e_nao_substitui() {
        let d = Destinos::em_memoria();
        let antigo = Identity::generate("PC").public();
        d.conferir(&antigo, Some(&antigo.safety_number())).unwrap();

        let impostor = Identity::generate("PC").public();
        assert!(por_confirmar(d.conferir(&impostor, None)).mudou);
        // O antigo continua confirmado: o aviso não apagou nada.
        d.conferir(&antigo, None).unwrap();
    }

    #[test]
    fn a_confirmacao_sobrevive_a_reabrir() {
        let dir = std::env::temp_dir().join(format!("pombo-destinos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let caminho = dir.join("destinos.json");
        let pc = Identity::generate("PC").public();

        Destinos::carregar(caminho.clone()).conferir(&pc, Some(&pc.safety_number())).unwrap();
        Destinos::carregar(caminho.clone()).conferir(&pc, None).unwrap();

        // Ilegível: volta a pedir, não deixa passar.
        std::fs::write(&caminho, b"lixo").unwrap();
        por_confirmar(Destinos::carregar(caminho).conferir(&pc, None));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
