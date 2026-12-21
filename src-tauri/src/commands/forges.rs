//! Forge management commands: list, create, rename, delete, set-active,
//! set forges root.
//!
//! A "Forge" is a directory under `forges_root` that contains a notes tree
//! (`daily/`, `notes/`, etc.). Switching the active Forge swaps the entire
//! root path that the rest of the backend resolves through `paths::get_notes_dir`.
//! Forge names are single safe directory components; successful switches also
//! rebuild Forge-scoped indexes and restart the watcher before consumers proceed.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use tauri::{AppHandle, Manager, State};

use crate::backlinks_index::BacklinksIndex;
#[cfg(desktop)]
use crate::forge_watcher;
use crate::forge_watcher::{RecentWrites, WatcherSlot};
#[cfg(desktop)]
use crate::paths::DEFAULT_FORGE_NAME;
use crate::paths::{get_active_forge_name, get_forges_root};
use crate::persist::{try_read_config, write_config};
use crate::types::ForgeInfo;
use crate::validation::{is_safe_filename, validate_path_within_base};

/// A directory looks like a Forge if it contains at least one of the
/// expected note subdirs.
pub(crate) fn looks_like_forge(dir: &Path) -> bool {
    if fs::symlink_metadata(dir)
        .map(|metadata| metadata.file_type().is_symlink())
        .unwrap_or(true)
    {
        return false;
    }
    if !dir.is_dir() {
        return false;
    }
    for sub in ["daily", "notes", "weekly", "templates"] {
        if dir.join(sub).is_dir() {
            return true;
        }
    }
    false
}

/// Validate a Forge name. Stricter than `is_safe_filename` — disallow
/// dotfiles and reserve `.trash` style names.
pub(crate) fn is_valid_forge_name(name: &str) -> bool {
    if !is_safe_filename(name) {
        return false;
    }
    if name.starts_with('.') {
        return false;
    }
    // Avoid Windows-y reserved names just in case.
    let upper = name.to_uppercase();
    if matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        return false;
    }
    // 64-char cap is plenty for a folder name and sidesteps fs limits.
    if name.chars().count() > 64 {
        return false;
    }
    true
}

/// Scaffold an empty Forge at `path` with the standard subdirs, leaving
/// permissions as the folder it is in gives them. A Forge in a folder picked
/// in Files uses this.
pub(crate) fn scaffold_forge_dirs(path: &Path) -> Result<(), String> {
    scaffold_forge_in(path, true)
}

/// Scaffold an empty Forge at `path` with the standard subdirs.
pub(crate) fn scaffold_forge(path: &Path) -> Result<(), String> {
    scaffold_forge_in(path, false)
}

fn scaffold_forge_in(path: &Path, external: bool) -> Result<(), String> {
    crate::paths::create_forge_dir_all(path, external)
        .map_err(|e| format!("Failed to create Forge dir: {}", e))?;
    for sub in ["daily", "notes", "weekly", "templates", ".trash"] {
        crate::paths::create_forge_dir_all(&path.join(sub), external)
            .map_err(|e| format!("Failed to create the Forge's {sub} folder: {e}"))?;
    }
    Ok(())
}

fn ensure_forge_at(path: &Path) -> Result<PathBuf, String> {
    if fs::symlink_metadata(path)
        .map(|metadata| metadata.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err("Refusing to use a symlinked Forge".to_string());
    }
    if !path.is_dir() {
        scaffold_forge(path)?;
    }
    Ok(path.to_path_buf())
}

/// The open folder Forge's id, on iOS only: elsewhere a folder Forge in an
/// imported config must never decide where notes are read or written.
pub(crate) fn folder_forge_in(config: &crate::types::AppConfig) -> Option<String> {
    if cfg!(target_os = "ios") {
        config.active_folder_forge.clone()
    } else {
        None
    }
}

pub(crate) fn active_folder_forge() -> Result<Option<String>, String> {
    Ok(folder_forge_in(&try_read_config()?))
}

pub(crate) fn ensure_active_forge() -> Result<PathBuf, String> {
    let forge = if try_read_config()?.active_synced_forge {
        crate::cloud_forge::root()?
    } else if let Some(id) = active_folder_forge()? {
        // Settings from before the selection was mirrored get it here.
        if let Err(error) = crate::folder_forges::remember_selected(Some(&id)) {
            log::warn!("[folder forge] {error}");
        }
        crate::folder_forges::root_for(&id)?
    } else {
        ensure_forge_at(&get_forges_root()?.join(get_active_forge_name()?))?
    };
    recover_asides_soon(forge.clone());
    Ok(forge)
}

/// Whether the retained local selection is the open Forge, not iCloud or a folder.
fn local_forge_is_active() -> Result<bool, String> {
    let config = try_read_config()?;
    Ok(!config.active_synced_forge && folder_forge_in(&config).is_none())
}

fn recover_asides_soon(forge: PathBuf) {
    tauri::async_runtime::spawn_blocking(move || {
        let found = crate::commands::locking::recover_asides(&forge);
        if found > 0 {
            log::info!("[forge] recovered {found} note copies an interrupted lock left aside");
        }
    });
}

