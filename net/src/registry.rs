//! Who can be told to stop.
//!
//! A transfer's identifier is the content root, so it does not tell apart the
//! same file going to two destinations, or going out and coming in at once.
//! The registry keeps one entry per transfer and each removes only its own.
//!
//! Each entry keeps who the other side is: a cancellation notice only counts
//! if signed by them (see [`crate::protocol::Cancellation`]).

use std::{
    sync::{Arc, Mutex, atomic::Ordering::Relaxed},
    time::{Duration, Instant},
};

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

/// A notice for a transfer not registered yet. The receiver can cancel the
/// moment it accepts, and its notice can arrive before the sender has read the
/// acceptance and registered the send; without this the notice was lost and
/// the sender saw only the cut connection ("failed" instead of "cancelled").
struct Early {
    id: String,
    session: String,
    notice: Cancellation,
    at: Instant,
}

/// How long an early notice waits for its send, and how many are kept: enough
/// for the acceptance to be read, and a bound for whoever sends notices at
/// random.
const EARLY_FOR: Duration = Duration::from_secs(30);
const EARLY_MAX: usize = 16;

#[derive(Default)]
struct Inner {
    running: Vec<Registered>,
    early: Vec<Early>,
}

/// Registry of the cancellation signals of what is running, shared between
/// the server (which hears the other side's notices), the sends and the
/// buttons.
#[derive(Clone, Default)]
pub struct Cancellables(Arc<Mutex<Inner>>);

impl Cancellables {
    pub(crate) fn enroll(&self, side: Side, id: &str, session: &str, par: &PublicIdentity, signal_value: &Cancel) {
        let mut inner = self.0.lock().unwrap();
        // A notice that arrived first counts now, if it is signed by this
        // transfer's other side.
        if let Some(at) = inner.early.iter().position(|e| {
            e.id == id && e.session == session && e.notice.verify(par, side.other(), id, session)
        }) {
            inner.early.remove(at);
            signal_value.store(true, Relaxed);
        }
        inner.running.push(Registered {
            side,
            id: id.to_string(),
            session: session.to_string(),
            par: par.clone(),
            signal_value: signal_value.clone(),
        });
    }

    /// Removes the transfer this signal belongs to, and no other.
    pub(crate) fn remove(&self, signal_value: &Cancel) {
        self.0.lock().unwrap().running.retain(|i| !Arc::ptr_eq(&i.signal_value, signal_value));
    }

    /// Notice from the other side: stops this session's transfer if signed by
    /// whoever is on its other side.
    pub(crate) fn warned(&self, id: &str, session: &str, notice: &Cancellation) -> Warned {
        let mut seen = Warned::Nobody;
        let mut inner = self.0.lock().unwrap();
        for i in inner.running.iter().filter(|i| i.id == id && i.session == session) {
            if notice.verify(&i.par, i.side.other(), id, session) {
                i.signal_value.store(true, Relaxed);
                seen = Warned::Stopped;
            } else if seen == Warned::Nobody {
                seen = Warned::Mismatch;
            }
        }
        if seen == Warned::Nobody {
            inner.early.retain(|e| e.at.elapsed() < EARLY_FOR && !(e.id == id && e.session == session));
            if inner.early.len() >= EARLY_MAX {
                inner.early.remove(0);
            }
            inner.early.push(Early { id: id.to_string(), session: session.to_string(), notice: notice.clone(), at: Instant::now() });
        }
        seen
    }

    /// The receiver's cancel button. Does not touch a send of the same content.
    pub fn cancel_reception(&self, id: &str) {
        for i in self.0.lock().unwrap().running.iter() {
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

#[cfg(test)]
mod tests {
    use std::sync::atomic::AtomicBool;

    use pombo_correio_core::identity::Identity;

    use super::*;
    use crate::protocol::sign_cancellation;

    #[test]
    fn a_notice_before_the_send_is_registered_still_stops_it() {
        let receiver = Identity::generate("B");
        let stranger = Identity::generate("C");
        let reg = Cancellables::default();

        // The receiver cancels before the sender registered the send.
        let notice = sign_cancellation(&receiver, Side::Reception, "id", "s1");
        assert_eq!(reg.warned("id", "s1", &notice), Warned::Nobody);
        // A stranger's notice for another session waits too, but must not count.
        let forged = sign_cancellation(&stranger, Side::Reception, "id", "s2");
        assert_eq!(reg.warned("id", "s2", &forged), Warned::Nobody);

        let send: Cancel = Arc::new(AtomicBool::new(false));
        reg.enroll(Side::Sending, "id", "s1", &receiver.public(), &send);
        assert!(send.load(Relaxed), "the early notice was lost");

        let other: Cancel = Arc::new(AtomicBool::new(false));
        reg.enroll(Side::Sending, "id", "s2", &receiver.public(), &other);
        assert!(!other.load(Relaxed), "an early notice from someone else stopped a send");

        // Used once: the same session registered again does not stop.
        let again: Cancel = Arc::new(AtomicBool::new(false));
        reg.enroll(Side::Sending, "id", "s1", &receiver.public(), &again);
        assert!(!again.load(Relaxed));
    }
}
