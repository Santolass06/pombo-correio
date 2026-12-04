//! Quem pode ser mandado parar.
//!
//! O identificador de uma transferência é a raiz do conteúdo, por isso não
//! distingue o mesmo ficheiro a ir para dois destinos, nem a sair e a entrar ao
//! mesmo tempo. O registo guarda uma entrada por transferência e cada uma retira
//! só a sua.
//!
//! Cada entrada guarda quem é o outro lado: um aviso de cancelamento só vale se
//! vier assinado por ele (ver [`crate::protocol::Cancellation`]).

use std::sync::{Arc, Mutex, atomic::Ordering::Relaxed};

use pombo_correio_core::identity::PublicIdentity;

use crate::{
    Cancel, Event, Listener,
    protocol::{Cancellation, Side},
};

struct Registered {
    side: Side,
    id: String,
    /// Ver [`crate::protocol::Acceptance::session`].
    session: String,
    /// O outro lado: quem pode mandar parar.
    par: PublicIdentity,
    signal_value: Cancel,
}

/// O que se fez com um aviso do outro lado.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Warned {
    /// Conferiu: a transferência vai parar.
    Stopped,
    /// Há essa transferência, mas o aviso não vem de quem está do outro lado.
    Mismatch,
    /// Não há transferência com esse identificador e sessão (já acabou, ou
    /// nunca houve).
    Nobody,
}

/// Registo dos sinais de cancelamento do que está a decorrer, partilhado entre o
/// servidor (que ouve os avisos do outro lado), os envios e os botões.
#[derive(Clone, Default)]
pub struct Cancellables(Arc<Mutex<Vec<Registered>>>);

impl Cancellables {
    pub(crate) fn enroll(&self, side: Side, id: &str, session: &str, par: &PublicIdentity, signal_value: &Cancel) {
        self.0.lock().unwrap().push(Registered {
            side,
            id: id.to_string(),
            session: session.to_string(),
            par: par.clone(),
            signal_value: signal_value.clone(),
        });
    }

    /// Retira a transferência a que este sinal pertence, e nenhuma outra.
    pub(crate) fn remove(&self, signal_value: &Cancel) {
        self.0.lock().unwrap().retain(|i| !Arc::ptr_eq(&i.signal_value, signal_value));
    }

    /// Aviso vindo do outro lado: para a transferência desta sessão se vier
    /// assinado por quem está do outro lado dela.
    pub(crate) fn warned(&self, id: &str, session: &str, notice: &Cancellation) -> Warned {
        let mut seen = Warned::Nobody;
        for i in self.0.lock().unwrap().iter().filter(|i| i.id == id && i.session == session) {
            if notice.verify(&i.par, i.side.other(), id, session) {
                i.signal_value.store(true, Relaxed);
                seen = Warned::Stopped;
            } else if seen == Warned::Nobody {
                seen = Warned::Mismatch;
            }
        }
        seen
    }

    /// O botão de cancelar de quem recebe. Não toca num envio do mesmo conteúdo.
    pub fn cancel_reception(&self, id: &str) {
        for i in self.0.lock().unwrap().iter() {
            if i.id == id && i.side == Side::Reception {
                i.signal_value.store(true, Relaxed);
            }
        }
    }

    /// Envolve o ouvinte de **um** envio, para que o aviso de quem recebe chegue
    /// ao sinal dele: inscreve-o quando a transferência é aceite e retira-o
    /// quando acaba. O destino, que é quem pode avisar, é o do `Evento::Destino`
    /// que o envio dá antes da oferta.
    pub fn follow_send(&self, signal_value: Cancel, listener: Listener) -> Listener {
        let log = self.clone();
        let destination: Mutex<Option<PublicIdentity>> = Mutex::new(None);
        Arc::new(move |e: Event| {
            match &e {
                Event::Destination { who } => *destination.lock().unwrap() = Some(who.clone()),
                Event::Offer { id, session, .. } => {
                    if let Some(par) = destination.lock().unwrap().as_ref() {
                        log.enroll(Side::Sending, id, session, par, &signal_value)
                    }
                }
                Event::Sent { .. } | Event::Cancelled { .. } | Event::Failed { .. } => {
                    log.remove(&signal_value)
                }
                _ => {}
            }
            listener(e)
        })
    }
}
