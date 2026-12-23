use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use pombo_correio_core::{chunk::Manifest, identity::PublicIdentity};
use serde::{Deserialize, Serialize};
use tokio::{sync::watch, time::Instant};

pub const YES_COUNTS_FOR: Duration = Duration::from_secs(60 * 60);
pub const A_WHILE: Duration = Duration::from_secs(10 * 60);
pub const NOBODY_HOLDING_FOR: Duration = Duration::from_secs(45);
pub const MOST_ASKS: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Yes,
    YesForAWhile,
    No,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Said {
    Nothing,
    Yes,
    No,
}

#[derive(Debug, Clone)]
pub struct Ask {
    pub id: String,
    pub from: PublicIdentity,
    pub file: String,
    pub size: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Through {
    ThisNetwork,
    TheRelay,
}

#[derive(Debug, Clone)]
pub enum Verdict {
    Go,
    Ask { new: Option<Ask> },
    Refused,
    Full,
}

struct Held {
    ask: Ask,
    session: String,
    through: Through,
    said: Said,
    holding: usize,
    touched: Instant,
}

impl Held {
    fn ends_at(&self) -> Option<Instant> {
        match (self.said, self.through) {
            (Said::Nothing, Through::TheRelay) => None,
            (Said::Nothing, Through::ThisNetwork) if self.holding > 0 => None,
            (Said::Nothing, Through::ThisNetwork) => Some(self.touched + NOBODY_HOLDING_FOR),
            (Said::Yes | Said::No, _) => Some(self.touched + YES_COUNTS_FOR),
        }
    }
}

#[derive(Default)]
struct Book {
    held: HashMap<String, Held>,
    for_a_while: HashMap<[u8; 32], Instant>,
    ended: Vec<String>,
}

impl Book {
    fn keep_only(&mut self, keep: impl Fn(&Held) -> bool) {
        let ended = &mut self.ended;
        self.held.retain(|id, held| {
            let kept = keep(held);
            if !kept && held.said == Said::Nothing {
                ended.push(id.clone());
            }
            kept
        });
    }
}

pub type NeverAsks = Arc<dyn Fn(&PublicIdentity) -> bool + Send + Sync>;

pub type AsksForTheSize = Arc<dyn Fn(u64) -> bool + Send + Sync>;

pub struct Asks {
    never_asks: NeverAsks,
    for_the_size: AsksForTheSize,
    book: Mutex<Book>,
    changed: watch::Sender<()>,
}

fn id_of(from: &PublicIdentity, manifest: &Manifest) -> String {
    let mut both = from.fingerprint().to_vec();
    both.extend_from_slice(&manifest.root);
    hex::encode(&blake3::hash(&both).as_bytes()[..16])
}

impl Asks {
    pub fn unless(never_asks: NeverAsks) -> Arc<Self> {
        Self::unless_and_for_the_size(never_asks, Arc::new(|_| false))
    }

    pub fn unless_and_for_the_size(never_asks: NeverAsks, for_the_size: AsksForTheSize) -> Arc<Self> {
        Arc::new(Self { never_asks, for_the_size, book: Mutex::default(), changed: watch::channel(()).0 })
    }

    pub fn nobody() -> Arc<Self> {
        Self::unless(Arc::new(|_| true))
    }

    pub fn changes(&self) -> watch::Receiver<()> {
        self.changed.subscribe()
    }

    pub fn may_receive(&self, from: &PublicIdentity, manifest: &Manifest, session: &str, through: Through) -> Verdict {
        let now = Instant::now();
        let large = (self.for_the_size)(manifest.size);
        if !large && (self.never_asks)(from) {
            return Verdict::Go;
        }
        let mut book = self.book.lock().unwrap();
        if !large && book.for_a_while.get(&from.fingerprint()).is_some_and(|until| now < *until) {
            return Verdict::Go;
        }
        let id = id_of(from, manifest);
        if let Some(held) = book.held.get_mut(&id).filter(|h| h.ends_at().is_none_or(|end| now < end)) {
            match held.said {
                Said::Yes => {
                    held.touched = now;
                    return Verdict::Go;
                }
                Said::No if held.session == session => return Verdict::Refused,
                Said::No => {}
                Said::Nothing => {
                    (held.session, held.through, held.touched) = (session.into(), through, now);
                    self.changed.send_replace(());
                    return Verdict::Ask { new: None };
                }
            }
        }
        if book.held.values().filter(|h| h.said == Said::Nothing).count() >= MOST_ASKS {
            return Verdict::Full;
        }
        let ask = Ask { id: id.clone(), from: from.clone(), file: manifest.name.clone(), size: manifest.size };
        let held = Held { ask: ask.clone(), session: session.into(), through, said: Said::Nothing, holding: 0, touched: now };
        book.held.insert(id, held);
        self.changed.send_replace(());
        Verdict::Ask { new: Some(ask) }
    }

