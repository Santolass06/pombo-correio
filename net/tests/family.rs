//! The family list at both doors: a member passes without a question, a
//! revoked device never, even if accepted or confirmed by hand. On loopback.
#![allow(clippy::disallowed_methods)]

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use pombo_correio_core::{
    family::{Action, FamilyKey, List},
    identity::{Identity, PublicIdentity},
};
use pombo_correio_net::{
    Event, Metrics,
    trusted::Trusted,
    destinations::{Destinations, Revoked},
    send::{self, NotYetAccepted},
    family::Family,
    receive, no_cancellation,
};

/// A family with one admin.
struct Home {
    admin: FamilyKey,
    list: List,
}

impl Home {
    fn new() -> Self {
        let root = FamilyKey::generate();
        let admin = FamilyKey::generate();
        let mut list = List::new(root.public());
        list
            .sign(
                &root,
                Action::Appoint {
                    admin: admin.public(),
                    name: "A".into(),
                    device: None,
                },
                0,
            )
            .unwrap();
        Self { admin, list }
    }

    fn enroll(&mut self, who: &PublicIdentity) {
        let action = Action::Enroll { fingerprint: who.fingerprint(), name: who.label.clone() };
        self.list.sign(&self.admin, action, 0).unwrap();
    }

    fn revoke(&mut self, who: &PublicIdentity) {
        let action = Action::Revoke { fingerprint: who.fingerprint(), name: who.label.clone() };
        self.list.sign(&self.admin, action, 0).unwrap();
    }

    fn family(&self) -> Arc<Family> {
        let f = Family::none();
        f.follow(self.list.clone()).unwrap();
        Arc::new(f)
    }
}

struct Receiver {
    root: PathBuf,
    port: u16,
    me: PublicIdentity,
    events: Arc<Mutex<Vec<Event>>>,
}

impl Drop for Receiver {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Receiver {
    async fn new(name: &str, me: Identity, trusted: Trusted) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("familia-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let trusted = Arc::new(trusted);
        let events: Arc<Mutex<Vec<Event>>> = Default::default();
        let guard = events.clone();
        let port = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        let public = me.public();
        tokio::spawn(receive::serve(
            me,
            root.join("received"),
            Arc::new(move |who| trusted.item(who)),
            port,
            Arc::new(move |e| guard.lock().unwrap().push(e)),
            Default::default(),
            Metrics::off(),
        ));
        for _ in 0..100 {
            if events.lock().unwrap().iter().any(|e| matches!(e, Event::Listening { .. })) {
                return Self { root, port, me: public, events };
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the receiver did not start");
    }

    fn was_requested(&self) -> bool {
        self.events.lock().unwrap().iter().any(|e| matches!(e, Event::NotYetAccepted { .. }))
    }

    fn received(&self) -> usize {
        std::fs::read_dir(self.root.join("received")).map_or(0, |d| d.count())
    }
}

async fn send_from(
    me: &Identity,
    r: &Receiver,
    destinations: &Destinations,
    confirm: Option<&str>,
) -> anyhow::Result<send::Outcome> {
    let source_path = r.root.join(format!("de-{}.bin", me.label));
    std::fs::write(&source_path, [5u8; 500]).unwrap();
    send::send(
        me,
        &source_path,
        ([127, 0, 0, 1], r.port).into(),
        pombo_correio_net::silence(),
        no_cancellation(),
        &Metrics::off(),
        0,
        &|who| destinations.verify(who, confirm),
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn a_member_passes_without_question_or_comparison() {
    let mut home = Home::new();
    let (phone, tablet) = (Identity::generate("Telemóvel"), Identity::generate("Tablet"));
    home.enroll(&phone.public());
    home.enroll(&tablet.public());

    let r = Receiver::new("membro", tablet, Trusted::in_memory().with_family(home.family())).await;
    // The sender did not confirm the tablet by hand; the receiver did not accept
    // the phone.
    let destinations = Destinations::in_memory().with_family(home.family());
    assert_eq!(send_from(&phone, &r, &destinations, None).await.unwrap(), send::Outcome::Sent);
    assert!(!r.was_requested());
    assert_eq!(r.received(), 1);

    // Whoever is not in the list is still asked.
    let visit = Identity::generate("Visita");
    let error = send_from(&visit, &r, &Destinations::in_memory(), Some(&r.me.safety_number())).await.unwrap_err();
    assert!(error.downcast_ref::<NotYetAccepted>().is_some(), "{error:#}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_revoked_device_does_not_deliver_even_if_accepted_by_hand() {
    let mut home = Home::new();
    let (stolen, tablet) = (Identity::generate("Roubado"), Identity::generate("Tablet"));
    home.enroll(&stolen.public());
    home.revoke(&stolen.public());

    let trusted = Trusted::in_memory().with_family(home.family());
    trusted.accept(&stolen.public()).unwrap();
    let r = Receiver::new("revogado", tablet, trusted).await;

    let error = send_from(&stolen, &r, &Destinations::in_memory(), Some(&r.me.safety_number()))
        .await
        .expect_err("o revogado entregou");
    assert!(error.to_string().contains("revogado pela família"), "{error:#}");
    // No card for the receiver, and nothing on disk.
    assert!(!r.was_requested());
    assert_eq!(r.received(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn no_encryption_for_a_revoked_destination_even_if_confirmed() {
    let mut home = Home::new();
    // The revoked device picks its own name: a direction mark that would make it
    // look like something else.
    let (phone, stolen) = (Identity::generate("Telemóvel"), Identity::generate("Roubado\u{202e}gnp.exe"));
    home.revoke(&stolen.public());
    let r = Receiver::new("destino-revogado", stolen, Trusted::in_memory()).await;

    let destinations = Destinations::in_memory().with_family(home.family());
    let error = send_from(&phone, &r, &destinations, Some(&r.me.safety_number())).await.unwrap_err();
    assert!(error.downcast_ref::<Revoked>().is_some(), "{error:#}");
    assert!(error.to_string().contains("«Roubado?gnp.exe»"), "the name arrived raw: {error}");
    // The destination never saw any offer.
    assert!(!r.events.lock().unwrap().iter().any(|e| matches!(e, Event::NotYetAccepted { .. } | Event::Offer { .. })));
    assert_eq!(r.received(), 0);
}