/// The local Forges under `root`, sorted; one is open when it is the active
/// local Forge or holds the open folder Forge under another path.
pub(crate) fn list_forges_under(
    root: &Path,
    active: &str,
    local_active: bool,
) -> Result<Vec<ForgeInfo>, String> {
    let mut out: Vec<ForgeInfo> = Vec::new();
    if root.exists() {
        let entries =
            fs::read_dir(root).map_err(|e| format!("Failed to read forges root: {}", e))?;
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            if !path.is_dir() {
                continue;
            }
            if !looks_like_forge(&path) {
                continue;
            }
            out.push(ForgeInfo {
                id: name.to_string(),
                is_synced: false,
                name: name.to_string(),
                path: path.to_string_lossy().to_string(),
                is_active: local_active && same_forge(root, name, active),
                open_through_files: crate::folder_forges::holds_open_forge(&path),
                ..Default::default()
            });
        }
    }
    out.sort_by_key(|f| f.name.to_lowercase());
    Ok(out)
}

#[tauri::command]
pub(crate) fn list_forges() -> Result<Vec<ForgeInfo>, String> {
    let root = get_forges_root()?;
    let active = get_active_forge_name()?;
    let config = try_read_config()?;
    let synced = config.active_synced_forge;
    let folder = folder_forge_in(&config);
    let local_active = !synced && folder.is_none();
    let mut out = list_forges_under(&root, &active, local_active)?;
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    out.push(ForgeInfo {
        id: crate::cloud_forge::FORGE_ID.to_string(),
        name: "Synced Forge".to_string(),
        is_synced: true,
        path: crate::cloud_forge::root()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default(),
        is_active: synced,
        ..Default::default()
    });
    if cfg!(target_os = "ios") {
        out.extend(crate::folder_forges::list(folder.as_deref()));
    }
    Ok(out)
}

#[tauri::command]
pub(crate) fn create_forge(name: String) -> Result<ForgeInfo, String> {
    if !is_valid_forge_name(&name) {
        return Err("Invalid Forge name".to_string());
    }
    let root = get_forges_root()?;
    fs::create_dir_all(&root).map_err(|e| format!("Failed to create forges root: {}", e))?;
    let path = root.join(&name);
    if path.exists() {
        return Err(format!("A Forge named \"{}\" already exists", name));
    }
    scaffold_forge(&path)?;
    Ok(ForgeInfo {
        id: name.clone(),
        is_synced: false,
        name: name.clone(),
        path: path.to_string_lossy().to_string(),
        is_active: false,
        ..Default::default()
    })
}

#[tauri::command]
pub(crate) async fn set_active_forge(
    name: String,
    app: AppHandle,
    recent: State<'_, Arc<RecentWrites>>,
    index: State<'_, Arc<BacklinksIndex>>,
) -> Result<String, String> {
    if name == crate::cloud_forge::FORGE_ID {
        let target = crate::cloud_forge::connect(&app).await?;
        let scaffold = target.clone();
        tauri::async_runtime::spawn_blocking(move || {
            // Validate each expected directory against the initial cloud
            // snapshot before creating it; a placeholder is not a new folder.
            for sub in ["daily", "notes", "weekly", "templates", ".trash"] {
                let directory = scaffold.join(sub);
                crate::note_file_access::write(&directory, |path| {
                    fs::create_dir_all(path).map_err(|error| error.to_string())
                })?;
            }
            Ok::<_, String>(())
        })
        .await
        .map_err(|error| error.to_string())??;
        let mut cfg = try_read_config()?;
        cfg.active_synced_forge = true;
        cfg.active_folder_forge = None;
        write_config(&cfg)?;
        crate::folder_forges::deactivate();
        refresh_active_forge(&app, recent.inner().clone(), index.inner().clone(), target);
        crate::cloud_forge::activated(&app);
        return Ok(name);
    }
    if crate::folder_forges::parse_id(&name).is_some() {
        if !cfg!(target_os = "ios") {
            return Err("Folders from Files are available on iPhone and iPad.".into());
        }
        // Check the Forge with its folder opened alongside the current one,
        // save the choice, and only then let the folder replace the open one.
        // A failure on the way leaves the open Forge and its access as they were.
        let id = name.clone();
        let prepared =
            tauri::async_runtime::spawn_blocking(move || crate::folder_forges::prepare(&id))
                .await
                .map_err(|error| error.to_string())??;
        let mut cfg = try_read_config()?;
        let previous = (cfg.active_synced_forge, cfg.active_folder_forge.clone());
        cfg.active_synced_forge = false;
        cfg.active_folder_forge = Some(name.clone());
        write_config(&cfg)?;
        let target = match prepared.commit() {
            Ok(target) => target,
            Err(error) => {
                (cfg.active_synced_forge, cfg.active_folder_forge) = previous;
                write_config(&cfg)?;
                return Err(error);
            }
        };
        refresh_active_forge(&app, recent.inner().clone(), index.inner().clone(), target);
        return Ok(name);
    }
    if !is_valid_forge_name(&name) {
        return Err("Invalid Forge name".to_string());
    }
    let root = get_forges_root()?;
    let target = root.join(&name);
    validate_path_within_base(&target, &root)
        .map_err(|_| "Refusing to use a symlinked Forge".to_string())?;
    if !target.is_dir() {
        return Err(format!("Forge \"{}\" does not exist", name));
    }
    if !looks_like_forge(&target) {
        // It's a plain dir that hasn't been scaffolded — make it a Forge.
        validate_path_within_base(&target, &root)
            .map_err(|_| "Refusing to use a symlinked Forge".to_string())?;
        scaffold_forge(&target)?;
    }
    let mut cfg = try_read_config()?;
    cfg.forges_root = Some(root.to_string_lossy().to_string());
    cfg.active_forge = Some(name.clone());
    cfg.active_synced_forge = false;
    cfg.active_folder_forge = None;
    // Clear the deprecated single-Forge field so subsequent reads use the
    // forges_root + active_forge pair only.
    cfg.notes_directory = None;
    write_config(&cfg)?;
    crate::folder_forges::deactivate();

    refresh_active_forge(&app, recent.inner().clone(), index.inner().clone(), target);
    Ok(name)
}