    pub fn answer(&self, id: &str, answer: Answer) -> bool {
        let now = Instant::now();
        let mut book = self.book.lock().unwrap();
        let Some(from) = book.held.get(id).filter(|h| h.said == Said::Nothing).map(|h| h.ask.from.fingerprint()) else {
            return false;
        };
        if answer == Answer::YesForAWhile {
            book.for_a_while.insert(from, now + A_WHILE);
        }
        let Book { held, ended, .. } = &mut *book;
        for (this, held) in held {
            let also = answer == Answer::YesForAWhile && held.said == Said::Nothing && held.ask.from.fingerprint() == from;
            if this == id || also {
                held.said = if answer == Answer::No { Said::No } else { Said::Yes };
                held.touched = now;
                ended.push(this.clone());
            }
        }
        self.changed.send_replace(());
        true
    }

    pub fn pending(&self) -> Vec<Ask> {
        self.book.lock().unwrap().held.values().filter(|h| h.said == Said::Nothing).map(|h| h.ask.clone()).collect()
    }

    pub fn said(&self, session: &str) -> Option<Said> {
        self.book.lock().unwrap().held.values().find(|h| h.session == session).map(|h| h.said)
    }

    pub fn relay_holds_only(&self, sessions: &[&str]) {
        let mut book = self.book.lock().unwrap();
        let before = book.held.len();
        book.keep_only(|h| h.said != Said::Nothing || h.through != Through::TheRelay || sessions.contains(&h.session.as_str()));
        if book.held.len() != before {
            self.changed.send_replace(());
        }
    }

    pub async fn hold(self: &Arc<Self>, session: &str, at_most: Duration) -> Option<Said> {
        let mut changes = self.changes();
        let _holding = Holding::on(self, session);
        let answered = async {
            loop {
                changes.borrow_and_update();
                match self.said(session) {
                    Some(Said::Nothing) => {}
                    ended => return ended,
                }
                if changes.changed().await.is_err() {
                    return None;
                }
            }
        };
        tokio::time::timeout(at_most, answered).await.unwrap_or(Some(Said::Nothing))
    }

    pub(crate) async fn tell_what_ends(self: Arc<Self>, tell: impl Fn(String)) {
        let mut changes = self.changes();
        loop {
            changes.borrow_and_update();
            let (ended, next) = self.drop_what_ended();
            for id in ended {
                tell(id);
            }
            let due = async {
                match next {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            };
            tokio::select! {
                () = due => {}
                changed = changes.changed() => if changed.is_err() { return },
            }
        }
    }

    fn drop_what_ended(&self) -> (Vec<String>, Option<Instant>) {
        let now = Instant::now();
        let mut book = self.book.lock().unwrap();
        book.keep_only(|h| h.ends_at().is_none_or(|end| now < end));
        book.for_a_while.retain(|_, until| now < *until);
        (std::mem::take(&mut book.ended), book.held.values().filter_map(Held::ends_at).min())
    }
}

struct Holding {
    asks: Arc<Asks>,
    session: String,
}

impl Holding {
    fn on(asks: &Arc<Asks>, session: &str) -> Self {
        let it = Self { asks: asks.clone(), session: session.into() };
        it.count(|holding| holding + 1);
        it
    }

