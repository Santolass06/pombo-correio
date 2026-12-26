use std::{
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use axum::body::Body;
use futures_util::StreamExt;
use pombo_correio_net::{protocol::Rejection, receive::{Rejected, rejection}, relayed::Shape};
use tokio::{
    io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt},
    sync::watch,
};

const READ_AT_ONCE: u64 = 1 << 20;

pub(crate) struct Kept {
    synced: watch::Sender<u64>,
    writing: tokio::sync::Mutex<()>,
    writers: watch::Sender<u64>,
    open: AtomicBool,
}

#[derive(Clone, Copy)]
pub(crate) struct Pace {
    pub hold: Duration,
    pub sync_every: u64,
}

impl Kept {
    pub(crate) fn new(on_disk: u64, open: bool) -> Arc<Self> {
        Arc::new(Self { synced: watch::Sender::new(on_disk), writing: Default::default(), writers: watch::Sender::new(0), open: AtomicBool::new(open) })
    }

    pub(crate) fn close(&self) {
        self.open.store(false, Ordering::SeqCst);
        self.synced.send_modify(|_| {});
    }

    pub(crate) fn whole(&self, shape: Shape) -> u32 {
        shape.whole_chunks_in(*self.synced.borrow())
    }

    pub(crate) async fn append(&self, path: &Path, shape: Shape, from: u32, pace: Pace, body: Body) -> Result<(), Rejected> {
        self.writers.send_modify(|n| *n = n.wrapping_add(1));
        let mine = *self.writers.borrow();
        let mut newer = self.writers.subscribe();
        let _turn = self.writing.lock().await;
        if *self.writers.borrow() != mine {
            return Err(rejection(Rejection::Busy));
        }
        if !self.open.load(Ordering::SeqCst) {
            return Err(rejection(Rejection::Unknown));
        }
        if from != self.whole(shape) {
            return Err(rejection(Rejection::OutOfOrder));
        }
        let start = shape.offset_of(from);
        let saved = |_: std::io::Error| rejection(Rejection::NotSaved);
        let mut file = tokio::fs::OpenOptions::new().write(true).open(path).await.map_err(saved)?;
        file.set_len(start).await.map_err(saved)?;
        file.seek(std::io::SeekFrom::Start(start)).await.map_err(saved)?;
        self.synced.send_replace(start);

        let mut at = start;
        let mut since_sync = 0u64;
        let mut last_sync = std::time::Instant::now();
        let mut body = body.into_data_stream();
        let mut ended = None;
        newer.borrow_and_update();
        loop {
            let piece = tokio::select! {
                piece = body.next() => piece,
                _ = newer.changed() => {
                    ended = Some(Rejection::Dropped);
                    break;
                }
            };
            let Some(piece) = piece else { break };
            let Ok(piece) = piece else {
                ended = Some(Rejection::Dropped);
                break;
            };
            let len = piece.len() as u64;
            if at.saturating_add(len) > shape.sealed_len {
                ended = Some(Rejection::Mismatch);
                break;
            }
            file.write_all(&piece).await.map_err(saved)?;
            at += len;
            since_sync += len;
            if since_sync >= pace.sync_every || last_sync.elapsed() >= pace.hold / 4 {
                file.sync_data().await.map_err(saved)?;
                self.synced.send_replace(at);
                since_sync = 0;
                last_sync = std::time::Instant::now();
            }
            if !self.open.load(Ordering::SeqCst) {
                ended = Some(Rejection::Cancelled);
                break;
            }
        }
        file.sync_data().await.map_err(saved)?;
        self.synced.send_replace(at);
        ended.map_or(Ok(()), |code| Err(rejection(code)))
    }

    pub(crate) async fn read(
        self: Arc<Self>,
        path: &Path,
        shape: Shape,
        from: u32,
        hold: Duration,
        mut may_serve: impl FnMut(u64) -> bool + Send + 'static,
    ) -> Result<Body, Rejected> {
        if shape.total().is_none_or(|total| from > total) {
            return Err(rejection(Rejection::OutOfOrder));
        }
        let mut file = tokio::fs::File::open(path).await.map_err(|_| rejection(Rejection::Unknown))?;
        let mut at = shape.offset_of(from);
        file.seek(std::io::SeekFrom::Start(at)).await.map_err(|_| rejection(Rejection::Internal))?;
        let mut synced = self.synced.subscribe();
        let stream = async_stream::try_stream! {
            loop {
                let ready = shape.offset_of(shape.whole_chunks_in(*synced.borrow_and_update()));
                if at < ready {
                    let want = (ready - at).min(READ_AT_ONCE);
                    if !may_serve(want) {
                        break;
                    }
                    let mut buf = vec![0u8; usize::try_from(want).expect("at most a mebibyte")];
                    file.read_exact(&mut buf).await?;
                    at += want;
                    yield bytes::Bytes::from(buf);
                    continue;
                }
                if at >= shape.sealed_len || !self.open.load(Ordering::SeqCst) {
                    break;
                }
                match tokio::time::timeout(hold, synced.changed()).await {
                    Ok(Ok(())) => {}
                    _ => break,
                }
            }
        };
        Ok(Body::from_stream(stream.map(|r: std::io::Result<bytes::Bytes>| r)))
    }
}
