//! Aparelhos aceites: de quem este aparelho recebe.
//!
//! Na primeira vez que um aparelho quer enviar, quem recebe vê o número de
//! segurança dele e decide. Só depois de aceite é que as ofertas passam.
//!
//! A chave é a impressão digital completa, nunca o nome: o nome escolhe-o o dono
//! do aparelho; a impressão só muda se o aparelho for outro, que é precisamente
//! o caso que interessa apanhar.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use anyhow::Result;
use pombo_correio_core::{familia::Pertenca, identity::PublicIdentity};

use crate::familia::Familia;

/// O que quem recebe faz a uma oferta de `quem`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entrada {
    /// Passa. `nome_anterior` se o aparelho mudou de nome desde que foi aceite.
    Aceite { nome_anterior: Option<String> },
    /// Ainda ninguém o aceitou: recusa-se, e a pessoa decide.
    PorAceitar,
    /// A família revogou-o: recusa-se sempre, mesmo que aceite à mão.
    Revogado,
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
    mapa: Mutex<crate::disco::Registo>,
    /// Números aceites de antemão (no terminal, `--aceitar`), ainda sem
    /// identidade: valem para a primeira que tiver esse número, e aí ficam.
    numeros: Mutex<Vec<String>>,
    /// A lista da família: os membros entram sem pergunta, os revogados nunca.
    familia: Arc<Familia>,
}

impl Aceites {
    /// Lê o registo. Em falta ou ilegível é vazio: o pior que acontece é voltar
    /// a perguntar, nunca aceitar sem perguntar.
    pub fn carregar(caminho: PathBuf) -> Self {
        let mapa = crate::disco::ler_registo(&caminho);
        Self { caminho: Some(caminho), mapa: Mutex::new(mapa), ..Self::em_memoria() }
    }

    pub fn em_memoria() -> Self {
        Self {
            caminho: None,
            mapa: Default::default(),
            numeros: Default::default(),
            familia: Arc::new(Familia::nenhuma()),
        }
    }

    /// Passa a ouvir a lista da família.
    pub fn com_familia(self, familia: Arc<Familia>) -> Self {
        Self { familia, ..self }
    }

    /// Aceita de antemão o aparelho cujo número de segurança é `numero`.
    pub fn aceitar_numero(&self, numero: &str) {
        self.numeros.lock().unwrap().push(algarismos(numero));
    }

    /// Decide sobre uma oferta de `quem`.
    pub fn entrada(&self, quem: &PublicIdentity) -> Result<Entrada> {
        // A revogação ganha sempre, à aceitação local incluída.
        let pertenca = self.familia.pertenca(quem);
        if pertenca == Pertenca::Revogado {
            return Ok(Entrada::Revogado);
        }
        let chave = impressao(quem);
        if let Some(nome) = self.mapa.lock().unwrap().get(&chave) {
            let nome_anterior = (*nome != quem.label).then(|| nome.clone());
            return Ok(Entrada::Aceite { nome_anterior });
        }
        if let Pertenca::Membro { .. } = pertenca {
            return Ok(Entrada::Aceite { nome_anterior: None });
        }
        let numero = algarismos(&quem.safety_number());
        // O número só se gasta depois de gravada a aceitação: se a gravação
        // falhar, continua à espera dessa identidade.
        if self.numeros.lock().unwrap().contains(&numero) {
            self.aceitar(quem)?;
            self.numeros.lock().unwrap().retain(|n| *n != numero);
            return Ok(Entrada::Aceite { nome_anterior: None });
        }
        Ok(Entrada::PorAceitar)
    }

    /// Grava `quem` como aceite.
    pub fn aceitar(&self, quem: &PublicIdentity) -> Result<()> {
        let mut mapa = self.mapa.lock().unwrap();
        crate::disco::acrescentar(self.caminho.as_deref(), &mut mapa, impressao(quem), quem.label.clone())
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
