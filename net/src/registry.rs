//! Who can be told to stop.
//!
//! A transfer's identifier is the content root, so it does not tell apart the
//! same file going to two destinations, or going out and coming in at once.
//! The registry keeps one entry per transfer and each removes only its own.
//!
//! Each entry keeps who the other side is: a cancellation notice only counts
//! if signed by them (see [`crate::protocol::Cancellation`]).

use std::sync::{Arc, Mutex, atomic::Ordering::Relaxed};

use pombo_correio_core::identity::PublicIdentity;

use crate::{
    Cancel, Event, Listener,
    protocol::{Cancellation, Side},
};

struct Registered {
    side: Side,
    id: String,
    /// See [`crate::protocol::Acceptance::session`].
    session: String,
    /// The other side: who may say stop.
    par: PublicIdentity,
    signal_value: Cancel,
}

/// What was done with a notice from the other side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Warned {
    /// It checked out: the transfer will stop.
    Stopped,
    /// That transfer exists, but the notice does not come from whoever is on the
    /// other side.
    Mismatch,
    /// No transfer with that identifier and session (it already ended, or never
    /// existed).
    Nobody,
}

/// Registry of the cancellation signals of what is running, shared between
/// the server (which hears the other side's notices), the sends and the
/// buttons.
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

    /// Removes the transfer this signal belongs to, and no other.
    pub(crate) fn remove(&self, signal_value: &Cancel) {
        self.0.lock().unwrap().retain(|i| !Arc::ptr_eq(&i.signal_value, signal_value));
    }

    /// Notice from the other side: stops this session's transfer if signed by
    /// whoever is on its other side.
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

    /// The receiver's cancel button. Does not touch a send of the same content.
    pub fn cancel_reception(&self, id: &str) {
        for i in self.0.lock().unwrap().iter() {
            if i.id == id && i.side == Side::Reception {
                i.signal_value.store(true, Relaxed);
            }
        }
    }

    /// Wraps the listener of **one** send, so the receiver's notice reaches its
    /// signal: registers it when the transfer is accepted and removes it when it
    /// ends. The destination, which is who may send the notice, is the one in
    /// the `Event::Destination` the send emits before the offer.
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
