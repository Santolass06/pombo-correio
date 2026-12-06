//! Acceptance on reception: a device only delivers files after the receiver
//! accepts it. On loopback.
#![allow(clippy::disallowed_methods)]

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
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
    events: Arc<Mutex<Vec<Event>>>,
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
        let events: Arc<Mutex<Vec<Event>>> = Default::default();
        let guard = events.clone();
        let port = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        tokio::spawn(receive::serve(
            Identity::generate("recetor"),
            root.join("received"),
            Arc::new(move |who| decide.item(who)),
            port,
            Arc::new(move |e| guard.lock().unwrap().push(e)),
            Default::default(),
            Metrics::off(),
        ));
        for _ in 0..100 {
            if events.lock().unwrap().iter().any(|e| matches!(e, Event::Listening { .. })) {
                return Self { root, port, trusted, events };
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the receiver did not start");
    }

    fn requests(&self) -> Vec<(PublicIdentity, String, u64)> {
        let events = self.events.lock().unwrap();
        events
            .iter()
            .filter_map(|e| match e {
                Event::NotYetAccepted { from, file, size } => Some((from.clone(), file.clone(), *size)),
                _ => None,
            })
            .collect()
    }

    fn offers(&self) -> Vec<Option<String>> {
        let events = self.events.lock().unwrap();
        events
            .iter()
            .filter_map(|e| match e {
                Event::Offer { previous_name, .. } => Some(previous_name.clone()),
                _ => None,
            })
            .collect()
    }
}

async fn send_from(me: &Identity, r: &Receiver, source_path: &Path) -> anyhow::Result<send::Outcome> {
    send::send(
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
    let r = Receiver::new("novo").await;
    let source_path = r.root.join("foto.jpg");
    std::fs::create_dir_all(&r.root).unwrap();
    std::fs::write(&source_path, [3u8; 1234]).unwrap();
    let phone = Identity::generate("Telemóvel");

    let error = send_from(&phone, &r, &source_path).await.expect_err("devia ser recusado");
    assert!(error.downcast_ref::<NotYetAccepted>().is_some(), "was not rejected as awaiting acceptance: {error:#}");
    // The receiver sees the request, with the file, and nothing was left on
    // disk.
    assert_eq!(r.requests(), [(phone.public(), "foto.jpg".to_string(), 1234)]);
    assert!(r.offers().is_empty());
    assert!(!r.root.join("received/foto.jpg").exists());
    assert!(std::fs::read_dir(r.root.join("received")).unwrap().next().is_none(), "a partial file was left");

    // Accepted, the retry passes.
    r.trusted.accept(&phone.public()).unwrap();
    assert_eq!(send_from(&phone, &r, &source_path).await.unwrap(), send::Outcome::Sent);
    assert_eq!(std::fs::read(r.root.join("received/foto.jpg")).unwrap(), [3u8; 1234]);

    // Another device with the same name does not inherit the acceptance.
    let impostor = Identity::generate("Telemóvel");
    let error = send_from(&impostor, &r, &source_path).await.expect_err("o impostor passou");
    assert!(error.downcast_ref::<NotYetAccepted>().is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn trusted_device_that_renames_passes_and_tells_its_old_name() {
    let r = Receiver::new("nome").await;
    std::fs::create_dir_all(&r.root).unwrap();
    let mut before = Identity::generate("x");
    before.label = "Portátil".into();
    r.trusted.accept(&before.public()).unwrap();

    for (n, name) in ["Portátil", "Portátil da sala"].iter().enumerate() {
        let source_path = r.root.join(format!("f{n}.bin"));
        std::fs::write(&source_path, [n as u8; 100]).unwrap();
        let mut me = before.clone();
        me.label = name.to_string();
        send_from(&me, &r, &source_path).await.unwrap();
    }
    assert_eq!(r.offers(), [None, Some("Portátil".to_string())]);
}

/// Per-address limit: ten rejections in a row and the next request gets
/// "full" on entry, without a new card; an accepted offer spends nothing.
#[tokio::test(flavor = "multi_thread")]
async fn too_many_rejections_from_one_address_wait() {
    let r = Receiver::new("limite").await;
    let source_path = r.root.join("x.bin");
    std::fs::create_dir_all(&r.root).unwrap();
    std::fs::write(&source_path, [1u8; 10]).unwrap();
    let accepted = Identity::generate("Aceite");
    r.trusted.accept(&accepted.public()).unwrap();
    for _ in 0..3 {
        assert_eq!(send_from(&accepted, &r, &source_path).await.unwrap(), send::Outcome::Sent);
    }
    let stranger = Identity::generate("Estranho");
    for _ in 0..10 {
        let error = send_from(&stranger, &r, &source_path).await.unwrap_err();
        assert!(error.downcast_ref::<NotYetAccepted>().is_some(), "{error:#}");
    }
    let error = send_from(&stranger, &r, &source_path).await.unwrap_err();
    assert!(error.downcast_ref::<NotYetAccepted>().is_none(), "did not wait: {error:#}");
    assert!(format!("{error:#}").contains("ocupado"), "{error:#}");
    assert_eq!(r.requests().len(), 10, "the 11th did not reach the window");
}
