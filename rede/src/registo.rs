//! Quem pode ser mandado parar.
//!
//! O identificador de uma transferência é a raiz do conteúdo, por isso não
//! distingue o mesmo ficheiro a ir para dois destinos, nem a sair e a entrar ao
//! mesmo tempo. O registo guarda uma entrada por transferência e cada uma retira
//! só a sua.
//!
//! Cada entrada guarda quem é o outro lado: um aviso de cancelamento só vale se
//! vier assinado por ele (ver [`crate::protocolo::Cancelamento`]).

use std::sync::{Arc, Mutex, atomic::Ordering::Relaxed};

use pombo_correio_core::identity::PublicIdentity;

use crate::{
    Cancelar, Evento, Ouvinte,
    protocolo::{Cancelamento, Lado},
};

struct Inscrito {
    lado: Lado,
    id: String,
    /// Ver [`crate::protocolo::Aceite::sessao`].
    sessao: String,
    /// O outro lado: quem pode mandar parar.
    par: PublicIdentity,
    sinal: Cancelar,
}

/// O que se fez com um aviso do outro lado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Avisado {
    /// Conferiu: a transferência vai parar.
    Parou,
    /// Há essa transferência, mas o aviso não vem de quem está do outro lado.
    NaoConfere,
    /// Não há transferência com esse identificador e sessão (já acabou, ou
    /// nunca houve).
    Ninguem,
}

/// Registo dos sinais de cancelamento do que está a decorrer, partilhado entre o
/// servidor (que ouve os avisos do outro lado), os envios e os botões.
#[derive(Clone, Default)]
pub struct Cancelaveis(Arc<Mutex<Vec<Inscrito>>>);

impl Cancelaveis {
    pub(crate) fn inscrever(&self, lado: Lado, id: &str, sessao: &str, par: &PublicIdentity, sinal: &Cancelar) {
        self.0.lock().unwrap().push(Inscrito {
            lado,
            id: id.to_string(),
            sessao: sessao.to_string(),
            par: par.clone(),
            sinal: sinal.clone(),
        });
    }

    /// Retira a transferência a que este sinal pertence, e nenhuma outra.
    pub(crate) fn retirar(&self, sinal: &Cancelar) {
        self.0.lock().unwrap().retain(|i| !Arc::ptr_eq(&i.sinal, sinal));
    }

    /// Aviso vindo do outro lado: para a transferência desta sessão se vier
    /// assinado por quem está do outro lado dela.
    pub(crate) fn avisado(&self, id: &str, sessao: &str, aviso: &Cancelamento) -> Avisado {
        let mut visto = Avisado::Ninguem;
        for i in self.0.lock().unwrap().iter().filter(|i| i.id == id && i.sessao == sessao) {
            if aviso.confere(&i.par, i.lado.outro(), id, sessao) {
                i.sinal.store(true, Relaxed);
                visto = Avisado::Parou;
            } else if visto == Avisado::Ninguem {
                visto = Avisado::NaoConfere;
            }
        }
        visto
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
    /// quando acaba. O destino, que é quem pode avisar, é o do `Evento::Destino`
    /// que o envio dá antes da oferta.
    pub fn acompanhar_envio(&self, sinal: Cancelar, ouvinte: Ouvinte) -> Ouvinte {
        let registo = self.clone();
        let destino: Mutex<Option<PublicIdentity>> = Mutex::new(None);
        Arc::new(move |e: Evento| {
            match &e {
                Evento::Destino { quem } => *destino.lock().unwrap() = Some(quem.clone()),
                Evento::Oferta { id, sessao, .. } => {
                    if let Some(par) = destino.lock().unwrap().as_ref() {
                        registo.inscrever(Lado::Envio, id, sessao, par, &sinal)
                    }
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
