//! Archive, encrypted-backup, and settings import/export commands.
//!
//! Archive entries and user-selected destinations are untrusted: imports reject
//! traversal and symlinks before extraction, exports exclude internal state,
//! and all restored user files receive restrictive permissions. Encrypted
//! backups wrap the archive as one authenticated payload and keep passwords and
//! plaintext buffers in zeroizing containers where possible.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read as IoRead, Seek, Write as IoWrite};
use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;
use walkdir::WalkDir;
use zeroize::Zeroizing;
use zip::write::SimpleFileOptions;
use zip::ZipArchive;

#[path = "transfer_publish.rs"]
mod transfer_publish;

use crate::backlinks_index::BacklinksIndex;
use crate::encryption;
use crate::forge_watcher::RecentWrites;
use crate::paths::get_notes_dir;
use crate::types::ImportResult;
use crate::validation::{
    has_safe_relative_path_syntax, validate_path_within_base, validate_user_export_path,
};

// Zip-bomb / malicious archive guardrails. Chosen to comfortably cover a
// very large real vault (tens of thousands of notes + images) while still
// rejecting pathological archives that would exhaust disk or memory.
const MAX_ARCHIVE_ENTRIES: usize = 50_000;
const MAX_ENTRY_UNCOMPRESSED_SIZE: u64 = 100 * 1024 * 1024; // 100 MB per file
const MAX_TOTAL_UNCOMPRESSED_SIZE: u64 = 2 * 1024 * 1024 * 1024; // 2 GB total

#[cfg(any(target_os = "ios", test))]
#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum MobileExport {
    Notes,
    Backup {
        password: String,
    },
    Settings {
        json: String,
    },
    Note {
        path: String,
    },
    Selection {
        paths: Vec<String>,
    },
    Text {
        path: String,
        filename: String,
        content: String,
    },
}

#[cfg(any(target_os = "ios", test))]
struct PreparedExport {
    directory: PathBuf,
    file: PathBuf,
}

