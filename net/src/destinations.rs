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

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use anyhow::Result;
use pombo_correio_core::{family::Membership, identity::PublicIdentity};

use crate::family::Family;

/// O envio parou antes de abrir transferência nenhuma: falta comparar o número
/// de segurança do destino.
#[derive(Debug, Clone)]
pub struct ToConfirm {
    /// A identidade que o destino apresentou neste envio.
    pub who: PublicIdentity,
    /// Já se confirmou um aparelho com este nome, mas com outra chave: a app
    /// foi reinstalada, ou alguém se faz passar por ele.
    pub changed: bool,
}

impl std::fmt::Display for ToConfirm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.changed {
            write!(f, "o destino mudou de chave desde que foi confirmado; ")?;
        } else {
            write!(f, "destino ainda não confirmado; ")?;
        }
        write!(f, "compara o número de segurança {}", self.who.safety_number())
    }
}

impl std::error::Error for ToConfirm {}

/// O envio parou antes de abrir transferência nenhuma: a família revogou o
/// destino. Confirmado à mão ou não, não se cifra para ele.
#[derive(Debug, Clone)]
pub struct Revoked {
    pub who: PublicIdentity,
}

impl std::fmt::Display for Revoked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // O nome escolhe-o o revogado: limpo, para não se fazer passar por outra coisa.
        write!(f, "«{}» foi revogado pela família; não se envia para ele", crate::displayable(&self.who.label))
    }
}

impl std::error::Error for Revoked {}

use crate::digits;

pub struct Destinations {
    /// `None`: só em memória, para testes.
    path: Option<PathBuf>,
    /// Impressão digital em hexadecimal → nome com que foi confirmado.
    map: Mutex<crate::disk::Log>,
    /// A lista da família: os membros passam sem comparação, os revogados nunca.
    family: Arc<Family>,
}

impl Destinations {
    /// Lê a lista. Um ficheiro em falta ou ilegível é uma lista vazia: o pior
    /// que acontece é voltar a pedir a confirmação, nunca enviar sem ela.
    pub fn load(path: PathBuf) -> Self {
        let map = crate::disk::read_record_map(&path);
        Self { path: Some(path), map: Mutex::new(map), ..Self::in_memory() }
    }

    /// Uma lista que não fica em disco.
    pub fn in_memory() -> Self {
        Self { path: None, map: Default::default(), family: Arc::new(Family::none()) }
    }

    /// Passa a ouvir a lista da família.
    pub fn with_family(self, family: Arc<Family>) -> Self {
        Self { family, ..self }
    }

    /// Deixa seguir o envio para `quem` se já foi confirmado, ou se `confirmar`
    /// é o número de segurança **desta** identidade; nesse caso fica guardado.
    ///
    /// Caso contrário devolve [`PorConfirmar`] (embrulhado no `anyhow`, de onde
    /// se tira com `downcast_ref`). Um aparelho conhecido com outra chave nunca
    /// se substitui sozinho: só com o número novo confirmado.
    pub fn verify(&self, who: &PublicIdentity, confirm: Option<&str>) -> Result<()> {
        match self.family.membership(who) {
            Membership::Revoked => return Err(Revoked { who: who.clone() }.into()),
            // O administrador comparou o número ao inscrevê-lo.
            Membership::Member { .. } => return Ok(()),
            Membership::Outsider => {}
        }
        let key = hex::encode(who.fingerprint());
        let mut map = self.map.lock().unwrap();
        if map.contains_key(&key) {
            return Ok(());
        }
        let matches = confirm.is_some_and(|n| digits(n) == digits(&who.safety_number()));
        if !matches {
            let changed = map.values().any(|name| *name == who.label);
            return Err(ToConfirm { who: who.clone(), changed }.into());
        }
        crate::disk::append(self.path.as_deref(), &mut map, key, who.label.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pombo_correio_core::identity::Identity;

    fn to_confirm(r: Result<()>) -> ToConfirm {
        r.unwrap_err().downcast::<ToConfirm>().expect("devia pedir confirmação")
    }

    #[test]
    fn only_proceeds_with_this_identitys_number() {
        let d = Destinations::in_memory();
        let tablet = Identity::generate("Tablet").public();

        let p = to_confirm(d.verify(&tablet, None));
        assert!(!p.changed);
        assert_eq!(p.who, tablet);

        // O número de outro aparelho não serve.
        let other = Identity::generate("Outro").public();
        to_confirm(d.verify(&tablet, Some(&other.safety_number())));

        // O certo, escrito de qualquer maneira, serve e fica.
        let written = tablet.safety_number().replace(' ', "-");
        d.verify(&tablet, Some(&written)).unwrap();
        d.verify(&tablet, None).unwrap();
    }

    #[test]
    fn same_name_with_another_key_warns_and_does_not_replace() {
        let d = Destinations::in_memory();
        let old = Identity::generate("PC").public();
        d.verify(&old, Some(&old.safety_number())).unwrap();

        let impostor = Identity::generate("PC").public();
        assert!(to_confirm(d.verify(&impostor, None)).changed);
        // O antigo continua confirmado: o aviso não apagou nada.
        d.verify(&old, None).unwrap();
    }

    #[test]
    fn the_confirmation_survives_reopening() {
        let dir = std::env::temp_dir().join(format!("pombo-destinos-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("destinos.json");
        let pc = Identity::generate("PC").public();

        Destinations::load(path.clone()).verify(&pc, Some(&pc.safety_number())).unwrap();
        Destinations::load(path.clone()).verify(&pc, None).unwrap();

        // Ilegível: volta a pedir, não deixa passar.
        std::fs::write(&path, b"lixo").unwrap();
        to_confirm(Destinations::load(path).verify(&pc, None));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