pub(crate) fn refresh_active_forge(
    app: &AppHandle,
    recent: Arc<RecentWrites>,
    index: Arc<BacklinksIndex>,
    target: PathBuf,
) {
    // The new Forge may sit outside the static asset scope, which would leave
    // every embedded image unreachable until the next launch.
    crate::paths::grant_forge_asset_access(app, &target);
    let slot = app.try_state::<WatcherSlot>();
    // Stop the old watcher before clearing `recent`, so an event still in
    // flight from the previous Forge cannot repopulate it after the clear.
    if let Some(slot) = &slot {
        slot.replace(None);
    }
    recent.clear();
    // Bump the index generation first: the new watcher's writes carry it, and
    // a batch still in flight from the old one carries the previous one.
    let rebuild = index.prepare_rebuild(target.clone());
    #[cfg(desktop)]
    match forge_watcher::spawn(app.clone(), recent.clone()) {
        Ok(handle) => {
            if let Some(slot) = &slot {
                slot.replace(Some(handle));
            }
        }
        Err(e) => log::warn!("[forge] watcher respawn failed: {}", e),
    }
    // Rebuild the backlinks index off-thread so the UI doesn't block.
    tauri::async_runtime::spawn_blocking(rebuild);
    // Swap the semantic index over to the new Forge (async, no-op if the
    // feature is disabled).
    crate::commands::semantic::on_forge_switched(app.clone());
    // The keyword index is per-Forge and lives outside the vault; reconcile
    // the incoming one off-thread. Search falls back to the scan until it lands.
    crate::activity_log::spawn_catch_up(target.clone());
    recover_asides_soon(target.clone());
    crate::search_index::spawn_reconcile(target);
}

#[tauri::command]
pub(crate) fn rename_forge(
    old_name: String,
    new_name: String,
    app: AppHandle,
    recent: State<'_, Arc<RecentWrites>>,
    index: State<'_, Arc<BacklinksIndex>>,
) -> Result<ForgeInfo, String> {
    if !is_valid_forge_name(&old_name) || !is_valid_forge_name(&new_name) {
        return Err("Invalid Forge name".to_string());
    }
    let root = get_forges_root()?;
    let was_active = same_forge(&root, &old_name, &get_active_forge_name()?);
    if old_name == new_name {
        let path = root.join(&old_name);
        return Ok(ForgeInfo {
            id: old_name.clone(),
            is_synced: false,
            name: old_name,
            path: path.to_string_lossy().to_string(),
            is_active: local_forge_is_active()? && was_active,
            ..Default::default()
        });
    }
    let to = rename_forge_dir(&root, &old_name, &new_name)?;

    // If the renamed Forge was active, update the config so it stays active
    // under the new name.
    let mut cfg = try_read_config()?;
    if was_active {
        cfg.active_forge = Some(new_name.clone());
        write_config(&cfg)?;
        if local_forge_is_active()? {
            refresh_active_forge(
                &app,
                recent.inner().clone(),
                index.inner().clone(),
                to.clone(),
            );
        }
    }

    Ok(ForgeInfo {
        id: new_name.clone(),
        is_synced: false,
        name: new_name.clone(),
        path: to.to_string_lossy().to_string(),
        is_active: local_forge_is_active()? && was_active,
        ..Default::default()
    })
}

pub(crate) fn rename_forge_dir(
    root: &Path,
    old_name: &str,
    new_name: &str,
) -> Result<PathBuf, String> {
    let from = root.join(old_name);
    let to = root.join(new_name);
    if !from.is_dir() {
        return Err(format!("Forge \"{}\" does not exist", old_name));
    }
    if crate::folder_forges::holds_open_forge(&from) {
        return Err(OPEN_THROUGH_FILES.to_string());
    }
    if to.exists() && !crate::persist::is_case_only_rename(&from, &to) {
        return Err(format!("A Forge named \"{}\" already exists", new_name));
    }
    // Filed under the old path's hash, the index would outlive the rename as a
    // full-text copy of the notes that no later delete_forge finds.
    crate::search_index::delete_for(&from);
    let activity = crate::activity_log::detach(&from);
    fs::rename(&from, &to).map_err(|e| format!("Failed to rename Forge: {}", e))?;
    crate::activity_log::reattach(activity, &to);
    Ok(to)
}

const OPEN_THROUGH_FILES: &str = "This Forge is open through Files. Switch to another Forge first.";

#[tauri::command]
pub(crate) fn delete_forge(name: String) -> Result<(), String> {
    if !is_valid_forge_name(&name) {
        return Err("Invalid Forge name".to_string());
    }
    let root = get_forges_root()?;
    if local_forge_is_active()? && same_forge(&root, &name, &get_active_forge_name()?) {
        return Err("Switch to another Forge before deleting the active Forge.".to_string());
    }
    let path = root.join(&name);
    if !path.is_dir() {
        return Err(format!("Forge \"{}\" does not exist", name));
    }
    // Before the directory goes: the index is filed under the hash of the
    // Forge's canonical path, which stops resolving once it is gone.
    crate::search_index::delete_for(&path);
    crate::activity_log::delete_for(&path);
    delete_forge_dir(&path)
}