#[cfg(any(target_os = "ios", test))]
impl Drop for PreparedExport {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

/// A share sheet the app was killed behind never drops its guard; nothing is
/// being shared at launch, so every staged export left in the cache is stale.
#[cfg(any(target_os = "ios", test))]
pub(crate) fn sweep_stale_exports(cache: &Path) {
    let Ok(entries) = fs::read_dir(cache) else {
        return;
    };
    for entry in entries.flatten() {
        let stale = entry
            .file_name()
            .to_string_lossy()
            .starts_with("moldavite-export-")
            && entry.file_type().is_ok_and(|kind| kind.is_dir());
        if stale {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// Build the complete payload in a private, unique staging directory. The
/// guard stays alive through the native picker and removes it on every exit.
#[cfg(any(target_os = "ios", test))]
fn prepare_mobile_export(
    notes: &Path,
    cache: &Path,
    request: MobileExport,
) -> Result<PreparedExport, String> {
    let date = chrono::Local::now().format("%Y-%m-%d");
    let filename = match &request {
        MobileExport::Notes => format!(
            "{}.zip",
            crate::validation::sanitize_path_segment(
                notes
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Forge"),
                "Forge"
            )
        ),
        MobileExport::Backup { .. } => format!("moldavite-backup-{date}.moldavite-backup"),
        MobileExport::Settings { .. } => format!("moldavite-settings-{date}.json"),
        MobileExport::Note { path } => export_note_source(notes, path)?
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        MobileExport::Selection { .. } => format!("moldavite-selected-{date}.zip"),
        MobileExport::Text { filename, .. } => {
            if !crate::validation::is_safe_filename(filename) || !filename.ends_with(".txt") {
                return Err("Invalid text export filename".to_string());
            }
            filename.clone()
        }
    };
    fs::create_dir_all(cache).map_err(|e| e.to_string())?;
    let directory = cache.join(format!("moldavite-export-{:032x}", rand::random::<u128>()));
    #[cfg(unix)]
    let mut builder = fs::DirBuilder::new();
    #[cfg(not(unix))]
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&directory).map_err(|e| e.to_string())?;
    let prepared = PreparedExport {
        file: directory.join(filename),
        directory,
    };
    match request {
        MobileExport::Notes => export_notes_from(notes, &prepared.file)?,
        MobileExport::Backup { password } => {
            let password = Zeroizing::new(password);
            export_encrypted_backup_from(notes, &prepared.file, &password)?;
        }
        MobileExport::Settings { json } => {
            write_settings_json(&prepared.file, &json)?;
        }
        MobileExport::Note { path } => {
            let source = export_note_source(notes, &path)?;
            let content = with_unlocked_source(&source, || {
                crate::note_file_access::read(&source, |read| {
                    if read != source {
                        return Err("The note moved during export".to_string());
                    }
                    if crate::cloud_forge::undelivered_within(read)? {
                        return Err(UNDELIVERED.into());
                    }
                    fs::read(read).map_err(|e| e.to_string())
                })
            })?;
            crate::persist::write_atomic(&prepared.file, &content, Some(0o600))?;
        }
        MobileExport::Selection { paths } => {
            export_selected_mobile_notes(notes, &prepared.file, &paths)?;
        }
        MobileExport::Text { path, content, .. } => {
            export_note_source(notes, &path)?;
            crate::persist::write_atomic(&prepared.file, content.as_bytes(), Some(0o600))?;
        }
    }
    Ok(prepared)
}

fn export_note_source(notes: &Path, path: &str) -> Result<PathBuf, String> {
    let (category, relative) = path.split_once('/').ok_or("Invalid note path")?;
    if !matches!(category, "notes" | "daily" | "weekly")
        || !crate::validation::is_safe_existing_note_path(relative)
        || !relative.ends_with(".md")
        || (category != "notes" && relative.contains('/'))
    {
        return Err("Invalid note path".to_string());
    }
    let base = notes.join(category);
    let source = base.join(relative);
    validate_path_within_base(&source, &base).map_err(|_| "Invalid note path")?;
    if has_locked_twin(&source)? {
        return Err("Unlock the selected note before exporting".to_string());
    }
    if crate::folder_forges::Pin::of_job().is_folder()
        && crate::cloud_forge::undelivered_within(&source)?
    {
        return Err(UNDELIVERED.into());
    }
    if !source.is_file() {
        return Err("Note not found".to_string());
    }
    Ok(source)
}

fn export_selected_mobile_notes(
    notes: &Path,
    destination: &Path,
    paths: &[String],
) -> Result<(), String> {
    if paths.is_empty() || paths.len() > MAX_ARCHIVE_ENTRIES {
        return Err("Invalid export selection".to_string());
    }
    let sources = paths
        .iter()
        .map(|path| export_note_source(notes, path))
        .collect::<Result<Vec<_>, _>>()?;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(destination).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipWriter::new(file);
    let mut inventory = Inventory::default();
    let pin = crate::folder_forges::Pin::of_job();
    for (relative, source) in paths.iter().zip(sources) {
        with_unlocked_source(&source, || {
            if pin.is_folder() {
                add_delivered_file(&mut archive, &mut inventory, &source, relative)
            } else {
                add_file(&mut archive, &mut inventory, &source, relative)
            }
        })?;
    }
    pin.check()?;
    inventory.mark(&mut archive, "selection")?;
    archive
        .finish()
        .map_err(|e| e.to_string())?
        .sync_all()
        .map_err(|e| e.to_string())
}

#[cfg(target_os = "ios")]
#[tauri::command]
pub(crate) async fn export_mobile_document(
    app: tauri::AppHandle,
    request: MobileExport,
    share: Option<bool>,
) -> Result<bool, String> {
    use tauri::Manager;
    use tauri_plugin_document_export::DocumentExportExt;
    let (notes, pin) = crate::paths::get_notes_dir_for_job()?;
    let cache = app.path().app_cache_dir().map_err(|e| e.to_string())?;
    let prepared = tauri::async_runtime::spawn_blocking(move || {
        pin.during(|| {
            if matches!(request, MobileExport::Notes | MobileExport::Backup { .. }) {
                require_local_files(&notes)?;
            }
            let prepared = prepare_mobile_export(&notes, &cache, request)?;
            pin.check()?;
            Ok::<_, String>(prepared)
        })
    })
    .await
    .map_err(|e| e.to_string())??;
    if share.unwrap_or(false) {
        app.document_export().share(&prepared.file).await
    } else {
        app.document_export().export(&prepared.file).await
    }
}

/// Hand one note's Markdown file to the system share sheet. The staged copy
/// lives until the sheet reports that its activity finished with the file.
#[cfg(target_os = "ios")]
#[tauri::command]
pub(crate) async fn share_mobile_note(app: tauri::AppHandle, path: String) -> Result<bool, String> {
    use tauri::Manager;
    use tauri_plugin_document_export::DocumentExportExt;
    let (notes, pin) = crate::paths::get_notes_dir_for_job()?;
    let cache = app.path().app_cache_dir().map_err(|e| e.to_string())?;
    let prepared = tauri::async_runtime::spawn_blocking(move || {
        pin.during(|| {
            let prepared = prepare_mobile_export(&notes, &cache, MobileExport::Note { path })?;
            pin.check()?;
            Ok::<_, String>(prepared)
        })
    })
    .await
    .map_err(|e| e.to_string())??;
    app.document_export().share(&prepared.file).await
}

/// Basic structure validation for a single ZIP entry name — rejects empty
/// names, absolute paths, drive letters, NUL bytes, and backslash separators
/// (which some Windows-created ZIPs use and that our `parts.len() != 2` split
/// on `/` would silently accept).
fn is_acceptable_entry_name(name: &str) -> bool {
    has_safe_relative_path_syntax(name)
}

fn archive_path_allowed(rest: &str, windows: bool) -> bool {
    crate::validation::is_safe_existing_note_path(rest)
        && rest.split('/').all(|part| {
            if part.chars().any(|c| c.is_control() || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')) {
                return false;
            }
            if !windows {
                return true;
            }
            let stem = part.split('.').next().unwrap_or_default().trim_end_matches(' ');
            !part.ends_with(['.', ' '])
                && !part.contains([':', '*', '?', '"', '<', '>', '|'])
                && !crate::validation::is_windows_reserved(stem)
                && !matches!(stem.to_ascii_uppercase().as_str(), "CONIN$" | "CONOUT$" | "COM¹" | "COM²" | "COM³" | "LPT¹" | "LPT²" | "LPT³")
        })
}

/// Existing-name rules, not portable ones: a backup holds whatever names the
/// Forge had (`Q3: plan.md`), so it must import them back. Hidden and `..`
/// components stay refused.
fn validated_archive_destination(notes_dir: &Path, name: &str) -> Option<(String, PathBuf)> {
    if !is_acceptable_entry_name(name) || name.ends_with('/') {
        return None;
    }
    let (subdir, rest) = name.split_once('/')?;
    if !TREES.contains(&subdir)
        || (matches!(subdir, "daily" | "weekly") && rest.contains('/'))
        || !archive_path_allowed(rest, cfg!(windows))
    {
        return None;
    }
    let destination = notes_dir.join(subdir).join(rest);
    Some((subdir.to_string(), destination))
}

fn ensure_import_parent(notes_dir: &Path, destination: &Path) -> Result<(), String> {
    let parent = destination
        .parent()
        .ok_or_else(|| "Invalid archive destination".to_string())?;
    let relative = parent
        .strip_prefix(notes_dir)
        .map_err(|_| "Archive destination escapes the Forge".to_string())?;
    let mut current = notes_dir.to_path_buf();
    for component in relative.components() {
        current.push(component);
        if current.exists() {
            let metadata = fs::symlink_metadata(&current)
                .map_err(|e| format!("Failed to inspect import directory: {e}"))?;
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                return Err("Archive destination contains an unsafe directory".to_string());
            }
        } else {
            fs::create_dir(&current)
                .map_err(|e| format!("Failed to create import directory: {e}"))?;
        }
    }
    validate_path_within_base(destination, notes_dir)
}

const TREES: [&str; 5] = ["daily", "weekly", "notes", "images", "templates"];
const MARKER: &str = "moldavite-archive.json\n";
/// The same on every platform, so a backup made on one device opens on all
/// of them. Export and import peak at about the backup's size plus 40 MiB
/// (`mobile_backup_peak_memory`: 537 MiB for a 500 MiB backup), well inside
/// the roughly 2 GB an iPhone 11-class device allows before jetsam.
const MAX_BACKUP_BYTES: u64 = 512 * 1024 * 1024;
const BACKUP_TOO_LARGE_TO_EXPORT: &str =
    "This Forge is too large for an encrypted backup (512 MB at most). Export a ZIP instead.";
const BACKUP_TOO_LARGE_TO_OPEN: &str =
    "This encrypted backup is too large to open (512 MB at most).";
const MAX_DIRECTORY_BYTES: u64 = 16 * 1024 * 1024;
/// The largest archive file the caps above allow: every entry at its limit,
/// plus local headers about the size of the central directory, and the end
/// record with the longest comment.
pub(crate) const MAX_ARCHIVE_FILE_BYTES: u64 =
    MAX_TOTAL_UNCOMPRESSED_SIZE + 2 * MAX_DIRECTORY_BYTES + 22 + 65_535;

#[derive(Default)]
struct Inventory {
    counts: ImportResult,
    entries: usize,
    directory_bytes: u64,
    folders: DirectoryNames,
}

impl Inventory {
    fn record(&mut self, name: &str, size: u64) -> Result<(), String> {
        self.entries += 1;
        if self.entries > MAX_ARCHIVE_ENTRIES {
            return Err(format!(
                "Archive has too many entries (maximum {MAX_ARCHIVE_ENTRIES})"
            ));
        }
        self.directory_bytes += 46 + name.len() as u64;
        if self.directory_bytes > MAX_DIRECTORY_BYTES {
            return Err("ZIP central directory too large".into());
        }
        self.folders.check(name)?;
        if size > MAX_ENTRY_UNCOMPRESSED_SIZE {
            return Err(format!(
                "Archive entry '{name}' exceeds per-file size limit"
            ));
        }
        self.counts.bytes += size;
        if self.counts.bytes > MAX_TOTAL_UNCOMPRESSED_SIZE {
            return Err("Archive total uncompressed size exceeds limit".into());
        }
        if !name.ends_with('/') {
            match name.split('/').next() {
                Some("daily") => self.counts.daily_notes += 1,
                Some("weekly") => self.counts.weekly_notes += 1,
                Some("notes") => self.counts.standalone_notes += 1,
                Some("templates") => self.counts.templates += 1,
                Some("images") => self.counts.images += 1,
                _ => return Err("Unknown Forge directory".into()),
            }
        }
        Ok(())
    }

    fn mark<W: IoWrite + Seek>(
        &self,
        zip: &mut zip::ZipWriter<W>,
        kind: &str,
    ) -> Result<(), String> {
        let marker = serde_json::json!({
            "version": 1, "kind": kind, "appVersion": env!("CARGO_PKG_VERSION"),
            "created": chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true), "counts": self.counts, "entries": self.entries
        });
        zip.set_comment(format!("{MARKER}{marker}"))
            .map_err(|e| e.to_string())
    }
}

fn add_file<W: IoWrite + Seek>(
    zip: &mut zip::ZipWriter<W>,
    inventory: &mut Inventory,
    source: &Path,
    name: &str,
) -> Result<(), String> {
    let file = fs::File::open(source).map_err(|e| e.to_string())?;
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    inventory.record(name, size)?;
    zip.start_file(
        name,
        SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .unix_permissions(0o600),
    )
    .map_err(|e| e.to_string())?;
    let written = std::io::copy(&mut file.take(size + 1), zip).map_err(|e| e.to_string())?;
    if written != size {
        return Err(format!("'{name}' changed during export. Try again."));
    }
    Ok(())
}

fn tree_exists(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => Ok(true),
        Ok(_) => Err(format!(
            "Unsafe Forge directory: {}",
            crate::persist::display_name(path)
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("Cannot inspect Forge directory: {e}")),
    }
}

fn walk_tree(root: &Path) -> impl Iterator<Item = Result<walkdir::DirEntry, String>> {
    WalkDir::new(root)
        .follow_root_links(false)
        .min_depth(1)
        .sort_by_file_name()
        .into_iter()
        .map(|entry| {
            let entry = entry
                .map_err(|e| format!("Cannot read Forge folder: {}", super::walk_error(&e)))?;
            if entry.file_type().is_symlink() {
                return Err(format!(
                    "Refusing linked path: {}",
                    crate::persist::display_name(entry.path())
                ));
            }
            Ok(entry)
        })
}

fn write_archive<W: IoWrite + Seek + Send>(writer: W, notes: &Path) -> Result<(), String> {
    let pin = crate::folder_forges::Pin::of_job();
    let folder = pin.is_folder();
    let mut zip = zip::ZipWriter::new(writer);
    let mut inventory = Inventory::default();
    for category in TREES {
        let root = notes.join(category);
        if !tree_exists(&root)? {
            continue;
        }
        for entry in WalkDir::new(&root)
            .follow_root_links(false)
            .min_depth(1)
            .into_iter()
            .filter_entry(|e| {
                let name = e.file_name();
                // A provider's stand-in for an undelivered note is hidden too.
                !name.to_string_lossy().starts_with('.')
                    || (folder && crate::cloud_forge::is_placeholder_name(name))
            })
        {
            let entry = entry
                .map_err(|e| format!("Cannot read Forge folder: {}", super::walk_error(&e)))?;
            let path = entry.path();
            if folder && crate::cloud_forge::is_placeholder_name(entry.file_name()) {
                return Err(UNDELIVERED.into());
            }
            let relative = path.strip_prefix(notes).map_err(|e| e.to_string())?;
            let name = relative
                .to_str()
                .ok_or("Invalid UTF-8 in Forge filename")?
                .replace(std::path::MAIN_SEPARATOR, "/");
            if validated_archive_destination(notes, &name).is_none() {
                return Err(format!("Unsupported archive path '{name}'"));
            }
            if entry.file_type().is_dir() {
                let name = format!("{name}/");
                inventory.record(&name, 0)?;
                zip.add_directory(name, SimpleFileOptions::default().unix_permissions(0o700))
                    .map_err(|e| e.to_string())?;
            } else if entry.file_type().is_file() {
                if path.extension().is_some_and(|ext| ext == "md") && has_locked_twin(path)? {
                    continue;
                }
                if folder {
                    add_delivered_file(&mut zip, &mut inventory, path, &name)?;
                } else {
                    add_file(&mut zip, &mut inventory, path, &name)?;
                }
            } else {
                return Err(format!("Unsupported file or link '{name}'"));
            }
        }
    }
    inventory.mark(&mut zip, "forge")?;
    zip.finish().map_err(|e| e.to_string())?;
    pin.check()
}

/// [`add_file`] for a folder Forge: read under the file's coordination, and
/// only once its provider has put it on this device.
fn add_delivered_file<W: IoWrite + Seek + Send>(
    zip: &mut zip::ZipWriter<W>,
    inventory: &mut Inventory,
    source: &Path,
    name: &str,
) -> Result<(), String> {
    crate::note_file_access::read(source, |path| {
        if path != source {
            return Err(format!("'{name}' moved during export. Try again."));
        }
        if crate::cloud_forge::undelivered_within(path)? {
            return Err(UNDELIVERED.into());
        }
        add_file(zip, inventory, path, name)
    })
}

pub(super) fn read_export_source(source: &Path) -> Result<String, String> {
    if crate::cloud_forge::is_remote_only(source) {
        return Err(crate::cloud_forge::NOT_DOWNLOADED.into());
    }
    crate::note_file_access::read(source, |path| {
        if path != source {
            return Err("The note moved during export".into());
        }
        with_unlocked_source(path, || fs::read_to_string(path).map_err(|e| e.to_string()))
    })
}

fn with_unlocked_source<T>(
    source: &Path,
    read: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let _guard = super::notes::conflict_copy_lock()
        .lock()
        .map_err(|_| "Save lock poisoned")?;
    if has_locked_twin(source)? {
        return Err("Unlock the selected note before exporting".into());
    }
    let body = read()?;
    if has_locked_twin(source)? {
        return Err("Unlock the selected note before exporting".into());
    }
    Ok(body)
}

pub(super) fn write_export(
    destination: &str,
    extension: &str,
    content: &[u8],
) -> Result<(), String> {
    if let Some(path) = destination.strip_prefix("bulk:") {
        let path = Path::new(path);
        validate_user_export_path(path, extension)?;
        transfer_publish::write_new(path, content)
    } else {
        let path = Path::new(destination);
        validate_user_export_path(path, extension)?;
        crate::persist::write_atomic(path, content, Some(0o600))
    }
}

fn has_locked_twin(source: &Path) -> Result<bool, String> {
    super::notes::locked_file_exists(&source.with_extension("md.locked"))
}

fn picker_path(input: &Path, ext: &str) -> Result<PathBuf, String> {
    let raw = input.to_str().ok_or("Invalid file path")?;
    let path = if raw.starts_with("file:") {
        let url = tauri::Url::parse(raw).map_err(|e| e.to_string())?;
        if url.host_str().is_some() || url.query().is_some() || url.fragment().is_some() {
            return Err("Choose a local file".into());
        }
        tauri_plugin_dialog::FilePath::Url(url)
            .into_path()
            .map_err(|e| e.to_string())?
    } else {
        input.to_owned()
    };
    if !path.is_absolute()
        || !path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case(ext))
    {
        return Err(format!("Choose a .{ext} file"));
    }
    #[cfg(target_os = "ios")]
    {
        let cache = dirs::cache_dir()
            .ok_or("No Files cache")?
            .canonicalize()
            .map_err(|e| e.to_string())?;
        if path.canonicalize().map_err(|e| e.to_string())?.parent() != Some(cache.as_path()) {
            return Err("Choose a file using Files".into());
        }
    }
    if !fs::symlink_metadata(&path)
        .map_err(|e| e.to_string())?
        .is_file()
    {
        return Err("Choose a regular file".into());
    }
    Ok(path)
}

#[derive(serde::Serialize, serde::Deserialize, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Preview {
    counts: ImportResult,
    new_name: String,
    current_name: String,
    conflicts: u32,
    current_notes: u32,
    current_images: u32,
    selection: bool,
    can_replace: bool,
    legacy: bool,
    other_files: u32,
    fingerprint: String,
}

#[derive(serde::Deserialize)]
#[serde(tag = "mode", rename_all = "camelCase")]
pub(crate) enum Transfer {
    Preview,
    New { expected: Preview },
    Merge { expected: Preview },
    Replace { expected: Preview },
}

#[derive(serde::Serialize, Debug)]
#[serde(untagged)]
pub(crate) enum Outcome {
    Preview(Preview),
    Imported {
        #[serde(flatten)]
        counts: ImportResult,
        #[serde(skip_serializing_if = "Option::is_none")]
        warning: Option<String>,
    },
}

fn new_forge_name(root: &Path, path: &Path) -> Result<String, String> {
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Imported");
    let clean = crate::validation::sanitize_path_segment(stem, "Imported");
    let base = clean.chars().take(56).collect::<String>();
    let base = if super::forges::is_valid_forge_name(&base) {
        &base
    } else {
        "Imported"
    };
    for n in 1..=MAX_ARCHIVE_ENTRIES {
        let name = if n == 1 {
            base.to_string()
        } else {
            format!("{base} {n}")
        };
        if !crate::persist::name_is_taken(root, &name) && !root.join(&name).is_symlink() {
            return Ok(name);
        }
    }
    Err("No available Forge name".into())
}

#[derive(Default)]
struct DirectoryNames(HashMap<(usize, String), usize>);

