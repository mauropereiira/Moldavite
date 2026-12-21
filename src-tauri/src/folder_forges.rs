//! Forges in folders picked from Files on iPhone and iPad: On My iPhone, iCloud
//! Drive, a File Provider such as Dropbox, a USB drive or a network share.
//!
//! A picked folder is a *location*, kept as a bookmark in app-private storage
//! (never in config.json, which Settings can export). It holds the same layout
//! a Mac uses: either one Forge, or a Forges folder whose Forge subfolders are
//! listed like the desktop Forges root. The active location stays open
//! (security-scoped and watched) until another Forge is chosen; every other
//! location is opened only to list it. An unavailable folder is an error,
//! never a reason to read or write anywhere else.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::commands::forges::{is_valid_forge_name, scaffold_forge_dirs};
use crate::types::ForgeInfo;

#[cfg(target_os = "macos")]
use crate::file_coordination as native;
#[cfg(target_os = "ios")]
use tauri_plugin_icloud::coordination as native;

pub(crate) const ID_PREFIX: &str = "folder:";

/// The frontend recognises "It may have been moved, renamed or deleted" (`cloudNotes.ts`).
pub(crate) fn unavailable(name: &str) -> String {
    format!(
        "The folder \u{201c}{name}\u{201d} isn't available. It may have been moved, renamed or deleted, or the app or drive that holds it is gone. Choose it again, or open another Forge."
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    /// The folder is a Forge.
    Forge,
    /// The folder holds Forges, like the desktop Forges root.
    Forges,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Location {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) kind: Kind,
    /// Base64 bookmark data from Files.
    pub(crate) bookmark: String,
    /// Each Forge of a Forges folder as it was first opened: another folder
    /// put in its place under the same name is a different Forge.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(crate) forges: std::collections::BTreeMap<String, String>,
}

#[derive(Default, Serialize, Deserialize)]
struct Store {
    #[serde(default)]
    locations: Vec<Location>,
    /// The folder Forge the settings last selected, kept apart from them so
    /// damaged settings can't quietly open another Forge in its place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selected: Option<String>,
}

/// A Forge in a location: `folder:<location>` or `folder:<location>/<Forge>`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ForgeRef {
    pub(crate) location: String,
    pub(crate) name: Option<String>,
}

pub(crate) fn forge_id(location: &str, name: Option<&str>) -> String {
    match name {
        Some(name) => format!("{ID_PREFIX}{location}/{name}"),
        None => format!("{ID_PREFIX}{location}"),
    }
}

fn is_location_id(id: &str) -> bool {
    id.len() == 16 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(crate) fn parse_id(id: &str) -> Option<ForgeRef> {
    let rest = id.strip_prefix(ID_PREFIX)?;
    let (location, name) = match rest.split_once('/') {
        Some((location, name)) => (location, Some(name)),
        None => (rest, None),
    };
    if !is_location_id(location) || name.is_some_and(|name| !is_valid_forge_name(name)) {
        return None;
    }
    Some(ForgeRef {
        location: location.to_string(),
        name: name.map(str::to_string),
    })
}

#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
fn new_location_id() -> String {
    format!("{:016x}", rand::random::<u64>())
}

#[cfg(test)]
thread_local! {
    static STORE_PATH: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
    /// Runs between a pick's decisions and its commit, as another command could.
    static BEFORE_COMMIT: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
}

fn before_commit() {
    #[cfg(test)]
    if let Some(hook) = BEFORE_COMMIT.with(|hook| hook.borrow_mut().take()) {
        hook();
    }
}

fn store_path() -> Result<PathBuf, String> {
    #[cfg(test)]
    if let Some(path) = STORE_PATH.with(|path| path.borrow().clone()) {
        return Ok(path);
    }
    Ok(dirs::data_dir()
        .ok_or("Cannot find the app's data folder")?
        .join("Moldavite")
        .join("folder-forges.json"))
}

fn load() -> Result<Store, String> {
    let path = store_path()?;
    match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map_err(|error| format!("Moldavite's list of folders can't be read: {error}")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Store::default()),
        Err(error) => Err(format!(
            "Moldavite's list of folders can't be read: {error}"
        )),
    }
}

fn save(store: &Store) -> Result<(), String> {
    let path = store_path()?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let json = serde_json::to_vec_pretty(store).map_err(|error| error.to_string())?;
    let temp = path.with_file_name(format!(
        ".folder-forges-{:032x}.tmp",
        rand::random::<u128>()
    ));
    let published = write_excluded(&temp, &json).and_then(|()| {
        std::fs::rename(&temp, &path)
            .map_err(|error| format!("Moldavite couldn't remember the folder: {error}"))
    });
    if published.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    published
}

#[cfg(test)]
thread_local! {
    static FAIL_EXCLUSION: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Write a new, private file and leave it out of backups before it replaces
/// anything, so the folder list is never published without the flag.
fn write_excluded(temp: &Path, json: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(temp)
        .map_err(|error| format!("Moldavite couldn't remember the folder: {error}"))?;
    file.write_all(json)
        .and_then(|()| file.sync_all())
        .map_err(|error| format!("Moldavite couldn't remember the folder: {error}"))?;
    let private =
        |error: String| format!("Moldavite couldn't keep its folder list private: {error}");
    #[cfg(test)]
    if FAIL_EXCLUSION.get() {
        return Err(private("test".into()));
    }
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    native::exclude_from_backup(temp).map_err(private)?;
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    let _ = private;
    Ok(())
}

/// Which folder a location was given, kept apart from its bookmark in the
/// Keychain: a bookmark that resolves anywhere else is refused.
fn identity_account(id: &str) -> String {
    format!("folder-forge:{id}")
}

#[cfg(test)]
thread_local! {
    static TEST_IDENTITIES: std::cell::RefCell<std::collections::HashMap<String, String>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

#[cfg(test)]
struct TestIdentities;

#[cfg(test)]
impl crate::secrets::SecretStore for TestIdentities {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        Ok(TEST_IDENTITIES.with(|map| map.borrow().get(account).cloned()))
    }
    fn set(&self, account: &str, value: &str) -> Result<(), String> {
        TEST_IDENTITIES.with(|map| map.borrow_mut().insert(account.into(), value.into()));
        Ok(())
    }
    fn delete(&self, account: &str) -> Result<(), String> {
        TEST_IDENTITIES.with(|map| map.borrow_mut().remove(account));
        Ok(())
    }
}

fn identities() -> Box<dyn crate::secrets::SecretStore> {
    #[cfg(test)]
    return Box::new(TestIdentities);
    #[cfg(not(test))]
    Box::new(crate::secrets::KeychainSecretStore)
}

/// A folder's volume and inode. A move within the volume keeps it; a copy,
/// or another folder put in its place, does not.
#[cfg(unix)]
fn identity_of(root: &Path, volume: Option<&str>) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(root).ok()?;
    let volume = volume.map_or_else(|| meta.dev().to_string(), str::to_string);
    Some(format!("{volume}:{}", meta.ino()))
}

#[cfg(not(unix))]
fn identity_of(_: &Path, _: Option<&str>) -> Option<String> {
    None
}

fn a_different_forge(forge: &str, location: &str) -> String {
    format!(
        "\u{201c}{forge}\u{201d} in \u{201c}{location}\u{201d} is a different folder from the Forge Moldavite opened there before. To use it, open \u{201c}{location}\u{201d} again with Open folder."
    )
}

fn replaced_while_open(name: &str) -> String {
    format!(
        "\u{201c}{name}\u{201d} was replaced by a different folder while it was open. Your changes are kept here. Choose it again, or open another Forge."
    )
}

/// What a write answers when the page's edits were made in another folder
/// than the one open now. Mirrored in `fileSystem.ts`.
pub(crate) const HELD_FOR_ANOTHER_FOLDER: &str = "This Forge's folder isn't the one these changes were made in, so Moldavite won't save them into it. Save them as a copy, or open the Forge again.";

fn not_the_same_folder(name: &str) -> String {
    format!(
        "Moldavite's access to \u{201c}{name}\u{201d} doesn't match the folder it was given. Choose it again."
    )
}

static STORE: Mutex<()> = Mutex::new(());

/// Change the store against its current contents. Every change goes through
/// here, so a pick, a refresh and a Remove never undo each other. `change`
/// must not open folders: a stale bookmark's refresh comes back through here.
fn mutate<T>(change: impl FnOnce(&mut Store) -> Result<T, String>) -> Result<T, String> {
    let _store = STORE.lock().unwrap_or_else(|poison| poison.into_inner());
    let mut store = load()?;
    let result = change(&mut store)?;
    save(&store)?;
    Ok(result)
}

/// Mirror the settings' folder Forge selection. Writes only on a change, and
/// nothing at all for a person who never picked a folder.
pub(crate) fn remember_selected(id: Option<&str>) -> Result<(), String> {
    let _store = STORE.lock().unwrap_or_else(|poison| poison.into_inner());
    if id.is_none() && !store_path()?.exists() {
        return Ok(());
    }
    let mut store = load()?;
    if store.selected.as_deref() == id {
        return Ok(());
    }
    store.selected = id.map(str::to_string);
    save(&store)
}

/// The folder Forge the settings last selected, as mirrored here, while its
/// folder is still listed: what missing settings had chosen.
#[cfg(any(test, target_os = "ios"))]
pub(crate) fn mirrored_selection() -> Option<String> {
    #[cfg(test)]
    if STORE_PATH.with(|path| path.borrow().is_none()) {
        return None;
    }
    let store = load().ok()?;
    let selected = store.selected?;
    let forge = parse_id(&selected)?;
    store
        .locations
        .iter()
        .any(|location| location.id == forge.location)
        .then_some(selected)
}

fn location(id: &str) -> Result<Location, String> {
    load()?
        .locations
        .into_iter()
        .find(|location| location.id == id)
        .ok_or_else(|| "Moldavite no longer has access to this folder. Choose it again.".into())
}

