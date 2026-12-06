//! Confirmed destination: the sender only encrypts for a destination whose
//! safety number was compared. On loopback.
#![allow(clippy::disallowed_methods)]

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use pombo_correio_core::identity::{Identity, PublicIdentity};
use pombo_correio_net::{
    Event, Metrics,
    destinations::{Destinations, ToConfirm},
    send, receive, no_cancellation,
};

/// Transfer tests are not about acceptance: everyone is accepted.
fn accept_all() -> receive::Gatekeeper {
    Arc::new(|_| Ok(pombo_correio_net::trusted::Admission::Acceptance { previous_name: None }))
}

struct Receiver {
    root: PathBuf,
    port: u16,
    public: PublicIdentity,
    events: Arc<Mutex<Vec<Event>>>,
}

impl Drop for Receiver {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Receiver {
    async fn new(name: &str, label: &str) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("destino-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("received")).unwrap();
        let me = Identity::generate(label);
        let public = me.public();
        let events: Arc<Mutex<Vec<Event>>> = Default::default();
        let guard = events.clone();
        let port = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap().local_addr().unwrap().port();
        tokio::spawn(receive::serve(
            me,
            root.join("received"),
            accept_all(),
            port,
            Arc::new(move |e| guard.lock().unwrap().push(e)),
            Default::default(),
            Metrics::off(),
        ));
        for _ in 0..100 {
            if events.lock().unwrap().iter().any(|e| matches!(e, Event::Listening { .. })) {
                return Self { root, port, public, events };
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the receiver did not start");
    }

    /// It saw no offer and stored nothing.
    fn untouched(&self) -> bool {
        !self.events.lock().unwrap().iter().any(|e| matches!(e, Event::Offer { .. }))
            && std::fs::read_dir(self.root.join("received")).unwrap().next().is_none()
    }
}

async fn send_to(r: &Receiver, source_path: &Path, destinations: &Destinations, confirm: Option<&str>) -> anyhow::Result<send::Outcome> {
    send::send(
        &Identity::generate("emissor"),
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
    r.expect_err("devia parar antes de enviar").downcast::<ToConfirm>().expect("should ask for confirmation")
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_destination_receives_nothing_until_confirmed() {
    let r = Receiver::new("novo", "Tablet").await;
    let source_path = r.root.join("origem.bin");
    std::fs::write(&source_path, [5u8; 1000]).unwrap();
    let destinations = Destinations::in_memory();

    let p = to_confirm(send_to(&r, &source_path, &destinations, None).await);
    assert_eq!(p.who, r.public);
    assert!(!p.changed);
    assert!(r.untouched(), "the unconfirmed destination received an offer");

    // With another device's number it stays stopped.
    let other = Identity::generate("Outro").public().safety_number();
    to_confirm(send_to(&r, &source_path, &destinations, Some(&other)).await);
    assert!(r.untouched());

    // With its number, it sends; from then on it no longer asks.
    let number = r.public.safety_number();
    assert_eq!(send_to(&r, &source_path, &destinations, Some(&number)).await.unwrap(), send::Outcome::Sent);
    assert_eq!(send_to(&r, &source_path, &destinations, None).await.unwrap(), send::Outcome::Sent);
}

#[tokio::test(flavor = "multi_thread")]
async fn another_device_with_the_same_name_does_not_inherit_the_confirmation() {
    let genuine = Receiver::new("verdadeiro", "PC").await;
    let source_path = genuine.root.join("origem.bin");
    std::fs::write(&source_path, [6u8; 1000]).unwrap();
    let destinations = Destinations::in_memory();
    let number = genuine.public.safety_number();
    send_to(&genuine, &source_path, &destinations, Some(&number)).await.unwrap();

    // An impostor with the same name, or the app reinstalled: a warning, and
    // nothing goes out.
    let impostor = Receiver::new("impostor", "PC").await;
    let p = to_confirm(send_to(&impostor, &source_path, &destinations, None).await);
    assert!(p.changed);
    assert!(impostor.untouched(), "the impostor received an offer");
    // Not even with the genuine one's number, which is what someone distracted
    // would repeat.
    to_confirm(send_to(&impostor, &source_path, &destinations, Some(&number)).await);
    assert!(impostor.untouched());
}

/// Counts how many times the file was opened.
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
    let r = Receiver::new("leitura", "Tablet").await;
    let source_path = r.root.join("origem.bin");
    std::fs::write(&source_path, [7u8; 1000]).unwrap();
    let openings: Arc<std::sync::atomic::AtomicUsize> = Default::default();
    let destinations = Destinations::in_memory();
    let outgoing = send::send_source(
        &Identity::generate("emissor"),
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
    // For a large file, reading it first delayed the confirmation card.
    assert_eq!(openings.load(std::sync::atomic::Ordering::Relaxed), 0);
}