impl DirectoryNames {
    fn check(&mut self, name: &str) -> Result<(), String> {
        let mut parent = 0;
        let mut components = name.split('/').peekable();
        while let Some(folder) = components.next() {
            if components.peek().is_none() {
                break;
            }
            let next = self.0.len() + 1;
            parent = *self.0.entry((parent, folder.to_owned())).or_insert(next);
            if parent > MAX_ARCHIVE_ENTRIES {
                return Err("Too many archive folders".into());
            }
        }
        Ok(())
    }
}

fn preflight_archive<R: IoRead + Seek>(
    archive: &mut ZipArchive<R>,
    notes: &Path,
    root: &Path,
    path: &Path,
) -> Result<(Preview, [u8; 32]), String> {
    use sha2::{Digest, Sha256};
    if archive.len() > MAX_ARCHIVE_ENTRIES {
        return Err(format!(
            "Archive has too many entries (maximum {MAX_ARCHIVE_ENTRIES})"
        ));
    }
    let mut inventory = Inventory::default();
    let mut conflicts = 0;
    let mut other_files = 0;
    let mut has_note = false;
    let mut fingerprint = Sha256::new();
    fingerprint.update(notes.as_os_str().as_encoded_bytes());
    fingerprint.update(archive.comment());
    let mut not_images = 0;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().map_err(|e| e.to_string())?.into_owned();
        let bare = name.strip_suffix('/').unwrap_or(&name);
        if entry.is_symlink()
            || (entry.is_dir() && entry.size() != 0)
            || entry.is_dir() != name.ends_with('/')
        {
            return Err(format!("Unsafe entry '{name}'"));
        }
        inventory.record(&name, entry.size())?;
        fingerprint.update(name.as_bytes());
        fingerprint.update(entry.size().to_le_bytes());
        fingerprint.update(entry.crc32().to_le_bytes());
        if entry.is_dir() && TREES.contains(&bare) {
            continue;
        }
        let (category, destination) = validated_archive_destination(notes, bare)
            .ok_or_else(|| format!("Archive contains unsafe entry path '{name}'"))?;
        if !entry.is_dir()
            && matches!(category.as_str(), "daily" | "weekly" | "notes")
            && (name.ends_with(".md") || name.ends_with(".md.locked"))
        {
            has_note = true;
        }
        if !entry.is_dir()
            && category != "images"
            && !(name.ends_with(".md") || name.ends_with(".md.locked"))
        {
            other_files += 1;
        }
        if !entry.is_dir() && category == "images" {
            let mut head = Vec::with_capacity(16);
            (&mut entry)
                .take(16)
                .read_to_end(&mut head)
                .map_err(|e| e.to_string())?;
            if !looks_like_image(&name, &head) {
                not_images += 1;
            }
        }
        if !entry.is_dir() && destination_is_taken(&destination) {
            conflicts += 1;
        }
    }
    let marker = archive.comment().strip_prefix(MARKER.as_bytes());
    let mut selection = false;
    if let Some(data) = marker {
        let info: serde_json::Value = serde_json::from_slice(data).map_err(|e| e.to_string())?;
        if info["version"] != 1 || !matches!(info["kind"].as_str(), Some("selection" | "forge")) {
            return Err("Unsupported Moldavite archive version or type".into());
        }
        selection = info["kind"] == "selection";
        if info["entries"] != inventory.entries
            || info["counts"] != serde_json::json!(inventory.counts)
        {
            return Err("Incomplete Moldavite archive".into());
        }
    }
    let (current_notes, current_images, live) = live_inventory(notes)?;
    fingerprint.update(live);
    let mut counts = inventory.counts;
    counts.images -= not_images;
    Ok((
        Preview {
            counts,
            conflicts,
            current_notes,
            current_images,
            selection,
            can_replace: has_note && !selection,
            legacy: marker.is_none(),
            other_files: other_files + not_images,
            new_name: new_forge_name(root, path)?,
            current_name: notes
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            fingerprint: crate::hex::lower_hex(&fingerprint.finalize()),
        },
        live,
    ))
}

/// Whether an entry under images/ is an image type the app saves, judged by
/// its first bytes as well as its name, so the preview never counts some
/// other file as an image.
fn looks_like_image(name: &str, head: &[u8]) -> bool {
    let extension = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    match extension.as_deref() {
        Some("png") => head.starts_with(b"\x89PNG"),
        Some("jpg" | "jpeg") => head.starts_with(&[0xff, 0xd8, 0xff]),
        Some("gif") => head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a"),
        Some("webp") => head.len() >= 12 && head.starts_with(b"RIFF") && &head[8..12] == b"WEBP",
        Some("svg") => String::from_utf8_lossy(head)
            .trim_start_matches('\u{feff}')
            .trim_start()
            .starts_with('<'),
        _ => false,
    }
}

fn live_inventory(notes: &Path) -> Result<(u32, u32, [u8; 32]), String> {
    use sha2::{Digest, Sha256};
    let mut fingerprint = Sha256::new();
    let mut current_notes = 0;
    let mut current_images = 0;
    for category in TREES {
        let dir = notes.join(category);
        if !tree_exists(&dir)? {
            continue;
        }
        for item in walk_tree(&dir) {
            let item = item?;
            let relative = item.path().strip_prefix(notes).map_err(|e| e.to_string())?;
            let name = relative.as_os_str().as_encoded_bytes();
            fingerprint.update(name.len().to_le_bytes());
            fingerprint.update(name);
            fingerprint.update([u8::from(item.file_type().is_dir())]);
            if item.file_type().is_dir() {
                continue;
            }
            if !item.file_type().is_file() {
                return Err("Unsupported file in Forge".into());
            }
            let metadata = item.metadata().map_err(|e| e.to_string())?;
            fingerprint.update(metadata.len().to_le_bytes());
            let modified = metadata.modified().map_err(|e| e.to_string())?;
            fingerprint.update(
                modified
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
                    .to_le_bytes(),
            );
            #[cfg(unix)]
            {
                use walkdir::os::unix::MetadataExt;
                fingerprint.update(metadata.ino().to_le_bytes());
                fingerprint.update(metadata.ctime().to_le_bytes());
                fingerprint.update(metadata.ctime_nsec().to_le_bytes());
            }
            if category == "images" {
                current_images += 1;
            } else if category != "templates" {
                current_notes += 1;
            }
        }
    }
    Ok((current_notes, current_images, fingerprint.finalize().into()))
}

fn write_staged(
    staging: &Path,
    destination: &Path,
    write: impl FnOnce(&mut fs::File) -> Result<(), String>,
) -> Result<(), String> {
    let short = staging.join(".entry");
    crate::persist::write_atomic_with(&short, Some(0o600), write)?;
    fs::rename(short, destination).map_err(|e| format!("Cannot stage archive file: {e}"))
}

fn extract_archive<R: IoRead + Seek>(
    archive: &mut ZipArchive<R>,
    staging: &Path,
) -> Result<(), String> {
    let mut names = Vec::with_capacity(archive.len());
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(|e| e.to_string())?;
        let name = file.name().map_err(|e| e.to_string())?.into_owned();
        let destination = staging.join(&name);
        names.push(name.clone());
        if file.is_dir() {
            ensure_import_parent(staging, &destination.join("child"))?;
            continue;
        }
        ensure_import_parent(staging, &destination)?;
        if destination_is_taken(&destination) {
            let previous = fs::read_dir(destination.parent().unwrap())
                .map_err(|e| e.to_string())?
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
                .into_iter()
                .find(|e| {
                    crate::wiki::same_note_name(
                        e.file_name().to_string_lossy().trim_end_matches(".locked"),
                        destination
                            .file_name()
                            .unwrap()
                            .to_string_lossy()
                            .trim_end_matches(".locked"),
                    )
                })
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .unwrap_or_default();
            return Err(format!("Archive paths collide: '{previous}' and '{name}'"));
        }
        let size = file.size();
        write_staged(staging, &destination, |out| {
            let copied =
                std::io::copy(&mut (&mut file).take(size + 1), out).map_err(|e| e.to_string())?;
            if copied != size {
                return Err(format!("Incorrect size for '{name}'"));
            }
            Ok(())
        })?;
    }
    let listed = walk_tree(staging)
        .map(|item| Ok(item?.path().strip_prefix(staging).unwrap().to_path_buf()))
        .collect::<Result<Vec<_>, String>>()?;
    if let Some(path) = archive_spelling_conflict(names.iter().map(String::as_str), listed) {
        return Err(format!(
            "Archive path spelling conflict at '{}'",
            path.display()
        ));
    }
    Ok(())
}

/// The archive path, or implicit parent, whose spelling the volume lost.
///
/// A volume may store a name in another Unicode normalization (HFS+ lists
/// names decomposed), which keeps the note and its locked identity, since that
/// is normalized too. Two archive spellings landing on one listed name, by
/// case or normalization, merged distinct folders or notes and are refused.
fn archive_spelling_conflict<'a>(
    names: impl IntoIterator<Item = &'a str>,
    listed: impl IntoIterator<Item = PathBuf>,
) -> Option<PathBuf> {
    use unicode_normalization::UnicodeNormalization;
    // By component, so a Windows path's separators don't change the key.
    let key = |path: &Path| {
        path.components()
            .map(|part| part.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/")
            .nfc()
            .collect::<String>()
    };
    let mut expected: HashMap<String, HashSet<PathBuf>> = HashMap::new();
    for name in names {
        let mut prefix = PathBuf::new();
        for part in Path::new(name).components() {
            prefix.push(part);
            expected
                .entry(key(&prefix))
                .or_default()
                .insert(prefix.clone());
        }
    }
    let mut found: HashMap<String, HashSet<PathBuf>> = HashMap::new();
    for path in listed {
        found.entry(key(&path)).or_default().insert(path);
    }
    expected.into_iter().find_map(|(key, spellings)| {
        let on_disk = found.get(&key);
        if on_disk.is_some_and(|disk| spellings.len() == 1 || spellings.is_subset(disk)) {
            return None;
        }
        spellings
            .into_iter()
            .min_by_key(|spelling| on_disk.is_some_and(|disk| disk.contains(spelling)))
    })
}

fn identical_images(left: &Path, right: &Path) -> std::io::Result<bool> {
    let mut left = fs::File::open(left)?;
    let mut right = fs::File::open(right)?;
    let mut a = [0u8; 8192];
    let mut b = [0u8; 8192];
    loop {
        let n = left.read(&mut a)?;
        if n == 0 {
            return Ok(right.read(&mut b)? == 0);
        }
        right.read_exact(&mut b[..n])?;
        if a[..n] != b[..n] {
            return Ok(false);
        }
    }
}

fn check_folder_spellings<'a>(folders: impl Iterator<Item = &'a Path>) -> Result<(), String> {
    let mut parents = HashMap::new();
    for path in folders {
        parents
            .entry(path.parent().unwrap())
            .or_insert_with(HashSet::new)
            .insert(path.file_name().unwrap());
    }
    let mut seen = HashSet::new();
    for (parent, mut names) in parents {
        for entry in fs::read_dir(parent).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            if !names.remove(entry.file_name().as_os_str()) {
                continue;
            }
            let metadata = entry.metadata().map_err(|e| e.to_string())?;
            #[cfg(unix)]
            let id = {
                use std::os::unix::fs::MetadataExt;
                (metadata.dev(), metadata.ino())
            };
            #[cfg(not(unix))]
            let id = entry.path().canonicalize().map_err(|e| e.to_string())?;
            if !metadata.is_dir() || !seen.insert(id) {
                return Err(format!(
                    "Conflicting folder '{}'",
                    crate::persist::display_name(&entry.path())
                ));
            }
            if names.is_empty() {
                break;
            }
        }
        if let Some(name) = names.iter().next() {
            return Err(format!(
                "Folder spelling conflict at '{}'",
                parent.join(name).display()
            ));
        }
    }
    Ok(())
}

