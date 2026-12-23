#![allow(clippy::disallowed_methods, reason = "tests read back the files they wrote themselves")]

mod common;
use std::{path::PathBuf, sync::Arc};

use pombo_correio_core::identity::Identity;
use pombo_correio_net::{
    Cancel, Event, Metrics,
    asks::{Answer, Ask, Asks},
    protocol::Rejection,
    receive,
    send::Outcome,
    texts,
};

struct Home {
    root: PathBuf,
    address: std::net::SocketAddr,
    asks: Arc<Asks>,
    events: Arc<common::Events>,
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Home {
    async fn new(name: &str) -> Self {
        let root = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("asking-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("received")).unwrap();
        std::fs::write(root.join("photo.jpg"), vec![7u8; 700_000]).unwrap();
        let (asks, events) = (Asks::unless(Arc::new(|_| false)), common::Events::new());
        tokio::spawn(receive::serve(
            Identity::generate("receiver"),
            receive::Destination::from(root.join("received")).asking_first(asks.clone()),
            Arc::new(|_| Ok(pombo_correio_net::trusted::Admission::Acceptance { previous_name: None })),
            0,
            events.listener(),
            Default::default(),
            Metrics::off(),
        ));
        let address = ([127, 0, 0, 1], events.port().await).into();
        Self { root, address, asks, events }
    }

    fn sending(&self, cancel: Cancel) -> (Arc<common::Events>, tokio::task::JoinHandle<anyhow::Result<Outcome>>) {
        let seen = common::Events::new();
        let (listener, file, address) = (seen.listener(), self.root.join("photo.jpg"), self.address);
        let task = tokio::spawn(async move {
            let me = Identity::generate("sender");
            common::send_patiently(&me, &file, address, listener, cancel, &Metrics::off(), 0, &|_| Ok(())).await
        });
        (seen, task)
    }

    async fn asked(&self) -> Ask {
        self.events
            .until("the question", |seen| seen.iter().find_map(|e| if let Event::Asked(ask) = e { Some(ask.clone()) } else { None }))
            .await
    }

    fn received(&self) -> Vec<PathBuf> {
        std::fs::read_dir(self.root.join("received")).unwrap().flatten().map(|e| e.path()).collect()
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_written_before_the_yes_and_then_the_file_arrives_by_itself() {
    let home = Home::new("yes").await;
    let (sender, sending) = home.sending(Cancel::default());
    let ask = home.asked().await;
    assert_eq!((ask.file.as_str(), ask.size, ask.from.label.as_str()), ("photo.jpg", 700_000, "sender"));
    assert_eq!(home.asks.pending().len(), 1);
    sender.until_any("the sender to know it waits", |e| matches!(e, Event::AwaitingAnswer { .. })).await;
    common::nothing_within(std::time::Duration::from_millis(300)).await;
    assert!(home.received().is_empty() && !sending.is_finished());
    assert_eq!(sender.all().iter().filter(|e| matches!(e, Event::AwaitingAnswer { .. })).count(), 1, "the sender offers it over and over instead of waiting");

    assert!(home.asks.answer(&ask.id, Answer::Yes));
    assert_eq!(sending.await.unwrap().unwrap(), Outcome::Sent);
    let received = home.received();
    assert_eq!(received.len(), 1);
    assert_eq!(std::fs::read(&received[0]).unwrap(), vec![7u8; 700_000]);
    home.events.until_any("the card to go", |e| matches!(e, Event::AskEnded { id } if *id == ask.id)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_no_reaches_the_sender_and_nothing_was_sent() {
    let home = Home::new("no").await;
    let (_, sending) = home.sending(Cancel::default());
    let ask = home.asked().await;
    home.asks.answer(&ask.id, Answer::No);
    assert_eq!(sending.await.unwrap().unwrap_err().to_string(), texts::for_sender(Rejection::Declined));
    assert!(home.received().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn giving_up_while_waiting_for_the_answer_ends_the_send() {
    let home = Home::new("cancelled").await;
    let cancel = Cancel::default();
    let (sender, sending) = home.sending(cancel.clone());
    home.asked().await;
    cancel.cancel();
    assert_eq!(sending.await.unwrap().unwrap(), Outcome::Cancelled);
    assert!(sender.any(|e| matches!(e, Event::Cancelled { .. })) && home.received().is_empty());
}