/// Remove a Forge directory, refusing a symlinked leaf so `remove_dir_all`
/// can never be pointed at an arbitrary target through a symlink named like
/// a Forge.
pub(crate) fn delete_forge_dir(path: &Path) -> Result<(), String> {
    if fs::symlink_metadata(path)
        .map(|metadata| metadata.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err("Refusing to delete a symlinked Forge".to_string());
    }
    if crate::folder_forges::holds_open_forge(path) {
        return Err(OPEN_THROUGH_FILES.to_string());
    }
    fs::remove_dir_all(path).map_err(|e| format!("Failed to delete Forge: {}", e))?;
    Ok(())
}

#[derive(Clone, Copy)]
#[cfg(desktop)]
pub(crate) enum StorageLocationKind {
    ForgesRoot,
    /// Validation rules for a single Forge directory rather than the root that
    /// holds them all — chiefly, refusing to sit a Forge inside a system or
    /// cloud-managed location.
    ///
    /// Nothing in the app constructs this today: its only caller was
    /// `set_notes_directory`, removed in 2.0 for fragmenting Forges. The rules
    /// and their tests are kept because they are the specification any future
    /// Forge-mover has to satisfy, and rewriting them from memory later is how
    /// a guard comes back weaker than it went out.
    #[allow(dead_code)]
    NotesDirectory,
}

#[derive(Clone, Copy)]
#[cfg(desktop)]
enum LocationPlatform {
    MacOs,
    Windows,
    Linux,
}