fn merge_staged(
    staging: &Path,
    notes: &Path,
    keep_staging: &mut bool,
) -> Result<ImportResult, String> {
    let mut inventory = Inventory::default();
    let mut publish = Vec::new();
    let mut existing = Vec::new();
    let mut missing = Vec::new();
    for item in walk_tree(staging) {
        let item = item?;
        let relative = item
            .path()
            .strip_prefix(staging)
            .map_err(|e| e.to_string())?;
        let dest = notes.join(relative);
        if item.file_type().is_dir() {
            if tree_exists(&dest)? {
                existing.push(dest);
            } else {
                missing.push(dest);
            }
            continue;
        } else if dest.is_dir() || dest.is_symlink() {
            return Err(format!("A directory blocks '{}'", relative.display()));
        }
        if destination_is_taken(&dest) {
            if relative.starts_with("images") {
                validate_path_within_base(&dest, notes)?;
                if fs::metadata(&dest).map_err(|e| e.to_string())?.len()
                    != item.metadata().map_err(|e| e.to_string())?.len()
                    || !identical_images(item.path(), &dest).map_err(|e| e.to_string())?
                {
                    return Err(format!(
                        "Different image at '{}'. Import into a new Forge.",
                        relative.display()
                    ));
                }
            }
            inventory.counts.skipped += 1;
        } else {
            publish.push((item, dest));
        }
    }
    check_folder_spellings(existing.iter().map(PathBuf::as_path))?;
    let images = notes.join("images");
    publish.sort_by_key(|(_, dest)| !dest.starts_with(&images));
    let mut installed = Vec::new();
    let result = (|| -> Result<(), String> {
        for dest in &missing {
            validate_path_within_base(dest, notes)?;
            fs::create_dir(dest).map_err(|e| {
                let shown = dest.strip_prefix(notes).unwrap_or(dest);
                format!("Cannot add '{}': {e}", shown.display())
            })?;
            installed.push(format!("{}/", dest.strip_prefix(notes).unwrap().display()));
        }
        check_folder_spellings(missing.iter().map(PathBuf::as_path))?;
        for (item, dest) in publish {
            validate_path_within_base(&dest, notes)?;
            if dest.extension().is_some_and(|ext| ext == "locked") {
                check_folder_spellings(dest.ancestors().skip(1).take_while(|path| *path != notes))?;
            }
            if destination_is_taken(&dest) {
                return Err("Destination changed during import".into());
            }
            let name = dest
                .strip_prefix(notes)
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/");
            inventory.record(&name, item.metadata().map_err(|e| e.to_string())?.len())?;
            *keep_staging = true;
            transfer_publish::install(item.path(), &dest)
                .map_err(|e| format!("Cannot add '{name}': {e}"))?;
            installed.push(name);
            #[cfg(test)]
            tests::transfer::HOOK.get()("merged", notes, staging);
        }
        Ok(())
    })();
    result.map_err(|e| {
        if installed.is_empty() {
            format!("Merge stopped before adding files: {e}")
        } else {
            format!("Merge stopped: {e}. Installed: {}", installed.join(", "))
        }
    })?;
    Ok(inventory.counts)
}

fn preserve_templates(staging: &Path, notes: &Path) -> Result<(), String> {
    let root = notes.join("templates");
    if !tree_exists(&root)? {
        return Ok(());
    }
    for item in walk_tree(&root) {
        let item = item?;
        let dest = staging.join(item.path().strip_prefix(notes).map_err(|e| e.to_string())?);
        if item.file_type().is_dir() {
            ensure_import_parent(staging, &dest.join("child"))?;
        } else if !dest.is_file() {
            ensure_import_parent(staging, &dest)?;
            write_staged(staging, &dest, |out| {
                let mut file = fs::File::open(item.path()).map_err(|e| e.to_string())?;
                std::io::copy(&mut file, out).map_err(|e| e.to_string())?;
                Ok(())
            })?;
        }
    }
    Ok(())
}

fn destination_is_taken(destination: &Path) -> bool {
    match (destination.parent(), destination.file_name()) {
        (Some(parent), Some(name)) => {
            crate::persist::name_is_taken(parent, &name.to_string_lossy())
        }
        _ => true,
    }
}

/// A hidden staging folder beside the Forge, or inside it when `inside`: a
/// folder Forge's access covers only the picked folder, so staging beside it
/// could fail or land somewhere the person never chose.
fn create_import_staging_dir(notes_dir: &Path, inside: bool) -> Result<PathBuf, String> {
    let parent = if inside {
        notes_dir
    } else {
        notes_dir
            .parent()
            .ok_or_else(|| "Forge has no parent directory".to_string())?
    };
    let forge_name = notes_dir
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("forge");

    for _ in 0..32 {
        let suffix = rand::Rng::next_u64(&mut rand::rand_core::UnwrapErr(rand::rngs::SysRng));
        let path = parent.join(format!(".{forge_name}.moldavite-import-{suffix:016x}.tmp"));
        // Only the Unix branch mutates this, so on Windows `mut` is unused and
        // `-D warnings` fails the build there. Windows inherits the parent
        // directory's ACL, which is the equivalent protection.
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        match builder.create(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(format!(
                    "Failed to create import staging directory: {error}"
                ))
            }
        }
    }

    Err("Failed to reserve an import staging directory".to_string())
}

fn rollback_swapped_subdirs(
    notes_dir: &Path,
    staging_root: &Path,
    swapped: &[&str],
    unpublished: Option<&str>,
    mut error: String,
) -> String {
    let rollback_root = staging_root.join(".rollback");
    for subdir in unpublished.into_iter().chain(swapped.iter().rev().copied()) {
        let live = notes_dir.join(subdir);
        let staged = staging_root.join(subdir);
        let backup = rollback_root.join(subdir);
        let restore = (|| {
            if Some(subdir) != unpublished {
                fs::rename(&live, &staged)?;
            }
            fs::rename(&backup, &live)
        })();
        if let Err(reason) = restore {
            error.push_str(&format!(". Could not restore {subdir}: {reason}"));
        }
    }
    error
}

fn swap_import_subdirs(notes_dir: &Path, staging_root: &Path) -> Result<(), String> {
    let rollback_root = staging_root.join(".rollback");
    fs::create_dir(&rollback_root)
        .map_err(|e| format!("Failed to prepare import rollback directory: {e}"))?;

    for subdir in TREES {
        let live = notes_dir.join(subdir);
        let staged = staging_root.join(subdir);
        fs::create_dir_all(&staged)
            .map_err(|e| format!("Failed to prepare staged {subdir}: {e}"))?;
        if !tree_exists(&live)? {
            fs::create_dir_all(&live)
                .map_err(|e| format!("Failed to prepare live {subdir}: {e}"))?;
        }
        validate_path_within_base(&live, notes_dir)
            .map_err(|_| format!("Live {subdir} directory is unsafe"))?;
        validate_path_within_base(&staged, staging_root)
            .map_err(|_| format!("Staged {subdir} directory is unsafe"))?;
        if !live.is_dir() || !staged.is_dir() {
            return Err(format!("Import {subdir} path is not a directory"));
        }
    }

    let mut swapped = Vec::new();
    for subdir in TREES {
        let live = notes_dir.join(subdir);
        let staged = staging_root.join(subdir);
        let backup = rollback_root.join(subdir);
        if let Err(error) = fs::rename(&live, &backup) {
            return Err(rollback_swapped_subdirs(
                notes_dir,
                staging_root,
                &swapped,
                None,
                format!("Failed to stage existing {subdir} for replacement: {error}"),
            ));
        }
        if let Err(error) = fs::rename(&staged, &live) {
            return Err(rollback_swapped_subdirs(
                notes_dir,
                staging_root,
                &swapped,
                Some(subdir),
                format!("Failed to publish imported {subdir}: {error}"),
            ));
        }
        swapped.push(subdir);
        #[cfg(test)]
        tests::transfer::HOOK.get()(subdir, notes_dir, staging_root);
    }
    Ok(())
}

/// A staging folder in the app's own storage, for an archive bound for a
/// folder Forge: nothing is extracted into a shared folder before it is
/// approved, a decrypted backup's skipped notes included.
fn create_private_import_dir() -> Result<PathBuf, String> {
    let base = std::env::temp_dir();
    for _ in 0..32 {
        let path = base.join(format!(
            ".moldavite-private-import-{:016x}",
            rand::random::<u64>()
        ));
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        match builder.create(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(format!(
                    "Failed to create import staging directory: {error}"
                ))
            }
        }
    }
    Err("Failed to reserve an import staging directory".to_string())
}

/// Every path under `root` with its kind and, for a file, its bytes' digest.
fn tree_contents(
    root: &Path,
) -> Result<std::collections::BTreeMap<PathBuf, Option<[u8; 32]>>, String> {
    use sha2::{Digest, Sha256};
    let mut contents = std::collections::BTreeMap::new();
    for item in walk_tree(root) {
        let item = item?;
        let relative = item
            .path()
            .strip_prefix(root)
            .map_err(|e| e.to_string())?
            .to_path_buf();
        if item.file_type().is_dir() {
            contents.insert(relative, None);
            continue;
        }
        if !item.file_type().is_file() {
            return Err("Unsupported file in import".into());
        }
        let mut file = fs::File::open(item.path()).map_err(|e| e.to_string())?;
        let mut digest = Sha256::new();
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let read = file.read(&mut buffer).map_err(|e| e.to_string())?;
            if read == 0 {
                break;
            }
            digest.update(&buffer[..read]);
        }
        contents.insert(relative, Some(digest.finalize().into()));
    }
    Ok(contents)
}

/// Copy the approved trees from private staging into `grant`, inside the
/// folder Forge, where they can be swapped in by rename.
fn stage_in_grant(private: &Path, grant: &Path) -> Result<(), String> {
    for item in walk_tree(private) {
        let item = item?;
        let relative = item
            .path()
            .strip_prefix(private)
            .map_err(|e| e.to_string())?;
        if relative.as_os_str().is_empty() {
            continue;
        }
        let destination = grant.join(relative);
        if item.file_type().is_dir() {
            crate::paths::create_private_dir_all(&destination).map_err(|e| e.to_string())?;
        } else {
            transfer_publish::copy_new(item.path(), &destination)?;
        }
    }
    Ok(())
}

