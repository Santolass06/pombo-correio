#![allow(clippy::disallowed_methods, reason = "tests read back the files they wrote themselves")]

mod common;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use pombo_correio_core::{
    family::{Action, FamilyKey, List},
    identity::{Identity, PublicIdentity},
};
use pombo_correio_net::{
    Event, Metrics,
    trusted::Trusted,
    destinations::{Destinations, Revoked, Suspended},
    send::{self, NotYetAccepted},
    family::Family,
    receive, no_cancellation,
};

struct Home {
    admin: FamilyKey,
    list: List,
}

impl Home {
    fn new() -> Self {
        let root = FamilyKey::generate();
        let admin = FamilyKey::generate();
        let mut list = List::new(root.public_key());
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

    fn suspend(&mut self, by: &Identity, whom: &PublicIdentity) {
        let old_enough = self.list.enrollments().into_iter().map(|(id, _)| id).collect();
        let act = self.list.suspending(Some(&by.public()), whom.fingerprint(), 1, &old_enough).unwrap();
        self.list.sign(&FamilyKey::of_device(by), act, 1).unwrap();
    }

    fn lift(&mut self, by: &Identity, whom: &PublicIdentity) {
        let old_enough = self.list.enrollments().into_iter().map(|(id, _)| id).collect();
        let act = self.list.lifting(Some(&by.public()), whom.fingerprint(), &old_enough).unwrap();
        self.list.sign(&FamilyKey::of_device(by), act, 2).unwrap();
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
    events: Arc<common::Events>,
}

impl Drop for Receiver {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Receiver {
    async fn new(name: &str, me: Identity, trusted: Trusted) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("family-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let trusted = Arc::new(trusted);
        let events = common::Events::new();
        let public = me.public();
        tokio::spawn(receive::serve(
            me,
            root.join("received"),
            Arc::new(move |who| trusted.item(who)),
            0,
            events.listener(),
            Default::default(),
            Metrics::off(),
        ));
        let port = events.port().await;
        Self { root, port, me: public, events }
    }

    fn was_requested(&self) -> bool {
        self.events.any(|e| matches!(e, Event::NotYetAccepted { .. }))
    }

    fn received(&self) -> usize {
        std::fs::read_dir(self.root.join("received")).map_or(0, std::iter::Iterator::count)
    }
}

async fn send_from(
    me: &Identity,
    r: &Receiver,
    destinations: &Destinations,
    confirm: Option<&str>,
) -> anyhow::Result<send::Outcome> {
    let source_path = r.root.join(format!("de-{}.bin", me.label()));
    std::fs::write(&source_path, [5u8; 500]).unwrap();
    common::send_patiently(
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
    let (phone, tablet) = (Identity::generate("Phone"), Identity::generate("Tablet"));
    home.enroll(&phone.public());
    home.enroll(&tablet.public());

    let r = Receiver::new("member", tablet, Trusted::in_memory().with_family(home.family())).await;
    let destinations = Destinations::in_memory().with_family(home.family());
    assert_eq!(send_from(&phone, &r, &destinations, None).await.unwrap(), send::Outcome::Sent);
    assert!(!r.was_requested());
    assert_eq!(r.received(), 1);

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
    let r = Receiver::new("revoked", tablet, trusted).await;

    let error = send_from(&stolen, &r, &Destinations::in_memory(), Some(&r.me.safety_number()))
        .await
        .expect_err("the revoked device delivered");
    assert!(error.to_string().contains("was revoked by"), "{error:#}");
    assert!(!r.was_requested());
    assert_eq!(r.received(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_suspended_device_neither_sends_nor_receives_until_it_is_lifted() {
    let mut home = Home::new();
    let (lost, tablet, phone) = (Identity::generate("Lost"), Identity::generate("Tablet"), Identity::generate("Phone"));
    for d in [&lost, &tablet, &phone] {
        home.enroll(&d.public());
    }
    home.suspend(&phone, &lost.public());

    let trusted = Trusted::in_memory().with_family(home.family());
    trusted.accept(&lost.public()).unwrap();
    let r = Receiver::new("suspended", tablet.clone(), trusted).await;
    let error = send_from(&lost, &r, &Destinations::in_memory(), Some(&r.me.safety_number())).await.expect_err("it delivered");
    assert!(error.to_string().contains("is suspended by"), "{error:#}");
    assert_eq!(r.received(), 0);

    let at_the_lost = Receiver::new("suspended-destination", lost.clone(), Trusted::in_memory()).await;
    let destinations = Destinations::in_memory().with_family(home.family());
    let error = send_from(&tablet, &at_the_lost, &destinations, Some(&at_the_lost.me.safety_number())).await.unwrap_err();
    assert!(error.downcast_ref::<Suspended>().is_some(), "{error:#}");
    assert!(error.to_string().contains("«Lost» is suspended"), "{error:#}");
    assert!(!at_the_lost.events.any(|e| matches!(e, Event::NotYetAccepted { .. } | Event::Offer { .. })));

    home.lift(&phone, &lost.public());
    let r = Receiver::new("lifted", tablet, Trusted::in_memory().with_family(home.family())).await;
    send_from(&lost, &r, &Destinations::in_memory(), Some(&r.me.safety_number())).await.unwrap();
    assert_eq!(r.received(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn no_encryption_for_a_revoked_destination_even_if_confirmed() {
    let mut home = Home::new();
    let (phone, stolen) = (Identity::generate("Phone"), Identity::generate("Stolen\u{202e}gnp.exe"));
    home.revoke(&stolen.public());
    let r = Receiver::new("revoked-destination", stolen, Trusted::in_memory()).await;

    let destinations = Destinations::in_memory().with_family(home.family());
    let error = send_from(&phone, &r, &destinations, Some(&r.me.safety_number())).await.unwrap_err();
    assert!(error.downcast_ref::<Revoked>().is_some(), "{error:#}");
    assert!(error.to_string().contains("«Stolen?gnp.exe»"), "the name arrived raw: {error}");
    assert!(!r.events.any(|e| matches!(e, Event::NotYetAccepted { .. } | Event::Offer { .. })));
    assert_eq!(r.received(), 0);
}
