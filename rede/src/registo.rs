//! Quem pode ser mandado parar.
//!
//! O identificador de uma transferência é a raiz do conteúdo, por isso não
//! distingue o mesmo ficheiro a ir para dois destinos, nem a sair e a entrar ao
//! mesmo tempo. O registo guarda uma entrada por transferência e cada uma retira
//! só a sua.

use std::sync::{Arc, Mutex, atomic::Ordering::Relaxed};

use crate::{Cancelar, Evento, Ouvinte};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lado {
    Envio,
    Rececao,
}

struct Inscrito {
    lado: Lado,
    id: String,
    /// Ver [`crate::protocolo::Aceite::sessao`].
    sessao: String,
    sinal: Cancelar,
}

/// Registo dos sinais de cancelamento do que está a decorrer, partilhado entre o
/// servidor (que ouve os avisos do outro lado), os envios e os botões.
#[derive(Clone, Default)]
pub struct Cancelaveis(Arc<Mutex<Vec<Inscrito>>>);

impl Cancelaveis {
    pub(crate) fn inscrever(&self, lado: Lado, id: &str, sessao: &str, sinal: &Cancelar) {
        self.0.lock().unwrap().push(Inscrito {
            lado,
            id: id.to_string(),
            sessao: sessao.to_string(),
            sinal: sinal.clone(),
        });
    }

    /// Retira a transferência a que este sinal pertence, e nenhuma outra.
    pub(crate) fn retirar(&self, sinal: &Cancelar) {
        self.0.lock().unwrap().retain(|i| !Arc::ptr_eq(&i.sinal, sinal));
    }

    /// Aviso vindo do outro lado. Sem sessão vale para tudo o que tenha este
    /// identificador.
    pub(crate) fn avisado(&self, id: &str, sessao: Option<&str>) {
        for i in self.0.lock().unwrap().iter() {
            if i.id == id && sessao.is_none_or(|s| s == i.sessao) {
                i.sinal.store(true, Relaxed);
            }
        }
    }

    /// O botão de cancelar de quem recebe. Não toca num envio do mesmo conteúdo.
    pub fn cancelar_rececao(&self, id: &str) {
        for i in self.0.lock().unwrap().iter() {
            if i.id == id && i.lado == Lado::Rececao {
                i.sinal.store(true, Relaxed);
            }
        }
    }

    /// Envolve o ouvinte de **um** envio, para que o aviso de quem recebe chegue
    /// ao sinal dele: inscreve-o quando a transferência é aceite e retira-o
    /// quando acaba.
    pub fn acompanhar_envio(&self, sinal: Cancelar, ouvinte: Ouvinte) -> Ouvinte {
        let registo = self.clone();
        Arc::new(move |e: Evento| {
            match &e {
                Evento::Oferta { id, sessao, .. } => {
                    registo.inscrever(Lado::Envio, id, sessao, &sinal)
                }
                Evento::Enviado { .. } | Evento::Cancelado { .. } | Evento::Falhou { .. } => {
                    registo.retirar(&sinal)
                }
                _ => {}
            }
            ouvinte(e)
        })
    }
}