fn process_archive<R: IoRead + Seek>(
    mut archive: ZipArchive<R>,
    notes: &Path,
    root: &Path,
    path: &Path,
    transfer: Option<Transfer>,
    merge: bool,
    pin: &crate::folder_forges::Pin,
) -> Result<Outcome, String> {
    let folder = pin.is_folder();
    let (preview, confirmed) = preflight_archive(&mut archive, notes, root, path)?;
    let new = matches!(transfer, Some(Transfer::New { .. }));
    let merge = match transfer {
        Some(Transfer::Preview) => return Ok(Outcome::Preview(preview)),
        Some(
            Transfer::New { ref expected }
            | Transfer::Merge { ref expected }
            | Transfer::Replace { ref expected },
        ) => {
            if *expected != preview {
                return Err("The archive or destination changed. Preview it again.".into());
            }
            matches!(transfer, Some(Transfer::Merge { .. }))
        }
        None => merge,
    };
    if new {
        fs::create_dir_all(root).map_err(|e| e.to_string())?;
    }
    if !merge && !new && !preview.can_replace {
        return Err("Only a Forge archive with notes can replace this Forge".into());
    }
    let destination = if new {
        root.join(&preview.new_name)
    } else {
        notes.to_owned()
    };
    let inside = !new && folder;
    let staging = if inside {
        create_private_import_dir()?
    } else {
        create_import_staging_dir(&destination, false)?
    };
    // For a folder Forge, the approved trees copied into it for the swap.
    let mut grant: Option<PathBuf> = None;
    let mut swapping = false;
    let mut keep_staging = false;
    let result = (|| {
        extract_archive(&mut archive, &staging)?;
        #[cfg(test)]
        tests::transfer::HOOK.get()("extracted", notes, &staging);
        if new {
            super::forges::scaffold_forge(&staging)?;
            if destination.try_exists().map_err(|e| e.to_string())? || destination.is_symlink() {
                return Err("Forge already exists. Preview again.".into());
            }
            fs::rename(&staging, &destination).map_err(|e| format!("Cannot publish Forge: {e}"))?;
        } else {
            // Coordinated on the whole Forge first, as every note write is,
            // so other apps and the provider see one change, then locked.
            let access = [crate::note_file_access::Access::write(notes)];
            let merged = crate::note_file_access::transaction(&access, || {
                let _forge = crate::persist::lock_forge(notes)?;
                let _guard = super::notes::conflict_copy_lock()
                    .lock()
                    .map_err(|_| "Save lock poisoned")?;
                pin.check()?;
                require_delivered(notes, folder)?;
                if merge {
                    return merge_staged(&staging, notes, &mut keep_staging).map(Some);
                }
                if super::notes::list_notes_in(&staging).is_empty() {
                    return Err("The archive contains no visible notes".into());
                }
                preserve_templates(&staging, notes)?;
                let publishing = if inside {
                    let staged = create_import_staging_dir(notes, true)?;
                    grant = Some(staged.clone());
                    stage_in_grant(&staging, &staged)?;
                    #[cfg(test)]
                    tests::transfer::HOOK.get()("staged", notes, &staged);
                    if tree_contents(&staged)? != tree_contents(&staging)? {
                        return Err(
                            "The files to import changed before they were added. Nothing was replaced."
                                .into(),
                        );
                    }
                    staged
                } else {
                    staging.clone()
                };
                if live_inventory(notes)?.2 != confirmed {
                    return Err("The Forge changed during extraction. Preview it again.".into());
                }
                pin.check()?;
                swapping = true;
                swap_import_subdirs(notes, &publishing).map(|()| None)
            })?;
            if let Some(counts) = merged {
                return Ok(counts);
            }
        }
        Ok(preview.counts)
    })();
    // The private extraction is never recovery data: the archive still holds it.
    let kept = if inside {
        let _ = fs::remove_dir_all(&staging);
        keep_staging = false;
        grant
    } else {
        Some(staging)
    };
    let recovery = kept.as_ref().map_or_else(String::new, |kept| {
        format!(
            "Recovery folder {} the Forge: {}",
            if inside { "inside" } else { "next to" },
            kept.file_name().unwrap().to_string_lossy()
        )
    });
    let rollback = kept
        .as_ref()
        .map_or_else(PathBuf::new, |kept| kept.join(".rollback"));
    let remove_kept = || kept.as_ref().map_or(Ok(()), fs::remove_dir_all);
    let counts = match result {
        Err(err) if swapping => {
            return Err(format!(
                "{err}. {recovery}. Previous trees are in .rollback where available."
            ))
        }
        Err(err) if keep_staging => return Err(format!("{err}. {recovery}")),
        Err(err) => {
            return match remove_kept() {
                Ok(()) => Err(err),
                Err(cleanup) => Err(format!("{err}. Cleanup failed: {cleanup}. {recovery}")),
            };
        }
        Ok(counts) => counts,
    };
    let warning = if new {
        None
    } else if !merge
        && !matches!(live_inventory(&rollback), Ok((_, _, digest)) if digest == confirmed)
    {
        Some(format!(
            "The previous files changed or could not be verified. {recovery}/.rollback"
        ))
    } else {
        remove_kept()
            .err()
            .map(|e| format!("Import complete, but cleanup failed: {e}. {recovery}"))
    };
    Ok(Outcome::Imported { counts, warning })
}

fn open_archive<R: IoRead + Seek>(mut reader: R) -> Result<ZipArchive<R>, String> {
    use std::io::SeekFrom;
    let length = reader.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?;
    let start = length.saturating_sub(22 + 65536);
    reader
        .seek(SeekFrom::Start(start))
        .map_err(|e| e.to_string())?;
    // For a decrypted backup this holds note paths and possibly note content.
    let mut tail = Zeroizing::new(vec![0; (length - start) as usize]);
    reader.read_exact(&mut tail).map_err(|e| e.to_string())?;
    // Only a record whose comment runs exactly to the end of the file counts,
    // so note bytes that happen to spell the signature don't make it ambiguous.
    let mut records = (0..tail.len().saturating_sub(21)).filter(|&pos| {
        tail[pos..pos + 4] == *b"PK\x05\x06"
            && pos + 22 + usize::from(u16::from_le_bytes([tail[pos + 20], tail[pos + 21]]))
                == tail.len()
    });
    let pos = records.next().ok_or("Missing ZIP central directory")?;
    let end = &tail[pos..];
    if records.next().is_some() {
        return Err("Ambiguous ZIP central directory".into());
    }
    let field = |i| u16::from_le_bytes([end[i], end[i + 1]]);
    let count = usize::from(field(10));
    let size = u32::from_le_bytes(end[12..16].try_into().unwrap());
    let offset = u32::from_le_bytes(end[16..20].try_into().unwrap());
    if count > MAX_ARCHIVE_ENTRIES {
        return Err(format!(
            "Archive has too many entries (maximum {MAX_ARCHIVE_ENTRIES})"
        ));
    }
    if u64::from(size) > MAX_DIRECTORY_BYTES
        || offset == u32::MAX
        || field(4) != 0
        || field(6) != 0
        || field(8) != field(10)
        || end.len() != 22 + usize::from(field(20))
        || u64::from(offset) + u64::from(size) != start + pos as u64
        || (size as usize) < count * 46
    {
        return Err("Invalid or oversized ZIP central directory".into());
    }
    let mut archive = ZipArchive::new(reader).map_err(|e| format!("Invalid ZIP archive: {e}"))?;
    archive
        .validate_header_consistency()
        .map_err(|e| e.to_string())?;
    Ok(archive)
}

#[cfg(test)]
fn transfer_file(
    notes: &Path,
    root: &Path,
    input: &Path,
    password: Option<&str>,
    transfer: Option<Transfer>,
    merge: bool,
) -> Result<Outcome, String> {
    transfer_file_pinned(
        notes,
        root,
        input,
        password,
        transfer,
        merge,
        &crate::folder_forges::Pin::none(),
    )
}

/// `pin`: the folder session the job started in, if the Forge is a folder Forge.
fn transfer_file_pinned(
    notes: &Path,
    root: &Path,
    input: &Path,
    password: Option<&str>,
    transfer: Option<Transfer>,
    merge: bool,
    pin: &crate::folder_forges::Pin,
) -> Result<Outcome, String> {
    pin.during(|| transfer_file_in(notes, root, input, password, transfer, merge, pin))
}

fn transfer_file_in(
    notes: &Path,
    root: &Path,
    input: &Path,
    password: Option<&str>,
    transfer: Option<Transfer>,
    merge: bool,
    pin: &crate::folder_forges::Pin,
) -> Result<Outcome, String> {
    if let Some(password) = password {
        #[cfg(target_os = "ios")]
        static IMPORT: std::sync::Mutex<()> = std::sync::Mutex::new(());
        #[cfg(target_os = "ios")]
        let _guard = IMPORT
            .try_lock()
            .map_err(|_| "Another backup is being opened")?;
        let path = picker_path(input, "moldavite-backup")?;
        let data = read_backup(&path, password)?;
        let archive = open_archive(std::io::Cursor::new(data.as_slice()))?;
        process_archive(archive, notes, root, &path, transfer, merge, pin)
    } else {
        let path = picker_path(input, "zip")?;
        let file = fs::File::open(&path).map_err(|e| e.to_string())?;
        let archive = open_archive(file)?;
        process_archive(archive, notes, root, &path, transfer, merge, pin)
    }
}

/// Write the archive a Wi-Fi transfer sends, exactly as Export Forge or the
/// selection export would, and read its counts back from the marker.
pub(crate) fn write_transfer_archive(
    notes: &Path,
    destination: &Path,
    selection: Option<&[String]>,
    pin: &crate::folder_forges::Pin,
) -> Result<ImportResult, String> {
    pin.during(|| match selection {
        Some(paths) => export_selected_mobile_notes(notes, destination, paths),
        None => {
            require_local_files(notes)?;
            export_notes_from(notes, destination)
        }
    })?;
    let archive = open_archive(fs::File::open(destination).map_err(|e| e.to_string())?)?;
    let marker = archive
        .comment()
        .strip_prefix(MARKER.as_bytes())
        .ok_or("Archive has no Moldavite marker")?;
    let info: serde_json::Value = serde_json::from_slice(marker).map_err(|e| e.to_string())?;
    serde_json::from_value(info["counts"].clone()).map_err(|e| e.to_string())
}

/// A note name the selection export can write: Markdown directly in daily/ or
/// weekly/, or anywhere under notes/.
fn selection_entry_allowed(name: &str) -> bool {
    let Some((category, relative)) = name.split_once('/') else {
        return false;
    };
    matches!(category, "notes" | "daily" | "weekly")
        && relative.ends_with(".md")
        && (category == "notes" || !relative.contains('/'))
        && archive_path_allowed(relative, cfg!(windows))
}

/// What a Wi-Fi receiver checks before keeping an archive: a current marker
/// of the offered kind, whose counts match both the entries and the offer, and
/// for a selection only Markdown notes the selection export could have written.
pub(crate) fn check_received(
    path: &Path,
    selection: bool,
    offered: &ImportResult,
) -> Result<(), String> {
    let mut archive = open_archive(fs::File::open(path).map_err(|e| e.to_string())?)?;
    let marker = archive
        .comment()
        .strip_prefix(MARKER.as_bytes())
        .ok_or("The archive has no Moldavite marker")?;
    let info: serde_json::Value =
        serde_json::from_slice(marker).map_err(|_| "The archive marker is not valid")?;
    if info["version"] != 1 || info["kind"] != if selection { "selection" } else { "forge" } {
        return Err("The archive is not the kind that was offered".into());
    }
    let mut inventory = Inventory::default();
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().map_err(|e| e.to_string())?;
        if entry.is_symlink() || (selection && (entry.is_dir() || !selection_entry_allowed(&name)))
        {
            return Err("The archive holds an entry its kind can't have".into());
        }
        inventory.record(&name, entry.size())?;
    }
    if info["entries"] != inventory.entries
        || info["counts"] != serde_json::json!(inventory.counts)
        || inventory.counts != *offered
    {
        return Err("The archive doesn't match its marker or the offer".into());
    }
    Ok(())
}

/// A received archive comes from app storage, never from a path the frontend
/// supplies, so it skips the picker checks but nothing after them.
pub(crate) fn transfer_received(
    notes: &Path,
    root: &Path,
    path: &Path,
    transfer: Transfer,
    pin: &crate::folder_forges::Pin,
) -> Result<Outcome, String> {
    pin.during(|| {
        let archive = open_archive(fs::File::open(path).map_err(|e| e.to_string())?)?;
        process_archive(archive, notes, root, path, Some(transfer), false, pin)
    })
}

#[cfg(test)]
fn import_notes_into(notes: &Path, path: &Path, merge: bool) -> Result<ImportResult, String> {
    let Outcome::Imported { counts, .. } =
        transfer_file(notes, notes.parent().unwrap(), path, None, None, merge)?
    else {
        unreachable!()
    };
    Ok(counts)
}

#[cfg(test)]
fn import_encrypted_backup_into(
    notes: &Path,
    path: &Path,
    password: &str,
    merge: bool,
) -> Result<ImportResult, String> {
    let Outcome::Imported { counts, .. } = transfer_file(
        notes,
        notes.parent().unwrap(),
        path,
        Some(password),
        None,
        merge,
    )?
    else {
        unreachable!()
    };
    Ok(counts)
}

