use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use pombo_correio_core::{chunk::Manifest, regular};
use pombo_correio_net::{receive::Moved, settings::Folder};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_android_fs::{AndroidFsExt, FsUri, PublicGeneralPurposeDir};

use crate::service_copies::{Request, ServiceCopies};
use crate::{CHANNEL, RECEPTION_PREFIX, ToInterface};

const DELIVERIES_REMEMBERED: usize = 1000;
const RECORD_LIMIT: u64 = 4 << 20;

#[derive(Clone, Serialize, Deserialize)]
struct Delivered {
    id: String,
    uri: FsUri,
    name: String,
    #[serde(default)]
    folder: Option<String>,
}

impl Delivered {
    fn shown(&self) -> PathBuf {
        Path::new(self.folder.as_deref().unwrap_or("Downloads")).join(&self.name)
    }

    fn in_shared_downloads(&self) -> Option<PathBuf> {
        let storage = std::env::var_os("EXTERNAL_STORAGE").filter(|_| self.folder.is_none())?;
        Some(Path::new(&storage).join("Download").join(&self.name))
    }
}

#[derive(Clone)]
pub(crate) struct Downloads {
    record: PathBuf,
    latest_last: Arc<Mutex<Vec<Delivered>>>,
    service: ServiceCopies,
}

impl Downloads {
    pub(crate) fn load(record: PathBuf, service: ServiceCopies) -> Self {
        let saved = regular::read_text(&record, RECORD_LIMIT).ok().and_then(|t| serde_json::from_str(&t).ok());
        Self { record, latest_last: Arc::new(Mutex::new(saved.unwrap_or_default())), service }
    }

    fn known(&self, id: &str) -> Option<Delivered> {
        self.latest_last.lock().unwrap().iter().rfind(|d| d.id == id).cloned()
    }

    pub(crate) fn find(&self, app: &AppHandle, id: &str) -> Option<Moved> {
        let delivered = self.known(id)?;
        let file = if app.webview_windows().is_empty() {
            regular::open(&delivered.in_shared_downloads()?).ok()?
        } else {
            app.android_fs().open_file_readable(&delivered.uri).ok()?
        };
        Some(Moved { path: delivered.shown(), file })
    }

    fn deliver(&self, app: &AppHandle, id: &str, path: &Path) -> anyhow::Result<Delivered> {
        let mut deliveries = self.latest_last.lock().unwrap();
        if std::fs::symlink_metadata(path).is_err()
            && let Some(earlier) = deliveries.iter().rfind(|d| d.id == id)
        {
            return Ok(earlier.clone());
        }
        let chosen = app.state::<crate::State>().settings.now().folder;
        let ((uri, name), folder) = if app.webview_windows().is_empty() {
            self.copy_by_the_service(id, path, chosen)?
        } else {
            let there = chosen.and_then(|folder| Some((copy_to_chosen(app, path, &folder).ok()?, Some(folder.name))));
            there.map_or_else(|| copy_to_downloads(app, path).map(|at| (at, None)), Ok)?
        };
        let delivered = Delivered { id: id.into(), uri, name, folder };
        deliveries.retain(|d| d.id != id);
        deliveries.push(delivered.clone());
        let excess = deliveries.len().saturating_sub(DELIVERIES_REMEMBERED);
        deliveries.drain(..excess);
        regular::write_whole(&self.record, &serde_json::to_vec(&*deliveries)?)?;
        std::fs::remove_file(path)?;
        Ok(delivered)
    }

    fn copy_by_the_service(&self, id: &str, path: &Path, chosen: Option<Folder>) -> anyhow::Result<((FsUri, String), Option<String>)> {
        let there = chosen.and_then(|folder| Some((serde_json::from_str::<FsUri>(&folder.place).ok()?, folder.name)));
        let request = Request { path: path.into(), folder: there.as_ref().map(|(at, _)| at.uri.clone()) };
        let copy = tauri::async_runtime::block_on(self.service.copy(id, &request))?;
        Ok(match there.filter(|_| copy.in_folder) {
            Some((at, name)) => ((FsUri { uri: copy.uri, ..at }, copy.name), Some(name)),
            None => ((FsUri::from_uri(copy.uri), copy.name), None),
        })
    }

    pub(crate) fn open(&self, app: &AppHandle, key: &str) -> Result<(), String> {
        let delivered = key.strip_prefix(RECEPTION_PREFIX).and_then(|id| self.known(id));
        let uri = delivered.ok_or("this file is no longer in the list")?.uri;
        app.android_fs().opener().open_file(&uri).map_err(|e| e.to_string())
    }
}

fn copy_to_chosen(app: &AppHandle, path: &Path, folder: &Folder) -> anyhow::Result<(FsUri, String)> {
    let folder: FsUri = serde_json::from_str(&folder.place)?;
    let uri = app.android_fs().create_new_file(&folder, path.file_name().unwrap_or_default(), None)?;
    fill(app, path, uri, false)
}

fn copy_to_downloads(app: &AppHandle, path: &Path) -> anyhow::Result<(FsUri, String)> {
    let name = path.file_name().unwrap_or_default();
    let uri = app.android_fs().public_storage().create_new_file_with_pending(None, PublicGeneralPurposeDir::Download, name, None)?;
    fill(app, path, uri, true)
}

fn fill(app: &AppHandle, path: &Path, uri: FsUri, pending: bool) -> anyhow::Result<(FsUri, String)> {
    let afs = app.android_fs();
    let mut source = regular::open(path)?;
    let size = source.metadata()?.len();
    let mut fill = || -> anyhow::Result<String> {
        let mut target = afs.open_file_writable(&uri)?;
        let copied = std::io::copy(&mut source, &mut target)?;
        anyhow::ensure!(copied == size, "{copied} of {size} bytes were copied");
        if let Ok(when) = source.metadata().and_then(|m| m.modified()) {
            let _ = target.set_modified(when);
        }
        target.sync_all()?;
        drop(target);
        if pending {
            afs.public_storage().set_pending(&uri, false)?;
        }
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
            Ok(delivered) => (delivered.shown().display().to_string(), true),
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
