#![allow(clippy::disallowed_methods, reason = "tests read back the files they wrote themselves")]

mod common;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use pombo_correio_core::identity::{Identity, PublicIdentity};
use pombo_correio_net::{
    Event, Metrics,
    destinations::{Destinations, ToConfirm},
    send, receive, no_cancellation,
};

fn accept_all() -> receive::Gatekeeper {
    Arc::new(|_| Ok(pombo_correio_net::trusted::Admission::Acceptance { previous_name: None }))
}

struct Receiver {
    root: PathBuf,
    port: u16,
    public: PublicIdentity,
    events: Arc<common::Events>,
}

impl Drop for Receiver {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Receiver {
    async fn new(name: &str, label: &str) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("destination-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("received")).unwrap();
        let me = Identity::generate(label);
        let public = me.public();
        let events = common::Events::new();
        tokio::spawn(receive::serve(
            me,
            root.join("received"),
            accept_all(),
            0,
            events.listener(),
            Default::default(),
            Metrics::off(),
        ));
        let port = events.port().await;
        Self { root, port, public, events }
    }

    fn untouched(&self) -> bool {
        !self.events.any(|e| matches!(e, Event::Offer { .. }))
            && std::fs::read_dir(self.root.join("received")).unwrap().next().is_none()
    }
}

async fn send_to(r: &Receiver, source_path: &Path, destinations: &Destinations, confirm: Option<&str>) -> anyhow::Result<send::Outcome> {
    common::send_patiently(
        &Identity::generate("sender"),
        source_path,
        ([127, 0, 0, 1], r.port).into(),
        pombo_correio_net::silence(),
        no_cancellation(),
        &Metrics::off(),
        0,
        &|who| destinations.verify(who, confirm),
    )
    .await
}

fn to_confirm(r: anyhow::Result<send::Outcome>) -> ToConfirm {
    r.expect_err("should stop before sending").downcast::<ToConfirm>().expect("should ask for confirmation")
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_destination_receives_nothing_until_confirmed() {
    let r = Receiver::new("new", "Tablet").await;
    let source_path = r.root.join("source.bin");
    std::fs::write(&source_path, [5u8; 1000]).unwrap();
    let destinations = Destinations::in_memory();

    let p = to_confirm(send_to(&r, &source_path, &destinations, None).await);
    assert_eq!(p.who, r.public);
    assert!(!p.changed);
    assert!(r.untouched(), "the unconfirmed destination received an offer");

    let other = Identity::generate("Other").public().safety_number();
    to_confirm(send_to(&r, &source_path, &destinations, Some(&other)).await);
    assert!(r.untouched());

    let number = r.public.safety_number();
    assert_eq!(send_to(&r, &source_path, &destinations, Some(&number)).await.unwrap(), send::Outcome::Sent);
    assert_eq!(send_to(&r, &source_path, &destinations, None).await.unwrap(), send::Outcome::Sent);
}

#[tokio::test(flavor = "multi_thread")]
async fn another_device_with_the_same_name_does_not_inherit_the_confirmation() {
    let genuine = Receiver::new("genuine", "PC").await;
    let source_path = genuine.root.join("source.bin");
    std::fs::write(&source_path, [6u8; 1000]).unwrap();
    let destinations = Destinations::in_memory();
    let number = genuine.public.safety_number();
    send_to(&genuine, &source_path, &destinations, Some(&number)).await.unwrap();

    let impostor = Receiver::new("impostor", "PC").await;
    let p = to_confirm(send_to(&impostor, &source_path, &destinations, None).await);
    assert!(p.changed);
    assert!(impostor.untouched(), "the impostor received an offer");
    to_confirm(send_to(&impostor, &source_path, &destinations, Some(&number)).await);
    assert!(impostor.untouched());
}

struct Counted(PathBuf, Arc<std::sync::atomic::AtomicUsize>);

impl pombo_correio_net::Source for Counted {
    fn name(&self) -> String {
        "contada.bin".into()
    }
    fn open(&self) -> std::io::Result<std::fs::File> {
        self.1.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::fs::File::open(&self.0)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_file_is_only_read_after_the_destination_passes() {
    let r = Receiver::new("reading", "Tablet").await;
    let source_path = r.root.join("source.bin");
    std::fs::write(&source_path, [7u8; 1000]).unwrap();
    let openings: Arc<std::sync::atomic::AtomicUsize> = Default::default();
    let destinations = Destinations::in_memory();
    let outgoing = common::send_source_patiently(
        &Identity::generate("sender"),
        &Counted(source_path, openings.clone()),
        ([127, 0, 0, 1], r.port).into(),
        pombo_correio_net::silence(),
        no_cancellation(),
        &Metrics::off(),
        0,
        &|who| destinations.verify(who, None),
    )
    .await;
    to_confirm(outgoing);
    assert_eq!(openings.load(std::sync::atomic::Ordering::Relaxed), 0);
}
