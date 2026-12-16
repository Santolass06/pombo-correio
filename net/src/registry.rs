use std::{
    sync::{Arc, Mutex},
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
    session: String,
    par: PublicIdentity,
    signal_value: Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Warned {
    Stopped,
    Mismatch,
    Nobody,
}

struct Early {
    id: String,
    session: String,
    notice: Cancellation,
    at: Instant,
}

const EARLY_FOR: Duration = Duration::from_secs(30);
const EARLY_MAX: usize = 16;

#[derive(Default)]
struct Inner {
    running: Vec<Registered>,
    early: Vec<Early>,
}

#[derive(Clone, Default)]
pub struct Cancellables(Arc<Mutex<Inner>>);

impl Cancellables {
    pub(crate) fn enroll(&self, side: Side, id: &str, session: &str, par: &PublicIdentity, signal_value: &Cancel) {
        let mut inner = self.0.lock().unwrap();
        if let Some(at) = inner.early.iter().position(|e| {
            e.id == id && e.session == session && e.notice.verify(par, side.other(), id, session)
        }) {
            inner.early.remove(at);
            signal_value.cancel();
        }
        inner.running.push(Registered {
            side,
            id: id.to_string(),
            session: session.to_string(),
            par: par.clone(),
            signal_value: signal_value.clone(),
        });
    }

    pub(crate) fn remove(&self, signal_value: &Cancel) {
        self.0.lock().unwrap().running.retain(|i| !i.signal_value.same(signal_value));
    }

    pub(crate) fn warned(&self, id: &str, session: &str, notice: &Cancellation) -> Warned {
        let mut seen = Warned::Nobody;
        let mut inner = self.0.lock().unwrap();
        for i in inner.running.iter().filter(|i| i.id == id && i.session == session) {
            if notice.verify(&i.par, i.side.other(), id, session) {
                i.signal_value.cancel();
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

    pub fn cancel_reception(&self, id: &str) {
        for i in &self.0.lock().unwrap().running {
            if i.id == id && i.side == Side::Reception {
                i.signal_value.cancel();
            }
        }
    }

    pub fn follow_send(&self, signal_value: Cancel, listener: Listener) -> Listener {
        let log = self.clone();
        let destination: Mutex<Option<PublicIdentity>> = Mutex::new(None);
        Arc::new(move |e: Event| {
            match &e {
                Event::Destination { who } => *destination.lock().unwrap() = Some(who.clone()),
                Event::Offer { id, session, .. } => {
                    if let Some(par) = destination.lock().unwrap().as_ref() {
                        log.enroll(Side::Sending, id, session, par, &signal_value);
                    }
                }
                Event::Sent { .. } | Event::Kept { .. } | Event::Cancelled { .. } | Event::Failed { .. } => {
                    log.remove(&signal_value);
                }
                _ => {}
            }
            listener(e);
        })
    }
}

#[cfg(test)]
mod tests {
    use pombo_correio_core::identity::Identity;

    use super::*;
    use crate::protocol::sign_cancellation;

    #[test]
    fn a_finished_transfer_leaves_the_registry_and_only_it() {
        let receiver = Identity::generate("B");
        let reg = Cancellables::default();
        let (done, running) = (Cancel::default(), Cancel::default());
        reg.enroll(Side::Sending, "a", "s", &receiver.public(), &done);
        reg.enroll(Side::Sending, "b", "s", &receiver.public(), &running);
        reg.remove(&done);
        let late = sign_cancellation(&receiver, Side::Reception, "a", "s");
        assert_eq!(reg.warned("a", "s", &late), Warned::Nobody, "a finished transfer was still registered");
        assert!(!done.is_cancelled());
        let notice = sign_cancellation(&receiver, Side::Reception, "b", "s");
        assert_eq!(reg.warned("b", "s", &notice), Warned::Stopped, "removing one took the other");
        assert!(running.is_cancelled());
    }

    #[test]
    fn a_notice_before_the_send_is_registered_still_stops_it() {
        let receiver = Identity::generate("B");
        let stranger = Identity::generate("C");
        let reg = Cancellables::default();

        let notice = sign_cancellation(&receiver, Side::Reception, "id", "s1");
        assert_eq!(reg.warned("id", "s1", &notice), Warned::Nobody);
        let forged = sign_cancellation(&stranger, Side::Reception, "id", "s2");
        assert_eq!(reg.warned("id", "s2", &forged), Warned::Nobody);

        let send: Cancel = Cancel::default();
        reg.enroll(Side::Sending, "id", "s1", &receiver.public(), &send);
        assert!(send.is_cancelled(), "the early notice was lost");

        let other: Cancel = Cancel::default();
        reg.enroll(Side::Sending, "id", "s2", &receiver.public(), &other);
        assert!(!other.is_cancelled(), "an early notice from someone else stopped a send");

        let again: Cancel = Cancel::default();
        reg.enroll(Side::Sending, "id", "s1", &receiver.public(), &again);
        assert!(!again.is_cancelled());
    }

    #[test]
    fn a_notice_repeated_many_times_is_kept_once_and_pushes_out_no_other() {
        let receiver = Identity::generate("B");
        let reg = Cancellables::default();
        let first = sign_cancellation(&receiver, Side::Reception, "first", "s1");
        assert_eq!(reg.warned("first", "s1", &first), Warned::Nobody);
        let repeated = sign_cancellation(&receiver, Side::Reception, "again", "s2");
        for _ in 0..EARLY_MAX {
            assert_eq!(reg.warned("again", "s2", &repeated), Warned::Nobody);
        }
        assert_eq!(reg.0.lock().unwrap().early.len(), 2);
        let send = Cancel::default();
        reg.enroll(Side::Sending, "first", "s1", &receiver.public(), &send);
        assert!(send.is_cancelled(), "the first notice was pushed out by copies of another");
    }

    #[test]
    fn a_send_that_ended_in_any_way_leaves_the_registry() {
        let receiver = Identity::generate("B");
        let reg = Cancellables::default();
        let ends = [
            Event::Sent { id: "a".into() },
            Event::Cancelled { id: "a".into() },
            Event::Failed { id: "a".into(), error: String::new() },
        ];
        for end in ends {
            let send = Cancel::default();
            let follow = reg.follow_send(send, crate::silence());
            follow(Event::Destination { who: receiver.public() });
            follow(Event::Offer {
                id: "a".into(),
                session: "s".into(),
                from: receiver.public(),
                file: "f".into(),
                size: 1,
                previous_name: None,
                resume: 0,
                total: 1,
            });
            assert_eq!(reg.0.lock().unwrap().running.len(), 1);
            follow(end);
            assert!(reg.0.lock().unwrap().running.is_empty(), "a send that ended stayed registered");
        }
    }
}
