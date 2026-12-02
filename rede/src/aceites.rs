//! Aparelhos aceites: de quem este aparelho recebe.
//!
//! Na primeira vez que um aparelho quer enviar, quem recebe vê o número de
//! segurança dele e decide. Só depois de aceite é que as ofertas passam.
//!
//! A chave é a impressão digital completa, nunca o nome: o nome escolhe-o o dono
//! do aparelho; a impressão só muda se o aparelho for outro, que é precisamente
//! o caso que interessa apanhar.

use std::{collections::HashMap, path::PathBuf, sync::Mutex};

use anyhow::{Context, Result};
use pombo_correio_core::identity::PublicIdentity;

/// O que quem recebe faz a uma oferta de `quem`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entrada {
    /// Passa. `nome_anterior` se o aparelho mudou de nome desde que foi aceite.
    Aceite { nome_anterior: Option<String> },
    /// Ainda ninguém o aceitou: recusa-se, e a pessoa decide.
    PorAceitar,
}

/// A impressão digital completa em hexadecimal: a chave dos registos, e o que
/// identifica um pedido na janela.
pub fn impressao(quem: &PublicIdentity) -> String {
    hex::encode(quem.fingerprint())
}

fn algarismos(numero: &str) -> String {
    numero.chars().filter(char::is_ascii_digit).collect()
}

pub struct Aceites {
    /// `None`: só em memória.
    caminho: Option<PathBuf>,
    /// Impressão digital em hexadecimal → nome com que foi aceite.
    mapa: Mutex<HashMap<String, String>>,
    /// Números aceites de antemão (no terminal, `--aceitar`), ainda sem
    /// identidade: valem para a primeira que tiver esse número, e aí ficam.
    numeros: Mutex<Vec<String>>,
}

impl Aceites {
    /// Lê o registo. Em falta ou ilegível é vazio: o pior que acontece é voltar
    /// a perguntar, nunca aceitar sem perguntar.
    pub fn carregar(caminho: PathBuf) -> Self {
        let mapa = std::fs::read(&caminho)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self { caminho: Some(caminho), mapa: Mutex::new(mapa), numeros: Default::default() }
    }

    pub fn em_memoria() -> Self {
        Self { caminho: None, mapa: Default::default(), numeros: Default::default() }
    }

    /// Aceita de antemão o aparelho cujo número de segurança é `numero`.
    pub fn aceitar_numero(&self, numero: &str) {
        self.numeros.lock().unwrap().push(algarismos(numero));
    }

    /// Decide sobre uma oferta de `quem`.
    pub fn entrada(&self, quem: &PublicIdentity) -> Result<Entrada> {
        let chave = impressao(quem);
        if let Some(nome) = self.mapa.lock().unwrap().get(&chave) {
            let nome_anterior = (*nome != quem.label).then(|| nome.clone());
            return Ok(Entrada::Aceite { nome_anterior });
        }
        let numero = algarismos(&quem.safety_number());
        let previsto = {
            let mut numeros = self.numeros.lock().unwrap();
            let antes = numeros.len();
            numeros.retain(|n| *n != numero);
            numeros.len() != antes
        };
        if previsto {
            self.aceitar(quem)?;
            return Ok(Entrada::Aceite { nome_anterior: None });
        }
        Ok(Entrada::PorAceitar)
    }

    /// Grava `quem` como aceite.
    pub fn aceitar(&self, quem: &PublicIdentity) -> Result<()> {
        let mut mapa = self.mapa.lock().unwrap();
        mapa.insert(impressao(quem), quem.label.clone());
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

    #[test]
    fn so_passa_depois_de_aceite_e_o_nome_nao_conta() {
        let a = Aceites::em_memoria();
        let pc = Identity::generate("PC").public();
        assert_eq!(a.entrada(&pc).unwrap(), Entrada::PorAceitar);
        a.aceitar(&pc).unwrap();
        assert_eq!(a.entrada(&pc).unwrap(), Entrada::Aceite { nome_anterior: None });

        // Mudar de nome não o torna estranho, e diz-se como se chamava.
        let mut renomeado = pc.clone();
        renomeado.label = "PC da sala".into();
        assert_eq!(a.entrada(&renomeado).unwrap(), Entrada::Aceite { nome_anterior: Some("PC".into()) });

        // Outro aparelho com o mesmo nome continua estranho.
        assert_eq!(a.entrada(&Identity::generate("PC").public()).unwrap(), Entrada::PorAceitar);
    }

    #[test]
    fn o_numero_de_antemao_so_vale_para_essa_identidade() {
        let a = Aceites::em_memoria();
        let tablet = Identity::generate("Tablet").public();
        a.aceitar_numero(&tablet.safety_number().replace(' ', ""));
        assert_eq!(a.entrada(&Identity::generate("Outro").public()).unwrap(), Entrada::PorAceitar);
        assert!(matches!(a.entrada(&tablet).unwrap(), Entrada::Aceite { .. }));
    }

    #[test]
    fn sobrevive_a_reabrir_e_ilegivel_volta_a_perguntar() {
        let dir = std::env::temp_dir().join(format!("pombo-aceites-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let caminho = dir.join("aceites.json");
        let pc = Identity::generate("PC").public();
        Aceites::carregar(caminho.clone()).aceitar(&pc).unwrap();
        assert!(matches!(Aceites::carregar(caminho.clone()).entrada(&pc).unwrap(), Entrada::Aceite { .. }));
        std::fs::write(&caminho, b"lixo").unwrap();
        assert_eq!(Aceites::carregar(caminho).entrada(&pc).unwrap(), Entrada::PorAceitar);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
