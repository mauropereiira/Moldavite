//! Optional iCloud storage, separate from the device's local Forge root.
//!
//! The metadata snapshot (`ITEMS`) is the only record of notes whose contents are
//! still in iCloud: their names are listed and reserved, reads of them answer
//! `NOT_DOWNLOADED` before any path check that would need the missing folder, and
//! nothing reads or writes their bytes until `download` has been asked for them.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use tauri::AppHandle;
#[cfg(any(target_os = "macos", target_os = "ios"))]
use tauri::{Emitter, Manager};

#[cfg(not(target_os = "ios"))]
#[path = "../plugins/tauri-plugin-icloud/src/models.rs"]
mod models;
#[cfg(any(target_os = "macos", target_os = "ios", test))]
use models::{ChangeKind, CloudChange};
use models::{CloudItem, DownloadState};
#[cfg(target_os = "ios")]
use tauri_plugin_icloud::models;

#[cfg(target_os = "macos")]
use crate::file_coordination as native;
#[cfg(target_os = "ios")]
use tauri_plugin_icloud::coordination as native;

pub(crate) const FORGE_ID: &str = "icloud://moldavite";
/// The frontend recognises this exact text (`NOT_DOWNLOADED_MESSAGE` in
/// `src/lib/cloudNotes.ts`), and the native layer returns it too.
pub(crate) const NOT_DOWNLOADED: &str =
    "This note is in iCloud and hasn't downloaded to this device yet.";
static APP: OnceLock<AppHandle> = OnceLock::new();
static ITEMS: Mutex<BTreeMap<String, CloudItem>> = Mutex::new(BTreeMap::new());

/// Whether the last connection attempt produced a readable root. A failed
/// attempt leaves the native query running, so its first pass can still arrive.
#[cfg_attr(not(any(target_os = "macos", target_os = "ios")), allow(dead_code))]
enum Readiness {
    Connecting,
    Ready,
    Failed(String),
}
static READINESS: Mutex<Readiness> = Mutex::new(Readiness::Connecting);

pub(crate) fn initialize(app: AppHandle) {
    let _ = APP.set(app);
}

pub(crate) fn root() -> Result<PathBuf, String> {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        native::cloud_root()
    }
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    Err("The iCloud Forge is available on Apple devices only".to_string())
}

/// The config's `active_synced_forge`, cached: name checks and scans ask on every
/// file. 0 is unknown, then 1 (local Forge) or 2 (synced). `write_config` updates it.
static ACTIVE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub(crate) fn remember_active(synced: bool) {
    ACTIVE.store(
        if synced { 2 } else { 1 },
        std::sync::atomic::Ordering::Relaxed,
    );
}

fn is_active() -> bool {
    match ACTIVE.load(std::sync::atomic::Ordering::Relaxed) {
        0 => {
            let synced = crate::persist::read_config().active_synced_forge;
            remember_active(synced);
            synced
        }
        state => state == 2,
    }
}

/// `ready`, `preparing` or `unavailable` (with the reason) for the synced Forge.
pub(crate) fn readiness() -> (&'static str, Option<String>) {
    if root().is_ok() {
        return ("ready", None);
    }
    match &*READINESS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
    {
        Readiness::Failed(message) => ("unavailable", Some(message.clone())),
        _ => ("preparing", None),
    }
}

/// Mark the root ready. Returns true when this ends a failed connection, so
/// the caller announces a root nothing else is going to announce.
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn become_ready() -> bool {
    let mut readiness = READINESS
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let late = matches!(*readiness, Readiness::Failed(_));
    *readiness = Readiness::Ready;
    late
}

/// Refresh the Forge the startup connection could not, and tell the frontend.
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn announce_late_ready(app: &AppHandle) {
    if !is_active() {
        return;
    }
    let (Ok(root), Some(recent), Some(index)) = (
        root(),
        app.try_state::<std::sync::Arc<crate::forge_watcher::RecentWrites>>(),
        app.try_state::<std::sync::Arc<crate::backlinks_index::BacklinksIndex>>(),
    ) else {
        return;
    };
    let (app, recent, index) = (app.clone(), recent.inner().clone(), index.inner().clone());
    tauri::async_runtime::spawn_blocking(move || {
        crate::commands::forges::refresh_active_forge(&app, recent, index, root);
        let _ = app.emit("icloud:ready", ());
    });
}