#[tauri::command]
#[cfg(desktop)]
pub(crate) fn check_bulk_export(path: String, destination: String) -> Result<String, String> {
    let target = Path::new(&destination);
    let ext = target
        .extension()
        .and_then(|s| s.to_str())
        .filter(|s| matches!(*s, "pdf" | "txt" | "md"))
        .ok_or("Invalid export extension")?;
    validate_user_export_path(target, ext)?;
    if destination_is_taken(target) {
        return Err("A file with this name already exists".into());
    }
    let source = export_note_source(&get_notes_dir()?, &path)?;
    if ext == "md" {
        return Ok(String::new());
    }
    let raw = read_export_source(&source)?;
    Ok(crate::frontmatter::parse_note(&raw).body)
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[cfg(desktop)]
pub(crate) struct FolderPreview {
    path: String,
    selected_forge: Option<String>,
    names: Vec<String>,
    active: String,
}

#[tauri::command]
#[cfg(desktop)]
pub(crate) fn preview_forges_folder(path: String) -> Result<FolderPreview, String> {
    use super::forges::{validate_storage_location, StorageLocationKind};
    let selected = Path::new(&path);
    if cfg!(target_os = "ios") || !selected.is_absolute() || !tree_exists(selected)? {
        return Err("Choose a local Forges folder".into());
    }
    let selected = validate_storage_location(
        &selected.canonicalize().map_err(|e| e.to_string())?,
        StorageLocationKind::ForgesRoot,
    )?;
    let root = if super::forges::looks_like_forge(&selected) {
        selected.parent().ok_or("No parent folder")?
    } else {
        &selected
    };
    let root = validate_storage_location(root, StorageLocationKind::ForgesRoot)?;
    folder_preview(&selected, &root, &crate::paths::get_active_forge_name()?)
}

#[cfg(desktop)]
fn folder_preview(selected: &Path, root: &Path, current: &str) -> Result<FolderPreview, String> {
    let mut names = Vec::new();
    for entry in fs::read_dir(root).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        if let Some(name) = entry.file_name().to_str() {
            if !name.starts_with('.') && super::forges::looks_like_forge(&entry.path()) {
                names.push(name.to_string());
            }
        }
    }
    names.sort_by_key(|s| s.to_lowercase());
    let active = if super::forges::is_valid_forge_name(current)
        && super::forges::looks_like_forge(&root.join(current))
    {
        current
    } else {
        crate::paths::DEFAULT_FORGE_NAME
    };
    Ok(FolderPreview {
        path: root.to_string_lossy().into_owned(),
        selected_forge: (root != selected).then(|| {
            selected
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        }),
        names,
        active: active.to_string(),
    })
}

/// A folder Forge's trees must all be on this device before they are copied
/// out or replaced: a provider can list a note, or a whole folder, before it
/// delivers it, and a tree that couldn't be read is not known to be complete.
const UNDELIVERED: &str =
    "Some notes in this folder aren't on this device yet. Download them in Files, then try again.";

fn require_delivered(notes: &Path, folder: bool) -> Result<(), String> {
    if !folder {
        return Ok(());
    }
    for tree in TREES {
        if crate::cloud_forge::undelivered_within(&notes.join(tree))? {
            return Err(UNDELIVERED.into());
        }
    }
    Ok(())
}

fn require_local_files(notes: &Path) -> Result<(), String> {
    require_delivered(notes, crate::folder_forges::Pin::of_job().is_folder())?;
    if crate::persist::try_read_config()?.active_synced_forge {
        for item in crate::cloud_forge::snapshot()? {
            if item.is_directory {
                continue;
            }
            if let Some((_, file)) = validated_archive_destination(notes, &item.path) {
                if crate::cloud_forge::is_remote_only(&file) {
                    return Err("Download all Forge files from iCloud first.".into());
                }
            }
        }
    }
    Ok(())
}

#[tauri::command]
#[cfg(desktop)]
pub(crate) fn export_notes(destination: String) -> Result<String, String> {
    let notes_dir = get_notes_dir()?;
    require_local_files(&notes_dir)?;
    let zip_path = PathBuf::from(&destination);

    export_notes_to(&notes_dir, &zip_path)?;
    Ok(zip_path.to_string_lossy().to_string())
}

#[cfg(desktop)]
fn export_notes_to(notes_dir: &Path, zip_path: &Path) -> Result<(), String> {
    validate_user_export_path(zip_path, "zip")?;
    export_notes_from(notes_dir, zip_path)
}

fn export_notes_from(notes_dir: &Path, zip_path: &Path) -> Result<(), String> {
    crate::persist::write_atomic_with(zip_path, Some(0o600), |file| write_archive(file, notes_dir))
        .map_err(|e| format!("Failed to create ZIP file: {e}"))
}

#[tauri::command]
pub(crate) async fn import_notes(
    zip_path: String,
    merge: bool,
    transfer: Option<Transfer>,
    app: tauri::AppHandle,
    recent: tauri::State<'_, Arc<RecentWrites>>,
    index: tauri::State<'_, Arc<BacklinksIndex>>,
) -> Result<Outcome, String> {
    run_import(zip_path, None, merge, transfer, &app, &recent, &index).await
}

async fn run_import(
    path: String,
    password: Option<Zeroizing<String>>,
    merge: bool,
    transfer: Option<Transfer>,
    app: &tauri::AppHandle,
    recent: &Arc<RecentWrites>,
    index: &Arc<BacklinksIndex>,
) -> Result<Outcome, String> {
    if transfer.is_none() && !merge {
        return Err("Preview the archive before replacing this Forge".into());
    }
    run_transfer(
        transfer,
        app,
        recent,
        index,
        move |notes, root, transfer, pin| {
            transfer_file_pinned(
                notes,
                root,
                Path::new(&path),
                password.as_ref().map(|p| p.as_str()),
                transfer,
                merge,
                pin,
            )
        },
    )
    .await
}

pub(crate) async fn import_received(
    path: PathBuf,
    transfer: Transfer,
    app: &tauri::AppHandle,
    recent: &Arc<RecentWrites>,
    index: &Arc<BacklinksIndex>,
) -> Result<Outcome, String> {
    run_transfer(
        Some(transfer),
        app,
        recent,
        index,
        move |notes, root, transfer, pin| {
            transfer_received(notes, root, &path, transfer.ok_or("Preview first")?, pin)
        },
    )
    .await
}

async fn run_transfer(
    transfer: Option<Transfer>,
    app: &tauri::AppHandle,
    recent: &Arc<RecentWrites>,
    index: &Arc<BacklinksIndex>,
    work: impl FnOnce(
            &Path,
            &Path,
            Option<Transfer>,
            &crate::folder_forges::Pin,
        ) -> Result<Outcome, String>
        + Send
        + 'static,
) -> Result<Outcome, String> {
    let (notes, pin) = crate::paths::get_notes_dir_for_job()?;
    let root = crate::paths::get_forges_root()?;
    let refresh = matches!(
        transfer,
        None | Some(Transfer::Merge { .. } | Transfer::Replace { .. })
    );
    let forge = notes.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        if matches!(transfer, Some(Transfer::Replace { .. })) {
            pin.during(|| require_local_files(&forge))?;
        } else if !matches!(transfer, Some(Transfer::New { .. } | Transfer::Preview)) {
            // A merge compares with and replaces notes already there.
            require_delivered(&forge, pin.is_folder())?;
        }
        work(&forge, &root, transfer, &pin)
    })
    .await
    .map_err(|e| e.to_string())?;
    if refresh && get_notes_dir().as_ref() == Ok(&notes) {
        refresh_after_import(app, recent, index, notes);
    }
    result
}

/// A replace import swaps note trees in by directory rename, which the watcher
/// ignores, and no import feeds the backlinks index.
fn refresh_after_import(
    app: &tauri::AppHandle,
    recent: &Arc<RecentWrites>,
    index: &Arc<BacklinksIndex>,
    notes_dir: PathBuf,
) {
    crate::commands::forges::refresh_active_forge(app, recent.clone(), index.clone(), notes_dir);
}

#[tauri::command]
#[cfg(desktop)]
pub(crate) fn export_encrypted_backup(
    destination: String,
    password: String,
) -> Result<String, String> {
    let password = Zeroizing::new(password);
    let notes_dir = get_notes_dir()?;
    require_local_files(&notes_dir)?;
    let backup_path = PathBuf::from(&destination);
    export_encrypted_backup_to(&notes_dir, &backup_path, &password)?;
    Ok(backup_path.to_string_lossy().to_string())
}

#[cfg(desktop)]
fn export_encrypted_backup_to(
    notes_dir: &Path,
    backup_path: &Path,
    password: &str,
) -> Result<(), String> {
    validate_user_export_path(backup_path, "moldavite-backup")?;
    export_encrypted_backup_from(notes_dir, backup_path, password)
}

const BACKUP_HEADER: &[u8] = b"MOLDAVITE_ENCRYPTED_BACKUP_V1\n";

fn backup_len(zip_len: usize) -> usize {
    BACKUP_HEADER.len()
        + encryption::sealed_len(
            base64::encoded_len(zip_len, true).expect("backup length overflow"),
        )
}

struct BackupWriter<'a> {
    cursor: std::io::Cursor<&'a mut Vec<u8>>,
    cap: u64,
}

impl IoWrite for BackupWriter<'_> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let end = self.cursor.position().saturating_add(data.len() as u64);
        if backup_len(end as usize) as u64 > self.cap {
            return Err(std::io::Error::other(BACKUP_TOO_LARGE_TO_EXPORT));
        }
        self.cursor.write(data)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.cursor.flush()
    }
}

impl Seek for BackupWriter<'_> {
    fn seek(&mut self, position: std::io::SeekFrom) -> std::io::Result<u64> {
        self.cursor.seek(position)
    }
}

/// Every Forge file in the clear until it is encrypted in place, so it is
/// wiped on the way out. Only the written length is wiped: `Zeroizing<Vec>`
/// would also zero the untouched spare capacity and fault in the whole
/// reservation.
struct SecretBuffer(Vec<u8>);

impl Drop for SecretBuffer {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(self.0.as_mut_slice());
    }
}

fn export_encrypted_backup_from(
    notes_dir: &Path,
    backup_path: &Path,
    password: &str,
) -> Result<(), String> {
    export_encrypted_backup_capped(notes_dir, backup_path, password, MAX_BACKUP_BYTES)
}

/// Builds the backup in one buffer: the ZIP, its base64, the AES-GCM
/// ciphertext and the base64 of that each overwrite the previous stage, so
/// the peak is about one backup's size. The capacity is reserved up front so
/// the buffer never reallocates (a reallocation would free a plaintext copy
/// without wiping it); pages are only committed as they are written.
fn export_encrypted_backup_capped(
    notes_dir: &Path,
    backup_path: &Path,
    password: &str,
    cap: u64,
) -> Result<(), String> {
    let mut buffer = SecretBuffer(Vec::with_capacity(cap as usize));
    write_archive(
        BackupWriter {
            cursor: std::io::Cursor::new(&mut buffer.0),
            cap,
        },
        notes_dir,
    )
    .map_err(|e| {
        if e.contains(BACKUP_TOO_LARGE_TO_EXPORT) {
            BACKUP_TOO_LARGE_TO_EXPORT.to_string()
        } else {
            e
        }
    })?;
    let zip_len = buffer.0.len();
    let total = backup_len(zip_len);
    if total as u64 > cap {
        return Err(BACKUP_TOO_LARGE_TO_EXPORT.into());
    }
    let body = BACKUP_HEADER.len() + encryption::SEALED_PREFIX_LEN;
    buffer.0.resize(total, 0);
    buffer.0.copy_within(0..zip_len, body);
    let encoded = encryption::encode_base64_in_place(&mut buffer.0[body..], zip_len);
    encryption::encrypt_content_in_place(&mut buffer.0[BACKUP_HEADER.len()..], encoded, password)?;
    buffer.0[..BACKUP_HEADER.len()].copy_from_slice(BACKUP_HEADER);

    crate::persist::write_atomic(backup_path, &buffer.0, Some(0o600))
        .map_err(|e| format!("Failed to write backup file: {}", e))?;
    Ok(())
}

#[tauri::command]
pub(crate) async fn import_encrypted_backup(
    backup_path: String,
    password: String,
    merge: bool,
    transfer: Option<Transfer>,
    app: tauri::AppHandle,
    recent: tauri::State<'_, Arc<RecentWrites>>,
    index: tauri::State<'_, Arc<BacklinksIndex>>,
) -> Result<Outcome, String> {
    run_import(
        backup_path,
        Some(Zeroizing::new(password)),
        merge,
        transfer,
        &app,
        &recent,
        &index,
    )
    .await
}