#[derive(Deserialize)]
struct Opened {
    path: String,
    bookmark: Option<String>,
    #[serde(default)]
    volume: Option<String>,
    /// Which opening of the folder this is; its presenter's events carry it.
    #[serde(default)]
    generation: u64,
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
#[derive(Deserialize)]
struct Materialized {
    downloaded: bool,
    error: Option<String>,
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn native_open(id: &str, bookmark: &str, watch: bool) -> Result<Opened, String> {
    let json = native::folder_open(id, bookmark, watch)?;
    serde_json::from_str(&json).map_err(|error| error.to_string())
}

#[cfg(not(any(target_os = "macos", target_os = "ios")))]
fn native_open(_: &str, _: &str, _: bool) -> Result<Opened, String> {
    Err("Folders from Files are available on iPhone and iPad.".into())
}

fn native_close(id: &str) {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    native::folder_close(id);
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    let _ = id;
}

/// The open location of the active Forge: what it was recorded as, and its
/// canonical root.
struct Active {
    location: String,
    name: String,
    kind: Kind,
    root: PathBuf,
    /// The root's device and inode when it was opened.
    stat: Option<(u64, u64)>,
    volume: Option<String>,
    generation: u64,
    /// The Forge's directory, the root itself or a Forge inside it, and its
    /// device and inode when it was checked.
    dir: PathBuf,
    dir_stat: Option<(u64, u64)>,
    /// Which directories these are: edits made while it was open are saved
    /// only while it still is.
    session: String,
}

#[cfg(unix)]
fn stat_of(root: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(root)
        .ok()
        .map(|meta| (meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
fn stat_of(_: &Path) -> Option<(u64, u64)> {
    None
}

/// The active location's name, kind and root, if `location` is the active
/// one and its root is still the directory that was opened. Another directory
/// put at its path ends the session, so the next lookup goes back through the
/// bookmark and its identity check.
fn active_root(location: &str) -> Option<(String, Kind, PathBuf, u64, Option<String>)> {
    let mut active = active();
    let current = active
        .as_ref()
        .filter(|active| active.location == location)?;
    if stat_of(&current.root) == current.stat && stat_of(&current.dir) == current.dir_stat {
        return Some((
            current.name.clone(),
            current.kind,
            current.root.clone(),
            current.generation,
            current.volume.clone(),
        ));
    }
    log::warn!("[folder forge] the open folder was replaced; reopening it");
    let previous = active.take();
    drop(active);
    if let Some(previous) = previous {
        *retired() = Some((previous.dir, previous.name));
        close_unless_in_use(&previous.location);
    }
    None
}

/// The active folder went away: end its session, so nothing is served from
/// whatever appears at its path until it is opened again.
fn folder_lost(location: &str) {
    let _opening = opening();
    let previous = active().take_if(|active| active.location == location);
    if let Some(previous) = previous {
        *retired() = Some((previous.dir, previous.name));
        close_unless_in_use(&previous.location);
    }
}

/// A picked folder's note its provider hasn't delivered. Swift's
/// `FolderError.pendingDownload` and `FOLDER_NOT_DOWNLOADED_MESSAGE` in
/// cloudNotes.ts say the same, so the app recognises it whichever side fails.
pub(crate) const NOT_DOWNLOADED: &str = "This note hasn't downloaded to this device yet.";

static ACTIVE: Mutex<Option<Active>> = Mutex::new(None);
/// The folder session the webview's page has been editing in. Set when a page
/// loads, or by the first session opened after it.
static BOUND: Mutex<Option<String>> = Mutex::new(None);

thread_local! {
    static EXPLICIT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The Forge directory of a session that ended because its folder went away
/// or was replaced. A write already on its way there is refused until a
/// session opens there again.
static RETIRED: Mutex<Option<(PathBuf, String)>> = Mutex::new(None);

fn retired() -> std::sync::MutexGuard<'static, Option<(PathBuf, String)>> {
    RETIRED.lock().unwrap_or_else(|poison| poison.into_inner())
}

fn bound() -> std::sync::MutexGuard<'static, Option<String>> {
    BOUND.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// A page started loading: its edits belong to the folder open now.
pub(crate) fn page_loaded() {
    let session = active().as_ref().map(|active| active.session.clone());
    *bound() = session;
}

/// Run a write the person asked for in so many words, such as Save as a
/// copy, which may go into the open folder whatever session the page began in.
pub(crate) fn explicitly<T>(write: impl FnOnce() -> T) -> T {
    let before = EXPLICIT.with(|explicit| explicit.replace(true));
    let result = write();
    EXPLICIT.with(|explicit| explicit.set(before));
    result
}

fn refuse_retired(path: &Path) -> Result<(), String> {
    match retired().as_ref() {
        Some((dir, name)) if path.starts_with(dir) => Err(replaced_while_open(name)),
        _ => Ok(()),
    }
}

/// Every write under the open folder Forge checks here, inside its
/// coordination: the Forge must still be the directory that was opened, and
/// the one the page's edits were made in.
pub(crate) fn check_write(path: &Path) -> Result<(), String> {
    let Some((dir, root, stat, dir_stat, session, name)) = active().as_ref().map(|active| {
        (
            active.dir.clone(),
            active.root.clone(),
            active.stat,
            active.dir_stat,
            active.session.clone(),
            active.name.clone(),
        )
    }) else {
        return refuse_retired(path);
    };
    if !path.starts_with(&dir) {
        return refuse_retired(path);
    }
    if stat_of(&root) != stat || stat_of(&dir) != dir_stat {
        return Err(replaced_while_open(&name));
    }
    if EXPLICIT.with(std::cell::Cell::get) {
        return Ok(());
    }
    match bound().as_deref() {
        Some(bound) if bound != session => Err(HELD_FOR_ANOTHER_FOLDER.into()),
        _ => Ok(()),
    }
}
/// Held while a location's access is opened, closed or counted, so a close
/// never lands between another caller's count and its open.
static OPENING: Mutex<()> = Mutex::new(());

thread_local! {
    static OPENING_DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// [`OPENING`], taken again freely by the thread that holds it.
struct Opening(#[allow(dead_code)] Option<std::sync::MutexGuard<'static, ()>>);

fn opening() -> Opening {
    let depth = OPENING_DEPTH.with(std::cell::Cell::get);
    let guard = (depth == 0).then(|| OPENING.lock().unwrap_or_else(|poison| poison.into_inner()));
    OPENING_DEPTH.with(|held| held.set(depth + 1));
    Opening(guard)
}

impl Drop for Opening {
    fn drop(&mut self) {
        OPENING_DEPTH.with(|held| held.set(held.get() - 1));
    }
}

/// How many switches not yet committed hold each location's access open.
static PROVISIONAL: Mutex<BTreeMap<String, usize>> = Mutex::new(BTreeMap::new());

fn provisional() -> std::sync::MutexGuard<'static, BTreeMap<String, usize>> {
    PROVISIONAL
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
}

fn release_provisional(id: &str) {
    let mut held = provisional();
    if let Some(count) = held.get_mut(id) {
        *count -= 1;
        if *count == 0 {
            held.remove(id);
        }
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "ios")))]
fn active_location() -> Option<String> {
    active().as_ref().map(|active| active.location.clone())
}

fn active() -> std::sync::MutexGuard<'static, Option<Active>> {
    ACTIVE.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Resolve `location`'s bookmark and return its canonical root and identity,
/// with access closed again on any failure.
fn open_native(location: &Location, watch: bool) -> Result<(PathBuf, String, Opened), String> {
    let opened = native_open(&location.id, &location.bookmark, watch)
        .map_err(|_| unavailable(&location.name))?;
    let Some((root, identity)) = canonical_dir(Path::new(&opened.path)).and_then(|root| {
        let identity = identity_of(&root, opened.volume.as_deref())?;
        Some((root, identity))
    }) else {
        close_unless_in_use(&location.id);
        return Err(unavailable(&location.name));
    };
    Ok((root, identity, opened))
}

/// Open `location` and return its canonical root, refusing a bookmark that
/// resolves to any folder but the one it was given. A refreshed bookmark from
/// a stale one is saved. Any failure names the folder and suggests choosing it again.
fn open(location: &Location, watch: bool) -> Result<(PathBuf, u64, Option<String>), String> {
    let (root, identity, opened) = open_native(location, watch)?;
    let given = identities().get(&identity_account(&location.id));
    if !matches!(given, Ok(Some(ref given)) if *given == identity) {
        close_unless_in_use(&location.id);
        return Err(not_the_same_folder(&location.name));
    }
    if let Some(bookmark) = opened.bookmark {
        if let Err(error) = refresh_bookmark(&location.id, &location.bookmark, &bookmark) {
            log::warn!("[folder forge] could not refresh a stale bookmark: {error}");
        }
    }
    Ok((root, opened.generation, opened.volume))
}

fn canonical_dir(path: &Path) -> Option<PathBuf> {
    let root = path.canonicalize().ok()?;
    std::fs::symlink_metadata(&root)
        .is_ok_and(|meta| meta.is_dir())
        .then_some(root)
}

/// Swap in a refreshed bookmark, unless the folder was chosen again or
/// removed since `previous` was read.
fn refresh_bookmark(id: &str, previous: &str, bookmark: &str) -> Result<(), String> {
    mutate(|store| {
        if let Some(location) = store
            .locations
            .iter_mut()
            .find(|location| location.id == id && location.bookmark == previous)
        {
            location.bookmark = bookmark.to_string();
        }
        Ok(())
    })
}

/// Run `body` with the location's root, opening it just for the call unless it
/// is the active location.
fn with_location<T>(location: &Location, body: impl FnOnce(&Path) -> T) -> Result<T, String> {
    if let Some((_, _, root, _, _)) = active_root(&location.id) {
        return Ok(body(&root));
    }
    let _opening = opening();
    let (root, _, _) = open(location, false)?;
    let result = body(&root);
    close_unless_in_use(&location.id);
    Ok(result)
}

/// Close a location's access unless it is the active one or a switch to it
/// is under way.
fn close_unless_in_use(id: &str) {
    let _opening = opening();
    let in_use = active()
        .as_ref()
        .is_some_and(|active| active.location == id)
        || provisional().contains_key(id);
    if !in_use {
        native_close(id);
    }
}

/// The Forge directory inside a location's root, as the location was
/// recorded. Nothing the frontend sends can name a directory outside it, or a
/// folder inside it that isn't one of the Forges it lists: one safe name, not
/// a symlink, laid out like a Forge.
fn forge_dir(
    root: &Path,
    kind: Kind,
    location: &str,
    name: Option<&str>,
) -> Result<PathBuf, String> {
    let dir = match (kind, name) {
        (Kind::Forge, None) => root.to_path_buf(),
        (Kind::Forges, Some(name)) if is_valid_forge_name(name) => root.join(name),
        _ => return Err("This Forge isn't in that folder.".into()),
    };
    let meta = std::fs::symlink_metadata(&dir);
    if meta
        .as_ref()
        .is_ok_and(|meta| meta.file_type().is_symlink())
    {
        return Err("Refusing to use a symlinked Forge".into());
    }
    if !meta.is_ok_and(|meta| meta.is_dir()) {
        return Err(unavailable(name.unwrap_or(location)));
    }
    if !looks_like_forge(&dir) {
        return Err(format!(
            "\u{201c}{}\u{201d} isn't a Forge in that folder.",
            name.unwrap_or(location)
        ));
    }
    Ok(dir)
}

/// A folder Forge checked and ready to become active. Its location's access
/// stays open only if [`Prepared::commit`] runs; dropping it closes access it
/// opened, so a failed or abandoned switch leaves the open Forge as it was.
pub(crate) struct Prepared {
    location: String,
    name: String,
    kind: Kind,
    root: PathBuf,
    dir: PathBuf,
    generation: u64,
    volume: Option<String>,
    /// The Forge inside a Forges folder, and its identity when checked.
    forge: Option<String>,
    forge_identity: Option<String>,
    /// The root's and the Forge's device and inode when they were checked.
    root_stat: Option<(u64, u64)>,
    dir_stat: Option<(u64, u64)>,
    committed: bool,
}

impl Prepared {
    #[cfg(all(test, any(target_os = "macos", target_os = "ios")))]
    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    /// Make this the active location, closing the one it replaces. Call once
    /// the selection is saved. Fails, leaving the open Forge as it was, when
    /// the folder or the Forge was replaced since it was checked.
    pub(crate) fn commit(self) -> Result<PathBuf, String> {
        self.commit_pinned().map(|(dir, _)| dir)
    }

    /// [`commit`](Self::commit), with the session it opened, so a job never
    /// pairs this directory with a later lookup's session.
    fn commit_pinned(mut self) -> Result<(PathBuf, Pin), String> {
        if stat_of(&self.root) != self.root_stat || stat_of(&self.dir) != self.dir_stat {
            let name = self.forge.clone().unwrap_or_else(|| self.name.clone());
            return Err(replaced_while_open(&name));
        }
        if let (Some(forge), Some(identity)) = (&self.forge, &self.forge_identity) {
            remember_forge(&self.location, forge, identity)?;
        }
        let _opening = opening();
        self.committed = true;
        release_provisional(&self.location);
        let session = format!(
            "{}/{}:{:?}:{:?}",
            self.location,
            self.forge.as_deref().unwrap_or_default(),
            self.root_stat,
            self.dir_stat
        );
        let previous = active().replace(Active {
            location: self.location.clone(),
            name: self.name.clone(),
            kind: self.kind,
            stat: self.root_stat,
            root: self.root.clone(),
            volume: self.volume.clone(),
            generation: self.generation,
            dir: self.dir.clone(),
            dir_stat: self.dir_stat,
            session: session.clone(),
        });
        bound().get_or_insert(session.clone());
        retired().take_if(|(dir, _)| *dir == self.dir || dir.starts_with(&self.dir));
        if let Some(previous) = previous.filter(|previous| previous.location != self.location) {
            close_unless_in_use(&previous.location);
        }
        Ok((self.dir.clone(), Pin(Some(session))))
    }
}

impl Drop for Prepared {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        let _opening = opening();
        release_provisional(&self.location);
        close_unless_in_use(&self.location);
    }
}

/// Check a folder Forge, opening its location if it isn't the active one,
/// without changing which Forge is active.
pub(crate) fn prepare(id: &str) -> Result<Prepared, String> {
    let forge = parse_id(id).ok_or("This Forge isn't in a folder Moldavite knows.")?;
    let _opening = opening();
    let already = active_root(&forge.location);
    let mut prepared = match already {
        Some((name, kind, root, generation, volume)) => Prepared {
            location: forge.location.clone(),
            name,
            kind,
            root,
            dir: PathBuf::new(),
            generation,
            volume,
            forge: forge.name.clone(),
            forge_identity: None,
            root_stat: None,
            dir_stat: None,
            committed: false,
        },
        None => {
            let location = location(&forge.location)?;
            let (root, generation, volume) = open(&location, true)?;
            Prepared {
                location: location.id,
                name: location.name,
                kind: location.kind,
                root,
                dir: PathBuf::new(),
                generation,
                volume,
                forge: forge.name.clone(),
                forge_identity: None,
                root_stat: None,
                dir_stat: None,
                committed: false,
            }
        }
    };
    *provisional().entry(prepared.location.clone()).or_default() += 1;
    prepared.dir = forge_dir(
        &prepared.root,
        prepared.kind,
        &prepared.name,
        forge.name.as_deref(),
    )?;
    prepared.root_stat = stat_of(&prepared.root);
    prepared.dir_stat = stat_of(&prepared.dir);
    if let Some(name) = forge.name.as_deref() {
        let current = identity_of(&prepared.dir, prepared.volume.as_deref());
        let known = location(&prepared.location)?.forges.get(name).cloned();
        if known.is_some() && known != current {
            return Err(a_different_forge(name, &prepared.name));
        }
        prepared.forge_identity = current;
    }
    Ok(prepared)
}

/// Remember which directory a Forge of a Forges folder is, the first time it opens.
fn remember_forge(location: &str, forge: &str, identity: &str) -> Result<(), String> {
    if self::location(location)?.forges.contains_key(forge) {
        return Ok(());
    }
    mutate(|store| {
        if let Some(location) = store
            .locations
            .iter_mut()
            .find(|known| known.id == location)
        {
            location
                .forges
                .entry(forge.to_string())
                .or_insert_with(|| identity.to_string());
        }
        Ok(())
    })
}

/// The root of the selected folder Forge, opening its location if needed.
/// Fails when the folder or the Forge in it is gone.
pub(crate) fn root_for(id: &str) -> Result<PathBuf, String> {
    prepare(id)?.commit()
}

/// A folder Forge's directory and the session that opened it, for a long job.
pub(crate) fn dir_and_pin_for(id: &str) -> Result<(PathBuf, Pin), String> {
    prepare(id)?.commit_pinned()
}

/// Close the active location, after another Forge became active.
pub(crate) fn deactivate() {
    let _opening = opening();
    let previous = active().take();
    if let Some(previous) = previous {
        close_unless_in_use(&previous.location);
    }
}

/// The open folder Forge's directory while it is still the one that was
/// opened, without opening anything.
#[cfg(any(all(test, target_os = "macos"), target_os = "ios"))]
pub(crate) fn open_dir() -> Option<PathBuf> {
    active().as_ref().and_then(|active| {
        (stat_of(&active.root) == active.stat && stat_of(&active.dir) == active.dir_stat)
            .then(|| active.dir.clone())
    })
}

/// Whether `path`, however it is reached, is the open folder Forge's
/// directory or one of its ancestors, so removing or moving it would take
/// the open Forge with it.
pub(crate) fn holds_open_forge(path: &Path) -> bool {
    let Some(dir) = active().as_ref().map(|active| active.dir.clone()) else {
        return false;
    };
    let Ok(target) = std::fs::metadata(path) else {
        return false;
    };
    dir.ancestors().any(|ancestor| {
        std::fs::metadata(ancestor)
            .is_ok_and(|found| same_directory(&found, &target, ancestor, path))
    })
}

#[cfg(unix)]
fn same_directory(a: &std::fs::Metadata, b: &std::fs::Metadata, _: &Path, _: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    a.dev() == b.dev() && a.ino() == b.ino()
}

#[cfg(not(unix))]
fn same_directory(_: &std::fs::Metadata, _: &std::fs::Metadata, a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// The folder session a long job began in, such as an import or an export,
/// so the job stops rather than carry on in a folder lost or replaced since.
#[derive(Clone, Debug)]
pub(crate) struct Pin(Option<String>);

thread_local! {
    static JOB: std::cell::RefCell<Option<Pin>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
const TEST_SESSION: &str = "test session";

impl Pin {
    /// The open folder Forge's session now. Jobs take theirs from
    /// [`dir_and_pin_for`] instead, with their directory.
    #[cfg(all(test, any(target_os = "macos", target_os = "ios")))]
    pub(crate) fn current() -> Self {
        Self(active().as_ref().map(|active| active.session.clone()))
    }

    /// Any Forge that isn't in a folder from Files.
    pub(crate) fn none() -> Self {
        Self(None)
    }

    #[cfg(test)]
    pub(crate) fn folder_for_test() -> Self {
        Self(Some(TEST_SESSION.into()))
    }

    #[cfg(test)]
    pub(crate) fn lost_for_test() -> Self {
        Self(Some("a session that ended".into()))
    }

    /// The pin of the job running on this thread; none outside one.
    pub(crate) fn of_job() -> Self {
        JOB.with(|job| job.borrow().clone()).unwrap_or(Self(None))
    }

    /// Run `work` as this pin's job.
    pub(crate) fn during<T>(&self, work: impl FnOnce() -> T) -> T {
        let before = JOB.with(|job| job.replace(Some(self.clone())));
        let result = work();
        JOB.with(|job| *job.borrow_mut() = before);
        result
    }

    pub(crate) fn is_folder(&self) -> bool {
        self.0.is_some()
    }

    /// Fails once the folder the job began in is no longer the one open.
    pub(crate) fn check(&self) -> Result<(), String> {
        let Some(session) = &self.0 else {
            return Ok(());
        };
        #[cfg(test)]
        if session == TEST_SESSION {
            return Ok(());
        }
        let current = active().as_ref().and_then(|active| {
            (stat_of(&active.root) == active.stat && stat_of(&active.dir) == active.dir_stat)
                .then(|| active.session.clone())
        });
        if current.as_ref() == Some(session) {
            Ok(())
        } else {
            Err(FOLDER_CHANGED_DURING_JOB.into())
        }
    }
}

const FOLDER_CHANGED_DURING_JOB: &str =
    "The folder this Forge is in was closed or replaced while Moldavite was working. Nothing more was changed.";

pub(crate) fn is_active() -> bool {
    active().is_some()
}

/// A Forge in a picked folder: laid out like one, with none of its folders a
/// link. Another app can put a link there, and a Forge read or written through
/// it would be wherever it points, another Forge in the same folder included.
fn looks_like_forge(dir: &Path) -> bool {
    crate::commands::forges::looks_like_forge(dir)
        && ["daily", "notes", "weekly"]
            .iter()
            .all(|category| crate::paths::category_dir(dir, category).is_ok())
        && !["templates", "images", ".trash"].iter().any(|sub| {
            std::fs::symlink_metadata(dir.join(sub)).is_ok_and(|meta| meta.file_type().is_symlink())
        })
}

fn forges_in(root: &Path) -> Vec<String> {
    read_forges_in(root).unwrap_or_default()
}

/// The Forges in a Forges folder, or why it couldn't be read.
fn read_forges_in(root: &Path) -> Result<Vec<String>, String> {
    let entries = std::fs::read_dir(root).map_err(|error| {
        format!(
            "Moldavite couldn't read \u{201c}{}\u{201d}: {error}",
            crate::persist::display_name(root)
        )
    })?;
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| is_valid_forge_name(name) && looks_like_forge(&root.join(name)))
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    Ok(names)
}

/// A folder Forge as the app sees it. Its path is relative to the picked
/// folder (empty for the folder itself): where the folder is on this device
/// stays in the backend.
fn info(location: &Location, name: Option<&str>, active: Option<&str>) -> ForgeInfo {
    let id = forge_id(&location.id, name);
    ForgeInfo {
        is_active: active == Some(id.as_str()),
        id,
        is_synced: false,
        open_through_files: false,
        name: name.unwrap_or(&location.name).to_string(),
        path: name.unwrap_or_default().to_string(),
        location: Some(location.name.clone()),
        location_id: Some(location.id.clone()),
        unavailable: None,
    }
}

/// Every Forge of a location as listed. A folder that is empty or can't be
/// read is one unavailable row, and the open Forge gone from its folder keeps
/// its row, so Settings can still offer to choose the folder again and the
/// open Forge keeps its place.
fn forges_at(location: &Location, root: &Path, active: Option<&str>) -> Vec<ForgeInfo> {
    if location.kind == Kind::Forge {
        return vec![info(location, None, active)];
    }
    let names = match read_forges_in(root) {
        Ok(names) => names,
        Err(error) => return vec![unavailable_info(location, active, error)],
    };
    let mut rows: Vec<ForgeInfo> = names
        .iter()
        .map(|name| info(location, Some(name), active))
        .collect();
    let open = active
        .and_then(parse_id)
        .filter(|forge| forge.location == location.id)
        .and_then(|forge| forge.name);
    if let Some(open) = open.filter(|open| !names.contains(open)) {
        rows.push(ForgeInfo {
            unavailable: Some(format!(
                "\u{201c}{open}\u{201d} is no longer in \u{201c}{}\u{201d}. Put it back, or choose the folder again.",
                location.name
            )),
            ..info(location, Some(&open), active)
        });
    }
    if rows.is_empty() {
        rows.push(unavailable_info(
            location,
            active,
            format!(
                "There's no Forge in \u{201c}{}\u{201d} any more.",
                location.name
            ),
        ));
    }
    rows
}

/// A location's one row while none of its Forges can be listed. The open
/// Forge keeps its id, which the app keys that Forge's settings by.
fn unavailable_info(location: &Location, active: Option<&str>, error: String) -> ForgeInfo {
    let open = active
        .and_then(parse_id)
        .filter(|forge| forge.location == location.id);
    let name = open.as_ref().and_then(|forge| forge.name.as_deref());
    ForgeInfo {
        id: forge_id(&location.id, name),
        is_synced: false,
        open_through_files: false,
        name: name.unwrap_or(&location.name).to_string(),
        path: String::new(),
        is_active: open.is_some(),
        location: Some(location.name.clone()),
        location_id: Some(location.id.clone()),
        unavailable: Some(error),
    }
}

/// Every Forge in every picked folder. A folder that can't be opened is listed
/// once, unavailable, so it can be chosen again or forgotten.
pub(crate) fn list(active: Option<&str>) -> Vec<ForgeInfo> {
    let locations = match load() {
        Ok(store) => store.locations,
        Err(error) => {
            log::warn!("[folder forge] {error}");
            return Vec::new();
        }
    };
    let mut out = Vec::new();
    for location in &locations {
        match with_location(location, |root| forges_at(location, root, active)) {
            Ok(forges) => out.extend(forges),
            Err(error) => out.push(unavailable_info(location, active, error)),
        }
    }
    out
}

/// What the person asked for when they picked a folder.
#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", tag = "action")]
pub(crate) enum PickIntent {
    /// Open the Forge or Forges in the folder.
    Open,
    /// Make a new Forge with this name inside the folder.
    Create { name: String },
    /// The same folder again, after it moved or its access was lost.
    Replace { location: String },
}

/// Record a folder picked in Files and return the Forges it holds.
#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
pub(crate) fn add_picked(
    name: &str,
    bookmark: &str,
    intent: &PickIntent,
    active: Option<&str>,
) -> Result<Vec<ForgeInfo>, String> {
    let probe = Location {
        id: new_location_id(),
        name: name.to_string(),
        kind: Kind::Forge,
        bookmark: bookmark.to_string(),
        forges: Default::default(),
    };
    let (root, identity, opened) = open_native(&probe, false)?;
    let result = record_picked(
        probe.clone(),
        &root,
        &identity,
        opened.volume.as_deref(),
        intent,
        active,
    );
    native_close(&probe.id);
    result
}

#[cfg_attr(not(target_os = "ios"), allow(dead_code))]
fn record_picked(
    mut picked: Location,
    root: &Path,
    identity: &str,
    volume: Option<&str>,
    intent: &PickIntent,
    active: Option<&str>,
) -> Result<Vec<ForgeInfo>, String> {
    let store = load()?;
    let is_forge = looks_like_forge(root);
    match intent {
        PickIntent::Replace { location } => {
            let existing = store
                .locations
                .iter()
                .find(|existing| existing.id == *location)
                .ok_or("Moldavite no longer lists this folder.")?;
            let given = identities().get(&identity_account(&existing.id))?;
            if given.as_deref() != Some(identity) {
                return Err(format!(
                    "\u{201c}{}\u{201d} is a different folder from the one \u{201c}{}\u{201d} was in. Use Open folder to add it.",
                    picked.name, existing.name
                ));
            }
            if existing.kind == Kind::Forge && !is_forge {
                return Err(format!(
                    "\u{201c}{}\u{201d} isn't a Forge. Choose the folder that holds the Forge's daily and notes folders.",
                    picked.name
                ));
            }
            if existing.kind == Kind::Forges && forges_in(root).is_empty() {
                return Err(format!(
                    "There's no Forge in \u{201c}{}\u{201d} any more.",
                    picked.name
                ));
            }
            // The open Forge's unsaved edits resume into this folder, so it
            // must still hold that Forge.
            if let Some(open) = active
                .and_then(parse_id)
                .filter(|forge| forge.location == existing.id)
                .and_then(|forge| forge.name)
            {
                let Ok(dir) = forge_dir(root, existing.kind, &existing.name, Some(&open)) else {
                    return Err(format!(
                        "\u{201c}{}\u{201d} no longer holds the Forge \u{201c}{open}\u{201d}. Put it back, or open another Forge.",
                        picked.name
                    ));
                };
                let known = existing.forges.get(&open);
                if known.is_some() && known.cloned() != identity_of(&dir, volume) {
                    return Err(a_different_forge(&open, &picked.name));
                }
            }
            before_commit();
            let replaced = mutate(|store| {
                let existing = store
                    .locations
                    .iter_mut()
                    .find(|existing| existing.id == *location)
                    .ok_or("Moldavite no longer lists this folder.")?;
                existing.bookmark = picked.bookmark;
                existing.name = picked.name;
                Ok(existing.clone())
            })?;
            if active
                .and_then(parse_id)
                .is_some_and(|forge| forge.location == replaced.id)
            {
                deactivate();
            }
            return Ok(forges_at(&replaced, root, active));
        }
        PickIntent::Create { name } => {
            if !is_valid_forge_name(name) {
                return Err("Invalid Forge name".into());
            }
            if is_forge {
                return Err(format!(
                    "\u{201c}{}\u{201d} is already a Forge. Use Open folder to open it.",
                    picked.name
                ));
            }
            let dir = root.join(name);
            if crate::persist::name_is_taken(root, name) {
                return Err(format!(
                    "A Forge named \u{201c}{name}\u{201d} already exists there"
                ));
            }
            crate::note_file_access::write(&dir, scaffold_forge_dirs)?;
            picked.kind = Kind::Forges;
        }
        PickIntent::Open => {
            if is_forge {
                picked.kind = Kind::Forge;
            } else if forges_in(root).is_empty() {
                return Err(format!(
                    "There's no Forge in \u{201c}{}\u{201d}. To start one there, use Create Forge in folder.",
                    picked.name
                ));
            } else {
                picked.kind = Kind::Forges;
            }
        }
    }
    before_commit();
    // Matched under the store's lock: a folder removed meanwhile is added
    // afresh, with its identity, rather than matched and then lost.
    let location = mutate(|store| {
        let existing = store.locations.iter_mut().find(|existing| {
            existing.kind == picked.kind
                && identities()
                    .get(&identity_account(&existing.id))
                    .is_ok_and(|given| given.as_deref() == Some(identity))
        });
        if existing.is_none() {
            identities().set(&identity_account(&picked.id), identity)?;
        }
        Ok(match existing {
            Some(existing) => {
                existing.bookmark = picked.bookmark;
                existing.name = picked.name;
                // Opening the folder again takes its Forges as they are now.
                if matches!(intent, PickIntent::Open) {
                    existing.forges.clear();
                }
                existing.clone()
            }
            None => {
                store.locations.push(picked.clone());
                picked
            }
        })
    })?;
    let forges = forges_at(&location, root, active);
    Ok(match intent {
        PickIntent::Create { name } => forges
            .into_iter()
            .filter(|forge| forge.id == forge_id(&location.id, Some(name)))
            .collect(),
        _ => forges,
    })
}

/// Forget a picked folder once `confirm`, a native question the webview can't
/// answer for the person, says yes. False when they said no.
#[cfg(any(all(test, target_os = "macos"), target_os = "ios"))]
pub(crate) fn forget_confirmed(
    location: &str,
    selected: impl Fn() -> Result<Option<String>, String>,
    confirm: impl FnOnce(&str) -> Result<bool, String>,
) -> Result<bool, String> {
    refuse_active(location, selected()?.as_deref())?;
    let name = self::location(location)?.name;
    if !confirm(&name)? {
        return Ok(false);
    }
    // The person may have switched to it while the alert was up.
    let _opening = opening();
    forget(location, selected()?.as_deref())?;
    Ok(true)
}

#[cfg(any(all(test, target_os = "macos"), target_os = "ios"))]
fn refuse_active(location: &str, active: Option<&str>) -> Result<(), String> {
    if active
        .and_then(parse_id)
        .is_some_and(|forge| forge.location == location)
    {
        return Err(SWITCH_BEFORE_REMOVING.into());
    }
    Ok(())
}

#[cfg(any(all(test, target_os = "macos"), target_os = "ios"))]
const SWITCH_BEFORE_REMOVING: &str = "Switch to another Forge before removing this folder.";

#[cfg(any(all(test, target_os = "macos"), target_os = "ios"))]
fn active_location_is(location: &str) -> bool {
    active()
        .as_ref()
        .is_some_and(|active| active.location == location)
}

/// Forget a picked folder. Its files stay where they are.
#[cfg(any(all(test, target_os = "macos"), target_os = "ios"))]
fn forget(location: &str, active: Option<&str>) -> Result<(), String> {
    let _opening = opening();
    refuse_active(location, active)?;
    if active_location_is(location) || provisional().contains_key(location) {
        return Err(SWITCH_BEFORE_REMOVING.into());
    }
    mutate(|store| {
        store.locations.retain(|existing| existing.id != location);
        Ok(())
    })?;
    close_unless_in_use(location);
    identities().delete(&identity_account(location))?;
    Ok(())
}

/// Ask the provider that holds an active folder Forge's note to deliver it.
/// Blocks until it arrives or the provider gives up.
pub(crate) fn download(path: &Path) -> Result<crate::cloud_forge::CloudDownload, String> {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        let reply: Materialized = serde_json::from_str(&native::folder_materialize(path)?)
            .map_err(|error| error.to_string())?;
        Ok(crate::cloud_forge::CloudDownload {
            downloaded: reply.downloaded && crate::cloud_forge::has_local_bytes(path),
            error: reply.error,
        })
    }
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    {
        let _ = path;
        Err("Folders from Files are available on iPhone and iPad.".into())
    }
}

/// The paths a presenter event names, relative to the active Forge, in the
/// spelling the Forge's directory listing uses. Events for another location,
/// or another Forge in the same Forges folder, give nothing.
pub(crate) fn forge_paths(
    location_root_paths: &[String],
    forge: &ForgeRef,
    forge_root: &Path,
) -> Vec<String> {
    let mut out = BTreeSet::new();
    for path in location_root_paths {
        let relative = match &forge.name {
            Some(name) => match path.split_once('/') {
                Some((first, rest)) if nfc(first) == nfc(name) => rest,
                _ => continue,
            },
            None => path.as_str(),
        };
        if !crate::validation::has_safe_relative_path_syntax(relative)
            || relative
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == "..")
        {
            continue;
        }
        out.insert(on_disk_spelling(forge_root, relative));
    }
    out.into_iter().collect()
}

fn nfc(value: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    value.nfc().collect()
}

/// Foundation reports names decomposed; the note list uses what is on disk.
fn on_disk_spelling(root: &Path, relative: &str) -> String {
    let mut dir = root.to_path_buf();
    let mut parts = Vec::new();
    for part in relative.split('/') {
        let wanted = nfc(part);
        let found = std::fs::read_dir(&dir).ok().and_then(|entries| {
            entries
                .flatten()
                .filter_map(|entry| entry.file_name().into_string().ok())
                .find(|name| nfc(name) == wanted)
        });
        let part = found.unwrap_or(wanted);
        dir.push(&part);
        parts.push(part);
    }
    parts.join("/")
}

#[derive(Deserialize)]
struct FolderChange {
    id: String,
    #[serde(default)]
    generation: u64,
    kind: String,
    #[serde(default)]
    paths: Vec<String>,
}

static APP: std::sync::OnceLock<tauri::AppHandle> = std::sync::OnceLock::new();
static CHANGES: std::sync::OnceLock<std::sync::mpsc::Sender<FolderChange>> =
    std::sync::OnceLock::new();

/// Hear the active folder's presenter. Events are handled in order on one
/// thread, a short burst at a time.
pub(crate) fn initialize(app: tauri::AppHandle) {
    if APP.set(app).is_err() {
        return;
    }
    let (send, receive) = std::sync::mpsc::channel::<FolderChange>();
    let spawned = std::thread::Builder::new()
        .name("folder-changes".into())
        .spawn(move || {
            while let Ok(first) = receive.recv() {
                let mut batch = vec![first];
                while let Ok(next) = receive.recv_timeout(std::time::Duration::from_millis(200)) {
                    batch.push(next);
                }
                publish(batch);
            }
        });
    if spawned.is_ok() && CHANGES.set(send).is_ok() {
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        native::folder_listen(folder_changed);
    }
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
extern "C" fn folder_changed(json: *const std::ffi::c_char) {
    let _ = std::panic::catch_unwind(|| {
        if json.is_null() {
            return;
        }
        // SAFETY: Swift lends a NUL-terminated string for this call.
        let bytes = unsafe { std::ffi::CStr::from_ptr(json) }.to_bytes();
        if let (Ok(change), Some(changes)) = (serde_json::from_slice(bytes), CHANGES.get()) {
            let _ = changes.send(change);
        }
    });
}

/// Heard by the presenter of the folder's current opening. One queued before
/// the folder was closed and opened again says nothing about the new opening.
fn from_current_opening(change: &FolderChange) -> bool {
    active().as_ref().is_some_and(|active| {
        active.location == change.id && active.generation == change.generation
    })
}

fn publish(batch: Vec<FolderChange>) {
    use tauri::{Emitter, Manager};
    let Some(app) = APP.get() else {
        return;
    };
    let Some(active_id) = crate::persist::read_config().active_folder_forge else {
        return;
    };
    let Some(forge) = parse_id(&active_id) else {
        return;
    };
    // The backlinks generation this batch belongs to: a switch while it is
    // processed must not file its paths under the next Forge.
    #[cfg(target_os = "ios")]
    let generation = app
        .try_state::<std::sync::Arc<crate::backlinks_index::BacklinksIndex>>()
        .map(|index| index.generation());
    let mut paths = Vec::new();
    for change in batch
        .into_iter()
        .filter(|change| change.id == forge.location && from_current_opening(change))
    {
        if change.kind == "lost" {
            folder_lost(&forge.location);
            let name = location(&forge.location)
                .map(|location| location.name)
                .unwrap_or_default();
            let _ = app.emit("folder:unavailable", unavailable(&name));
            continue;
        }
        paths.extend(change.paths);
    }
    if paths.is_empty() {
        return;
    }
    let Ok(root) = root_for(&active_id) else {
        return;
    };
    let recent = app.try_state::<std::sync::Arc<crate::forge_watcher::RecentWrites>>();
    let external: Vec<String> = forge_paths(&paths, &forge, &root)
        .into_iter()
        .filter(|path| {
            !recent
                .as_ref()
                .is_some_and(|recent| recent.matches_current_content(&root.join(path)))
        })
        .collect();
    #[cfg(target_os = "ios")]
    {
        let backlinks = app.try_state::<std::sync::Arc<crate::backlinks_index::BacklinksIndex>>();
        let backlinks = backlinks
            .as_deref()
            .zip(generation)
            .map(|(index, generation)| index.for_generation(generation));
        let stale = crate::cloud_forge::index_cloud_changes(&root, &external, backlinks);
        crate::semantic::service().notes_changed_in(stale, root.clone());
    }
    for path in external {
        let _ = app.emit(
            "forge:changed",
            serde_json::json!({ "kind": "modified", "relPath": path }),
        );
    }
}

// The tests pick real folders through the Apple bookmark and coordination
// APIs, so they run on macOS (and in CI's macOS jobs) only.
#[cfg(all(test, any(target_os = "macos", target_os = "ios")))]
mod tests {
    use super::*;
    use crate::commands::forges::scaffold_forge;

    static SERIAL: Mutex<()> = Mutex::new(());

    struct Fixture {
        dir: PathBuf,
        _serial: std::sync::MutexGuard<'static, ()>,
    }

    impl Fixture {
        fn new(tag: &str) -> Self {
            let serial = SERIAL.lock().unwrap_or_else(|poison| poison.into_inner());
            deactivate();
            *bound() = None;
            *retired() = None;
            let dir = std::env::temp_dir().join(format!(
                "moldavite-folder-forge-{tag}-{}-{}",
                std::process::id(),
                rand::random::<u32>()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            STORE_PATH.with(|path| *path.borrow_mut() = Some(dir.join("app/folder-forges.json")));
            TEST_IDENTITIES.with(|map| map.borrow_mut().clear());
            Self {
                dir,
                _serial: serial,
            }
        }

        fn folder(&self, path: &str) -> PathBuf {
            let folder = self.dir.join(path);
            std::fs::create_dir_all(&folder).unwrap();
            folder
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            deactivate();
            STORE_PATH.with(|path| *path.borrow_mut() = None);
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn bookmark(folder: &Path) -> String {
        native::folder_bookmark(folder).unwrap()
    }

    fn pick(folder: &Path, intent: PickIntent) -> Result<Vec<ForgeInfo>, String> {
        let name = folder.file_name().unwrap().to_string_lossy().into_owned();
        add_picked(&name, &bookmark(folder), &intent, None)
    }

    #[test]
    fn forge_ids_name_one_location_and_at_most_one_forge_inside_it() {
        assert_eq!(
            parse_id("folder:0123456789abcdef/Work"),
            Some(ForgeRef {
                location: "0123456789abcdef".into(),
                name: Some("Work".into())
            })
        );
        assert_eq!(
            parse_id("folder:0123456789abcdef").and_then(|forge| forge.name),
            None
        );
        for bad in [
            "folder:0123456789abcdef/..",
            "folder:0123456789abcdef/a/b",
            "folder:0123456789abcdef/.trash",
            "folder:../../etc",
            "folder:0123456789abcdeg",
            "folder:",
            "Default",
            "icloud://moldavite",
        ] {
            assert_eq!(parse_id(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_folder_that_is_a_forge_opens_as_that_forge() {
        let fixture = Fixture::new("single");
        let forge = fixture.folder("On My iPhone/Notes Forge ✨");
        scaffold_forge(&forge).unwrap();

        let forges = pick(&forge, PickIntent::Open).unwrap();

        assert_eq!(forges.len(), 1);
        assert_eq!(forges[0].name, "Notes Forge ✨");
        let root = root_for(&forges[0].id).unwrap();
        assert!(crate::persist::same_file(&root, &forge));
        assert!(is_active());
    }

    /// Put a different Forge where `name` was, keeping the old one beside it.
    fn replace_child(collection: &Path, name: &str) {
        std::fs::rename(
            collection.join(name),
            collection.join(format!("{name} old")),
        )
        .unwrap();
        scaffold_forge(&collection.join(name)).unwrap();
    }

    fn work_in_collection(fixture: &Fixture) -> (PathBuf, String) {
        let collection = fixture.folder("Collection");
        scaffold_forge(&collection.join("Work")).unwrap();
        let id = pick(&collection, PickIntent::Open).unwrap()[0].id.clone();
        (collection, id)
    }

    #[test]
    fn high_6_a_local_alias_of_the_open_forge_or_an_ancestor_holds_it() {
        let fixture = Fixture::new("alias");
        let (collection, id) = work_in_collection(&fixture);
        scaffold_forge(&collection.join("Other")).unwrap();
        let outside = fixture.folder("Outside");
        assert!(!holds_open_forge(&collection));
        root_for(&id).unwrap();

        assert!(holds_open_forge(&collection.join("Work")));
        assert!(holds_open_forge(&collection));
        assert!(holds_open_forge(&fixture.dir));
        assert!(!holds_open_forge(&collection.join("Other")));
        assert!(!holds_open_forge(&outside));
        #[cfg(unix)]
        {
            let link = fixture.dir.join("Alias");
            std::os::unix::fs::symlink(collection.join("Work"), &link).unwrap();
            assert!(holds_open_forge(&link));
        }
        let forges =
            crate::commands::forges::list_forges_under(&collection, "Other", true).unwrap();
        let work = forges.iter().find(|forge| forge.name == "Work").unwrap();
        assert!(
            work.open_through_files,
            "the alias of the open Forge shows as open"
        );
        assert!(!work.is_active);
        assert!(crate::commands::forges::delete_forge_dir(&collection.join("Work")).is_err());
        assert!(crate::commands::forges::rename_forge_dir(&collection, "Work", "Moved").is_err());
        assert!(collection.join("Work/notes").is_dir());

        deactivate();
        assert!(!holds_open_forge(&collection.join("Work")));
    }

    #[test]
    fn medium_10_a_job_pinned_to_a_folder_stops_once_it_is_replaced_or_lost() {
        let fixture = Fixture::new("pin");
        let (collection, id) = work_in_collection(&fixture);
        assert!(!Pin::current().is_folder());
        root_for(&id).unwrap();
        let pin = Pin::current();
        assert!(pin.is_folder());
        assert!(pin.check().is_ok());

        replace_child(&collection, "Work");
        assert!(pin.check().is_err());

        deactivate();
        assert!(pin.check().is_err());
    }

    #[test]
    fn medium_14_missing_settings_keep_the_folder_forge_they_had_selected() {
        let fixture = Fixture::new("mirror");
        let forge = fixture.folder("Forge");
        scaffold_forge(&forge).unwrap();
        let id = pick(&forge, PickIntent::Open).unwrap()[0].id.clone();
        let missing = fixture.dir.join("app/config.json");
        assert_eq!(
            crate::persist::try_read_config_at(&missing)
                .unwrap()
                .active_folder_forge,
            None
        );

        remember_selected(Some(&id)).unwrap();
        assert_eq!(
            crate::persist::try_read_config_at(&missing)
                .unwrap()
                .active_folder_forge,
            Some(id.clone())
        );
        // A folder no longer listed isn't brought back.
        let location = location_of(&id);
        remember_selected(None).unwrap();
        forget(&location, None).unwrap();
        mutate(|store| {
            store.selected = Some(id.clone());
            Ok(())
        })
        .unwrap();
        assert_eq!(
            crate::persist::try_read_config_at(&missing)
                .unwrap()
                .active_folder_forge,
            None
        );
    }

    #[test]
    fn medium_16_an_empty_or_unreadable_folder_keeps_its_row() {
        let fixture = Fixture::new("empty-collection");
        let (collection, _) = work_in_collection(&fixture);
        std::fs::rename(collection.join("Work"), fixture.dir.join("Work aside")).unwrap();

        let rows = list(None);
        assert_eq!(rows.len(), 1);
        assert!(rows[0].unavailable.is_some());
        assert_eq!(rows[0].location.as_deref(), Some("Collection"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::rename(fixture.dir.join("Work aside"), collection.join("Work")).unwrap();
            std::fs::set_permissions(&collection, std::fs::Permissions::from_mode(0o300)).unwrap();
            let rows = list(None);
            std::fs::set_permissions(&collection, std::fs::Permissions::from_mode(0o755)).unwrap();
            assert_eq!(rows.len(), 1);
            assert!(rows[0].unavailable.is_some());
        }
    }

    #[cfg(unix)]
    #[test]
    fn review_3_low_16_an_unreadable_folder_keeps_its_open_forges_id() {
        use std::os::unix::fs::PermissionsExt;
        let fixture = Fixture::new("unreadable-active");
        let (collection, id) = work_in_collection(&fixture);
        std::fs::set_permissions(&collection, std::fs::Permissions::from_mode(0o300)).unwrap();
        let rows = list(Some(&id));
        // Another location's selection leaves this row as the folder itself.
        let elsewhere = list(Some("folder:fedcba9876543210/Elsewhere"));
        std::fs::set_permissions(&collection, std::fs::Permissions::from_mode(0o755)).unwrap();

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, id);
        assert!(rows[0].is_active);
        assert!(rows[0].unavailable.is_some());
        assert_eq!(elsewhere.len(), 1);
        assert_eq!(
            elsewhere[0].id,
            forge_id(&parse_id(&id).unwrap().location, None)
        );
        assert!(!elsewhere[0].is_active);
    }

    #[test]
    fn medium_16_the_open_forge_gone_from_its_folder_keeps_its_row_and_id() {
        let fixture = Fixture::new("missing-child");
        let (collection, id) = work_in_collection(&fixture);
        scaffold_forge(&collection.join("Other")).unwrap();
        std::fs::rename(collection.join("Work"), fixture.dir.join("Work aside")).unwrap();

        let rows = list(Some(&id));
        let work = rows
            .iter()
            .find(|row| row.id == id)
            .expect("the open Forge's row");
        assert!(work.is_active);
        assert!(work.unavailable.is_some());
        let other = rows.iter().find(|row| row.name == "Other").unwrap();
        assert!(other.unavailable.is_none());
    }

    #[test]
    fn item_3_only_the_open_folder_forge_serves_images() {
        let fixture = Fixture::new("images");
        let first = fixture.folder("First");
        let second = fixture.folder("Second");
        for forge in [&first, &second] {
            scaffold_forge(forge).unwrap();
            std::fs::create_dir_all(forge.join("images")).unwrap();
        }
        std::fs::write(first.join("images/first.png"), b"first").unwrap();
        let first_id = pick(&first, PickIntent::Open).unwrap()[0].id.clone();
        let second_id = pick(&second, PickIntent::Open).unwrap()[0].id.clone();
        let image = |name: &str| {
            open_dir().and_then(|dir| crate::forge_images::serve_image_in(&dir, name).ok())
        };

        root_for(&first_id).unwrap();
        assert!(image("/first.png").is_some());
        root_for(&second_id).unwrap();
        assert!(image("/first.png").is_none());
        deactivate();
        assert!(open_dir().is_none());
    }

    #[test]
    fn high_1_a_forge_replaced_under_its_name_is_a_different_forge() {
        let fixture = Fixture::new("child-replaced");
        let (collection, id) = work_in_collection(&fixture);
        let work = root_for(&id).unwrap();
        let note = work.join("notes/plan.md");
        assert!(check_write(&note).is_ok());

        replace_child(&collection, "Work");

        assert!(check_write(&note).is_err());
        let location = parse_id(&id).unwrap().location;
        let refused = add_picked(
            "Collection",
            &bookmark(&collection),
            &PickIntent::Replace { location },
            Some(&id),
        )
        .unwrap_err();
        assert!(refused.contains("different folder"), "{refused}");
        let error = root_for(&id).unwrap_err();
        assert!(error.contains("different folder"), "{error}");
        assert!(check_write(&note).is_err());
    }

    #[test]
    fn medium_10_a_job_gets_its_directory_and_session_from_one_selection() {
        let fixture = Fixture::new("job-target");
        let (_collection, id) = work_in_collection(&fixture);
        let (dir, pin) = dir_and_pin_for(&id).unwrap();
        assert!(dir.ends_with("Work"), "{dir:?}");
        assert!(pin.is_folder());
        assert!(pin.check().is_ok());

        // Loss where the directory and the session used to be looked up apart.
        folder_lost(&parse_id(&id).unwrap().location);
        assert!(
            !Pin::current().is_folder(),
            "a second lookup now reads as ordinary storage"
        );
        assert!(pin.check().is_err(), "the job's own session ended");
    }

    #[test]
    fn high_1_a_replacement_between_prepare_and_commit_is_refused() {
        let fixture = Fixture::new("commit-replaced");
        let (collection, id) = work_in_collection(&fixture);
        let prepared = prepare(&id).unwrap();
        replace_child(&collection, "Work");
        assert!(prepared.commit().is_err());
        assert!(!is_active());
    }

    #[test]
    fn high_1_edits_are_held_for_the_session_the_page_was_bound_to() {
        let fixture = Fixture::new("bound-session");
        let first = fixture.folder("First");
        let second = fixture.folder("Second");
        scaffold_forge(&first).unwrap();
        scaffold_forge(&second).unwrap();
        let first_id = pick(&first, PickIntent::Open).unwrap()[0].id.clone();
        let second_id = pick(&second, PickIntent::Open).unwrap()[0].id.clone();

        let first_root = root_for(&first_id).unwrap();
        page_loaded();
        assert!(check_write(&first_root.join("notes/a.md")).is_ok());

        // A switch commits before the page reloads: nothing it owes lands here.
        let second_root = root_for(&second_id).unwrap();
        let held = check_write(&second_root.join("notes/a.md")).unwrap_err();
        assert_eq!(held, HELD_FOR_ANOTHER_FOLDER);
        // The writers themselves refuse, not only this check.
        let note = second_root.join("notes/a.md");
        assert_eq!(
            crate::persist::write_atomic(&note, b"mine", Some(0o600)).unwrap_err(),
            HELD_FOR_ANOTHER_FOLDER
        );
        assert!(!note.exists());
        assert!(crate::note_file_access::write(&note, |_| Ok(())).is_err());
        // Save as a copy is the person's own choice.
        assert!(explicitly(|| check_write(&second_root.join("notes/a.md"))).is_ok());

        page_loaded();
        assert!(check_write(&second_root.join("notes/a.md")).is_ok());
        // Outside the open folder, nothing is checked here.
        assert!(check_write(&fixture.dir.join("app/x.json")).is_ok());
    }

    #[test]
    fn high_1_opening_the_folder_again_accepts_the_forge_now_there() {
        let fixture = Fixture::new("child-accepted");
        let (collection, id) = work_in_collection(&fixture);
        root_for(&id).unwrap();
        page_loaded();
        replace_child(&collection, "Work");
        assert!(root_for(&id).is_err());

        pick(&collection, PickIntent::Open).unwrap();
        let work = root_for(&id).unwrap();
        // Still held: the page's edits were made in the Forge that was replaced.
        assert_eq!(
            check_write(&work.join("notes/a.md")).unwrap_err(),
            HELD_FOR_ANOTHER_FOLDER
        );
        page_loaded();
        assert!(check_write(&work.join("notes/a.md")).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn high_2_a_forge_with_a_linked_note_folder_is_never_listed_or_opened() {
        let fixture = Fixture::new("linked-category");
        let collection = fixture.folder("Collection");
        scaffold_forge(&collection.join("B")).unwrap();
        std::fs::create_dir_all(collection.join("A")).unwrap();
        std::os::unix::fs::symlink(collection.join("B/notes"), collection.join("A/notes")).unwrap();

        let forges = pick(&collection, PickIntent::Open).unwrap();
        let names: Vec<&str> = forges.iter().map(|forge| forge.name.as_str()).collect();
        assert_eq!(names, ["B"]);
        let location = forges[0].location_id.clone().unwrap();
        assert!(root_for(&forge_id(&location, Some("A"))).is_err());

        // A picked folder that is a Forge only through a link.
        let single = fixture.folder("Single");
        std::os::unix::fs::symlink(collection.join("B/daily"), single.join("daily")).unwrap();
        assert!(pick(&single, PickIntent::Open).is_err());

        // Linked after it was picked: the next lookup refuses it.
        let work = fixture.folder("Work");
        scaffold_forge(&work).unwrap();
        let id = pick(&work, PickIntent::Open).unwrap()[0].id.clone();
        std::fs::remove_dir(work.join("weekly")).unwrap();
        std::os::unix::fs::symlink(collection.join("B/weekly"), work.join("weekly")).unwrap();
        assert!(root_for(&id).is_err());
    }

    #[test]
    fn a_forges_folder_lists_its_forges_like_the_desktop_root() {
        let fixture = Fixture::new("root");
        let dropbox = fixture.folder("Dropbox/Moldavite");
        for name in ["Work", "Personal"] {
            scaffold_forge(&dropbox.join(name)).unwrap();
        }
        std::fs::create_dir_all(dropbox.join("Not a Forge")).unwrap();
        std::fs::create_dir_all(dropbox.join(".hidden/notes")).unwrap();

        let forges = pick(&dropbox, PickIntent::Open).unwrap();

        let names: Vec<&str> = forges.iter().map(|forge| forge.name.as_str()).collect();
        assert_eq!(names, ["Personal", "Work"]);
        assert!(forges
            .iter()
            .all(|forge| forge.location.as_deref() == Some("Moldavite")));
        let work = root_for(&forges[1].id).unwrap();
        assert!(crate::persist::same_file(&work, &dropbox.join("Work")));
        assert_eq!(list(None).len(), 2);
    }

    #[test]
    fn create_forge_in_folder_makes_the_desktop_layout_inside_the_picked_folder() {
        let fixture = Fixture::new("create");
        let folder = fixture.folder("USB/Notes");

        let created = pick(
            &folder,
            PickIntent::Create {
                name: "Field notes".into(),
            },
        )
        .unwrap();

        assert_eq!(created.len(), 1);
        for sub in ["daily", "notes", "weekly", "templates", ".trash"] {
            assert!(folder.join("Field notes").join(sub).is_dir(), "{sub}");
        }
        assert!(pick(
            &folder,
            PickIntent::Create {
                name: "Field notes".into()
            }
        )
        .is_err());
        assert!(pick(
            &folder.join("Field notes"),
            PickIntent::Create { name: "x".into() }
        )
        .is_err());
    }

    #[test]
    fn an_empty_folder_is_not_opened_and_nothing_is_written_into_it() {
        let fixture = Fixture::new("empty");
        let folder = fixture.folder("Empty");
        let error = pick(&folder, PickIntent::Open).unwrap_err();
        assert!(error.contains("Create Forge in folder"), "{error}");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
        assert!(list(None).is_empty());
    }

    #[test]
    fn picking_the_same_folder_again_keeps_one_location() {
        let fixture = Fixture::new("again");
        let forge = fixture.folder("Forge");
        scaffold_forge(&forge).unwrap();
        let first = pick(&forge, PickIntent::Open).unwrap();
        let second = pick(&forge, PickIntent::Open).unwrap();
        assert_eq!(first[0].id, second[0].id);
        assert_eq!(list(None).len(), 1);
    }

    #[test]
    fn a_folder_that_went_away_is_unavailable_and_never_recreated() {
        let fixture = Fixture::new("gone");
        let forge = fixture.folder("Removable/Forge");
        scaffold_forge(&forge).unwrap();
        let id = pick(&forge, PickIntent::Open).unwrap()[0].id.clone();
        std::fs::remove_dir_all(fixture.dir.join("Removable")).unwrap();

        let error = root_for(&id).unwrap_err();
        assert!(error.contains("isn't available"), "{error}");
        assert!(!fixture.dir.join("Removable").exists());
        let listed = list(Some(&id));
        assert_eq!(listed.len(), 1);
        assert!(listed[0].unavailable.is_some());
        assert!(listed[0].is_active);
    }

    #[test]
    fn an_event_from_an_earlier_opening_of_the_folder_is_ignored() {
        let fixture = Fixture::new("event-generation");
        let forge = fixture.folder("Tagged");
        scaffold_forge(&forge).unwrap();
        let id = pick(&forge, PickIntent::Open).unwrap()[0].id.clone();
        let location = parse_id(&id).unwrap().location;
        root_for(&id).unwrap();
        let first = active().as_ref().unwrap().generation;
        let event = |generation| FolderChange {
            id: location.clone(),
            generation,
            kind: "lost".into(),
            paths: Vec::new(),
        };
        assert!(from_current_opening(&event(first)));

        deactivate();
        root_for(&id).unwrap();
        let second = active().as_ref().unwrap().generation;
        assert_ne!(first, second);
        assert!(!from_current_opening(&event(first)));
        assert!(from_current_opening(&event(second)));
    }

    #[test]
    fn an_open_folder_that_goes_away_is_named_in_the_message() {
        let fixture = Fixture::new("open-gone");
        let forge = fixture.folder("Field Forge");
        scaffold_forge(&forge).unwrap();
        let id = pick(&forge, PickIntent::Open).unwrap()[0].id.clone();
        root_for(&id).unwrap();
        std::fs::remove_dir_all(&forge).unwrap();

        let error = root_for(&id).unwrap_err();
        assert!(error.contains("\u{201c}Field Forge\u{201d}"), "{error}");
        assert!(!forge.exists());
    }

    #[test]
    fn a_forge_removed_from_a_forges_folder_is_unavailable_not_recreated() {
        let fixture = Fixture::new("forge-gone");
        let root = fixture.folder("Dropbox/Moldavite");
        scaffold_forge(&root.join("Work")).unwrap();
        let id = pick(&root, PickIntent::Open).unwrap()[0].id.clone();
        root_for(&id).unwrap();
        std::fs::remove_dir_all(root.join("Work")).unwrap();
        assert!(root_for(&id).is_err());
        assert!(!root.join("Work").exists());
    }

    #[test]
    fn forgetting_a_folder_keeps_its_files_and_the_active_one_is_kept() {
        let fixture = Fixture::new("forget");
        let forge = fixture.folder("Forge");
        scaffold_forge(&forge).unwrap();
        let info = pick(&forge, PickIntent::Open).unwrap().remove(0);
        let location = info.location_id.clone().unwrap();
        assert!(forget(&location, Some(&info.id)).is_err());
        forget(&location, None).unwrap();
        assert!(list(None).is_empty());
        assert!(forge.join("notes").is_dir());
    }

    #[test]
    fn choosing_the_folder_again_after_it_moved_restores_access() {
        let fixture = Fixture::new("moved");
        let forge = fixture.folder("Old place/Forge");
        scaffold_forge(&forge).unwrap();
        let info = pick(&forge, PickIntent::Open).unwrap().remove(0);
        let moved = fixture.dir.join("New place");
        std::fs::create_dir_all(&moved).unwrap();
        std::fs::rename(&forge, moved.join("Forge")).unwrap();
        std::fs::remove_dir_all(fixture.dir.join("Old place")).unwrap();

        let location = info.location_id.clone().unwrap();
        let again = pick(&moved.join("Forge"), PickIntent::Replace { location }).unwrap();

        assert_eq!(again[0].id, info.id);
        assert!(crate::persist::same_file(
            &root_for(&info.id).unwrap(),
            &moved.join("Forge")
        ));
    }

    #[test]
    fn the_bookmark_store_is_private_to_the_app() {
        let fixture = Fixture::new("private");
        let forge = fixture.folder("Forge");
        scaffold_forge(&forge).unwrap();
        pick(&forge, PickIntent::Open).unwrap();
        let store = store_path().unwrap();
        assert!(store.starts_with(fixture.dir.join("app")));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&store).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0);
        }
        assert!(!std::fs::read_dir(&forge)
            .unwrap()
            .flatten()
            .any(|entry| entry
                .file_name()
                .to_string_lossy()
                .contains("folder-forges")));
    }

    #[test]
    fn presenter_paths_map_to_the_active_forge_in_its_on_disk_spelling() {
        let fixture = Fixture::new("paths");
        let root = fixture.folder("Moldavite");
        let work = root.join("Work");
        scaffold_forge(&work).unwrap();
        std::fs::write(work.join("notes/Café plan.md"), "x").unwrap();
        let forge = ForgeRef {
            location: "0123456789abcdef".into(),
            name: Some("Work".into()),
        };

        let paths = forge_paths(
            &[
                "Work/notes/Cafe\u{301} plan.md".into(),
                "Personal/notes/a.md".into(),
                "Work/../escape.md".into(),
                "Work".into(),
            ],
            &forge,
            &work,
        );

        assert_eq!(paths, ["notes/Café plan.md"]);
    }

    #[test]
    fn notes_in_a_picked_folder_validate_against_its_root_and_nothing_outside() {
        use crate::validation::validate_path_within_base;
        let fixture = Fixture::new("validate");
        let outside = fixture.folder("Elsewhere");
        let forge = fixture.folder("File Provider Storage/Cafe\u{301} notes 🌿");
        scaffold_forge(&forge).unwrap();
        let id = pick(&forge, PickIntent::Open).unwrap()[0].id.clone();
        let root = root_for(&id).unwrap();

        let note = root.join("notes/Café ☕️ plan.md");
        assert!(validate_path_within_base(&note, &root).is_ok());
        assert!(
            validate_path_within_base(&root.join("notes/../../Elsewhere/x.md"), &root).is_err()
        );
        assert!(validate_path_within_base(&root.join("../Elsewhere/x.md"), &root).is_err());
        std::fs::create_dir_all(root.with_file_name("Cafe\u{301} notes 🌿2")).unwrap();
        assert!(validate_path_within_base(
            &root.with_file_name("Cafe\u{301} notes 🌿2").join("x.md"),
            &root
        )
        .is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, root.join("notes/linked")).unwrap();
            std::os::unix::fs::symlink(outside.join("x.md"), root.join("notes/leaf.md")).unwrap();
            assert!(validate_path_within_base(&root.join("notes/linked/x.md"), &root).is_err());
            assert!(validate_path_within_base(&root.join("notes/leaf.md"), &root).is_err());
        }

        crate::note_file_access::write(&note, |path| {
            crate::persist::write_atomic(path, "# Café".as_bytes(), Some(0o600))
        })
        .unwrap();
        let read = crate::note_file_access::read(&note, |path| {
            std::fs::read_to_string(path).map_err(|error| error.to_string())
        })
        .unwrap();
        assert_eq!(read, "# Café");
        assert!(!outside.join("x.md").exists());
    }

    #[test]
    fn a_symlinked_forge_in_a_forges_folder_is_refused() {
        let fixture = Fixture::new("symlinked-forge");
        let root = fixture.folder("Moldavite");
        scaffold_forge(&root.join("Real")).unwrap();
        let elsewhere = fixture.folder("Elsewhere");
        scaffold_forge(&elsewhere).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&elsewhere, root.join("Linked")).unwrap();
        let forges = pick(&root, PickIntent::Open).unwrap();
        assert_eq!(
            forges
                .iter()
                .map(|forge| forge.name.as_str())
                .collect::<Vec<_>>(),
            ["Real"]
        );
        let location = forges[0].location_id.clone().unwrap();
        assert!(root_for(&forge_id(&location, Some("Linked"))).is_err());
    }

    #[test]
    fn a_pick_keeps_a_remove_and_a_refresh_that_land_while_it_runs() {
        let fixture = Fixture::new("race");
        let mut ids = Vec::new();
        for name in ["One", "Two"] {
            let forge = fixture.folder(name);
            scaffold_forge(&forge).unwrap();
            ids.push(
                pick(&forge, PickIntent::Open).unwrap()[0]
                    .location_id
                    .clone()
                    .unwrap(),
            );
        }
        let (one, two) = (ids[0].clone(), ids[1].clone());
        let old_two = location(&two).unwrap().bookmark;
        let third = fixture.folder("Three");
        scaffold_forge(&third).unwrap();
        let refreshed = bookmark(&fixture.folder("Two"));
        let (forget_one, refresh_two, fresh) = (one.clone(), two.clone(), refreshed.clone());
        BEFORE_COMMIT.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                forget(&forget_one, None).unwrap();
                refresh_bookmark(&refresh_two, &old_two, &fresh).unwrap();
            }))
        });

        pick(&third, PickIntent::Open).unwrap();

        let store = load().unwrap();
        let names: Vec<&str> = store.locations.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["Two", "Three"]);
        assert_eq!(location(&two).unwrap().bookmark, refreshed);
    }

    #[test]
    fn medium_8_a_repick_of_a_folder_removed_meanwhile_still_opens() {
        let fixture = Fixture::new("repick-removed");
        let forge = fixture.folder("Forge");
        scaffold_forge(&forge).unwrap();
        let first = pick(&forge, PickIntent::Open).unwrap()[0]
            .location_id
            .clone()
            .unwrap();
        BEFORE_COMMIT.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || forget(&first, None).unwrap()))
        });

        let again = pick(&forge, PickIntent::Open).unwrap();

        assert_eq!(list(None).len(), 1);
        let root = root_for(&again[0].id).unwrap();
        assert!(crate::persist::same_file(&root, &forge));
    }

    #[test]
    fn a_refresh_applies_only_over_the_bookmark_it_replaces() {
        let fixture = Fixture::new("refresh");
        let forge = fixture.folder("Forge");
        scaffold_forge(&forge).unwrap();
        let id = pick(&forge, PickIntent::Open).unwrap()[0]
            .location_id
            .clone()
            .unwrap();
        let current = location(&id).unwrap().bookmark;

        refresh_bookmark(&id, "an older bookmark", "stale refresh").unwrap();
        assert_eq!(location(&id).unwrap().bookmark, current);
        refresh_bookmark(&id, &current, "new bookmark").unwrap();
        assert_eq!(location(&id).unwrap().bookmark, "new bookmark");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_folder_list_is_left_out_of_backups_after_every_save() {
        let fixture = Fixture::new("backup");
        for name in ["One", "Two"] {
            let forge = fixture.folder(name);
            scaffold_forge(&forge).unwrap();
            pick(&forge, PickIntent::Open).unwrap();
            let store = store_path().unwrap();
            assert!(
                xattr::get(&store, "com.apple.metadata:com_apple_backup_excludeItem")
                    .unwrap()
                    .is_some(),
                "after picking {name}"
            );
        }
    }

    #[test]
    fn medium_15_a_folder_list_that_cant_be_left_out_of_backups_is_never_published() {
        let fixture = Fixture::new("exclusion-fails");
        let one = fixture.folder("One");
        scaffold_forge(&one).unwrap();
        pick(&one, PickIntent::Open).unwrap();
        let store = store_path().unwrap();
        let before = std::fs::read(&store).unwrap();

        FAIL_EXCLUSION.set(true);
        let two = fixture.folder("Two");
        scaffold_forge(&two).unwrap();
        let result = pick(&two, PickIntent::Open);
        FAIL_EXCLUSION.set(false);

        assert!(result.is_err());
        assert_eq!(std::fs::read(&store).unwrap(), before);
        let names: Vec<String> = std::fs::read_dir(store.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["folder-forges.json"], "no temporary file left");
    }

    #[test]
    fn a_bookmark_swapped_into_another_folders_id_is_refused() {
        let fixture = Fixture::new("swap");
        let mut ids = Vec::new();
        for name in ["One", "Two"] {
            let forge = fixture.folder(name);
            scaffold_forge(&forge).unwrap();
            ids.push(pick(&forge, PickIntent::Open).unwrap()[0].id.clone());
        }
        let mut store = load().unwrap();
        let first = store.locations[0].bookmark.clone();
        store.locations[0].bookmark = store.locations[1].bookmark.clone();
        store.locations[1].bookmark = first;
        save(&store).unwrap();

        for id in &ids {
            let error = root_for(id).unwrap_err();
            assert!(error.contains("Choose it again"), "{error}");
            assert!(!is_active());
        }
    }

    #[test]
    fn choosing_a_different_folder_to_replace_one_is_refused() {
        let fixture = Fixture::new("replace-other");
        let forge = fixture.folder("Forge");
        scaffold_forge(&forge).unwrap();
        let info = pick(&forge, PickIntent::Open).unwrap().remove(0);
        let other = fixture.folder("Other");
        scaffold_forge(&other).unwrap();

        let location = info.location_id.clone().unwrap();
        assert!(pick(&other, PickIntent::Replace { location }).is_err());
        assert!(crate::persist::same_file(
            &root_for(&info.id).unwrap(),
            &forge
        ));
    }

    fn location_of(id: &str) -> String {
        parse_id(id).unwrap().location
    }

    #[test]
    fn an_open_single_forge_folder_names_no_forge_inside_it() {
        let fixture = Fixture::new("kind-forge");
        let forge = fixture.folder("Forge");
        scaffold_forge(&forge).unwrap();
        let id = pick(&forge, PickIntent::Open).unwrap()[0].id.clone();
        root_for(&id).unwrap();

        let location = location_of(&id);
        for child in ["notes", "daily"] {
            assert!(
                root_for(&forge_id(&location, Some(child))).is_err(),
                "{child}"
            );
        }
    }

    #[test]
    fn an_open_forges_folder_serves_only_the_forges_it_lists() {
        let fixture = Fixture::new("kind-forges");
        let root = fixture.folder("Moldavite");
        scaffold_forge(&root.join("Work")).unwrap();
        std::fs::create_dir_all(root.join("Photos")).unwrap();
        let id = pick(&root, PickIntent::Open).unwrap()[0].id.clone();
        root_for(&id).unwrap();

        let location = location_of(&id);
        assert!(root_for(&forge_id(&location, None)).is_err());
        assert!(root_for(&forge_id(&location, Some("Photos"))).is_err());
        assert!(root_for(&forge_id(&location, Some("Missing"))).is_err());
        assert!(!root.join("Missing").exists());
    }

    #[test]
    fn a_switch_changes_nothing_until_it_is_committed() {
        let fixture = Fixture::new("commit");
        let first = fixture.folder("First");
        scaffold_forge(&first).unwrap();
        let second = fixture.folder("Second");
        scaffold_forge(&second).unwrap();
        let first_id = pick(&first, PickIntent::Open).unwrap()[0].id.clone();
        let second_id = pick(&second, PickIntent::Open).unwrap()[0].id.clone();
        root_for(&first_id).unwrap();

        let prepared = prepare(&second_id).unwrap();
        assert!(crate::persist::same_file(prepared.dir(), &second));
        assert_eq!(
            active_location().as_deref(),
            Some(location_of(&first_id).as_str())
        );
        drop(prepared);
        assert!(!native::folder_is_open(&location_of(&second_id)));
        assert!(native::folder_is_open(&location_of(&first_id)));

        let dir = prepare(&second_id).unwrap().commit().unwrap();
        assert!(crate::persist::same_file(&dir, &second));
        assert_eq!(
            active_location().as_deref(),
            Some(location_of(&second_id).as_str())
        );
        assert!(!native::folder_is_open(&location_of(&first_id)));
    }

    #[test]
    fn medium_7_access_stays_open_while_any_preparation_or_the_session_holds_it() {
        let fixture = Fixture::new("two-preparations");
        let forge = fixture.folder("Forge");
        scaffold_forge(&forge).unwrap();
        let id = pick(&forge, PickIntent::Open).unwrap()[0].id.clone();
        let location = location_of(&id);

        let first = prepare(&id).unwrap();
        let second = prepare(&id).unwrap();
        drop(first);
        assert!(native::folder_is_open(&location));
        second.commit().unwrap();
        assert!(native::folder_is_open(&location));

        // A preparation dropped after the session opened leaves it open too.
        let late = prepare(&id).unwrap();
        drop(late);
        assert!(native::folder_is_open(&location));
        assert!(root_for(&id).is_ok());
    }

    #[test]
    fn medium_7_remove_rechecks_after_the_alert_and_refuses_an_open_folder() {
        let fixture = Fixture::new("remove-recheck");
        let forge = fixture.folder("Forge");
        scaffold_forge(&forge).unwrap();
        let id = pick(&forge, PickIntent::Open).unwrap()[0].id.clone();
        let location = location_of(&id);

        // The folder became the open Forge while the alert was up.
        let result = forget_confirmed(
            &location,
            || Ok(None),
            |_| {
                root_for(&id).unwrap();
                Ok(true)
            },
        );
        assert!(result.is_err());
        assert!(native::folder_is_open(&location));
        assert_eq!(list(None).len(), 1);
        deactivate();

        // Or the selection was saved for it meanwhile.
        let selected = std::cell::Cell::new(None);
        let result = forget_confirmed(
            &location,
            || Ok(selected.take()),
            |_| {
                selected.set(Some(id.clone()));
                Ok(true)
            },
        );
        assert!(result.is_err());
        assert_eq!(list(None).len(), 1);

        // Or a switch to it is under way.
        let prepared = prepare(&id).unwrap();
        assert!(forget(&location, None).is_err());
        assert!(native::folder_is_open(&location));
        drop(prepared);
        forget(&location, None).unwrap();
        assert!(list(None).is_empty());
        assert!(!native::folder_is_open(&location));
    }

    #[test]
    fn a_failed_switch_closes_the_access_it_opened_and_keeps_the_open_forge() {
        let fixture = Fixture::new("failed-switch");
        let first = fixture.folder("First");
        scaffold_forge(&first).unwrap();
        let collection = fixture.folder("Collection");
        scaffold_forge(&collection.join("Work")).unwrap();
        let first_id = pick(&first, PickIntent::Open).unwrap()[0].id.clone();
        let work_id = pick(&collection, PickIntent::Open).unwrap()[0].id.clone();
        root_for(&first_id).unwrap();

        let missing = forge_id(&location_of(&work_id), Some("Gone"));
        assert!(prepare(&missing).is_err());
        assert!(root_for(&missing).is_err());

        assert!(!native::folder_is_open(&location_of(&work_id)));
        assert_eq!(
            active_location().as_deref(),
            Some(location_of(&first_id).as_str())
        );
        assert!(native::folder_is_open(&location_of(&first_id)));
    }

    #[test]
    fn removing_a_folder_waits_for_the_persons_own_yes() {
        let fixture = Fixture::new("forget-confirm");
        let forge = fixture.folder("Field notes");
        scaffold_forge(&forge).unwrap();
        let location = pick(&forge, PickIntent::Open).unwrap()[0]
            .location_id
            .clone()
            .unwrap();

        let mut asked = Vec::new();
        let removed = forget_confirmed(
            &location,
            || Ok(None),
            |name| {
                asked.push(name.to_string());
                Ok(false)
            },
        )
        .unwrap();
        assert!(!removed);
        assert_eq!(asked, ["Field notes"]);
        assert_eq!(list(None).len(), 1);

        assert!(forget_confirmed(&location, || Ok(None), |_| Ok(true)).unwrap());
        assert!(list(None).is_empty());
        assert!(forge.join("notes").is_dir());
    }

    #[test]
    fn relinking_the_open_forge_needs_the_forge_it_had_open() {
        let fixture = Fixture::new("relink-child");
        let collection = fixture.folder("Collection");
        scaffold_forge(&collection.join("Work")).unwrap();
        scaffold_forge(&collection.join("Home")).unwrap();
        let picked = pick(&collection, PickIntent::Open).unwrap();
        let work = picked
            .iter()
            .find(|forge| forge.name == "Work")
            .unwrap()
            .id
            .clone();
        let location = location_of(&work);
        let before = location_of_store(&location);
        std::fs::remove_dir_all(collection.join("Work")).unwrap();

        let name = "Collection";
        let error = add_picked(
            name,
            &bookmark(&collection),
            &PickIntent::Replace {
                location: location.clone(),
            },
            Some(&work),
        )
        .unwrap_err();
        assert!(error.contains("Work"), "{error}");
        assert_eq!(location_of_store(&location), before);
    }

    #[test]
    fn relinking_a_folder_that_holds_no_forge_any_more_is_an_error_not_a_cancel() {
        let fixture = Fixture::new("relink-empty");
        let collection = fixture.folder("Collection");
        scaffold_forge(&collection.join("Work")).unwrap();
        let location = pick(&collection, PickIntent::Open).unwrap()[0]
            .location_id
            .clone()
            .unwrap();
        std::fs::remove_dir_all(collection.join("Work")).unwrap();

        let result = pick(&collection, PickIntent::Replace { location });
        assert!(result.is_err(), "{result:?}");
    }

    fn location_of_store(id: &str) -> Option<String> {
        load()
            .unwrap()
            .locations
            .into_iter()
            .find(|location| location.id == id)
            .map(|location| location.bookmark)
    }

    #[test]
    fn an_open_forge_replaced_by_another_folder_at_its_path_is_not_served() {
        let fixture = Fixture::new("replaced-root");
        let forge = fixture.folder("Forge");
        scaffold_forge(&forge).unwrap();
        let id = pick(&forge, PickIntent::Open).unwrap()[0].id.clone();
        root_for(&id).unwrap();

        std::fs::rename(&forge, fixture.dir.join("Moved")).unwrap();
        scaffold_forge(&forge).unwrap();

        if let Ok(root) = root_for(&id) {
            assert!(!crate::persist::same_file(&root, &forge));
        }
    }

    #[test]
    fn a_lost_folder_ends_the_open_session() {
        let fixture = Fixture::new("lost");
        let forge = fixture.folder("Forge");
        scaffold_forge(&forge).unwrap();
        let id = pick(&forge, PickIntent::Open).unwrap()[0].id.clone();
        root_for(&id).unwrap();
        let location = location_of(&id);

        folder_lost(&location);
        assert!(!is_active());
        assert!(!native::folder_is_open(&location));
    }

    #[cfg(unix)]
    #[test]
    fn a_forge_created_in_a_picked_folder_keeps_the_folders_own_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let fixture = Fixture::new("create-mode");
        let picked = fixture.folder("Dropbox");
        let sibling = picked.join("sibling");
        std::fs::create_dir(&sibling).unwrap();
        pick(
            &picked,
            PickIntent::Create {
                name: "Work".into(),
            },
        )
        .unwrap();
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&picked.join("Work")), mode(&sibling));
    }

    #[test]
    fn remembering_no_selection_writes_nothing_when_no_folder_was_ever_picked() {
        let _fixture = Fixture::new("no-store");
        remember_selected(None).unwrap();
        assert!(!store_path().unwrap().exists());
    }

    #[test]
    fn folder_forges_reach_the_app_without_paths_on_this_device() {
        let fixture = Fixture::new("no-paths");
        let single = fixture.folder("Single");
        scaffold_forge(&single).unwrap();
        let collection = fixture.folder("Collection");
        scaffold_forge(&collection.join("Work")).unwrap();
        let mut infos = pick(&single, PickIntent::Open).unwrap();
        infos.extend(pick(&collection, PickIntent::Open).unwrap());
        infos.extend(list(None));

        let device = fixture.dir.to_string_lossy().into_owned();
        for info in infos {
            assert!(!info.path.starts_with('/'), "{}", info.path);
            assert!(!info.path.contains(&device), "{}", info.path);
        }
    }
}