/// Metadata sends every item on every update, including upload progress. Only
/// these reach the frontend, which reloads the note list and reads notes on them.
#[cfg(any(target_os = "macos", target_os = "ios", test))]
#[derive(Debug, Default, PartialEq)]
struct ChangeEffects {
    /// A name was added or removed, or a note's contents arrived or left.
    refresh_list: bool,
    /// Paths whose local contents may differ from what the frontend last read.
    modified: Vec<String>,
    /// Download progress for items whose local-ness or error changed.
    updates: Vec<ItemUpdate>,
    /// Notes with unresolved iCloud conflict versions.
    conflicts: Vec<String>,
    /// Local notes iCloud now calls stale, whose newest version to request.
    downloads: Vec<String>,
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ItemUpdate {
    path: String,
    downloaded: bool,
    error: Option<String>,
}

fn state_is_local(state: DownloadState) -> bool {
    matches!(
        state,
        DownloadState::Local | DownloadState::Current | DownloadState::Downloaded
    )
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
fn is_note_item(path: &str) -> bool {
    let Some((category, relative)) = path.split_once('/') else {
        return false;
    };
    matches!(category, "notes" | "daily" | "weekly")
        && relative.ends_with(".md")
        && crate::validation::is_safe_existing_note_path(relative)
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
fn is_stale_note(item: &CloudItem) -> bool {
    item.download_state == DownloadState::Downloaded
        && !item.is_directory
        && is_note_item(&item.path)
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
fn stale_notes(items: &BTreeMap<String, CloudItem>) -> Vec<String> {
    items
        .values()
        .filter(|item| is_stale_note(item))
        .map(|item| item.path.clone())
        .collect()
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
fn apply_change(items: &mut BTreeMap<String, CloudItem>, change: &CloudChange) -> ChangeEffects {
    let mut effects = ChangeEffects::default();
    let conflicted =
        |item: &CloudItem| item.has_conflicts && !item.is_directory && is_note_item(&item.path);
    match change.kind {
        ChangeKind::Initial => {
            items.clear();
            for item in &change.items {
                items.insert(item.path.clone(), item.clone());
            }
            effects.refresh_list = true;
            effects.conflicts = items
                .values()
                .filter(|item| conflicted(item))
                .map(|item| item.path.clone())
                .collect();
            effects.downloads = stale_notes(items);
        }
        ChangeKind::AccountChanged => effects.refresh_list = true,
        ChangeKind::Changed => {
            for item in &change.items {
                let Some(previous) = items.insert(item.path.clone(), item.clone()) else {
                    effects.refresh_list = true;
                    // iOS has no file watcher: a note or locked copy that
                    // arrives with its bytes is announced here or never.
                    if !item.is_directory && state_is_local(item.download_state) {
                        effects.modified.push(item.path.clone());
                    }
                    if conflicted(item) {
                        effects.conflicts.push(item.path.clone());
                    }
                    continue;
                };
                let was_local = state_is_local(previous.download_state);
                let is_local = state_is_local(item.download_state);
                let update = ItemUpdate {
                    path: item.path.clone(),
                    downloaded: is_local,
                    error: item.error.clone(),
                };
                // The content date can move before the new bytes land, so the end
                // of a download (a state change, or is_downloading clearing) also
                // asks for a read. iOS has no file watcher to do it instead.
                let contents_may_differ = (item.modified.is_some()
                    && previous.modified != item.modified)
                    || previous.download_state != item.download_state
                    || (previous.is_downloading && !item.is_downloading);
                if is_stale_note(item) && previous.download_state != DownloadState::Downloaded {
                    effects.downloads.push(item.path.clone());
                }
                if was_local != is_local {
                    effects.refresh_list = true;
                    if is_local {
                        effects.modified.push(item.path.clone());
                    }
                    effects.updates.push(update);
                } else if is_local && contents_may_differ {
                    effects.modified.push(item.path.clone());
                } else if !is_local && previous.error != item.error {
                    effects.updates.push(update);
                }
                // A conflicted note that had no local bytes was skipped; resolve
                // it once its contents arrive.
                if conflicted(item) && (!previous.has_conflicts || (is_local && !was_local)) {
                    effects.conflicts.push(item.path.clone());
                }
            }
            for path in &change.removed {
                if items.remove(path).is_some() {
                    effects.refresh_list = true;
                    effects.modified.push(path.clone());
                }
            }
        }
    }
    effects
}

/// Size and modification time of a note's local bytes, read without
/// downloading anything.
#[cfg(any(target_os = "macos", target_os = "ios", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: Option<std::time::SystemTime>,
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn local_stamp(path: &Path) -> Option<Stamp> {
    let metadata = std::fs::symlink_metadata(path).ok()?;
    (metadata.is_file() && !is_dataless(&metadata)).then(|| Stamp {
        len: metadata.len(),
        modified: metadata.modified().ok(),
    })
}

/// Notes whose local bytes changed, or appeared after being seen absent, since
/// the last metadata update that listed them. iCloud can move the content date
/// or call a note current before the new bytes land, and the update in which
/// they land may change no metadata field the diff watches; iOS has no file
/// watcher to notice the write instead.
#[cfg(any(target_os = "macos", target_os = "ios", test))]
fn landed_bytes(
    stamps: &mut BTreeMap<String, Option<Stamp>>,
    change: &CloudChange,
    stamp_of: impl Fn(&str) -> Option<Stamp>,
) -> Vec<String> {
    let notes = change
        .items
        .iter()
        .filter(|item| !item.is_directory && is_note_item(&item.path));
    if change.kind != ChangeKind::Changed {
        stamps.clear();
        if change.kind == ChangeKind::Initial {
            for item in notes {
                stamps.insert(item.path.clone(), stamp_of(&item.path));
            }
        }
        return Vec::new();
    }
    for path in &change.removed {
        stamps.remove(path);
    }
    notes
        .filter_map(|item| {
            let now = stamp_of(&item.path);
            let previous = stamps.insert(item.path.clone(), now)?;
            (now.is_some() && previous != now).then(|| item.path.clone())
        })
        .collect()
}

/// iOS has no file watcher, so notes iCloud downloads, changes or removes reach
/// the search and backlinks indexes here, with a rebuild's guards: never a
/// symlink, an evicted file, or a plaintext note that a locked copy replaced.
/// Returns the notes semantic search must refresh.
#[cfg(any(target_os = "ios", test))]
pub(crate) fn index_cloud_changes(
    root: &Path,
    paths: &[String],
    backlinks: Option<crate::backlinks_index::ForgeBacklinks<'_>>,
) -> Vec<String> {
    let mut stale = Vec::new();
    for rel in paths {
        let rel = rel.strip_suffix(".locked").unwrap_or(rel);
        if !is_note_item(rel) {
            continue;
        }
        let path = root.join(rel);
        let body = (std::fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file())
            && crate::validation::validate_path_within_base(&path, root).is_ok()
            && has_local_bytes(&path)
            && !crate::commands::notes::has_locked_sibling(&path))
        .then(|| std::fs::read_to_string(&path).ok())
        .flatten()
        .map(|raw| crate::frontmatter::parse_note(&raw).body);
        if body.is_some() {
            crate::search_index::note_changed_in(rel, root.to_path_buf());
        } else {
            crate::search_index::note_removed_in(rel, root.to_path_buf());
        }
        if let Some(index) = backlinks.filter(|_| crate::backlinks_index::is_indexed_path(rel)) {
            match &body {
                Some(body) => index.update_note(rel, body),
                None => index.remove_note(rel),
            }
        }
        stale.push(rel.to_string());
    }
    stale
}

/// A metadata batch whose snapshot update is done, waiting for the reads,
/// indexing and events that follow it.
#[cfg(any(target_os = "macos", target_os = "ios"))]
struct Published {
    change: CloudChange,
    effects: ChangeEffects,
    generation: Option<u64>,
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
fn spawn_ordered<T: Send + 'static>(
    name: &str,
    mut handle: impl FnMut(T) + Send + 'static,
) -> Option<std::sync::mpsc::Sender<T>> {
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name(name.into())
        .spawn(move || receive.into_iter().for_each(&mut handle))
        .map_err(|error| log::warn!("[icloud] could not start the change worker: {error}"))
        .ok()?;
    Some(send)
}

#[cfg(any(target_os = "macos", target_os = "ios", test))]
fn merge_unique(modified: &mut Vec<String>, more: Vec<String>) {
    let mut seen: std::collections::HashSet<String> = modified.iter().cloned().collect();
    modified.extend(more.into_iter().filter(|path| seen.insert(path.clone())));
}

/// Runs on the main thread, which both platforms' metadata callbacks use: only
/// the in-memory snapshot and readiness change here, so a connection that
/// waits for the first pass still finds it listed. Everything that touches
/// files runs in arrival order on one worker thread.
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn changed(change: CloudChange) {
    static WORKER: OnceLock<Option<std::sync::mpsc::Sender<Published>>> = OnceLock::new();
    let effects = match ITEMS.lock() {
        Ok(mut items) => apply_change(&mut items, &change),
        Err(_) => return,
    };
    if change.kind == ChangeKind::AccountChanged {
        if let Ok(mut readiness) = READINESS.lock() {
            *readiness = Readiness::Failed(
                "The iCloud account changed. Reopen the synced Forge before continuing.".into(),
            );
        }
    }
    let Some(app) = APP.get() else {
        return;
    };
    if change.kind == ChangeKind::Initial && become_ready() {
        announce_late_ready(app);
    }
    let batch = Published {
        change,
        effects,
        generation: app
            .try_state::<std::sync::Arc<crate::backlinks_index::BacklinksIndex>>()
            .map(|index| index.generation()),
    };
    match WORKER.get_or_init(|| spawn_ordered("icloud-changes", publish)) {
        Some(worker) => {
            if let Err(std::sync::mpsc::SendError(batch)) = worker.send(batch) {
                publish(batch);
            }
        }
        None => publish(batch),
    }
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn publish(batch: Published) {
    static STAMPS: Mutex<BTreeMap<String, Option<Stamp>>> = Mutex::new(BTreeMap::new());
    let Published {
        change,
        mut effects,
        generation,
    } = batch;
    if let (Ok(root), Ok(mut stamps)) = (root(), STAMPS.lock()) {
        let landed = landed_bytes(&mut stamps, &change, |rel| local_stamp(&root.join(rel)));
        merge_unique(&mut effects.modified, landed);
    }
    let initial = change.kind == ChangeKind::Initial;
    let Some(app) = APP.get() else {
        return;
    };
    if !is_active() {
        return;
    }
    if effects.refresh_list || !effects.updates.is_empty() {
        let _ = app.emit(
            "icloud:changed",
            serde_json::json!({
                "refreshList": effects.refresh_list,
                "initial": initial,
                "items": effects.updates,
            }),
        );
    }
    // Existing reconciliation protects dirty open buffers. A metadata
    // update must request a read, never synthesize an empty note body.
    let external: Vec<&String> = effects
        .modified
        .iter()
        .filter(|path| {
            let own = root()
                .ok()
                .zip(app.try_state::<std::sync::Arc<crate::forge_watcher::RecentWrites>>());
            !own.is_some_and(|(root, recent)| recent.matches_current_content(&root.join(path)))
        })
        .collect();
    #[cfg(target_os = "ios")]
    if let Ok(root) = root() {
        let paths: Vec<String> = external.iter().map(|path| path.to_string()).collect();
        let backlinks = app.try_state::<std::sync::Arc<crate::backlinks_index::BacklinksIndex>>();
        let backlinks = backlinks
            .as_deref()
            .zip(generation)
            .map(|(index, generation)| index.for_generation(generation));
        let stale = index_cloud_changes(&root, &paths, backlinks);
        crate::semantic::service().notes_changed_in(stale, root);
    }
    #[cfg(not(target_os = "ios"))]
    let _ = generation;
    let batch = crate::forge_watcher::next_change_batch();
    for path in external {
        let _ = app.emit(
            "forge:changed",
            serde_json::json!({ "kind": "modified", "relPath": path, "batch": batch }),
        );
    }
    if initial || change.kind == ChangeKind::AccountChanged {
        let _ = app.emit("forges:changed", ());
    }
    for path in effects.conflicts {
        resolve_conflicts(app, path);
    }
    request_downloads(effects.downloads);
}

/// Stale notes and conflicts found while a local Forge was active were never
/// acted on; the synced Forge's activation does it.
pub(crate) fn activated(app: &AppHandle) {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        let (downloads, conflicts): (Vec<String>, Vec<String>) = match ITEMS.lock() {
            Ok(items) => (
                stale_notes(&items),
                items
                    .values()
                    .filter(|item| {
                        item.has_conflicts && !item.is_directory && is_note_item(&item.path)
                    })
                    .map(|item| item.path.clone())
                    .collect(),
            ),
            Err(_) => return,
        };
        for path in conflicts {
            resolve_conflicts(app, path);
        }
        request_downloads(downloads);
    }
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    let _ = app;
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn request_downloads(paths: Vec<String>) {
    for path in paths {
        tauri::async_runtime::spawn_blocking(move || {
            if let Err(error) = native::start_download(&path) {
                log::warn!("[icloud] could not refresh {path}: {error}");
            }
        });
    }
}

/// Save each unresolved iCloud conflict version of a note as the app's usual
/// `(conflict …)` copy beside it, then let iCloud discard those versions.
/// A locked note is left alone: its ciphertext authenticates its own path,
/// so a copy under another name could never be decrypted.
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn resolve_conflicts(app: &AppHandle, rel: String) {
    static RESOLVING: Mutex<std::collections::BTreeSet<String>> =
        Mutex::new(std::collections::BTreeSet::new());
    if !RESOLVING
        .lock()
        .map(|mut resolving| resolving.insert(rel.clone()))
        .unwrap_or(false)
    {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let result = root().and_then(|root| {
            let path = root.join(&rel);
            if !has_local_bytes(&path) {
                return Ok(Vec::new());
            }
            native::resolve_conflicts(&path, |paths| {
                let (note, versions) = paths
                    .split_first()
                    .ok_or("The file coordinator returned no paths")?;
                crate::commands::notes::preserve_conflict_versions(note, versions)
            })
        });
        match result {
            Ok(copies) => {
                let folder = rel.rsplit_once('/').map_or("", |(folder, _)| folder);
                for (name, body) in copies {
                    let copy = format!("{folder}/{name}");
                    if let Some(index) =
                        app.try_state::<std::sync::Arc<crate::backlinks_index::BacklinksIndex>>()
                    {
                        index.update_note(&copy, &body);
                    }
                    crate::search_index::note_changed(&copy);
                    crate::semantic::note_changed(&copy);
                }
            }
            Err(error) => log::warn!("[icloud] could not resolve conflicts for {rel}: {error}"),
        }
        if let Ok(mut resolving) = RESOLVING.lock() {
            resolving.remove(&rel);
        }
    });
}

#[cfg(target_os = "macos")]
extern "C" fn desktop_change(json: *const std::ffi::c_char) {
    // The native observer lends its JSON string only for this callback.
    // Never allow a Rust panic to unwind into Foundation.
    let _ = std::panic::catch_unwind(|| {
        if json.is_null() {
            return;
        }
        let bytes = unsafe { std::ffi::CStr::from_ptr(json) }.to_bytes();
        if let Ok(change) = serde_json::from_slice(bytes) {
            changed(change);
        }
    });
}

pub(crate) async fn connect(app: &AppHandle) -> Result<PathBuf, String> {
    if let Ok(mut readiness) = READINESS.lock() {
        *readiness = Readiness::Connecting;
    }
    let result = match connect_native(app).await {
        // The first metadata pass can finish just after the wait gave up.
        Err(_) if root().is_ok() => root(),
        other => other,
    };
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    match &result {
        Ok(_) => {
            become_ready();
        }
        Err(error) => {
            if let Ok(mut readiness) = READINESS.lock() {
                *readiness = Readiness::Failed(error.clone());
            }
            if root().is_ok() && become_ready() {
                announce_late_ready(app);
            }
        }
    }
    result
}

async fn connect_native(app: &AppHandle) -> Result<PathBuf, String> {
    #[cfg(target_os = "ios")]
    {
        use tauri_plugin_icloud::ICloudExt;
        app.icloud().resolve().await?;
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        let channel = tauri::ipc::Channel::new(move |body| {
            let change: CloudChange = body.deserialize()?;
            let initial = matches!(
                change.kind,
                ChangeKind::Initial | ChangeKind::AccountChanged
            );
            changed(change);
            if initial {
                let _ = send.try_send(());
            }
            Ok(())
        });
        app.icloud().observe(channel).await?;
        tauri::async_runtime::spawn_blocking(move || {
            receive
                .recv_timeout(std::time::Duration::from_secs(15))
                .map_err(|_| {
                    "iCloud is still preparing this Forge. Try again shortly.".to_string()
                })?;
            root()
        })
        .await
        .map_err(|error| error.to_string())?
    }
    #[cfg(target_os = "macos")]
    {
        let _ = app;
        tauri::async_runtime::spawn_blocking(|| {
            crate::file_coordination::connect_cloud(desktop_change)
        })
        .await
        .map_err(|error| error.to_string())?
    }
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    {
        let _ = app;
        Err("The iCloud Forge is available on Apple devices only".to_string())
    }
}

pub(crate) fn snapshot() -> Result<Vec<CloudItem>, String> {
    root()?;
    ITEMS
        .lock()
        .map(|items| items.values().cloned().collect())
        .map_err(|error| error.to_string())
}

/// SF_DATALESS from `<sys/stat.h>`: the file's contents are not on this device,
/// and reading it makes the system download them first.
#[cfg(any(target_os = "macos", target_os = "ios"))]
const SF_DATALESS: u32 = 0x4000_0000;

fn is_dataless(metadata: &std::fs::Metadata) -> bool {
    #[cfg(target_os = "ios")]
    use std::os::ios::fs::MetadataExt;
    #[cfg(target_os = "macos")]
    use std::os::macos::fs::MetadataExt;
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    return metadata.st_flags() & SF_DATALESS != 0;
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    {
        let _ = metadata;
        false
    }
}

/// Whether the file's own bytes are on this device. A legacy `.name.icloud`
/// placeholder leaves no file at `path`, and a dataless file has none of its bytes.
pub(crate) fn has_local_bytes(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|metadata| metadata.is_file() && !is_dataless(&metadata))
        .unwrap_or(false)
}

/// A file whose bytes a provider or iCloud hasn't put on this device.
pub(crate) fn is_dataless_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|metadata| is_dataless(&metadata))
}

/// An older iCloud Drive's `.name.icloud` stand-in for a file not on this device.
pub(crate) fn is_placeholder_name(name: &std::ffi::OsStr) -> bool {
    let name = name.to_string_lossy();
    name.starts_with('.') && name.ends_with(".icloud")
}

/// Whether anything at or under `path` is listed but not on this device: a
/// dataless file or folder, or an older iCloud placeholder. Bulk operations
/// that copy, replace or delete a tree check this first. Links are never
/// followed, and a folder that can't be read is an error: what it holds is
/// unknown.
pub(crate) fn undelivered_within(path: &Path) -> Result<bool, String> {
    let unreadable = |error: std::io::Error| format!("Moldavite couldn't check a folder: {error}");
    if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
        let mut marker = std::ffi::OsString::from(".");
        marker.push(name);
        marker.push(".icloud");
        if parent.join(marker).exists() {
            return Ok(true);
        }
    }
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(unreadable(error)),
    };
    if is_dataless(&metadata) {
        return Ok(true);
    }
    if !metadata.is_dir() {
        return Ok(false);
    }
    for entry in std::fs::read_dir(path).map_err(unreadable)? {
        let entry = entry.map_err(unreadable)?;
        if is_placeholder_name(&entry.file_name()) {
            return Ok(true);
        }
        let child = entry.path();
        let metadata = std::fs::symlink_metadata(&child).map_err(unreadable)?;
        if is_dataless(&metadata) || (metadata.is_dir() && undelivered_within(&child)?) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A file in the synced Forge whose contents are still in iCloud. Whole-Forge
/// scans skip it so that indexing never downloads every note.
pub(crate) fn is_evicted(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|metadata| is_dataless(&metadata))
        .unwrap_or(false)
        && (is_active() || crate::folder_forges::is_active())
}