    fn count(&self, change: impl Fn(usize) -> usize) {
        let mut book = self.asks.book.lock().unwrap();
        if let Some(held) = book.held.values_mut().find(|h| h.session == self.session) {
            held.holding = change(held.holding);
            if held.said == Said::Nothing {
                held.touched = Instant::now();
            }
        }
    }
}

impl Drop for Holding {
    fn drop(&mut self) {
        self.count(|holding| holding.saturating_sub(1));
        self.asks.changed.send_replace(());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pombo_correio_core::identity::Identity;

    fn person(name: &str) -> PublicIdentity {
        Identity::generate(name).public()
    }

    fn file(content: &[u8]) -> Manifest {
        Manifest::from_bytes("photo.jpg", content)
    }

    fn everyone() -> Arc<Asks> {
        Asks::unless(Arc::new(|_| false))
    }

    fn asked(v: Verdict) -> Ask {
        match v {
            Verdict::Ask { new: Some(ask) } => ask,
            other => panic!("not a new question: {other:?}"),
        }
    }

    fn with_a_stopped_clock(test: impl Future<Output = ()>) {
        tokio::runtime::Builder::new_current_thread().enable_time().start_paused(true).build().unwrap().block_on(test);
    }

    #[test]
    fn a_large_file_on_mobile_data_is_asked_about_even_from_who_is_never_asked() {
        let asks = Asks::unless_and_for_the_size(Arc::new(|_| true), Arc::new(|size| size >= 5));
        let ana = pombo_correio_core::identity::Identity::generate("Ana").public();
        let sent = |bytes: &[u8]| asks.may_receive(&ana, &Manifest::from_bytes("a", bytes), "s", Through::ThisNetwork);
        assert!(matches!(sent(b"1234"), Verdict::Go));
        let Verdict::Ask { new: Some(ask) } = sent(b"12345") else { panic!("it was not asked about") };
        asks.answer(&ask.id, Answer::Yes);
        assert!(matches!(sent(b"12345"), Verdict::Go), "a yes for that file was not enough");
    }

    #[test]
    fn a_yes_counts_for_that_content_from_that_device_and_for_nothing_else() {
        with_a_stopped_clock(async {
            let asks = everyone();
            let (ana, rui) = (person("Ana"), person("Rui"));
            let go = |who: &PublicIdentity, f: &Manifest| matches!(asks.may_receive(who, f, "s", Through::ThisNetwork), Verdict::Go);
            let ask = asked(asks.may_receive(&ana, &file(b"a"), "s", Through::ThisNetwork));
            assert_eq!((ask.file.as_str(), ask.size, asks.pending().len()), ("photo.jpg", 1, 1));
            assert!(asks.answer(&ask.id, Answer::Yes));
            assert!(!asks.answer(&ask.id, Answer::No), "answered twice");
            assert!(asks.pending().is_empty());
            assert!(go(&ana, &file(b"a")));
            assert!(!go(&ana, &file(b"b")) && !go(&rui, &file(b"a")));
            tokio::time::advance(Duration::from_secs(3599)).await;
            assert!(go(&ana, &file(b"a")), "a yes that ends too soon");
            tokio::time::advance(Duration::from_secs(3600)).await;
            assert!(!go(&ana, &file(b"a")), "a yes that never ends");
        });
    }

    #[test]
    fn a_no_ends_that_send_and_a_new_one_asks_again() {
        with_a_stopped_clock(async {
            let asks = everyone();
            let ana = person("Ana");
            let ask = asked(asks.may_receive(&ana, &file(b"a"), "first", Through::ThisNetwork));
            assert!(asks.answer(&ask.id, Answer::No));
            assert_eq!(asks.said("first"), Some(Said::No));
            assert!(matches!(asks.may_receive(&ana, &file(b"a"), "first", Through::ThisNetwork), Verdict::Refused));
            asked(asks.may_receive(&ana, &file(b"a"), "second", Through::ThisNetwork));
        });
    }

    #[test]
    fn yes_for_a_while_covers_what_that_device_sends_in_ten_minutes_and_nobody_else() {
        with_a_stopped_clock(async {
            let asks = everyone();
            let (ana, rui) = (person("Ana"), person("Rui"));
            let first = asked(asks.may_receive(&ana, &file(b"a"), "1", Through::ThisNetwork));
            asked(asks.may_receive(&ana, &file(b"b"), "2", Through::TheRelay));
            asked(asks.may_receive(&rui, &file(b"c"), "3", Through::ThisNetwork));
            assert!(asks.answer(&first.id, Answer::YesForAWhile));
            assert_eq!((asks.said("1"), asks.said("2"), asks.said("3")), (Some(Said::Yes), Some(Said::Yes), Some(Said::Nothing)));
            tokio::time::advance(Duration::from_secs(599)).await;
            assert!(matches!(asks.may_receive(&ana, &file(b"d"), "4", Through::ThisNetwork), Verdict::Go));
            tokio::time::advance(Duration::from_secs(1)).await;
            asked(asks.may_receive(&ana, &file(b"e"), "5", Through::ThisNetwork));
        });
    }

    #[test]
    fn a_question_nobody_waits_for_is_taken_down_and_one_somebody_holds_stays() {
        with_a_stopped_clock(async {
            let asks = everyone();
            let ana = person("Ana");
            let ended: Arc<Mutex<Vec<String>>> = Arc::default();
            let tells = ended.clone();
            let answered_before_anyone_told = asked(asks.may_receive(&ana, &file(b"quick"), "quick", Through::ThisNetwork));
            asks.answer(&answered_before_anyone_told.id, Answer::Yes);
            tokio::spawn(asks.clone().tell_what_ends(move |id| tells.lock().unwrap().push(id)));
            tokio::time::sleep(Duration::from_secs(1)).await;
            assert_eq!(std::mem::take(&mut *ended.lock().unwrap()), [answered_before_anyone_told.id]);
            let held = asked(asks.may_receive(&ana, &file(b"a"), "held", Through::ThisNetwork));
            let relay = asked(asks.may_receive(&ana, &file(b"b"), "relay", Through::TheRelay));
            let holding = tokio::spawn({
                let asks = asks.clone();
                async move { asks.hold("held", 10 * NOBODY_HOLDING_FOR).await }
            });
            tokio::time::sleep(5 * NOBODY_HOLDING_FOR).await;
            assert!(ended.lock().unwrap().is_empty());
            holding.abort();
            tokio::time::sleep(NOBODY_HOLDING_FOR + Duration::from_secs(1)).await;
            assert_eq!(*ended.lock().unwrap(), [held.id]);
            asks.relay_holds_only(&["relay"]);
            assert_eq!(asks.pending().len(), 1);
            asks.relay_holds_only(&[]);
            tokio::time::sleep(Duration::from_secs(1)).await;
            assert_eq!(ended.lock().unwrap().last(), Some(&relay.id), "it left the relay and is still asked");
        });
    }

    #[test]
    fn what_left_the_relay_takes_down_only_what_was_there_and_says_so_only_if_it_did() {
        with_a_stopped_clock(async {
            let asks = everyone();
            let ana = person("Ana");
            asked(asks.may_receive(&ana, &file(b"a"), "here", Through::ThisNetwork));
            asked(asks.may_receive(&ana, &file(b"b"), "relay", Through::TheRelay));
            let changes = asks.changes();
            asks.relay_holds_only(&["relay"]);
            assert_eq!((asks.pending().len(), changes.has_changed().unwrap()), (2, false));
            asks.relay_holds_only(&[]);
            assert_eq!((asks.said("here"), asks.said("relay")), (Some(Said::Nothing), None));
            assert!(changes.has_changed().unwrap());
        });
    }

    #[test]
    fn holding_one_question_does_not_keep_another_up() {
        with_a_stopped_clock(async {
            let asks = everyone();
            let ana = person("Ana");
            asked(asks.may_receive(&ana, &file(b"a"), "held", Through::ThisNetwork));
            let left = asked(asks.may_receive(&ana, &file(b"b"), "left", Through::ThisNetwork));
            let holding = Holding::on(&asks, "held");
            tokio::time::advance(NOBODY_HOLDING_FOR).await;
            assert_eq!(asks.drop_what_ended(), (vec![left.id], None));
            assert_eq!(asks.said("held"), Some(Said::Nothing));
            tokio::time::advance(NOBODY_HOLDING_FOR).await;
            drop(holding);
            assert_eq!(asks.drop_what_ended(), (vec![], Some(Instant::now() + NOBODY_HOLDING_FOR)), "let go just now, it has no time to be held again");
        });
    }

    #[test]
    fn a_yes_for_a_while_is_kept_until_it_ends_and_then_forgotten() {
        with_a_stopped_clock(async {
            let asks = everyone();
            let ana = person("Ana");
            let ask = asked(asks.may_receive(&ana, &file(b"a"), "1", Through::ThisNetwork));
            asks.answer(&ask.id, Answer::YesForAWhile);
            asks.drop_what_ended();
            assert!(matches!(asks.may_receive(&ana, &file(b"b"), "2", Through::ThisNetwork), Verdict::Go));
            tokio::time::advance(A_WHILE).await;
            asks.drop_what_ended();
            assert!(asks.book.lock().unwrap().for_a_while.is_empty());
        });
    }

    #[test]
    fn who_holds_learns_the_answer_at_once_and_otherwise_that_there_is_none() {
        with_a_stopped_clock(async {
            let asks = everyone();
            let ask = asked(asks.may_receive(&person("Ana"), &file(b"a"), "s", Through::ThisNetwork));
            assert_eq!(asks.hold("s", Duration::from_secs(20)).await, Some(Said::Nothing));
            assert_eq!(asks.hold("unknown", Duration::from_secs(20)).await, None);
            let start = Instant::now();
            let answering = async {
                tokio::time::sleep(Duration::from_secs(3)).await;
                asks.answer(&ask.id, Answer::Yes);
            };
            let (said, ()) = tokio::join!(asks.hold("s", Duration::from_secs(20)), answering);
            assert_eq!((said, start.elapsed()), (Some(Said::Yes), Duration::from_secs(3)));
        });
    }

    #[test]
    fn a_device_that_never_asks_passes_and_the_questions_have_a_limit() {
        with_a_stopped_clock(async {
            let ana = person("Ana");
            let hers = ana.fingerprint();
            let asks = Asks::unless(Arc::new(move |who| who.fingerprint() == hers));
            assert!(matches!(asks.may_receive(&ana, &file(b"a"), "s", Through::ThisNetwork), Verdict::Go));
            let rui = person("Rui");
            for i in 0..MOST_ASKS {
                asked(asks.may_receive(&rui, &file(&i.to_be_bytes()), &i.to_string(), Through::ThisNetwork));
            }
            assert!(matches!(asks.may_receive(&rui, &file(b"more"), "more", Through::ThisNetwork), Verdict::Full));
        });
    }
}