fn read_backup(backup_path: &Path, password: &str) -> Result<Zeroizing<Vec<u8>>, String> {
    read_backup_capped(backup_path, password, MAX_BACKUP_BYTES)
}

/// Reads, decrypts and decodes the backup within one buffer the size of the
/// file (see `export_encrypted_backup_capped`), returning the ZIP.
fn read_backup_capped(
    backup_path: &Path,
    password: &str,
    cap: u64,
) -> Result<Zeroizing<Vec<u8>>, String> {
    let mut file = fs::File::open(backup_path).map_err(|e| e.to_string())?;
    let len = file.metadata().map_err(|e| e.to_string())?.len();
    if len > cap {
        return Err(BACKUP_TOO_LARGE_TO_OPEN.into());
    }
    let mut data = Zeroizing::new(vec![0u8; len as usize]);
    file.read_exact(&mut data).map_err(|e| e.to_string())?;
    if file.read(&mut [0u8; 1]).map_err(|e| e.to_string())? != 0 {
        return Err("The backup changed while it was being read".into());
    }
    if !data.starts_with(BACKUP_HEADER) {
        return Err("Invalid backup file format".into());
    }
    let encrypted = &mut data[BACKUP_HEADER.len()..];
    if encrypted.iter().filter(|&&b| b == b'$').take(3).count() != 2 {
        return Err("Invalid backup file format".into());
    }
    let encoded = encryption::decrypt_content_in_place(encrypted, password)?;
    let zip_len = encryption::decode_base64_in_place(encrypted, 0..encoded, 0)
        .map_err(|e| format!("Failed to decode backup data: {}", e))?;
    data.truncate(BACKUP_HEADER.len() + zip_len);
    data.drain(..BACKUP_HEADER.len());
    Ok(data)
}

/// Write a settings JSON file to a user-chosen path.
#[tauri::command]
#[cfg(desktop)]
pub(crate) fn export_settings_json(path: String, json: String) -> Result<(), String> {
    let file_path = Path::new(&path);
    validate_user_export_path(file_path, "json")?;
    write_settings_json(file_path, &json)
}

fn write_settings_json(file_path: &Path, json: &str) -> Result<(), String> {
    // Reject oversized payloads (settings JSON should be tiny).
    if json.len() > 2 * 1024 * 1024 {
        return Err("Settings JSON too large".to_string());
    }

    crate::persist::write_atomic(file_path, json.as_bytes(), Some(0o600))
}