fn relative_to(root: &Path, path: &Path) -> Option<String> {
    let relative = path.strip_prefix(root).ok()?;
    let parts = relative
        .components()
        .map(|component| match component {
            std::path::Component::Normal(part) => part.to_str(),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    Some(parts.join("/"))
}

/// Metadata trails the app's own deletes, renames, moves and locks. An entry
/// iCloud last saw on this device whose file is gone was changed here, so it
/// no longer holds a name. Only entries iCloud never had locally stay listed
/// without a file.
fn is_stale(root: &Path, item: &CloudItem) -> bool {
    state_is_local(item.download_state) && std::fs::symlink_metadata(root.join(&item.path)).is_err()
}

fn lookup(items: &BTreeMap<String, CloudItem>, root: &Path, path: &Path) -> Option<CloudItem> {
    items
        .get(&relative_to(root, path)?)
        .filter(|item| !is_stale(root, item))
        .cloned()
}

fn listed(path: &Path) -> Option<CloudItem> {
    #[cfg(test)]
    if let Some(found) = test_snapshot::lookup(path) {
        return found;
    }
    if !is_active() {
        return None;
    }
    let root = root().ok()?;
    lookup(&*ITEMS.lock().ok()?, &root, path)
}

/// Stand-in metadata for tests, per thread, so they never read the real config.
#[cfg(test)]
pub(crate) mod test_snapshot {
    use super::{BTreeMap, CloudItem, DownloadState, Path, PathBuf};
    use std::cell::RefCell;

    thread_local! {
        static SNAPSHOT: RefCell<Option<(PathBuf, BTreeMap<String, CloudItem>)>> =
            const { RefCell::new(None) };
    }

    pub(crate) struct Installed;

    impl Drop for Installed {
        fn drop(&mut self) {
            SNAPSHOT.with(|snapshot| *snapshot.borrow_mut() = None);
        }
    }

    /// List `remote` (paths relative to `root`) as notes not yet downloaded.
    pub(crate) fn install(root: &Path, remote: &[&str]) -> Installed {
        let items = remote
            .iter()
            .map(|path| {
                let item = CloudItem {
                    path: path.to_string(),
                    is_directory: false,
                    download_state: DownloadState::Pending,
                    is_downloading: false,
                    is_uploading: false,
                    has_conflicts: false,
                    error: None,
                    modified: None,
                };
                (path.to_string(), item)
            })
            .collect();
        SNAPSHOT.with(|snapshot| *snapshot.borrow_mut() = Some((root.to_path_buf(), items)));
        Installed
    }

    pub(super) fn lookup(path: &Path) -> Option<Option<CloudItem>> {
        SNAPSHOT.with(|snapshot| {
            snapshot
                .borrow()
                .as_ref()
                .map(|(root, items)| super::lookup(items, root, path))
        })
    }
}

/// iCloud lists this name, whether or not its contents are on this device.
pub(crate) fn is_remote_name(path: &Path) -> bool {
    listed(path).is_some()
}

/// iCloud lists this note but its contents are not on this device. Checked
/// before path validation, which needs the note's folder to exist locally.
pub(crate) fn is_remote_only(path: &Path) -> bool {
    listed(path).is_some_and(|item| !item.is_directory) && !has_local_bytes(path)
}

#[derive(Debug, serde::Serialize)]
pub(crate) struct CloudDownload {
    pub(crate) downloaded: bool,
    pub(crate) error: Option<String>,
}

/// Ask iCloud to download a listed note. Completion arrives as a metadata update.
/// A stale local copy (`Downloaded`) still has bytes, but only iCloud has the
/// newest version.
fn needs_native_download(state: DownloadState, has_bytes: bool) -> bool {
    !has_bytes || state == DownloadState::Downloaded
}

pub(crate) fn download(path: &Path) -> Result<CloudDownload, String> {
    let item = listed(path).ok_or("This note is not in the synced Forge")?;
    if item.is_directory {
        return Err("Only notes can be downloaded".to_string());
    }
    if !needs_native_download(item.download_state, has_local_bytes(path)) {
        return Ok(CloudDownload {
            downloaded: true,
            error: None,
        });
    }
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        let relative = root()
            .ok()
            .and_then(|root| relative_to(&root, path))
            .ok_or("This note is not in the synced Forge")?;
        let item: CloudItem =
            serde_json::from_str(&native::start_download(&relative)?).map_err(|e| e.to_string())?;
        Ok(CloudDownload {
            downloaded: has_local_bytes(path),
            error: item.error,
        })
    }
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    Err("The iCloud Forge is available on Apple devices only".to_string())
}

/// Add remote names to the same note list as files already on disk, and mark
/// the ones whose contents are still in iCloud.
pub(crate) fn merge_notes(notes: &mut Vec<crate::types::NoteFile>) -> Result<(), String> {
    if !is_active() {
        return Ok(());
    }
    let root = root()?;
    let items = snapshot()?
        .into_iter()
        .filter(|item| !is_stale(&root, item))
        .collect();
    merge_note_items(notes, items, |relative| {
        has_local_bytes(&root.join(relative))
    });
    Ok(())
}

/// Seconds from the Unix epoch to 2001-01-01, where Foundation counts from:
/// a Swift `Date` crosses the bridge as `timeIntervalSinceReferenceDate`.
const APPLE_REFERENCE_UNIX_SECONDS: f64 = 978_307_200.0;

fn merge_note_items(
    notes: &mut Vec<crate::types::NoteFile>,
    items: Vec<CloudItem>,
    has_local_bytes: impl Fn(&str) -> bool,
) {
    let mut index: std::collections::HashMap<String, usize> = notes
        .iter()
        .enumerate()
        .map(|(position, note)| (note.path.clone(), position))
        .collect();
    for item in items {
        let Some((category, relative)) = item.path.split_once('/') else {
            continue;
        };
        if item.is_directory
            || relative.split('/').any(|part| part.starts_with('.'))
            || !matches!(category, "notes" | "daily" | "weekly")
            || !crate::validation::is_safe_existing_note_path(relative)
            || (category != "notes" && relative.contains('/'))
        {
            continue;
        }
        let locked = relative.ends_with(".md.locked");
        let Some(relative) = (if locked {
            relative.strip_suffix(".locked")
        } else {
            Some(relative)
        })
        .filter(|relative| relative.ends_with(".md")) else {
            continue;
        };
        let path = format!("{category}/{relative}");
        let not_downloaded = !has_local_bytes(&item.path);
        if let Some(&position) = index.get(&path) {
            let existing = &mut notes[position];
            existing.is_locked |= locked;
            existing.not_downloaded |= not_downloaded;
            continue;
        }
        index.insert(path.clone(), notes.len());
        let name = relative.rsplit('/').next().unwrap_or(relative).to_string();
        let stem = name.trim_end_matches(".md").to_string();
        notes.push(crate::types::NoteFile {
            name,
            path,
            is_daily: category == "daily",
            is_weekly: category == "weekly",
            date: (category == "daily" && crate::commands::notes::is_date_stem(&stem))
                .then_some(stem.clone()),
            week: (category == "weekly" && crate::commands::notes::is_week_stem(&stem))
                .then_some(stem),
            is_locked: locked,
            folder_path: if category == "notes" {
                relative
                    .rsplit_once('/')
                    .map(|(parent, _)| parent.to_string())
            } else {
                None
            },
            // A placeholder holds no file to stat, so the time iCloud reports
            // for the contents stands in.
            modified_at: item
                .modified
                .map(|seconds| (seconds + APPLE_REFERENCE_UNIX_SECONDS).floor() as i64),
            created_at: None,
            not_downloaded,
        });
    }
}

pub(crate) fn merge_folders(folders: &mut Vec<crate::types::FolderInfo>) -> Result<(), String> {
    if !is_active() {
        return Ok(());
    }
    let root = root()?;
    let items = snapshot()?
        .into_iter()
        .filter(|item| !is_stale(&root, item))
        .collect();
    merge_folder_items(folders, items);
    Ok(())
}

fn merge_folder_items(folders: &mut Vec<crate::types::FolderInfo>, items: Vec<CloudItem>) {
    fn insert(folders: &mut Vec<crate::types::FolderInfo>, components: &[&str], parent: &str) {
        let Some((name, rest)) = components.split_first() else {
            return;
        };
        let path = if parent.is_empty() {
            name.to_string()
        } else {
            format!("{parent}/{name}")
        };
        let position = match folders.iter().position(|folder| folder.path == path) {
            Some(position) => position,
            None => {
                folders.push(crate::types::FolderInfo {
                    name: name.to_string(),
                    path: path.clone(),
                    children: Vec::new(),
                });
                folders.len() - 1
            }
        };
        insert(&mut folders[position].children, rest, &path);
    }
    fn sort(folders: &mut [crate::types::FolderInfo]) {
        folders.sort_by_key(|folder| folder.name.to_lowercase());
        for folder in folders {
            sort(&mut folder.children);
        }
    }
    let mut parents = std::collections::BTreeSet::new();
    for item in items {
        let Some(relative) = item.path.strip_prefix("notes/") else {
            continue;
        };
        if !crate::validation::is_safe_existing_note_path(relative)
            || relative.split('/').any(|part| part.starts_with('.'))
        {
            continue;
        }
        // File metadata includes every ancestor, including directories that
        // have not yet materialized in the local filesystem.
        let parent = if item.is_directory {
            relative
        } else {
            let Some((parent, _)) = relative.rsplit_once('/') else {
                continue;
            };
            parent
        };
        parents.insert(parent.to_string());
    }
    for parent in &parents {
        insert(folders, &parent.split('/').collect::<Vec<_>>(), "");
    }
    sort(folders);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(path: &str, is_directory: bool) -> CloudItem {
        CloudItem {
            path: path.into(),
            is_directory,
            download_state: DownloadState::Pending,
            is_downloading: false,
            is_uploading: false,
            has_conflicts: false,
            error: None,
            modified: None,
        }
    }

    #[test]
    fn remote_notes_preserve_paths_locks_and_calendar_classification() {
        let mut notes = Vec::new();
        merge_note_items(
            &mut notes,
            vec![
                item("notes/Project/Plan.md", false),
                item("notes/Project/Plan.md.locked", false),
                item("daily/2026-09-06.md", false),
                item("daily/2026-09-06 (conflict).md", false),
                item("weekly/2026-W36.md", false),
                item("notes/Empty.md", true),
                item("notes/.hidden/Secret.md", false),
                item("notes/../outside.md", false),
                item("daily/nested/2026-09-06.md", false),
            ],
            |_| false,
        );
        assert_eq!(notes.len(), 4);
        assert_eq!(notes[0].path, "notes/Project/Plan.md");
        assert_eq!(notes[0].folder_path.as_deref(), Some("Project"));
        assert!(notes[0].is_locked);
        assert_eq!(notes[1].date.as_deref(), Some("2026-09-06"));
        assert_eq!(notes[2].date, None);
        assert_eq!(notes[3].week.as_deref(), Some("2026-W36"));
    }

    #[test]
    fn notes_without_local_bytes_are_marked_not_downloaded() {
        let listed_on_disk = |path: &str| crate::types::NoteFile {
            name: path.rsplit('/').next().unwrap().into(),
            path: path.into(),
            is_daily: path.starts_with("daily/"),
            is_weekly: false,
            date: None,
            week: None,
            is_locked: false,
            folder_path: None,
            modified_at: None,
            created_at: None,
            not_downloaded: false,
        };
        let mut notes = vec![
            listed_on_disk("notes/Dataless.md"),
            listed_on_disk("notes/Local.md"),
        ];
        merge_note_items(
            &mut notes,
            vec![
                item("notes/Dataless.md", false),
                item("notes/Local.md", false),
                item("notes/Remote/Plan.md", false),
                item("daily/2026-09-20.md", false),
            ],
            |path| path == "notes/Local.md" || path == "daily/2026-09-20.md",
        );
        let flag = |path: &str| {
            notes
                .iter()
                .find(|note| note.path == path)
                .unwrap()
                .not_downloaded
        };
        assert!(flag("notes/Dataless.md"));
        assert!(!flag("notes/Local.md"));
        assert!(flag("notes/Remote/Plan.md"));
        assert!(!flag("daily/2026-09-20.md"));
    }

    #[test]
    fn a_remote_note_carries_the_time_icloud_reports_for_its_contents() {
        let mut notes = Vec::new();
        merge_note_items(
            &mut notes,
            vec![
                CloudItem {
                    modified: Some(781_430_400.5),
                    ..item("notes/Remote.md", false)
                },
                item("notes/Unknown.md", false),
            ],
            |_| false,
        );
        // 2025-10-06T08:00:00Z, counted from 2001-01-01 as Foundation does.
        assert_eq!(notes[0].modified_at, Some(1_759_737_600));
        assert_eq!(notes[0].created_at, None);
        assert_eq!(notes[1].modified_at, None);
    }

    fn at(path: &str, state: DownloadState) -> CloudItem {
        CloudItem {
            download_state: state,
            ..item(path, false)
        }
    }

    fn change(kind: ChangeKind, items: Vec<CloudItem>, removed: Vec<&str>) -> CloudChange {
        CloudChange {
            kind,
            items,
            removed: removed.into_iter().map(String::from).collect(),
        }
    }

    #[test]
    fn the_initial_gather_is_one_list_refresh() {
        let mut items = BTreeMap::new();
        let effects = apply_change(
            &mut items,
            &change(
                ChangeKind::Initial,
                (0..500)
                    .map(|n| at(&format!("notes/{n}.md"), DownloadState::Current))
                    .collect(),
                vec![],
            ),
        );
        assert_eq!(
            effects,
            ChangeEffects {
                refresh_list: true,
                ..Default::default()
            }
        );
        assert_eq!(items.len(), 500);
    }

    #[test]
    fn upload_progress_and_unchanged_items_emit_nothing() {
        let mut items = BTreeMap::new();
        let note = CloudItem {
            modified: Some(10.0),
            ..at("notes/a.md", DownloadState::Current)
        };
        let pending = at("notes/b.md", DownloadState::Pending);
        apply_change(
            &mut items,
            &change(
                ChangeKind::Initial,
                vec![note.clone(), pending.clone()],
                vec![],
            ),
        );
        let uploading = CloudItem {
            is_uploading: true,
            ..note.clone()
        };
        let downloading = CloudItem {
            is_downloading: true,
            ..pending
        };
        let effects = apply_change(
            &mut items,
            &change(
                ChangeKind::Changed,
                vec![uploading, downloading, note],
                vec![],
            ),
        );
        assert_eq!(effects, ChangeEffects::default());
    }

    #[test]
    fn download_state_changes_and_remote_edits_are_reported() {
        let mut items = BTreeMap::new();
        let edited = CloudItem {
            modified: Some(10.0),
            ..at("notes/edited.md", DownloadState::Current)
        };
        apply_change(
            &mut items,
            &change(
                ChangeKind::Initial,
                vec![
                    at("notes/remote.md", DownloadState::Pending),
                    at("notes/failing.md", DownloadState::Pending),
                    edited.clone(),
                    at("notes/gone.md", DownloadState::Current),
                ],
                vec![],
            ),
        );
        let effects = apply_change(
            &mut items,
            &change(
                ChangeKind::Changed,
                vec![
                    at("notes/remote.md", DownloadState::Current),
                    CloudItem {
                        error: Some("The Internet connection appears to be offline.".into()),
                        ..at("notes/failing.md", DownloadState::Pending)
                    },
                    CloudItem {
                        modified: Some(20.0),
                        ..edited
                    },
                ],
                vec!["notes/gone.md"],
            ),
        );
        assert!(effects.refresh_list);
        assert_eq!(
            effects.modified,
            vec!["notes/remote.md", "notes/edited.md", "notes/gone.md"]
        );
        assert_eq!(
            effects.updates,
            vec![
                ItemUpdate {
                    path: "notes/remote.md".into(),
                    downloaded: true,
                    error: None,
                },
                ItemUpdate {
                    path: "notes/failing.md".into(),
                    downloaded: false,
                    error: Some("The Internet connection appears to be offline.".into()),
                },
            ]
        );
    }

    #[test]
    fn an_error_alone_does_not_reload_the_list() {
        let mut items = BTreeMap::new();
        apply_change(
            &mut items,
            &change(
                ChangeKind::Initial,
                vec![at("notes/a.md", DownloadState::Pending)],
                vec![],
            ),
        );
        let effects = apply_change(
            &mut items,
            &change(
                ChangeKind::Changed,
                vec![CloudItem {
                    error: Some("offline".into()),
                    ..at("notes/a.md", DownloadState::Pending)
                }],
                vec![],
            ),
        );
        assert!(!effects.refresh_list);
        assert!(effects.modified.is_empty());
        assert_eq!(effects.updates.len(), 1);
    }

    #[test]
    fn conflicts_are_resolved_once_and_never_for_locked_notes() {
        let conflicted = |path: &str| CloudItem {
            has_conflicts: true,
            ..at(path, DownloadState::Current)
        };
        let mut items = BTreeMap::new();
        let effects = apply_change(
            &mut items,
            &change(
                ChangeKind::Initial,
                vec![
                    conflicted("notes/a.md"),
                    conflicted("notes/Secret.md.locked"),
                    conflicted("templates/t.json"),
                ],
                vec![],
            ),
        );
        assert_eq!(effects.conflicts, vec!["notes/a.md"]);
        let effects = apply_change(
            &mut items,
            &change(
                ChangeKind::Changed,
                vec![conflicted("notes/a.md"), conflicted("daily/2026-09-20.md")],
                vec![],
            ),
        );
        assert_eq!(effects.conflicts, vec!["daily/2026-09-20.md"]);
    }

    #[test]
    fn the_end_of_a_download_asks_for_a_read_even_when_the_date_moved_first() {
        let mut items = BTreeMap::new();
        let downloading = CloudItem {
            modified: Some(20.0),
            is_downloading: true,
            ..at("notes/a.md", DownloadState::Downloaded)
        };
        apply_change(
            &mut items,
            &change(ChangeKind::Initial, vec![downloading.clone()], vec![]),
        );
        let finished = CloudItem {
            is_downloading: false,
            ..downloading.clone()
        };
        let effects = apply_change(
            &mut items,
            &change(ChangeKind::Changed, vec![finished], vec![]),
        );
        assert_eq!(effects.modified, vec!["notes/a.md"]);
        let current = CloudItem {
            is_downloading: false,
            ..at("notes/a.md", DownloadState::Current)
        };
        let current = CloudItem {
            modified: Some(20.0),
            ..current
        };
        let effects = apply_change(
            &mut items,
            &change(ChangeKind::Changed, vec![current], vec![]),
        );
        assert_eq!(effects.modified, vec!["notes/a.md"]);
        assert!(!effects.refresh_list);
    }

    #[test]
    fn bytes_that_land_without_a_metadata_diff_are_reported_once() {
        let mut items = BTreeMap::new();
        let note = CloudItem {
            modified: Some(20.0),
            ..at("notes/a.md", DownloadState::Current)
        };
        apply_change(
            &mut items,
            &change(ChangeKind::Initial, vec![note.clone()], vec![]),
        );
        let batch = change(ChangeKind::Changed, vec![note], vec![]);
        assert_eq!(apply_change(&mut items, &batch), ChangeEffects::default());

        let stamp = |len| Stamp {
            len,
            modified: Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(len)),
        };
        let mut stamps = BTreeMap::new();
        let disk = std::cell::Cell::new(Some(stamp(4)));
        let landed = |stamps: &mut BTreeMap<String, Option<Stamp>>, batch: &CloudChange| {
            landed_bytes(stamps, batch, |_| disk.get())
        };
        assert!(landed(&mut stamps, &batch).is_empty());
        assert!(landed(&mut stamps, &batch).is_empty());
        disk.set(Some(stamp(9)));
        assert_eq!(landed(&mut stamps, &batch), ["notes/a.md"]);
        assert!(landed(&mut stamps, &batch).is_empty());

        disk.set(None);
        assert!(landed(&mut stamps, &batch).is_empty());
        disk.set(Some(stamp(9)));
        assert_eq!(landed(&mut stamps, &batch), ["notes/a.md"]);
        assert!(landed(&mut stamps, &batch).is_empty());

        let folder = change(ChangeKind::Changed, vec![item("notes/Sub", true)], vec![]);
        disk.set(Some(stamp(1)));
        assert!(landed(&mut stamps, &folder).is_empty());
        landed(&mut stamps, &change(ChangeKind::Initial, vec![], vec![]));
        assert!(stamps.is_empty());
    }

    #[test]
    fn bytes_that_arrive_after_icloud_already_called_the_note_current_are_reported() {
        let mut items = BTreeMap::new();
        let mut stamps = BTreeMap::new();
        let disk = std::cell::Cell::new(None);
        let stamp = Stamp {
            len: 4,
            modified: Some(std::time::UNIX_EPOCH),
        };
        let mut batch = |change: CloudChange| {
            let mut effects = apply_change(&mut items, &change);
            for path in landed_bytes(&mut stamps, &change, |_| disk.get()) {
                if !effects.modified.contains(&path) {
                    effects.modified.push(path);
                }
            }
            effects.modified
        };
        batch(change(
            ChangeKind::Initial,
            vec![at("notes/a.md", DownloadState::Pending)],
            vec![],
        ));
        let current = || {
            change(
                ChangeKind::Changed,
                vec![at("notes/a.md", DownloadState::Current)],
                vec![],
            )
        };
        assert_eq!(batch(current()), ["notes/a.md"]);
        disk.set(Some(stamp));
        assert_eq!(batch(current()), ["notes/a.md"]);
        assert!(batch(current()).is_empty());
    }

    #[test]
    fn a_note_or_locked_copy_first_seen_on_this_device_is_reported() {
        let mut items = BTreeMap::new();
        apply_change(&mut items, &change(ChangeKind::Initial, vec![], vec![]));
        let effects = apply_change(
            &mut items,
            &change(
                ChangeKind::Changed,
                vec![
                    at("notes/new.md", DownloadState::Current),
                    at("notes/old.md.locked", DownloadState::Local),
                    at("notes/remote.md", DownloadState::Pending),
                    item("notes/Folder", true),
                ],
                vec![],
            ),
        );
        assert!(effects.refresh_list);
        assert_eq!(effects.modified, ["notes/new.md", "notes/old.md.locked"]);
    }

    #[test]
    fn bytes_missing_at_launch_are_reported_when_they_land() {
        let mut stamps = BTreeMap::new();
        let disk = std::cell::Cell::new(None);
        let initial = change(
            ChangeKind::Initial,
            vec![at("notes/a.md", DownloadState::Current)],
            vec![],
        );
        assert!(landed_bytes(&mut stamps, &initial, |_| disk.get()).is_empty());
        disk.set(Some(Stamp {
            len: 4,
            modified: Some(std::time::UNIX_EPOCH),
        }));
        let current = change(
            ChangeKind::Changed,
            vec![at("notes/a.md", DownloadState::Current)],
            vec![],
        );
        assert_eq!(
            landed_bytes(&mut stamps, &current, |_| disk.get()),
            ["notes/a.md"]
        );
        assert!(landed_bytes(&mut stamps, &current, |_| disk.get()).is_empty());
    }

    #[test]
    fn metadata_batches_are_handled_off_the_callers_thread_in_arrival_order() {
        let (seen_tx, seen_rx) = std::sync::mpsc::channel();
        let caller = std::thread::current().id();
        let send = spawn_ordered("cloud-order-test", move |n: usize| {
            seen_tx
                .send((n, std::thread::current().id() != caller))
                .unwrap();
        })
        .unwrap();
        for n in 0..200 {
            send.send(n).unwrap();
        }
        let seen: Vec<(usize, bool)> = (0..200).map(|_| seen_rx.recv().unwrap()).collect();
        assert_eq!(seen, (0..200).map(|n| (n, true)).collect::<Vec<_>>());
    }

    #[test]
    fn landed_paths_join_the_modified_list_once_each() {
        let mut modified: Vec<String> = (0..20_000).map(|n| format!("notes/{n}.md")).collect();
        let landed: Vec<String> = (10_000..30_000).map(|n| format!("notes/{n}.md")).collect();
        merge_unique(&mut modified, landed);
        assert_eq!(modified.len(), 30_000);
        assert_eq!(modified[29_999], "notes/29999.md");
    }

    #[test]
    fn a_note_already_stale_at_launch_asks_for_its_newest_version() {
        let mut items = BTreeMap::new();
        let effects = apply_change(
            &mut items,
            &change(
                ChangeKind::Initial,
                vec![
                    at("notes/stale.md", DownloadState::Downloaded),
                    at("notes/current.md", DownloadState::Current),
                    at("notes/remote.md", DownloadState::Pending),
                    at("notes/Secret.md.locked", DownloadState::Downloaded),
                ],
                vec![],
            ),
        );
        assert_eq!(effects.downloads, ["notes/stale.md"]);
    }

    #[test]
    fn a_stale_local_note_still_goes_to_icloud_when_asked_for() {
        assert!(!needs_native_download(DownloadState::Current, true));
        assert!(!needs_native_download(DownloadState::Local, true));
        assert!(needs_native_download(DownloadState::Downloaded, true));
        assert!(needs_native_download(DownloadState::Pending, false));
    }

    #[test]
    fn notes_icloud_downloads_or_changes_reach_backlinks_unless_a_locked_copy_exists() {
        let root = std::env::temp_dir().join(format!(
            "moldavite-cloud-index-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("notes")).unwrap();
        let _snapshot = test_snapshot::install(&root, &[]);
        let backlinks = crate::backlinks_index::BacklinksIndex::new();
        let sources = || -> Vec<String> {
            backlinks
                .get("target.md", "Target")
                .into_iter()
                .map(|link| link.from_path)
                .collect()
        };

        std::fs::write(root.join("notes/a.md"), "see [[Target]]").unwrap();
        let stale = index_cloud_changes(
            &root,
            &["notes/a.md".to_string()],
            Some(backlinks.current()),
        );
        assert_eq!(stale, ["notes/a.md"]);
        assert_eq!(sources(), ["notes/a.md"]);

        std::fs::write(root.join("notes/a.md.locked"), "ciphertext").unwrap();
        index_cloud_changes(
            &root,
            &["notes/a.md".to_string()],
            Some(backlinks.current()),
        );
        assert!(sources().is_empty());

        std::fs::remove_file(root.join("notes/a.md.locked")).unwrap();
        index_cloud_changes(
            &root,
            &["notes/a.md".to_string()],
            Some(backlinks.current()),
        );
        assert_eq!(sources(), ["notes/a.md"]);
        std::fs::remove_file(root.join("notes/a.md")).unwrap();
        index_cloud_changes(
            &root,
            &["notes/a.md".to_string()],
            Some(backlinks.current()),
        );
        assert!(sources().is_empty());

        assert!(index_cloud_changes(
            &root,
            &["notes/Folder".to_string()],
            Some(backlinks.current())
        )
        .is_empty());
        crate::search_index::delete_for(&root);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_local_note_that_turns_stale_asks_for_its_newest_version_once() {
        let mut items = BTreeMap::new();
        apply_change(
            &mut items,
            &change(
                ChangeKind::Initial,
                vec![
                    at("notes/a.md", DownloadState::Current),
                    at("notes/evicted.md", DownloadState::Current),
                    at("notes/Secret.md.locked", DownloadState::Current),
                ],
                vec![],
            ),
        );
        let stale = change(
            ChangeKind::Changed,
            vec![
                at("notes/a.md", DownloadState::Downloaded),
                at("notes/evicted.md", DownloadState::Pending),
                at("notes/Secret.md.locked", DownloadState::Downloaded),
            ],
            vec![],
        );
        let effects = apply_change(&mut items, &stale);
        assert_eq!(effects.downloads, ["notes/a.md"]);
        assert!(effects.modified.contains(&"notes/a.md".to_string()));
        assert!(apply_change(&mut items, &stale).downloads.is_empty());
    }

    #[test]
    fn a_conflict_found_before_the_download_is_resolved_when_it_arrives() {
        let conflicted = |state| CloudItem {
            has_conflicts: true,
            ..at("notes/a.md", state)
        };
        let mut items = BTreeMap::new();
        apply_change(
            &mut items,
            &change(
                ChangeKind::Initial,
                vec![conflicted(DownloadState::Pending)],
                vec![],
            ),
        );
        let effects = apply_change(
            &mut items,
            &change(
                ChangeKind::Changed,
                vec![conflicted(DownloadState::Current)],
                vec![],
            ),
        );
        assert_eq!(effects.conflicts, vec!["notes/a.md"]);
    }

    #[test]
    fn a_name_the_app_removed_is_free_before_the_metadata_catches_up() {
        let root = std::env::temp_dir().join(format!("moldavite-stale-{}", std::process::id()));
        std::fs::create_dir_all(root.join("daily")).unwrap();
        std::fs::write(root.join("daily/2026-09-20.md"), "body").unwrap();
        let items = BTreeMap::from([
            (
                "daily/2026-09-20.md".to_string(),
                at("daily/2026-09-20.md", DownloadState::Current),
            ),
            (
                "notes/Remote.md".to_string(),
                at("notes/Remote.md", DownloadState::Pending),
            ),
        ]);
        assert!(lookup(&items, &root, &root.join("daily/2026-09-20.md")).is_some());
        std::fs::remove_file(root.join("daily/2026-09-20.md")).unwrap();
        assert!(lookup(&items, &root, &root.join("daily/2026-09-20.md")).is_none());
        assert!(lookup(&items, &root, &root.join("notes/Remote.md")).is_some());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn remote_names_are_found_by_absolute_path() {
        let root = Path::new("/cloud/Documents");
        let items = BTreeMap::from([(
            "notes/Remote Folder/Plan.md".to_string(),
            item("notes/Remote Folder/Plan.md", false),
        )]);
        assert!(lookup(&items, root, &root.join("notes/Remote Folder/Plan.md")).is_some());
        assert!(lookup(&items, root, &root.join("notes/Plan.md")).is_none());
        assert!(lookup(
            &items,
            root,
            Path::new("/elsewhere/notes/Remote Folder/Plan.md")
        )
        .is_none());
        assert!(lookup(
            &items,
            root,
            &root.join("notes/../notes/Remote Folder/Plan.md")
        )
        .is_none());
    }

    #[test]
    fn a_regular_file_has_local_bytes() {
        let dir = std::env::temp_dir().join(format!("moldavite-bytes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("note.md");
        std::fs::write(&file, "body").unwrap();
        assert!(has_local_bytes(&file));
        assert!(!has_local_bytes(&dir.join("absent.md")));
        assert!(!has_local_bytes(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remote_folders_include_empty_directories_without_duplicates() {
        let mut folders = Vec::new();
        merge_folder_items(
            &mut folders,
            vec![
                item("notes/Zebra/Empty", true),
                item("notes/Zebra/Note.md", false),
                item("notes/Alpha", true),
                item("notes/.hidden/Secret.md", false),
            ],
        );
        assert_eq!(folders.len(), 2);
        assert_eq!(folders[0].name, "Alpha");
        assert_eq!(folders[1].children.len(), 1);
        assert_eq!(folders[1].children[0].path, "Zebra/Empty");
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "moldavite-undelivered-{tag}-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        std::fs::create_dir_all(dir.join("notes/Projects")).unwrap();
        std::fs::write(dir.join("notes/Projects/plan.md"), "body").unwrap();
        dir
    }

    #[test]
    fn delivered_trees_have_nothing_undelivered() {
        let dir = scratch("clean");
        assert_eq!(undelivered_within(&dir.join("notes")), Ok(false));
        assert_eq!(undelivered_within(&dir.join("absent")), Ok(false));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_hidden_placeholder_anywhere_in_a_tree_is_undelivered() {
        let dir = scratch("marker");
        std::fs::write(dir.join("notes/Projects/.later.md.icloud"), "meta").unwrap();
        assert_eq!(undelivered_within(&dir.join("notes")), Ok(true));
        assert_eq!(
            undelivered_within(&dir.join("notes/Projects/later.md")),
            Ok(true)
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_cannot_be_read_is_not_taken_as_delivered() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch("unreadable");
        let projects = dir.join("notes/Projects");
        std::fs::set_permissions(&projects, std::fs::Permissions::from_mode(0o000)).unwrap();
        let checked = undelivered_within(&dir.join("notes"));
        std::fs::set_permissions(&projects, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(checked.is_err(), "{checked:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
