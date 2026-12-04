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
use pombo_correio_core::{family::Membership, identity::PublicIdentity};

use crate::family::Family;

/// O que quem recebe faz a uma oferta de `quem`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admission {
    /// Passa. `nome_anterior` se o aparelho mudou de nome desde que foi aceite.
    Acceptance { previous_name: Option<String> },
    /// Ainda ninguém o aceitou: recusa-se, e a pessoa decide.
    NotYetAccepted,
    /// A família revogou-o: recusa-se sempre, mesmo que aceite à mão.
    Revoked,
}

/// A impressão digital completa em hexadecimal: a chave dos registos, e o que
/// identifica um pedido na janela.
pub fn fingerprint(who: &PublicIdentity) -> String {
    hex::encode(who.fingerprint())
}

use crate::digits;

pub struct Trusted {
    /// `None`: só em memória.
    path: Option<PathBuf>,
    /// Impressão digital em hexadecimal → nome com que foi aceite.
    map: Mutex<crate::disk::Log>,
    /// Números aceites de antemão (no terminal, `--aceitar`), ainda sem
    /// identidade: valem para a primeira que tiver esse número, e aí ficam.
    numbers: Mutex<Vec<String>>,
    /// A lista da família: os membros entram sem pergunta, os revogados nunca.
    family: Arc<Family>,
}

impl Trusted {
    /// Lê o registo. Em falta ou ilegível é vazio: o pior que acontece é voltar
    /// a perguntar, nunca aceitar sem perguntar.
    pub fn load(path: PathBuf) -> Self {
        let map = crate::disk::read_record_map(&path);
        Self { path: Some(path), map: Mutex::new(map), ..Self::in_memory() }
    }

    pub fn in_memory() -> Self {
        Self {
            path: None,
            map: Default::default(),
            numbers: Default::default(),
            family: Arc::new(Family::none()),
        }
    }

    /// Passa a ouvir a lista da família.
    pub fn with_family(self, family: Arc<Family>) -> Self {
        Self { family, ..self }
    }

    /// Aceita de antemão o aparelho cujo número de segurança é `numero`.
    pub fn accept_number(&self, number: &str) {
        self.numbers.lock().unwrap().push(digits(number));
    }

    /// Decide sobre uma oferta de `quem`.
    pub fn item(&self, who: &PublicIdentity) -> Result<Admission> {
        // A revogação ganha sempre, à aceitação local incluída.
        let membership = self.family.membership(who);
        if membership == Membership::Revoked {
            return Ok(Admission::Revoked);
        }
        let key = fingerprint(who);
        if let Some(name) = self.map.lock().unwrap().get(&key) {
            let previous_name = (*name != who.label).then(|| name.clone());
            return Ok(Admission::Acceptance { previous_name });
        }
        if let Membership::Member { .. } = membership {
            return Ok(Admission::Acceptance { previous_name: None });
        }
        let number = digits(&who.safety_number());
        // O número só se gasta depois de gravada a aceitação: se a gravação
        // falhar, continua à espera dessa identidade.
        if self.numbers.lock().unwrap().contains(&number) {
            self.accept(who)?;
            self.numbers.lock().unwrap().retain(|n| *n != number);
            return Ok(Admission::Acceptance { previous_name: None });
        }
        Ok(Admission::NotYetAccepted)
    }

    /// Grava `quem` como aceite.
    pub fn accept(&self, who: &PublicIdentity) -> Result<()> {
        let mut map = self.map.lock().unwrap();
        crate::disk::append(self.path.as_deref(), &mut map, fingerprint(who), who.label.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pombo_correio_core::identity::Identity;

    #[test]
    fn passes_only_after_acceptance_and_the_name_does_not_count() {
        let a = Trusted::in_memory();
        let pc = Identity::generate("PC").public();
        assert_eq!(a.item(&pc).unwrap(), Admission::NotYetAccepted);
        a.accept(&pc).unwrap();
        assert_eq!(a.item(&pc).unwrap(), Admission::Acceptance { previous_name: None });

        // Mudar de nome não o torna estranho, e diz-se como se chamava.
        let mut renamed = pc.clone();
        renamed.label = "PC da sala".into();
        assert_eq!(a.item(&renamed).unwrap(), Admission::Acceptance { previous_name: Some("PC".into()) });

        // Outro aparelho com o mesmo nome continua estranho.
        assert_eq!(a.item(&Identity::generate("PC").public()).unwrap(), Admission::NotYetAccepted);
    }

    #[test]
    fn a_number_given_in_advance_only_counts_for_that_identity() {
        let a = Trusted::in_memory();
        let tablet = Identity::generate("Tablet").public();
        a.accept_number(&tablet.safety_number().replace(' ', ""));
        assert_eq!(a.item(&Identity::generate("Outro").public()).unwrap(), Admission::NotYetAccepted);
        assert!(matches!(a.item(&tablet).unwrap(), Admission::Acceptance { .. }));
    }

    #[test]
    fn survives_reopening_and_unreadable_asks_again() {
        let dir = std::env::temp_dir().join(format!("pombo-aceites-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("aceites.json");
        let pc = Identity::generate("PC").public();
        Trusted::load(path.clone()).accept(&pc).unwrap();
        assert!(matches!(Trusted::load(path.clone()).item(&pc).unwrap(), Admission::Acceptance { .. }));
        std::fs::write(&path, b"lixo").unwrap();
        assert_eq!(Trusted::load(path).item(&pc).unwrap(), Admission::NotYetAccepted);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