/// Read a settings JSON file from a user-chosen path.
#[tauri::command]
pub(crate) fn import_settings_json(path: String) -> Result<String, String> {
    let file_path = picker_path(Path::new(&path), "json")?;
    let file = fs::File::open(file_path).map_err(|e| e.to_string())?;
    let mut json = String::new();
    file.take(2 * 1024 * 1024 + 1)
        .read_to_string(&mut json)
        .map_err(|e| e.to_string())?;
    if json.len() > 2 * 1024 * 1024 {
        return Err("Settings JSON too large".to_string());
    }
    Ok(json)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::Instant;

    #[test]
    fn launch_sweep_removes_only_staged_exports() {
        let cache = std::env::temp_dir().join(format!("moldavite-sweep-{}", rand::random::<u64>()));
        fs::create_dir_all(cache.join("moldavite-export-abc/inner")).unwrap();
        fs::write(cache.join("moldavite-export-abc/inner/a.zip"), "x").unwrap();
        fs::create_dir_all(cache.join("other")).unwrap();
        fs::write(cache.join("moldavite-export-file"), "keep").unwrap();
        sweep_stale_exports(&cache);
        let staged_gone = !cache.join("moldavite-export-abc").exists();
        let other_kept =
            cache.join("other").is_dir() && cache.join("moldavite-export-file").is_file();
        fs::remove_dir_all(&cache).unwrap();
        assert!(staged_gone);
        assert!(other_kept);
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "moldavite-archive-{tag}-{}-{}-{:016x}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos(),
                rand::random::<u64>()
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_folder_forge_with_notes_not_on_this_device_is_not_exported_or_replaced() {
        let forge = TempDir::new("undelivered-export");
        let notes = &forge.0;
        fs::create_dir_all(notes.join("notes/Projects")).unwrap();
        fs::create_dir_all(notes.join(".trash")).unwrap();
        fs::write(notes.join(".trash/.old.md.icloud"), "meta").unwrap();
        assert!(require_delivered(notes, true).is_ok());

        fs::write(notes.join("notes/Projects/.later.md.icloud"), "meta").unwrap();
        assert!(require_delivered(notes, true).is_err());
        assert!(require_delivered(notes, false).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_forge_that_could_not_be_checked_is_not_exported_or_replaced() {
        use std::os::unix::fs::PermissionsExt;
        let forge = TempDir::new("unchecked-export");
        let sealed = forge.0.join("notes/Sealed");
        fs::create_dir_all(&sealed).unwrap();
        fs::set_permissions(&sealed, fs::Permissions::from_mode(0o000)).unwrap();
        let checked = require_delivered(&forge.0, true);
        fs::set_permissions(&sealed, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(checked.is_err());
    }

    #[test]
    fn a_folder_forge_import_stages_inside_the_folder_it_was_given() {
        let forge = TempDir::new("staging-inside");
        let staging = create_import_staging_dir(&forge.0, true).unwrap();
        assert_eq!(staging.parent(), Some(forge.0.as_path()));
        assert!(staging
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with('.'));
        let beside = create_import_staging_dir(&forge.0, false).unwrap();
        assert_eq!(beside.parent(), forge.0.parent());
        fs::remove_dir_all(beside).unwrap();
    }

    struct ExportTempDir(PathBuf);

    impl ExportTempDir {
        fn new(tag: &str) -> Self {
            #[cfg(target_os = "macos")]
            let parent = PathBuf::from("/private/tmp");
            #[cfg(not(target_os = "macos"))]
            let parent = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target");
            let path = parent.join(format!(
                "moldavite-export-{tag}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            #[cfg(not(target_os = "macos"))]
            fs::create_dir_all(parent).unwrap();
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for ExportTempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn scaffold(path: &Path) {
        for subdir in ["daily", "weekly", "notes", "templates", "images"] {
            fs::create_dir_all(path.join(subdir)).unwrap();
        }
    }

    #[test]
    fn mobile_exports_contain_complete_payloads_and_remove_staging_files() {
        let tmp = ExportTempDir::new("mobile-payloads");
        let source = tmp.0.join("source");
        let cache = tmp.0.join("cache");
        scaffold(&source);
        fs::write(source.join("notes/note.md"), "private note").unwrap();

        let prepared = prepare_mobile_export(&source, &cache, MobileExport::Notes).unwrap();
        let path = prepared.file.clone();
        let mut archive = ZipArchive::new(fs::File::open(&path).unwrap()).unwrap();
        let mut note = String::new();
        archive
            .by_name("notes/note.md")
            .unwrap()
            .read_to_string(&mut note)
            .unwrap();
        assert_eq!(note, "private note");
        drop(archive);
        drop(prepared);
        assert!(!path.exists());

        let json = "{\"app\":\"moldavite\"}";
        let prepared = prepare_mobile_export(
            &source,
            &cache,
            MobileExport::Settings { json: json.into() },
        )
        .unwrap();
        assert_eq!(fs::read_to_string(&prepared.file).unwrap(), json);
        drop(prepared);

        let prepared = prepare_mobile_export(
            &source,
            &cache,
            MobileExport::Backup {
                password: "test password".into(),
            },
        )
        .unwrap();
        let restored = tmp.0.join("restored");
        scaffold(&restored);
        import_encrypted_backup_into(&restored, &prepared.file, "test password", true).unwrap();
        assert_eq!(
            fs::read_to_string(restored.join("notes/note.md")).unwrap(),
            "private note"
        );
        drop(prepared);
        assert_eq!(fs::read_dir(&cache).unwrap().count(), 0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn mobile_exports_allow_private_cache_but_desktop_exports_reject_it() {
        let tmp = TempDir::new("mobile-private-cache");
        let source = tmp.0.join("source");
        let cache = tmp.0.join("cache");
        scaffold(&source);
        fs::create_dir_all(&cache).unwrap();
        fs::write(source.join("notes/note.md"), "private note").unwrap();
        let blocked = "Cannot write to system directories".to_string();
        assert_eq!(
            export_notes_to(&source, &cache.join("notes.zip")),
            Err(blocked.clone())
        );
        assert_eq!(
            export_encrypted_backup_to(&source, &cache.join("notes.moldavite-backup"), "password"),
            Err(blocked.clone())
        );
        assert_eq!(
            export_settings_json(
                cache.join("settings.json").to_string_lossy().into_owned(),
                "{}".into()
            ),
            Err(blocked)
        );

        let errors: Vec<_> = [
            MobileExport::Notes,
            MobileExport::Backup {
                password: "password".into(),
            },
            MobileExport::Settings { json: "{}".into() },
        ]
        .into_iter()
        .filter_map(|request| prepare_mobile_export(&source, &cache, request).err())
        .collect();
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(fs::read_dir(&cache).unwrap().count(), 0);
    }

    #[test]
    fn a_failed_mobile_export_removes_its_staging_directory() {
        let tmp = ExportTempDir::new("mobile-failed");
        let cache = tmp.0.join("cache");
        let result = prepare_mobile_export(
            &tmp.0,
            &cache,
            MobileExport::Settings {
                json: "x".repeat(2 * 1024 * 1024 + 1),
            },
        );
        assert!(result.is_err());
        assert_eq!(fs::read_dir(cache).unwrap().count(), 0);
    }

    #[test]
    fn mobile_note_exports_preserve_metadata_and_distinguish_nested_names() {
        let tmp = ExportTempDir::new("mobile-selection");
        let source = tmp.0.join("source");
        let cache = tmp.0.join("cache");
        scaffold(&source);
        fs::create_dir_all(source.join("notes/Project")).unwrap();
        let raw = "---\ncolor: sage\ncustom: keep\n---\n# Nested note\n";
        fs::write(source.join("notes/Project/same.md"), raw).unwrap();
        fs::write(source.join("notes/same.md"), "root note").unwrap();
        let prepared = prepare_mobile_export(
            &source,
            &cache,
            MobileExport::Note {
                path: "notes/Project/same.md".into(),
            },
        )
        .unwrap();
        assert_eq!(prepared.file.file_name().unwrap(), "same.md");
        assert_eq!(fs::read_to_string(&prepared.file).unwrap(), raw);
        drop(prepared);

        let prepared = prepare_mobile_export(
            &source,
            &cache,
            MobileExport::Selection {
                paths: vec!["notes/Project/same.md".into(), "notes/same.md".into()],
            },
        )
        .unwrap();
        let mut archive = ZipArchive::new(fs::File::open(&prepared.file).unwrap()).unwrap();
        assert_eq!(archive.len(), 2);
        let mut content = String::new();
        archive
            .by_name("notes/Project/same.md")
            .unwrap()
            .read_to_string(&mut content)
            .unwrap();
        assert_eq!(content, raw);
        content.clear();
        archive
            .by_name("notes/same.md")
            .unwrap()
            .read_to_string(&mut content)
            .unwrap();
        assert_eq!(content, "root note");
        drop(archive);
        drop(prepared);

        let prepared = prepare_mobile_export(
            &source,
            &cache,
            MobileExport::Text {
                path: "notes/Project/same.md".into(),
                filename: "note.txt".into(),
                content: "Plain text ✓".into(),
            },
        )
        .unwrap();
        assert_eq!(fs::read_to_string(&prepared.file).unwrap(), "Plain text ✓");
    }

    #[test]
    fn mobile_note_exports_reject_internal_paths_traversal_and_locked_notes() {
        let tmp = ExportTempDir::new("mobile-note-validation");
        scaffold(&tmp.0);
        fs::write(tmp.0.join("notes/secret.md"), "stale plaintext").unwrap();
        fs::write(tmp.0.join("notes/secret.md.locked"), "encrypted").unwrap();
        for path in [
            "notes/secret.md",
            "notes/secret.md.locked",
            "notes/../secret.md",
            "daily/sub/note.md",
            "images/note.md",
            ".trash/note.md",
            "/etc/passwd",
            "notes/missing.md",
        ] {
            assert!(export_note_source(&tmp.0, path).is_err(), "{path}");
        }
        for filename in ["../outside.txt", "/tmp/outside.txt", "note.md"] {
            assert!(prepare_mobile_export(
                &tmp.0,
                &tmp.0.join("cache"),
                MobileExport::Text {
                    path: "notes/secret.md".into(),
                    filename: filename.into(),
                    content: "text".into()
                }
            )
            .is_err());
        }
    }

    #[test]
    fn interrupted_lock_exports_keep_ciphertext_without_stale_plaintext() {
        let tmp = ExportTempDir::new("interrupted-lock");
        let source = tmp.0.join("source");
        scaffold(&source);
        fs::write(source.join("notes/secret.md"), "confidential needle").unwrap();
        fs::write(source.join("notes/secret.md.locked"), "ciphertext").unwrap();
        fs::write(source.join("notes/visible.md"), "visible").unwrap();
        let destination = tmp.0.join("notes.zip");
        export_notes_from(&source, &destination).unwrap();
        let mut archive = ZipArchive::new(fs::File::open(destination).unwrap()).unwrap();
        assert!(archive.by_name("notes/secret.md").is_err());
        let mut ciphertext = String::new();
        archive
            .by_name("notes/secret.md.locked")
            .unwrap()
            .read_to_string(&mut ciphertext)
            .unwrap();
        assert_eq!(ciphertext, "ciphertext");
        assert!(archive.by_name("notes/visible.md").is_ok());
    }

    #[test]
    fn export_notes_rejects_unsafe_destination_and_creates_private_archive() {
        let tmp = ExportTempDir::new("zip-validation");
        let source = tmp.0.join("source");
        scaffold(&source);
        fs::write(source.join("notes/note.md"), "private note").unwrap();

        assert!(export_notes_to(&source, Path::new("relative.zip")).is_err());
        assert!(!Path::new("relative.zip").exists());

        let archive = tmp.0.join("vault.zip");
        export_notes_to(&source, &archive).unwrap();
        assert!(archive.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&archive).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
    }

    #[test]
    fn encrypted_backup_rejects_unsafe_destination_and_accepts_valid_backup_path() {
        let tmp = ExportTempDir::new("encrypted-validation");
        let source = tmp.0.join("source");
        scaffold(&source);
        fs::write(source.join("notes/note.md"), "private note").unwrap();

        assert!(export_encrypted_backup_to(
            &source,
            Path::new("relative.moldavite-backup"),
            "password"
        )
        .is_err());

        let backup = tmp.0.join("vault.moldavite-backup");
        export_encrypted_backup_to(&source, &backup, "password").unwrap();
        assert!(backup.is_file());
    }

    #[test]
    fn stress_zip_round_trip_preserves_500_notes_nested_weekly_and_assets() {
        let tmp = TempDir::new("roundtrip-500");
        let source = tmp.0.join("source");
        let restored = tmp.0.join("restored");
        scaffold(&source);
        scaffold(&restored);
        for i in 0..500 {
            let folder = source.join("notes").join(format!("group-{}", i % 10));
            fs::create_dir_all(&folder).unwrap();
            fs::write(
                folder.join(format!("note-{i}.md")),
                format!("body {i} 日本語"),
            )
            .unwrap();
        }
        fs::write(source.join("weekly/2020-W53.md"), "week 53").unwrap();
        fs::write(source.join("templates/large.json"), "template").unwrap();
        fs::write(source.join("images/pixel.png"), b"\x89PNG\r\n\x1a\n").unwrap();
        let archive = tmp.0.join("vault.zip");

        let started = Instant::now();
        export_notes_from(&source, &archive).unwrap();
        let result = import_notes_into(&restored, &archive, false).unwrap();
        let elapsed = started.elapsed();
        assert_eq!(result.standalone_notes, 500);
        assert_eq!(result.daily_notes, 0);
        assert_eq!(result.weekly_notes, 1);
        assert_eq!(result.templates, 1);
        assert_eq!(result.images, 1);
        for i in 0..500 {
            assert_eq!(
                fs::read_to_string(
                    restored
                        .join("notes")
                        .join(format!("group-{}", i % 10))
                        .join(format!("note-{i}.md"))
                )
                .unwrap(),
                format!("body {i} 日本語")
            );
        }
        assert_eq!(
            fs::read_to_string(restored.join("weekly/2020-W53.md")).unwrap(),
            "week 53"
        );
        eprintln!("[stress] 500-note ZIP round trip took {elapsed:?}");
        assert!(
            elapsed.as_secs() < crate::stress_test::REGRESSION_BUDGET_SECS,
            "ZIP round trip took {elapsed:?}"
        );
    }

    #[test]
    fn encrypted_backup_round_trip_rejects_wrong_password() {
        let tmp = TempDir::new("encrypted");
        let source = tmp.0.join("source");
        let restored = tmp.0.join("restored");
        scaffold(&source);
        scaffold(&restored);
        fs::create_dir_all(source.join("notes/Nested")).unwrap();
        fs::write(source.join("notes/Nested/secret.md"), "private body").unwrap();
        let backup = tmp.0.join("vault.moldavite-backup");
        export_encrypted_backup_from(&source, &backup, "correct horse battery staple").unwrap();
        let wrong =
            import_encrypted_backup_into(&restored, &backup, "wrong password", false).unwrap_err();
        assert!(wrong.contains("wrong password or corrupted data"));
        let result =
            import_encrypted_backup_into(&restored, &backup, "correct horse battery staple", false)
                .unwrap();
        assert_eq!(result.standalone_notes, 1);
        assert_eq!(
            fs::read_to_string(restored.join("notes/Nested/secret.md")).unwrap(),
            "private body"
        );
    }

    fn write_zip(path: &Path, names: impl IntoIterator<Item = String>) {
        let file = fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for name in names {
            zip.start_file(name, options).unwrap();
            zip.write_all(b"x").unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn malicious_zip_traversal_is_rejected_with_actionable_error() {
        let tmp = TempDir::new("traversal");
        let destination = tmp.0.join("destination");
        scaffold(&destination);
        fs::write(
            destination.join("notes/keep.md"),
            "must survive failed import",
        )
        .unwrap();
        let archive = tmp.0.join("malicious.zip");
        write_zip(&archive, ["notes/../../escaped.md".to_string()]);
        let error = import_notes_into(&destination, &archive, false).unwrap_err();
        assert!(error.contains("unsafe entry path"));
        assert!(error.contains("../../escaped.md"));
        assert!(!tmp.0.join("escaped.md").exists());
        assert_eq!(
            fs::read_to_string(destination.join("notes/keep.md")).unwrap(),
            "must survive failed import"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_backup_of_notes_with_non_portable_names_imports() {
        let tmp = TempDir::new("nonportable-names");
        let archive = tmp.0.join("backup.zip");
        let names = [
            "notes/Q3: plan.md",
            "notes/Legacy/What?.md",
            "images/Q3: chart.png",
        ];
        write_zip(&archive, names.map(String::from));

        for merge in [false, true] {
            let destination = tmp.0.join(format!("destination-{merge}"));
            scaffold(&destination);

            import_notes_into(&destination, &archive, merge).unwrap();

            for name in names {
                assert_eq!(fs::read_to_string(destination.join(name)).unwrap(), "x");
            }
        }
    }

    #[test]
    fn a_merge_import_never_lands_a_note_beside_its_locked_twin() {
        let tmp = TempDir::new("merge-locked");
        let destination = tmp.0.join("destination");
        scaffold(&destination);
        fs::write(destination.join("notes/Foo.md.locked"), "ciphertext").unwrap();
        let archive = tmp.0.join("backup.zip");
        write_zip(&archive, ["notes/Foo.md".to_string()]);

        import_notes_into(&destination, &archive, true).unwrap();

        assert!(!destination.join("notes/Foo.md").exists());
        assert_eq!(
            fs::read_to_string(destination.join("notes/Foo.md.locked")).unwrap(),
            "ciphertext"
        );
    }

    #[test]
    fn security_regression_replace_import_keeps_live_notes_when_late_entry_is_corrupt() {
        const CORRUPT_PAYLOAD: &[u8] = b"uniquely-corrupt-late-entry-payload";

        let tmp = TempDir::new("late-corruption");
        let destination = tmp.0.join("destination");
        scaffold(&destination);
        fs::write(destination.join("notes/keep.md"), "must survive").unwrap();
        let archive_path = tmp.0.join("corrupt-late-entry.zip");
        {
            let file = fs::File::create(&archive_path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let options =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            zip.start_file("notes/valid-first.md", options).unwrap();
            zip.write_all(b"valid first entry").unwrap();
            zip.start_file("notes/corrupt-late.md", options).unwrap();
            zip.write_all(CORRUPT_PAYLOAD).unwrap();
            zip.finish().unwrap();
        }
        let mut bytes = fs::read(&archive_path).unwrap();
        let payload_start = bytes
            .windows(CORRUPT_PAYLOAD.len())
            .position(|window| window == CORRUPT_PAYLOAD)
            .unwrap();
        bytes[payload_start] ^= 0xff;
        fs::write(&archive_path, bytes).unwrap();

        assert!(import_notes_into(&destination, &archive_path, false).is_err());
        assert!(import_notes_into(&destination, &archive_path, true).is_err());
        assert_eq!(
            fs::read_to_string(destination.join("notes/keep.md")).unwrap(),
            "must survive"
        );
        assert!(!destination.join("notes/valid-first.md").exists());
    }

    #[test]
    fn replace_import_swaps_note_trees_but_preserves_unmentioned_templates() {
        let tmp = TempDir::new("replace-compatibility");
        let destination = tmp.0.join("destination");
        scaffold(&destination);
        fs::write(destination.join("notes/old.md"), "old note").unwrap();
        fs::write(
            destination.join("templates/existing.json"),
            "existing template",
        )
        .unwrap();
        let archive_path = tmp.0.join("replacement.zip");
        {
            let file = fs::File::create(&archive_path).unwrap();
            let mut zip = zip::ZipWriter::new(file);
            let options =
                SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            zip.start_file("notes/new.md", options).unwrap();
            zip.write_all(b"new note").unwrap();
            zip.start_file("templates/imported.json", options).unwrap();
            zip.write_all(b"imported template").unwrap();
            zip.finish().unwrap();
        }

        let result = import_notes_into(&destination, &archive_path, false).unwrap();

        assert_eq!(result.standalone_notes, 1);
        assert_eq!(result.templates, 1);
        assert!(!destination.join("notes/old.md").exists());
        assert_eq!(
            fs::read_to_string(destination.join("notes/new.md")).unwrap(),
            "new note"
        );
        assert_eq!(
            fs::read_to_string(destination.join("templates/existing.json")).unwrap(),
            "existing template"
        );
        assert_eq!(
            fs::read_to_string(destination.join("templates/imported.json")).unwrap(),
            "imported template"
        );
    }

    #[test]
    fn malicious_zip_entry_count_limit_fails_before_extraction() {
        let tmp = TempDir::new("entry-limit");
        let destination = tmp.0.join("destination");
        scaffold(&destination);
        let archive = tmp.0.join("too-many.zip");
        write_zip(
            &archive,
            (0..=MAX_ARCHIVE_ENTRIES).map(|i| format!("notes/entry-{i}.md")),
        );
        let error = import_notes_into(&destination, &archive, true).unwrap_err();
        assert!(error.contains("too many entries"));
        assert!(error.contains(&MAX_ARCHIVE_ENTRIES.to_string()));
        assert_eq!(fs::read_dir(destination.join("notes")).unwrap().count(), 0);
    }

    pub(super) mod transfer {
        include!("transfer_tests.rs");
    }
}
