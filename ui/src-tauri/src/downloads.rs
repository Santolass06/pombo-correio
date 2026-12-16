use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use pombo_correio_core::{chunk::Manifest, regular};
use pombo_correio_net::receive::Moved;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_android_fs::{AndroidFsExt, FsUri, PublicGeneralPurposeDir};

use crate::{CHANNEL, RECEPTION_PREFIX, ToInterface};

const DELIVERIES_REMEMBERED: usize = 1000;
const RECORD_LIMIT: u64 = 4 << 20;

#[derive(Clone, Serialize, Deserialize)]
struct Delivered {
    id: String,
    uri: FsUri,
    name: String,
}

#[derive(Clone)]
pub(crate) struct Downloads {
    record: PathBuf,
    latest_last: Arc<Mutex<Vec<Delivered>>>,
}

impl Downloads {
    pub(crate) fn load(record: PathBuf) -> Self {
        let saved = regular::read_text(&record, RECORD_LIMIT).ok().and_then(|t| serde_json::from_str(&t).ok());
        Self { record, latest_last: Arc::new(Mutex::new(saved.unwrap_or_default())) }
    }

    fn known(&self, id: &str) -> Option<Delivered> {
        self.latest_last.lock().unwrap().iter().rfind(|d| d.id == id).cloned()
    }

    pub(crate) fn find(&self, app: &AppHandle, id: &str) -> Option<Moved> {
        let Delivered { uri, name, .. } = self.known(id)?;
        let file = app.android_fs().open_file_readable(&uri).ok()?;
        Some(Moved { path: shown(&name), file })
    }

    fn deliver(&self, app: &AppHandle, id: &str, path: &Path) -> anyhow::Result<Delivered> {
        let mut deliveries = self.latest_last.lock().unwrap();
        if std::fs::symlink_metadata(path).is_err()
            && let Some(earlier) = deliveries.iter().rfind(|d| d.id == id)
        {
            return Ok(earlier.clone());
        }
        let (uri, name) = copy_to_downloads(app, path)?;
        let delivered = Delivered { id: id.into(), uri, name };
        deliveries.retain(|d| d.id != id);
        deliveries.push(delivered.clone());
        let excess = deliveries.len().saturating_sub(DELIVERIES_REMEMBERED);
        deliveries.drain(..excess);
        regular::write_whole(&self.record, &serde_json::to_vec(&*deliveries)?)?;
        std::fs::remove_file(path)?;
        Ok(delivered)
    }

    pub(crate) fn open(&self, app: &AppHandle, key: &str) -> Result<(), String> {
        let delivered = key.strip_prefix(RECEPTION_PREFIX).and_then(|id| self.known(id));
        let uri = delivered.ok_or("this file is no longer in the list")?.uri;
        app.android_fs().opener().open_file(&uri).map_err(|e| e.to_string())
    }
}

fn shown(name: &str) -> PathBuf {
    Path::new("Downloads").join(name)
}

fn copy_to_downloads(app: &AppHandle, path: &Path) -> anyhow::Result<(FsUri, String)> {
    let afs = app.android_fs();
    let mut source = regular::open(path)?;
    let size = source.metadata()?.len();
    let name = path.file_name().unwrap_or_default();
    let uri = afs.public_storage().create_new_file_with_pending(None, PublicGeneralPurposeDir::Download, name, None)?;
    let mut fill = || -> anyhow::Result<String> {
        let mut target = afs.open_file_writable(&uri)?;
        let copied = std::io::copy(&mut source, &mut target)?;
        anyhow::ensure!(copied == size, "{copied} of {size} bytes were copied");
        if let Ok(when) = source.metadata().and_then(|m| m.modified()) {
            let _ = target.set_modified(when);
        }
        target.sync_all()?;
        drop(target);
        afs.public_storage().set_pending(&uri, false)?;
        Ok(afs.get_name(&uri)?)
    };
    match fill() {
        Ok(name) => Ok((uri, name)),
        Err(e) => {
            let _ = afs.remove_file(&uri);
            Err(e)
        }
    }
}

pub(crate) fn hand_over(app: &AppHandle, id: String, path: PathBuf) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let key = format!("{RECEPTION_PREFIX}{id}");
        let downloads = app.state::<Downloads>().inner().clone();
        let (path, can_open) = match downloads.deliver(&app, &id, &path) {
            Ok(Delivered { name, .. }) => (shown(&name).display().to_string(), true),
            Err(e) => {
                let _ = app.emit(CHANNEL, not_delivered(&e));
                (path.display().to_string(), false)
            }
        };
        let _ = app.emit(CHANNEL, ToInterface::Received { key, path, can_open });
    });
}

fn id_of(path: &Path) -> anyhow::Result<String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let file = regular::open(path)?;
    let size = file.metadata()?.len();
    Ok(hex::encode(Manifest::from_reader(name, size, file)?.root))
}

fn not_delivered(e: &anyhow::Error) -> ToInterface {
    ToInterface::Alert {
        text: format!("The file arrived whole but could not be put in Downloads: {e:#}. The app keeps it and tries again when it opens."),
    }
}

pub(crate) fn deliver_what_was_left(app: &AppHandle, received: PathBuf) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        if !app.android_fs().public_storage().request_permission().unwrap_or(false) {
            return;
        }
        let downloads = app.state::<Downloads>().inner().clone();
        for path in pombo_correio_net::receive::finished_files(&received) {
            let delivered = id_of(&path).and_then(|id| downloads.deliver(&app, &id, &path));
            if let Err(e) = delivered {
                let _ = app.emit(CHANNEL, not_delivered(&e));
            }
        }
    });
}