#[cfg(desktop)]
pub(crate) fn strip_windows_verbatim_prefix(path: &Path) -> PathBuf {
    let value = path.to_string_lossy();
    if value
        .get(..8)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(r"\\?\UNC\"))
    {
        return PathBuf::from(format!(r"\\{}", &value[8..]));
    }
    if let Some(without_prefix) = value.strip_prefix(r"\\?\") {
        return PathBuf::from(without_prefix);
    }
    path.to_path_buf()
}

#[cfg(desktop)]
fn normalize_windows_path(path: &Path) -> String {
    strip_windows_verbatim_prefix(path)
        .to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

#[cfg(desktop)]
fn windows_path_has_valid_shape(path: &Path) -> bool {
    let path = strip_windows_verbatim_prefix(path)
        .to_string_lossy()
        .replace('/', "\\");
    if path
        .split('\\')
        .any(|component| matches!(component, "." | ".."))
    {
        return false;
    }

    let bytes = path.as_bytes();
    let is_drive_absolute =
        bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\';
    if is_drive_absolute {
        return true;
    }

    let Some(share) = path.strip_prefix(r"\\") else {
        return false;
    };
    let mut components = share.split('\\');
    components.next().is_some_and(|server| !server.is_empty())
        && components.next().is_some_and(|share| !share.is_empty())
}

#[cfg(desktop)]
fn windows_path_is_within(candidate: &str, root: &str) -> bool {
    candidate == root
        || candidate
            .strip_prefix(root)
            .is_some_and(|suffix| suffix.starts_with('\\'))
}

#[cfg(desktop)]
fn macos_forbidden_prefixes(kind: StorageLocationKind) -> &'static [&'static str] {
    const FORGES_ROOT: &[&str] = &[
        "/system",
        "/usr",
        "/bin",
        "/sbin",
        "/etc",
        "/var",
        "/private/var",
        "/private/etc",
        "/library",
        "/applications",
        "/cores",
        "/dev",
    ];
    const NOTES_DIRECTORY: &[&str] = &[
        "/system",
        "/usr",
        "/bin",
        "/sbin",
        "/etc",
        "/var",
        "/private/var",
        "/private/etc",
        "/library",
        "/applications",
        "/cores",
        "/dev",
        "/tmp",
        "/private/tmp",
    ];

    match kind {
        StorageLocationKind::ForgesRoot => FORGES_ROOT,
        StorageLocationKind::NotesDirectory => NOTES_DIRECTORY,
    }
}

#[cfg(desktop)]
fn system_directory_error(kind: StorageLocationKind, platform: LocationPlatform) -> String {
    match (kind, platform) {
        (StorageLocationKind::ForgesRoot, LocationPlatform::MacOs) => {
            "Cannot use system directories".to_string()
        }
        (StorageLocationKind::NotesDirectory, LocationPlatform::MacOs) => {
            "Cannot use system directories for notes storage".to_string()
        }
        (StorageLocationKind::ForgesRoot, LocationPlatform::Windows) => {
            "Forges root cannot be inside Windows system directories".to_string()
        }
        (StorageLocationKind::NotesDirectory, LocationPlatform::Windows) => {
            "Notes directory cannot be inside Windows system directories".to_string()
        }
        (StorageLocationKind::ForgesRoot, LocationPlatform::Linux) => {
            "Forges root cannot be inside Linux system directories".to_string()
        }
        (StorageLocationKind::NotesDirectory, LocationPlatform::Linux) => {
            "Notes directory cannot be inside Linux system directories".to_string()
        }
    }
}

#[cfg(desktop)]
fn validate_storage_location_for_platform(
    candidate: &Path,
    home: Option<&Path>,
    windows_system_directories: &[PathBuf],
    platform: LocationPlatform,
    kind: StorageLocationKind,
) -> Result<(), String> {
    match platform {
        LocationPlatform::MacOs => {
            let path_str = candidate.to_string_lossy().to_lowercase();
            if macos_forbidden_prefixes(kind)
                .iter()
                .any(|prefix| path_str.starts_with(prefix))
            {
                return Err(system_directory_error(kind, platform));
            }

            let home = home.ok_or("Could not determine home directory")?;
            if !candidate.starts_with(home) && !candidate.starts_with("/Volumes/") {
                return Err(match kind {
                    StorageLocationKind::ForgesRoot => {
                        "Forges root must be in your home folder or on an external volume"
                            .to_string()
                    }
                    StorageLocationKind::NotesDirectory => {
                        "Notes directory must be in your home folder or on an external volume"
                            .to_string()
                    }
                });
            }
        }
        LocationPlatform::Windows => {
            if !windows_path_has_valid_shape(candidate) {
                return Err(match kind {
                    StorageLocationKind::ForgesRoot => {
                        "Forges root must be an absolute drive or UNC path without . or .. components"
                            .to_string()
                    }
                    StorageLocationKind::NotesDirectory => {
                        "Notes directory must be an absolute drive or UNC path without . or .. components"
                            .to_string()
                    }
                });
            }

            let candidate = normalize_windows_path(candidate);
            const BASELINE_SYSTEM_DIRECTORIES: &[&str] = &[
                r"C:\Windows",
                r"C:\Program Files",
                r"C:\Program Files (x86)",
                r"C:\ProgramData",
            ];
            let is_system_directory = BASELINE_SYSTEM_DIRECTORIES
                .iter()
                .map(|root| normalize_windows_path(Path::new(root)))
                .chain(
                    windows_system_directories
                        .iter()
                        .map(|root| normalize_windows_path(root)),
                )
                .any(|root| !root.is_empty() && windows_path_is_within(&candidate, &root));
            if is_system_directory {
                return Err(system_directory_error(kind, platform));
            }
        }
        LocationPlatform::Linux => {
            const FORBIDDEN: &[&str] = &[
                "/usr", "/bin", "/sbin", "/etc", "/boot", "/proc", "/sys", "/dev",
            ];
            if FORBIDDEN.iter().any(|root| candidate.starts_with(root)) {
                return Err(system_directory_error(kind, platform));
            }

            let home = home.ok_or("Could not determine home directory")?;
            let is_valid_location = candidate.starts_with(home)
                || ["/mnt", "/media", "/run/media"]
                    .iter()
                    .any(|root| candidate.starts_with(root));
            if !is_valid_location {
                return Err(match kind {
                    StorageLocationKind::ForgesRoot => {
                        "Forges root must be in your home folder or under /mnt, /media, or /run/media"
                            .to_string()
                    }
                    StorageLocationKind::NotesDirectory => {
                        "Notes directory must be in your home folder or under /mnt, /media, or /run/media"
                            .to_string()
                    }
                });
            }
        }
    }

    Ok(())
}

#[cfg(desktop)]
pub(crate) fn validate_storage_location(
    candidate: &Path,
    kind: StorageLocationKind,
) -> Result<PathBuf, String> {
    let candidate = strip_windows_verbatim_prefix(candidate);
    let canonical_home = dirs::home_dir().map(|home| home.canonicalize().unwrap_or(home));
    let system_directories: Vec<PathBuf> = [
        "SystemRoot",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramData",
    ]
    .iter()
    .filter_map(std::env::var_os)
    .map(PathBuf::from)
    .collect();
    let platform = if cfg!(target_os = "windows") {
        LocationPlatform::Windows
    } else if cfg!(target_os = "macos") {
        LocationPlatform::MacOs
    } else {
        LocationPlatform::Linux
    };
    validate_storage_location_for_platform(
        &candidate,
        canonical_home.as_deref(),
        &system_directories,
        platform,
        kind,
    )?;
    Ok(candidate)
}

#[tauri::command]
#[cfg(desktop)]
pub(crate) fn set_forges_root(
    path: String,
    app: AppHandle,
    recent: State<'_, Arc<RecentWrites>>,
    index: State<'_, Arc<BacklinksIndex>>,
) -> Result<String, String> {
    if cfg!(target_os = "ios") {
        return Err("The Forges folder is fixed to the app's container on iOS".to_string());
    }
    let new_root = PathBuf::from(&path);
    if !new_root.is_absolute() {
        return Err("Path must be absolute".to_string());
    }
    let canonical = match new_root.canonicalize() {
        Ok(p) => p,
        Err(_) => {
            let parent = new_root
                .parent()
                .ok_or_else(|| "Path must have a parent directory".to_string())?
                .canonicalize()
                .map_err(|e| format!("Failed to resolve parent directory: {}", e))?;
            let name = new_root
                .file_name()
                .ok_or_else(|| "Path must name a directory".to_string())?;
            parent.join(name)
        }
    };
    let canonical = validate_storage_location(&canonical, StorageLocationKind::ForgesRoot)?;

    fs::create_dir_all(&canonical).map_err(|e| format!("Failed to create root: {}", e))?;
    ensure_forge_at(&canonical.join(DEFAULT_FORGE_NAME))?;
    let active = active_forge_under(&canonical, &get_active_forge_name()?);
    let mut cfg = try_read_config()?;
    cfg.forges_root = Some(canonical.to_string_lossy().to_string());
    cfg.active_forge = Some(active.clone());
    cfg.active_synced_forge = false;
    cfg.notes_directory = None;
    write_config(&cfg)?;
    refresh_active_forge(
        &app,
        recent.inner().clone(),
        index.inner().clone(),
        canonical.join(active),
    );
    Ok(canonical.to_string_lossy().to_string())
}

fn same_forge(root: &Path, a: &str, b: &str) -> bool {
    a == b || crate::persist::same_file(&root.join(a), &root.join(b))
}

/// Keeping a name with no Forge under `root` would scaffold an empty Forge there.
#[cfg(desktop)]
fn active_forge_under(root: &Path, current: &str) -> String {
    let name = if is_valid_forge_name(current) && looks_like_forge(&root.join(current)) {
        current
    } else {
        DEFAULT_FORGE_NAME
    };
    let Ok(entries) = fs::read_dir(root) else {
        return name.to_string();
    };
    entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .find(|candidate| same_forge(root, candidate, name))
        .unwrap_or_else(|| name.to_string())
}

#[tauri::command]
pub(crate) fn get_forges_root_path() -> Result<String, String> {
    Ok(get_forges_root()?.to_string_lossy().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safety_active_forge_uses_directory_spelling() {
        let root = temp_root("active-case");
        scaffold_forge(&root.join("work")).unwrap();
        let insensitive = root.join("Work").is_dir();
        if !insensitive {
            scaffold_forge(&root.join("Work")).unwrap();
        }
        let active = active_forge_under(&root, "Work");
        assert_eq!(same_forge(&root, "Work", "work"), insensitive);
        fs::remove_dir_all(root).unwrap();
        assert_eq!(active, if insensitive { "work" } else { "Work" });
    }

    #[test]
    fn valid_forge_names() {
        assert!(is_valid_forge_name("Personal"));
        assert!(is_valid_forge_name("Work-2024"));
        assert!(is_valid_forge_name("My Forge"));
    }

    #[test]
    fn invalid_forge_names() {
        assert!(!is_valid_forge_name(""));
        assert!(!is_valid_forge_name(".hidden"));
        assert!(!is_valid_forge_name("../escape"));
        assert!(!is_valid_forge_name("a/b"));
        assert!(!is_valid_forge_name("a\0b"));
        let too_long: String = "x".repeat(80);
        assert!(!is_valid_forge_name(&too_long));
    }

    #[test]
    fn looks_like_forge_detects_subdirs() {
        let tmp = std::env::temp_dir().join(format!(
            "moldavite-forge-detect-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(tmp.join("daily")).unwrap();
        assert!(looks_like_forge(&tmp));
        let _ = fs::remove_dir_all(&tmp);

        let tmp2 = std::env::temp_dir().join(format!(
            "moldavite-forge-detect2-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&tmp2).unwrap();
        assert!(!looks_like_forge(&tmp2));
        let _ = fs::remove_dir_all(&tmp2);
    }

    fn temp_root(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "{label}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn a_case_only_forge_rename_is_not_refused_on_a_case_insensitive_volume() {
        let root = temp_root("moldavite-forge-case-rename");
        scaffold_forge(&root.join("Work")).unwrap();
        if !root.join("work").exists() {
            let _ = fs::remove_dir_all(&root);
            return;
        }

        let renamed = rename_forge_dir(&root, "Work", "work");

        let names: Vec<String> = fs::read_dir(&root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        let _ = fs::remove_dir_all(&root);
        assert_eq!(renamed.unwrap(), root.join("work"));
        assert_eq!(names, ["work"]);
    }

    #[test]
    fn renaming_a_forge_leaves_no_search_index_behind_for_the_old_path() {
        let root = temp_root("moldavite-forge-rename-index");
        scaffold_forge(&root.join("Work")).unwrap();
        fs::write(root.join("Work/notes/secret.md"), "full text copy").unwrap();
        crate::search_index::reconcile(&root.join("Work")).unwrap();
        let old_index = PathBuf::from(crate::search_index::status(&root.join("Work")).index_path);
        assert!(old_index.is_file());

        rename_forge_dir(&root, "Work", "Life").unwrap();

        let orphaned = old_index.exists();
        crate::search_index::delete_for(&root.join("Life"));
        let _ = fs::remove_dir_all(&root);
        assert!(
            !orphaned,
            "the old path's index still holds the notes' text"
        );
    }

    #[test]
    fn a_new_forges_root_keeps_the_active_forge_only_if_it_exists_there() {
        let root = temp_root("moldavite-forge-new-root");
        scaffold_forge(&root.join("Work")).unwrap();
        fs::create_dir_all(root.join("Plain")).unwrap();

        let kept = active_forge_under(&root, "Work");
        let missing = active_forge_under(&root, "Personal");
        let not_a_forge = active_forge_under(&root, "Plain");
        let _ = fs::remove_dir_all(&root);

        assert_eq!(kept, "Work");
        assert_eq!(missing, DEFAULT_FORGE_NAME);
        assert_eq!(not_a_forge, DEFAULT_FORGE_NAME);
    }

    #[cfg(unix)]
    #[test]
    fn security_regression_symlinked_forge_is_never_accepted() {
        use std::os::unix::fs::symlink;

        let tmp = std::env::temp_dir().join(format!(
            "moldavite-forge-symlink-target-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let outside = tmp.join("outside");
        let link = tmp.join("LinkedForge");
        fs::create_dir_all(outside.join("daily")).unwrap();
        symlink(&outside, &link).unwrap();

        assert!(!looks_like_forge(&link));
        assert_eq!(
            ensure_forge_at(&link),
            Err("Refusing to use a symlinked Forge".to_string())
        );
        let _ = fs::remove_dir_all(&tmp);
    }

    #[cfg(unix)]
    #[test]
    fn security_regression_delete_forge_rejects_symlinked_leaf() {
        use std::os::unix::fs::symlink;

        let tmp = std::env::temp_dir().join(format!(
            "moldavite-delete-forge-symlink-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let target = tmp.join("target");
        let link = tmp.join("LinkedForge");
        fs::create_dir_all(target.join("daily")).unwrap();
        fs::write(target.join("daily/keep.md"), "keep").unwrap();
        symlink(&target, &link).unwrap();

        assert_eq!(
            delete_forge_dir(&link),
            Err("Refusing to delete a symlinked Forge".to_string())
        );
        assert!(target.join("daily/keep.md").exists());
        assert_eq!(
            fs::read_to_string(target.join("daily/keep.md")).unwrap(),
            "keep"
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn scaffold_creates_subdirs() {
        let tmp = std::env::temp_dir().join(format!(
            "moldavite-scaffold-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        scaffold_forge(&tmp).unwrap();
        for sub in ["daily", "notes", "weekly", "templates", ".trash"] {
            assert!(tmp.join(sub).is_dir(), "missing {}", sub);
        }
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn ensure_forge_scaffolds_missing_path() {
        let tmp = std::env::temp_dir().join(format!(
            "moldavite-ensure-forge-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));

        assert_eq!(ensure_forge_at(&tmp), Ok(tmp.clone()));
        for sub in ["daily", "notes", "weekly", "templates", ".trash"] {
            assert!(tmp.join(sub).is_dir(), "missing {}", sub);
        }

        let _ = fs::remove_dir_all(&tmp);
    }

    #[cfg(unix)]
    #[test]
    fn ensure_forge_rejects_symlink_without_creating_target() {
        use std::os::unix::fs::symlink;

        let base = std::env::temp_dir().join(format!(
            "moldavite-ensure-forge-symlink-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let target = base.join("target");
        let forge = base.join("Default");
        fs::create_dir_all(&base).unwrap();
        symlink(&target, &forge).unwrap();

        assert_eq!(
            ensure_forge_at(&forge),
            Err("Refusing to use a symlinked Forge".to_string())
        );
        assert!(!target.exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn macos_storage_policy_is_unchanged() {
        let home = Path::new("/Users/mauro");
        assert!(validate_storage_location_for_platform(
            Path::new("/Users/mauro/Documents/Moldavite"),
            Some(home),
            &[],
            LocationPlatform::MacOs,
            StorageLocationKind::ForgesRoot,
        )
        .is_ok());
        assert!(validate_storage_location_for_platform(
            Path::new("/Volumes/External/Moldavite"),
            Some(home),
            &[],
            LocationPlatform::MacOs,
            StorageLocationKind::NotesDirectory,
        )
        .is_ok());
        assert_eq!(
            validate_storage_location_for_platform(
                Path::new("/System/Library/Moldavite"),
                Some(home),
                &[],
                LocationPlatform::MacOs,
                StorageLocationKind::ForgesRoot,
            ),
            Err("Cannot use system directories".to_string())
        );
        assert_eq!(
            validate_storage_location_for_platform(
                Path::new("/Users/someone-else/Moldavite"),
                Some(home),
                &[],
                LocationPlatform::MacOs,
                StorageLocationKind::NotesDirectory,
            ),
            Err("Notes directory must be in your home folder or on an external volume".to_string())
        );
    }

    #[test]
    fn windows_storage_policy_accepts_non_system_drive() {
        assert!(validate_storage_location_for_platform(
            Path::new(r"D:\Notes"),
            None,
            &[],
            LocationPlatform::Windows,
            StorageLocationKind::ForgesRoot,
        )
        .is_ok());
        assert!(validate_storage_location_for_platform(
            Path::new(r"\\server\share\Moldavite"),
            None,
            &[],
            LocationPlatform::Windows,
            StorageLocationKind::NotesDirectory,
        )
        .is_ok());
        assert!(validate_storage_location_for_platform(
            Path::new(r"C:\Program Files-old\Moldavite"),
            None,
            &[],
            LocationPlatform::Windows,
            StorageLocationKind::ForgesRoot,
        )
        .is_ok());
    }

    #[test]
    fn windows_storage_policy_rejects_unresolved_traversal() {
        assert!(validate_storage_location_for_platform(
            Path::new(r"D:\missing-parent\..\Notes"),
            None,
            &[],
            LocationPlatform::Windows,
            StorageLocationKind::NotesDirectory,
        )
        .is_err());
    }

    #[test]
    fn windows_storage_policy_uses_baseline_when_environment_is_absent() {
        assert!(validate_storage_location_for_platform(
            Path::new(r"C:\Windows\System32"),
            None,
            &[],
            LocationPlatform::Windows,
            StorageLocationKind::ForgesRoot,
        )
        .is_err());
    }

    #[test]
    fn windows_storage_policy_rejects_system_directories() {
        let system_directories = vec![
            PathBuf::from(r"D:\Windows"),
            PathBuf::from(r"D:\Program Files"),
            PathBuf::from(r"D:\Program Files (x86)"),
        ];
        assert!(validate_storage_location_for_platform(
            Path::new(r"\\?\D:\WINDOWS\System32"),
            None,
            &system_directories,
            LocationPlatform::Windows,
            StorageLocationKind::ForgesRoot,
        )
        .is_err());
        assert!(validate_storage_location_for_platform(
            Path::new(r"D:\Program Files\Moldavite"),
            None,
            &system_directories,
            LocationPlatform::Windows,
            StorageLocationKind::NotesDirectory,
        )
        .is_err());
    }

    #[test]
    fn linux_storage_policy_accepts_home_and_mount_points() {
        let home = Path::new("/home/mauro");
        for candidate in [
            "/home/mauro/Documents/Moldavite",
            "/mnt/storage/Moldavite",
            "/media/mauro/drive/Moldavite",
            "/run/media/mauro/drive/Moldavite",
        ] {
            assert!(validate_storage_location_for_platform(
                Path::new(candidate),
                Some(home),
                &[],
                LocationPlatform::Linux,
                StorageLocationKind::ForgesRoot,
            )
            .is_ok());
        }
    }

    #[test]
    fn linux_storage_policy_rejects_system_and_other_trees() {
        let home = Path::new("/home/mauro");
        assert_eq!(
            validate_storage_location_for_platform(
                Path::new("/usr/local/share/Moldavite"),
                Some(home),
                &[],
                LocationPlatform::Linux,
                StorageLocationKind::ForgesRoot,
            ),
            Err("Forges root cannot be inside Linux system directories".to_string())
        );
        assert_eq!(
            validate_storage_location_for_platform(
                Path::new("/srv/Moldavite"),
                Some(home),
                &[],
                LocationPlatform::Linux,
                StorageLocationKind::NotesDirectory,
            ),
            Err(
                "Notes directory must be in your home folder or under /mnt, /media, or /run/media"
                    .to_string()
            )
        );
    }

    #[test]
    fn strips_windows_verbatim_prefix() {
        assert_eq!(
            strip_windows_verbatim_prefix(Path::new(r"\\?\C:\Users\me\Documents\Moldavite")),
            PathBuf::from(r"C:\Users\me\Documents\Moldavite")
        );
        assert_eq!(
            strip_windows_verbatim_prefix(Path::new(r"\\?\UNC\server\share\Moldavite")),
            PathBuf::from(r"\\server\share\Moldavite")
        );
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CloudReadiness {
    state: &'static str,
    message: Option<String>,
    /// For a folder Forge, the picked folder to choose again when it's unavailable.
    #[serde(skip_serializing_if = "Option::is_none")]
    location_id: Option<String>,
}

/// Whether the active Forge can be read: `local`, or the synced Forge's
/// `ready`, `preparing` or `unavailable`, or a folder Forge's `ready` or
/// `unavailable`. The frontend waits on this at launch.
#[tauri::command]
pub(crate) fn icloud_readiness() -> CloudReadiness {
    let config = match try_read_config() {
        Ok(config) => config,
        Err(message) => {
            return CloudReadiness {
                state: "unavailable",
                message: Some(message),
                location_id: None,
            }
        }
    };
    if let Some(id) = folder_forge_in(&config) {
        let location_id = crate::folder_forges::parse_id(&id).map(|forge| forge.location);
        return match crate::folder_forges::root_for(&id) {
            Ok(_) => CloudReadiness {
                state: "ready",
                message: None,
                location_id,
            },
            Err(message) => CloudReadiness {
                state: "unavailable",
                message: Some(message),
                location_id,
            },
        };
    }
    if !config.active_synced_forge {
        return CloudReadiness {
            state: "local",
            message: None,
            location_id: None,
        };
    }
    let (state, message) = crate::cloud_forge::readiness();
    CloudReadiness {
        state,
        message,
        location_id: None,
    }
}

/// Pick a folder in Files and open, create or re-link a Forge there. An empty
/// list means the person cancelled.
#[tauri::command]
pub(crate) async fn pick_folder_forge(
    intent: crate::folder_forges::PickIntent,
    app: AppHandle,
) -> Result<Vec<ForgeInfo>, String> {
    #[cfg(target_os = "ios")]
    {
        use tauri_plugin_icloud::ICloudExt;
        let Some(picked) = app.icloud().pick_folder().await? else {
            return Ok(Vec::new());
        };
        let active = active_folder_forge()?;
        tauri::async_runtime::spawn_blocking(move || {
            crate::folder_forges::add_picked(
                &picked.name,
                &picked.bookmark,
                &intent,
                active.as_deref(),
            )
        })
        .await
        .map_err(|error| error.to_string())?
    }
    #[cfg(not(target_os = "ios"))]
    {
        let _ = (intent, app);
        Err("Folders from Files are available on iPhone and iPad.".into())
    }
}

/// Stop listing a picked folder once the person confirms in a native alert.
/// Its files are left alone.
#[tauri::command]
pub(crate) async fn forget_folder_forge(location: String, app: AppHandle) -> Result<(), String> {
    #[cfg(target_os = "ios")]
    {
        use tauri_plugin_icloud::ICloudExt;
        tauri::async_runtime::spawn_blocking(move || {
            crate::folder_forges::forget_confirmed(&location, active_folder_forge, |name| {
                tauri::async_runtime::block_on(app.icloud().confirm_remove_folder(name))
            })
        })
        .await
        .map_err(|error| error.to_string())?
        .map(|_| ())
    }
    #[cfg(not(target_os = "ios"))]
    {
        let _ = (location, app);
        Err("Folders from Files are available on iPhone and iPad.".into())
    }
}

/// Settings switches between iCloud and the retained local selection.
#[tauri::command]
pub(crate) async fn set_synced_forge_enabled(
    enabled: bool,
    app: AppHandle,
    recent: State<'_, Arc<RecentWrites>>,
    index: State<'_, Arc<BacklinksIndex>>,
) -> Result<String, String> {
    let target = if enabled {
        crate::cloud_forge::FORGE_ID.to_string()
    } else {
        get_active_forge_name()?
    };
    set_active_forge(target, app, recent, index).await
}
