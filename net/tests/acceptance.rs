#![allow(clippy::disallowed_methods, reason = "tests read back the files they wrote themselves")]

mod common;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use pombo_correio_core::identity::{Identity, PublicIdentity};
use pombo_correio_net::{
    Event, Metrics,
    trusted::Trusted,
    send::{self, NotYetAccepted},
    receive, no_cancellation,
};

struct Receiver {
    root: PathBuf,
    port: u16,
    trusted: Arc<Trusted>,
    events: Arc<common::Events>,
}

impl Drop for Receiver {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Receiver {
    async fn new(name: &str) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("aceitacao-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let trusted = Arc::new(Trusted::load(root.join("trusted.json")));
        let decide = trusted.clone();
        let events = common::Events::new();
        tokio::spawn(receive::serve(
            Identity::generate("receiver"),
            root.join("received"),
            Arc::new(move |who| decide.item(who)),
            0,
            events.listener(),
            Default::default(),
            Metrics::off(),
        ));
        let port = events.port().await;
        Self { root, port, trusted, events }
    }

    fn requests(&self) -> Vec<(PublicIdentity, String, u64)> {
        self.events
            .all()
            .into_iter()
            .filter_map(|e| match e {
                Event::NotYetAccepted { from, file, size } => Some((from, file, size)),
                _ => None,
            })
            .collect()
    }

    fn offers(&self) -> Vec<Option<String>> {
        self.events
            .all()
            .into_iter()
            .filter_map(|e| match e {
                Event::Offer { previous_name, .. } => Some(previous_name),
                _ => None,
            })
            .collect()
    }
}

async fn send_from(me: &Identity, r: &Receiver, source_path: &Path) -> anyhow::Result<send::Outcome> {
    common::send_patiently(
        me,
        source_path,
        ([127, 0, 0, 1], r.port).into(),
        pombo_correio_net::silence(),
        no_cancellation(),
        &Metrics::off(),
        0,
        &|_| Ok(()),
    )
    .await
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_is_rejected_until_accepted() {
    let r = Receiver::new("new").await;
    let source_path = r.root.join("photo.jpg");
    std::fs::create_dir_all(&r.root).unwrap();
    std::fs::write(&source_path, [3u8; 1234]).unwrap();
    let phone = Identity::generate("Phone");

    let error = send_from(&phone, &r, &source_path).await.expect_err("should have been refused");
    assert!(error.downcast_ref::<NotYetAccepted>().is_some(), "was not rejected as awaiting acceptance: {error:#}");
    assert_eq!(r.requests(), [(phone.public(), "photo.jpg".to_string(), 1234)]);
    assert!(r.offers().is_empty());
    assert!(!r.root.join("received/photo.jpg").exists());
    assert!(std::fs::read_dir(r.root.join("received")).unwrap().next().is_none(), "a partial file was left");

    r.trusted.accept(&phone.public()).unwrap();
    assert_eq!(send_from(&phone, &r, &source_path).await.unwrap(), send::Outcome::Sent);
    assert_eq!(std::fs::read(r.root.join("received/photo.jpg")).unwrap(), [3u8; 1234]);

    let impostor = Identity::generate("Phone");
    let error = send_from(&impostor, &r, &source_path).await.expect_err("the impostor got through");
    assert!(error.downcast_ref::<NotYetAccepted>().is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn trusted_device_that_renames_passes_and_tells_its_old_name() {
    let r = Receiver::new("name").await;
    std::fs::create_dir_all(&r.root).unwrap();
    let mut before = Identity::generate("x");
    before.label = "Laptop".into();
    r.trusted.accept(&before.public()).unwrap();

    for (n, name) in ["Laptop", "Living room laptop"].iter().enumerate() {
        let source_path = r.root.join(format!("f{n}.bin"));
        std::fs::write(&source_path, [u8::try_from(n).unwrap(); 100]).unwrap();
        let mut me = before.clone();
        me.label = name.to_string();
        send_from(&me, &r, &source_path).await.unwrap();
    }
    assert_eq!(r.offers(), [None, Some("Laptop".to_string())]);
}

#[tokio::test(flavor = "multi_thread")]
async fn too_many_rejections_from_one_address_wait() {
    let r = Receiver::new("limit").await;
    let source_path = r.root.join("x.bin");
    std::fs::create_dir_all(&r.root).unwrap();
    std::fs::write(&source_path, [1u8; 10]).unwrap();
    let accepted = Identity::generate("Accepted");
    r.trusted.accept(&accepted.public()).unwrap();
    for _ in 0..3 {
        assert_eq!(send_from(&accepted, &r, &source_path).await.unwrap(), send::Outcome::Sent);
    }
    let stranger = Identity::generate("Stranger");
    for _ in 0..10 {
        let error = send_from(&stranger, &r, &source_path).await.unwrap_err();
        assert!(error.downcast_ref::<NotYetAccepted>().is_some(), "{error:#}");
    }
    let error = send_from(&stranger, &r, &source_path).await.unwrap_err();
    assert!(error.downcast_ref::<NotYetAccepted>().is_none(), "did not wait: {error:#}");
    assert!(format!("{error:#}").contains("busy"), "{error:#}");
    assert_eq!(r.requests().len(), 10, "the 11th did not reach the window");
}
