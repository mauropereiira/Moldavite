//! Note listing, reads, writes, creation, rename, move, duplication, and deletion.
//!
//! Daily and weekly notes are addressed by bare filename; standalone notes are
//! addressed by their `notes/`-relative path, including folders. Display titles
//! never select a disk path. Writes are atomic and compare the caller's base hash
//! with current disk content; a mismatch preserves both versions via a conflict
//! copy. Disk mutations update backlinks, semantic search, and watcher suppression
//! only after the filesystem operation succeeds.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use tauri::State;

use crate::backlinks_index::BacklinksIndex;
use crate::forge_watcher::RecentWrites;
use crate::frontmatter;
use crate::note_file_access::{self, Access};
use crate::paths::{
    file_created_unix, file_modified_unix, get_daily_dir, get_notes_dir, get_standalone_dir,
    get_weekly_dir,
};
use crate::persist::{generate_unique_filename, write_atomic};
use crate::types::{NoteFile, NoteRead, NoteWriteResult};
use crate::validation::{
    has_locked_suffix, is_linkable_note_name, is_plaintext_note_ref, is_safe_existing_filename,
    is_safe_existing_note_path, is_safe_filename, sanitize_note_name, validate_path_within_base,
    MAX_PORTABLE_FILENAME_LENGTH,
};

/// Standalone notes may live in folders and are addressed by a notes/-relative
/// path; daily and weekly notes are always addressed by a bare filename.
fn is_valid_existing_note_ref(filename: &str, is_daily: bool, is_weekly: bool) -> bool {
    // A note is addressed by its plaintext name whether it is locked or not.
    // Accepting the ciphertext's name, in any case, would let a save replace
    // an encrypted note with plaintext, since the "is this locked" probe looks
    // for a `.locked` suffix that such a ref already carries.
    if !is_plaintext_note_ref(filename) {
        return false;
    }
    if is_daily || is_weekly {
        is_safe_existing_filename(filename)
    } else {
        is_safe_existing_note_path(filename)
    }
}

fn is_valid_new_note_ref(dir: &Path, filename: &str, is_daily: bool, is_weekly: bool) -> bool {
    if !is_plaintext_note_ref(filename) {
        return false;
    }
    if is_daily || is_weekly {
        return is_safe_filename(filename);
    }
    if !is_safe_existing_note_path(filename) {
        return false;
    }

    let mut current = dir.to_path_buf();
    let mut components = filename.split('/').peekable();
    while let Some(component) = components.next() {
        if components.peek().is_none() {
            return is_safe_filename(component);
        }
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(metadata) => {
                if metadata.file_type().is_symlink()
                    || !metadata.is_dir()
                    || !is_safe_existing_filename(component)
                {
                    return false;
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if !is_safe_filename(component) {
                    return false;
                }
            }
            Err(_) => return false,
        }
    }
    false
}

fn portable_derived_stem(stem: &str, suffix: &str) -> String {
    let sanitized = sanitize_note_name(stem, "Untitled");
    let available = MAX_PORTABLE_FILENAME_LENGTH.saturating_sub(suffix.chars().count());
    let base: String = sanitized.chars().take(available).collect();
    format!("{base}{suffix}")
}

/// A locked note lives as `<name>.md.locked`, so `exists()` on the plaintext
/// name reports a taken name as free. Every check that picks or accepts a new
/// note name has to see both forms; otherwise a new note lands beside a locked
/// one under the same address and the pair can no longer be unlocked.
fn locked_sibling(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".locked");
    PathBuf::from(name)
}

pub(crate) fn has_locked_sibling(path: &Path) -> bool {
    locked_file_exists(&locked_sibling(path)).unwrap_or(true)
}

pub(super) fn locked_file_exists(locked: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(locked) {
        Ok(_) => return Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            #[cfg(unix)]
            let too_long = error.raw_os_error() == Some(libc::ENAMETOOLONG);
            // NTFS caps a name at 255 UTF-16 units. Past that, a long path
            // (which std opens with the \\?\ prefix) reports an invalid name
            // rather than a long one, so the name's length decides.
            #[cfg(windows)]
            let too_long = matches!(error.raw_os_error(), Some(123) | Some(206))
                && locked.file_name().is_some_and(|name| {
                    use std::os::windows::ffi::OsStrExt;
                    name.encode_wide().count() > 255
                });
            if !too_long {
                return Err(error.to_string());
            }
            let parent = locked.parent().ok_or("Missing note directory")?;
            let wanted = locked.file_name().ok_or("Missing note name")?;
            for entry in fs::read_dir(parent).map_err(|e| e.to_string())? {
                let name = entry.map_err(|e| e.to_string())?.file_name();
                // NTFS and APFS match names without regard to case, as the
                // lookup above did. On a case-sensitive volume this can only
                // over-report a lock, which refuses the write instead of
                // replacing ciphertext.
                if name.to_string_lossy().to_lowercase() == wanted.to_string_lossy().to_lowercase()
                {
                    return Ok(true);
                }
            }
        }
    }
    Ok(crate::cloud_forge::is_remote_name(locked))
}

/// A name iCloud lists in the synced Forge is taken even before its contents
/// reach this device.
fn note_name_is_taken(path: &Path) -> bool {
    let locked = locked_sibling(path);
    path.exists()
        || locked.exists()
        || crate::cloud_forge::is_remote_name(path)
        || crate::cloud_forge::is_remote_name(&locked)
}

/// `generate_unique_filename` only sees plaintext names, so step past any
/// candidate whose locked form is already taken.
fn unique_unlocked_filename(dir: &Path, base_name: &str) -> String {
    let mut name = generate_unique_filename(dir, base_name, "md");
    let mut counter = 2u32;
    while note_name_is_taken(&dir.join(&name)) && counter <= 10_000 {
        name = generate_unique_filename(dir, &format!("{base_name} ({counter})"), "md");
        counter += 1;
    }
    name
}

/// MCP can claim the chosen name before this publishes; step to the next one
/// instead of replacing its note.
/// A new note named after `base_name`, stepping past taken names, published
/// by [`create_note_exclusively`].
fn publish_new_note(
    base: &Path,
    dir: &Path,
    base_name: &str,
    contents: &[u8],
) -> Result<String, String> {
    let leaf = unique_unlocked_filename(dir, base_name);
    create_note_exclusively(base, dir, &leaf, contents, true)?
        .ok_or_else(|| "Cannot find a free name for the note".to_string())
}

#[cfg(test)]
thread_local! {
    /// Runs once between choosing a new note's name and publishing it.
    pub(crate) static BEFORE_NEW_NOTE: std::cell::Cell<Option<fn(&Path)>> =
        const { std::cell::Cell::new(None) };
}

pub(crate) fn before_new_note(_path: &Path) {
    #[cfg(test)]
    if let Some(hook) = BEFORE_NEW_NOTE.take() {
        hook(_path);
    }
}

/// Publish `contents` as a new note named `leaf` in `dir`, a folder within the
/// category folder `base`, inside the same file coordination, Forge lock and
/// save mutex as a save. The name is claimed only while it is free, so a note
/// that appeared after the name was chosen is never replaced. With
/// `next_free`, a taken name steps to the next free one; without it, a taken
/// name returns `None`. Returns the leaf used.
pub(crate) fn create_note_exclusively(
    base: &Path,
    dir: &Path,
    leaf: &str,
    contents: &[u8],
    next_free: bool,
) -> Result<Option<String>, String> {
    let forge_root = base.parent().ok_or("Invalid note directory")?;
    let stem = leaf.strip_suffix(".md").unwrap_or(leaf);
    let mut name = leaf.to_string();
    for _ in 0..32 {
        let path = dir.join(&name);
        let locked = locked_sibling(&path);
        validate_path_within_base(&path, base).map_err(|_| "Invalid note path".to_string())?;
        before_new_note(&path);
        let published =
            note_file_access::transaction(&[Access::write(&path), Access::write(&locked)], || {
                let _forge = crate::persist::lock_forge(forge_root)?;
                validate_path_within_base(&path, base)
                    .map_err(|_| "Invalid note path".to_string())?;
                validate_path_within_base(&locked, base)
                    .map_err(|_| "Invalid note path".to_string())?;
                let _guard = conflict_copy_lock()
                    .lock()
                    .map_err(|_| "Conflict-copy lock poisoned".to_string())?;
                if note_name_is_taken(&path) {
                    return Ok(false);
                }
                crate::persist::write_new(&path, contents, Some(0o600))
            })?;
        if published {
            return Ok(Some(name));
        }
        if !next_free {
            return Ok(None);
        }
        name = unique_unlocked_filename(dir, stem);
    }
    Err("Cannot find a free name for the note".to_string())
}

/// SHA-256 hex digest of a note body. The frontend keeps the hash from its
/// last read and sends it back on save so we can tell whether the disk copy
/// changed underneath it (external editor, sync tool, git…).
pub(crate) fn sha256_hex(content: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(content.as_bytes());
    crate::hex::lower_hex(&hasher.finalize())
}

/// Classify a notes-tree directory entry as a note file, stripping the
/// shared `.md.locked` suffix back to `.md`. Returns `(base_name, is_locked)`
/// for `.md` and `.md.locked` files, `None` for anything else (an
/// extraneous file that isn't a note).
fn classify_note_entry(path: &Path) -> Option<(String, bool)> {
    let filename = path.file_name()?.to_string_lossy().to_string();
    if filename.ends_with(".md.locked") {
        let base_name = filename.strip_suffix(".locked").unwrap().to_string();
        Some((base_name, true))
    } else if path.extension().is_some_and(|ext| ext == "md") {
        Some((filename, false))
    } else {
        None
    }
}

/// True when a daily-note stem is an actual date ("2025-01-01"). Files in
/// daily/ with other names (e.g. conflict copies) are listed without a
/// `date` so the frontend never tries to parse them as calendar days.
pub(crate) fn is_date_stem(stem: &str) -> bool {
    let b = stem.as_bytes();
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            _ => c.is_ascii_digit(),
        })
}

/// True when a weekly-note stem is an actual ISO week ("2024-W52").
pub(crate) fn is_week_stem(stem: &str) -> bool {
    let b = stem.as_bytes();
    b.len() == 8
        && b[..4].iter().all(u8::is_ascii_digit)
        && &b[4..6] == b"-W"
        && b[6..].iter().all(u8::is_ascii_digit)
}

/// External-edit conflict safety: when the on-disk note diverged from what
/// the frontend last read (`base_hash`) AND from what it is about to write,
/// copy the disk version to a sibling `<stem> (conflict YYYY-MM-DD HHMM).md`
/// before the save overwrites it, so neither version is lost.
///
/// Returns `Some((conflict_filename, disk_body))` when a copy was created —
/// the body is handed back so the caller can index it — or `None` when no
/// conflict exists (no base hash, missing file, hash matches, or the incoming
/// content is identical to the disk anyway).
pub(crate) fn conflict_copy_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn conflict_copy_destination(path: &Path, stamp: &str) -> Result<(PathBuf, String), String> {
    let dir = path
        .parent()
        .ok_or_else(|| "Invalid note path".to_string())?;
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| "Invalid note path".to_string())?;
    let suffix = format!(" (conflict {stamp})");
    let base = portable_derived_stem(stem, &suffix);
    let name = unique_unlocked_filename(dir, &base);
    Ok((dir.join(&name), name))
}

#[cfg(test)]
fn preserve_conflict_copy_at(
    path: &Path,
    base_hash: Option<&str>,
    new_content: &str,
    stamp: &str,
) -> Result<Option<(String, String)>, String> {
    // Filename selection plus creation must be one critical section. Without
    // it, two saves in the same minute can both select the same free conflict
    // name and the later atomic rename silently replaces the first copy.
    let _guard = conflict_copy_lock()
        .lock()
        .map_err(|_| "Conflict-copy lock poisoned".to_string())?;
    preserve_conflict_copy_unlocked(path, base_hash, new_content, stamp)
}

#[cfg(test)]
fn preserve_conflict_copy_unlocked(
    path: &Path,
    base_hash: Option<&str>,
    new_content: &str,
    stamp: &str,
) -> Result<Option<(String, String)>, String> {
    if base_hash.is_none() {
        return Ok(None);
    }
    let raw = read_existing_note(path)?;
    preserve_conflict_of(path, raw.as_deref(), base_hash, new_content, stamp)
}

fn read_existing_note(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(raw) => Ok(Some(raw)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("Cannot read the existing note: {error}")),
    }
}

/// [`preserve_conflict_copy_unlocked`] for a disk version already read.
fn preserve_conflict_of(
    path: &Path,
    raw: Option<&str>,
    base_hash: Option<&str>,
    new_content: &str,
    stamp: &str,
) -> Result<Option<(String, String)>, String> {
    let Some(base) = base_hash else {
        // Caller didn't opt in to conflict detection — legacy behavior.
        return Ok(None);
    };
    // A missing file can't conflict — the save simply creates it.
    let Some(raw) = raw else {
        return Ok(None);
    };
    let disk_body = frontmatter::parse_note(raw).body;
    // No conflict when the disk still matches what the frontend last read,
    // or when the incoming save is identical to the disk content anyway.
    if sha256_hex(&disk_body) == base || disk_body == new_content {
        return Ok(None);
    }
    let (conflict_path, conflict_name) = conflict_copy_destination(path, stamp)?;
    // Preserve the disk version byte-for-byte (frontmatter included).
    write_atomic(&conflict_path, raw.as_bytes(), Some(0o600))?;
    Ok(Some((conflict_name, disk_body)))
}

/// What a conflict-copy swap left behind: the note's new body hash and the
/// body now in the copy.
#[derive(Debug)]
pub(crate) struct SwappedCopy {
    pub(crate) note_hash: String,
    pub(crate) copy_body: String,
}

/// Swap a note with its conflict copy, byte for byte, so the version kept in
/// the copy becomes the note and the note's text moves into that same copy.
/// Refuses unless the note still holds `note_hash` and `copy` is a conflict
/// copy in the note's own folder; on any failure both files are left as they
/// were, or the note's text survives in a hidden staging file beside the copy.
pub(crate) fn swap_conflict_copy_in(
    dir: &Path,
    filename: &str,
    copy: &str,
    note_hash: &str,
) -> Result<SwappedCopy, String> {
    let folder = |name: &str| name.rsplit_once('/').map(|(folder, _)| folder.to_string());
    let copy_name = copy.rsplit('/').next().unwrap_or(copy);
    if folder(copy) != folder(filename)
        || copy == filename
        || copy.split('/').any(|part| part == ".." || part.is_empty())
        || !copy_name.ends_with(".md")
        || !copy_name.contains(" (conflict ")
    {
        return Err("Not a conflict copy of this note".to_string());
    }
    let path = dir.join(filename);
    let copy_path = dir.join(copy);
    validate_path_within_base(&path, dir).map_err(|_| "Invalid note path".to_string())?;
    validate_path_within_base(&copy_path, dir).map_err(|_| "Invalid note path".to_string())?;
    let forge_root = dir.parent().ok_or("Invalid note directory")?;
    with_note_write_lock(forge_root, &path, || {
        let read = |path: &Path| {
            fs::read_to_string(path).map_err(|error| format!("Cannot read the note: {error}"))
        };
        let note_raw = read(&path)?;
        if sha256_hex(&frontmatter::parse_note(&note_raw).body) != note_hash {
            return Err("The note changed again; nothing was swapped".to_string());
        }
        let copy_raw = read(&copy_path)?;
        let staging = copy_path.with_file_name(format!(".{copy_name}.swap"));
        write_atomic(&staging, note_raw.as_bytes(), Some(0o600))?;
        if let Err(error) = write_atomic(&path, copy_raw.as_bytes(), Some(0o600)) {
            let _ = fs::remove_file(&staging);
            return Err(error);
        }
        fs::rename(&staging, &copy_path)
            .map_err(|error| format!("Cannot update the conflict copy: {error}"))?;
        Ok(SwappedCopy {
            note_hash: sha256_hex(&frontmatter::parse_note(&copy_raw).body),
            copy_body: frontmatter::parse_note(&note_raw).body,
        })
    })
}

/// "Use disk version" after an autosave already saved the edit over the other
/// version: the note takes the version kept in `copy`, and the edit moves into
/// that same copy. Returns the note's new body hash.
#[tauri::command]
pub(crate) fn swap_conflict_copy(
    filename: String,
    copy: String,
    is_daily: bool,
    is_weekly: bool,
    note_hash: String,
    index: State<'_, Arc<BacklinksIndex>>,
    recent: State<'_, Arc<RecentWrites>>,
) -> Result<String, String> {
    if !is_valid_existing_note_ref(&filename, is_daily, is_weekly) {
        return Err("Invalid filename".to_string());
    }
    let dir = if is_weekly {
        get_weekly_dir()?
    } else if is_daily {
        get_daily_dir()?
    } else {
        get_standalone_dir()?
    };
    let swapped = swap_conflict_copy_in(&dir, &filename, &copy, &note_hash)?;
    recent.record(&dir.join(&filename), &swapped.note_hash);
    recent.record(&dir.join(&copy), &sha256_hex(&swapped.copy_body));
    for (rel, body) in [
        (
            filename.as_str(),
            fs::read_to_string(dir.join(&filename)).ok(),
        ),
        (copy.as_str(), Some(swapped.copy_body.clone())),
    ] {
        let rel = crate::semantic::note_rel_path(rel, is_daily, is_weekly);
        if let Some(body) = body {
            index.update_note(&rel, &frontmatter::parse_note(&body).body);
        }
        crate::semantic::note_changed(&rel);
        crate::search_index::note_changed(&rel);
        crate::activity_log::record(crate::activity_log::Action::Edited, &rel);
    }
    Ok(swapped.note_hash)
}

#[cfg(test)]
fn preserve_buffer_copy_at(path: &Path, content: &str, stamp: &str) -> Result<String, String> {
    let _guard = conflict_copy_lock()
        .lock()
        .map_err(|_| "Conflict-copy lock poisoned".to_string())?;
    preserve_buffer_copy_unlocked(path, content, stamp)
}

fn preserve_buffer_copy_unlocked(path: &Path, body: &str, stamp: &str) -> Result<String, String> {
    let (conflict_path, conflict_name) = conflict_copy_destination(path, stamp)?;
    let serialized = frontmatter::serialize_note(None, &Default::default(), body);
    write_atomic(&conflict_path, serialized.as_bytes(), Some(0o600))?;
    Ok(conflict_name)
}

/// Keep each iCloud conflict version of `note` that differs from it as a
/// `(conflict …)` copy beside it. Returns each copy's file name and body.
#[cfg(any(target_os = "macos", target_os = "ios", test))]
pub(crate) fn preserve_conflict_versions(
    note: &Path,
    versions: &[PathBuf],
) -> Result<Vec<(String, String)>, String> {
    let _guard = conflict_copy_lock()
        .lock()
        .map_err(|_| "Conflict-copy lock poisoned".to_string())?;
    let current = fs::read(note).map_err(|error| format!("Cannot read the note: {error}"))?;
    let stamp = chrono::Local::now().format("%Y-%m-%d %H%M").to_string();
    let mut copies = Vec::new();
    for version in versions {
        let bytes = fs::read(version)
            .map_err(|error| format!("Cannot read a conflict version: {error}"))?;
        if bytes == current {
            continue;
        }
        let (path, name) = conflict_copy_destination(note, &stamp)?;
        write_atomic(&path, &bytes, Some(0o600))?;
        let body = frontmatter::parse_note(&String::from_utf8_lossy(&bytes)).body;
        copies.push((name, body));
    }
    Ok(copies)
}

/// Keep `bytes`, which `note` held, as a `(conflict …)` copy beside it and
/// return the copy's file name.
pub(crate) fn preserve_conflict_bytes(note: &Path, bytes: &[u8]) -> Result<String, String> {
    let _guard = conflict_copy_lock()
        .lock()
        .map_err(|_| "Conflict-copy lock poisoned".to_string())?;
    preserve_conflict_bytes_unlocked(note, bytes)
}

pub(crate) fn preserve_conflict_bytes_unlocked(
    note: &Path,
    bytes: &[u8],
) -> Result<String, String> {
    let stamp = chrono::Local::now().format("%Y-%m-%d %H%M").to_string();
    let (path, name) = conflict_copy_destination(note, &stamp)?;
    write_atomic(&path, bytes, Some(0o600))?;
    Ok(name)
}

fn delete_note_at(path: &Path, base_hash: Option<&str>) -> Result<bool, String> {
    if !path.exists() {
        return Ok(false);
    }
    if let Some(base) = base_hash {
        let raw = fs::read_to_string(path).map_err(|e| e.to_string())?;
        let body = frontmatter::parse_note(&raw).body;
        if sha256_hex(&body) != base {
            return Err("Note changed on disk since it was last read — not deleting".to_string());
        }
    }
    fs::remove_file(path).map_err(|e| e.to_string())?;
    Ok(true)
}

fn delete_note_within_base(
    base: &Path,
    path: &Path,
    base_hash: Option<&str>,
) -> Result<bool, String> {
    validate_path_within_base(path, base).map_err(|_| "Invalid note path".to_string())?;
    let forge_root = base.parent().ok_or("Invalid note directory")?;
    note_file_access::transaction(&[Access::deleting(path)], || {
        let _forge = crate::persist::lock_forge(forge_root)?;
        validate_path_within_base(path, base)?;
        let _guard = conflict_copy_lock()
            .lock()
            .map_err(|_| "Conflict-copy lock poisoned".to_string())?;
        delete_note_at(path, base_hash)
    })
}

/// The error a read of a note's plaintext returns while its `.locked` form
/// exists too.
pub(crate) const NOTE_LOCKED_PAIR: &str =
    "This note is locked. Unlock it to open it, which also settles any unlocked copy an interrupted lock left behind.";

/// Read a note's plaintext unless its locked form exists too, or `None` when
/// the note doesn't exist. An interrupted lock or unlock leaves both forms; the
/// pair is one locked note, so the plaintext stays unreadable until an unlock,
/// which proves the password, settles it. The save mutex is held throughout:
/// where a save has to set the note aside for a moment, a read waits for it
/// rather than reporting the note missing.
fn read_unlocked_plaintext(path: &Path) -> Result<Option<String>, String> {
    let _guard = conflict_copy_lock()
        .lock()
        .map_err(|_| "Conflict-copy lock poisoned".to_string())?;
    // Only a lookup that answers "not found" proves the note is absent; any
    // other failure is unknown, never an empty note.
    match fs::metadata(path) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("Cannot read the note: {error}")),
    }
    if has_locked_sibling(path) {
        return Err(NOTE_LOCKED_PAIR.to_string());
    }
    let raw = fs::read_to_string(path).map_err(|e| e.to_string())?;
    if has_locked_sibling(path) {
        return Err(NOTE_LOCKED_PAIR.to_string());
    }
    Ok(Some(raw))
}

fn read_note_at(path: &Path) -> Result<NoteRead, String> {
    if crate::cloud_forge::is_dataless_file(path) {
        return Err(if crate::folder_forges::is_active() {
            crate::folder_forges::NOT_DOWNLOADED
        } else {
            crate::cloud_forge::NOT_DOWNLOADED
        }
        .to_string());
    }
    let Some(raw) = read_unlocked_plaintext(path)? else {
        return Ok(NoteRead {
            content: String::new(),
            color: None,
            content_hash: sha256_hex(""),
            missing: true,
        });
    };
    let parsed = frontmatter::parse_note(&raw);
    Ok(NoteRead {
        content_hash: sha256_hex(&parsed.body),
        content: parsed.body,
        color: parsed.color,
        missing: false,
    })
}

fn read_note_within_base(base: &Path, path: &Path) -> Result<NoteRead, String> {
    validate_path_within_base(path, base).map_err(|_| "Invalid note path".to_string())?;
    crate::note_file_access::read(path, |coordinated| {
        validate_path_within_base(coordinated, base)
            .map_err(|_| "Invalid note path".to_string())?;
        read_note_at(coordinated)
    })
}

/// Outcome of a conflict-safe save.
#[derive(Debug)]
pub(crate) struct SavedNote {
    /// `(conflict filename, disk body)` for each external edit preserved,
    /// oldest first. A second one only appears when a writer changed the
    /// note again while it was being saved.
    pub(crate) conflicts: Vec<(String, String)>,
    /// Hash of the body a read of the saved file returns, which is the base
    /// hash the next save must send.
    pub(crate) content_hash: String,
}

/// Serialize conflict detection, frontmatter preservation, and the replacing
/// write as one operation. This prevents concurrent saves from both observing
/// the same old disk version and then silently overwriting one another.
///
/// `body` is the note body only, as the editor holds it: a leading `---` block
/// in it is a horizontal rule and text, never frontmatter.
#[cfg(test)]
fn save_note_with_conflict_in(
    base: &Path,
    path: &Path,
    base_hash: Option<&str>,
    body: &str,
    color: Option<&str>,
) -> Result<SavedNote, String> {
    save_note_in(base, path, base_hash, body, color, false)
}

/// [`save_note_with_conflict_in`]; with `hold_if_absent`, a note found gone
/// inside the save's coordination is refused rather than written back.
fn save_note_in(
    base: &Path,
    path: &Path,
    base_hash: Option<&str>,
    body: &str,
    color: Option<&str>,
    hold_if_absent: bool,
) -> Result<SavedNote, String> {
    validate_path_within_base(path, base).map_err(|_| "Invalid note path".to_string())?;
    let forge_root = base.parent().ok_or("Invalid note directory")?;
    let incoming = frontmatter::ParsedNote {
        body: body.to_string(),
        ..Default::default()
    };
    save_parsed_with_conflict(
        forge_root,
        path,
        base_hash,
        incoming,
        color,
        hold_if_absent,
        |path, serialized, publish| publish.write(path, serialized),
    )
}

/// How many times a save starts over because the note changed on disk while
/// it was being saved. Each pass keeps the version it found as a conflict copy.
const SAVE_ATTEMPTS: usize = 3;

/// Publishes a save only over the version it was merged with. The recheck
/// before the rename catches a writer that changed the note during the save;
/// the guarded replace keeps whatever the rename itself displaced, so a write
/// landing after that recheck becomes a conflict copy instead of being lost.
pub(crate) struct NotePublish {
    expected: Option<Vec<u8>>,
    displaced: Mutex<Option<crate::persist::Displaced>>,
}

impl NotePublish {
    fn new(expected: Option<&str>) -> Self {
        Self {
            expected: expected.map(|raw| raw.as_bytes().to_vec()),
            displaced: Mutex::new(None),
        }
    }

    pub(crate) fn write(&self, path: &Path, serialized: &str) -> Result<(), String> {
        self.write_then(path, serialized, &|_| {})
    }

    /// [`Self::write`] with `late` run right after the last check, where a
    /// writer outside the app's locks can still change the note.
    fn write_then(
        &self,
        path: &Path,
        serialized: &str,
        late: &dyn Fn(&Path),
    ) -> Result<(), String> {
        let displaced = crate::persist::write_atomic_guarded(
            path,
            Some(0o600),
            |file| {
                use std::io::Write;
                file.write_all(serialized.as_bytes())
                    .map_err(|e| e.to_string())
            },
            || {
                let now = match fs::read(path) {
                    Ok(bytes) => Some(bytes),
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                    Err(error) => return Err(format!("Cannot read the existing note: {error}")),
                };
                if now != self.expected {
                    return Err(crate::persist::DESTINATION_CHANGED.to_string());
                }
                late(path);
                Ok(())
            },
        )?;
        let raced = matches!(displaced, crate::persist::Displaced::Raced(_));
        if let Ok(mut slot) = self.displaced.lock() {
            *slot = Some(displaced);
        }
        if raced {
            return Err(crate::persist::DESTINATION_CHANGED.to_string());
        }
        Ok(())
    }

    /// Keep the version the publish displaced as a conflict copy when it is
    /// not the one this save was merged with and its text differs from the
    /// save's; otherwise drop it. A displaced file that can't be read is
    /// kept, since nothing shows it holds no one's edit.
    fn keep_displaced(
        &self,
        path: &Path,
        new_body: &str,
        stamp: &str,
    ) -> Result<Option<(String, String)>, String> {
        let displaced = self.displaced.lock().ok().and_then(|mut slot| slot.take());
        let aside = match displaced {
            Some(crate::persist::Displaced::Aside(aside))
            | Some(crate::persist::Displaced::Raced(aside)) => aside,
            _ => return Ok(None),
        };
        let bytes = fs::read(&aside);
        let unchanged = bytes.as_ref().is_ok_and(|bytes| {
            Some(bytes) == self.expected.as_ref()
                || frontmatter::parse_note(&String::from_utf8_lossy(bytes)).body == new_body
        });
        if unchanged {
            let _ = fs::remove_file(&aside);
            return Ok(None);
        }
        let (copy, name) = conflict_copy_destination(path, stamp)?;
        fs::rename(&aside, &copy).map_err(|error| {
            format!(
                "Cannot keep the version replaced on disk (left hidden beside the note): {error}"
            )
        })?;
        let body =
            frontmatter::parse_note(&String::from_utf8_lossy(&bytes.unwrap_or_default())).body;
        Ok(Some((name, body)))
    }
}

/// Save complete Markdown, as MCP clients send it: a leading frontmatter
/// block is split off and merged with the keys already on disk. The callback
/// runs with the final serialized note while the conflict lock is still held
/// and owns the replacing write, which must go through `publish`. It runs again
/// when `publish` finds the note changed on disk, with the note merged afresh.
pub(crate) fn save_markdown_with_conflict_using<F>(
    forge_root: &Path,
    path: &Path,
    base_hash: Option<&str>,
    markdown: &str,
    write: F,
) -> Result<SavedNote, String>
where
    F: FnMut(&Path, &str, &NotePublish) -> Result<(), String> + Send,
{
    let incoming = frontmatter::parse_note(markdown);
    save_parsed_with_conflict(forge_root, path, base_hash, incoming, None, false, write)
}

fn save_parsed_with_conflict<F>(
    forge_root: &Path,
    path: &Path,
    base_hash: Option<&str>,
    incoming: frontmatter::ParsedNote,
    color: Option<&str>,
    hold_if_absent: bool,
    mut write: F,
) -> Result<SavedNote, String>
where
    F: FnMut(&Path, &str, &NotePublish) -> Result<(), String> + Send,
{
    with_note_write_lock(forge_root, path, || {
        let stamp = chrono::Local::now().format("%Y-%m-%d %H%M").to_string();
        let mut conflicts = Vec::new();
        let mut base = base_hash.map(str::to_owned);
        for _ in 0..SAVE_ATTEMPTS {
            // One read serves the conflict check, the merge and the recheck,
            // so nothing written between them goes unseen.
            let existing = read_existing_note(path)?;
            if existing.is_none() && hold_if_absent {
                return Err(NOTE_REMOVED_OUTSIDE.to_string());
            }
            conflicts.extend(preserve_conflict_of(
                path,
                existing.as_deref(),
                base.as_deref(),
                &incoming.body,
                &stamp,
            )?);
            let parsed_existing = frontmatter::parse_note(existing.as_deref().unwrap_or(""));
            // Keys the caller sent win; disk keys it did not mention are
            // preserved, so external metadata still survives a round trip.
            let mut merged_extra = parsed_existing.extra;
            merged_extra.extend(incoming.extra.clone());
            let resolved_color = match color {
                Some("") | Some("default") => None,
                Some(value) => Some(value.to_string()),
                None => incoming.color.clone().or(parsed_existing.color),
            };
            let serialized = frontmatter::serialize_note(
                resolved_color.as_deref(),
                &merged_extra,
                &incoming.body,
            );
            let publish = NotePublish::new(existing.as_deref());
            match write(path, &serialized, &publish) {
                Ok(()) => {
                    conflicts.extend(publish.keep_displaced(path, &incoming.body, &stamp)?);
                    return Ok(SavedNote {
                        conflicts,
                        content_hash: sha256_hex(&frontmatter::parse_note(&serialized).body),
                    });
                }
                Err(error) if error == crate::persist::DESTINATION_CHANGED => {
                    conflicts.extend(publish.keep_displaced(path, &incoming.body, &stamp)?);
                    if existing.is_some() && !path.exists() {
                        return Err(NOTE_VANISHED_DURING_SAVE.to_string());
                    }
                    // Whatever replaced the version just read is compared
                    // against it, so the next pass keeps it as a copy.
                    base = Some(sha256_hex(&parsed_existing.body));
                }
                Err(error) => return Err(error),
            }
        }
        // Every caller says the edit is kept, so the reason stays short.
        Err("The note kept changing on disk".to_string())
    })
}

const NOTE_VANISHED_DURING_SAVE: &str = "The note was removed or renamed on disk while saving";

/// Mirrored in `fileSystem.ts`, where Try again drops the stale base.
const NOTE_REMOVED_OUTSIDE: &str = "The note was deleted or moved outside Moldavite";

/// Whether a save holds the edit when its note is gone: in a folder Forge,
/// for a note the editor knew on disk (`existed`, or for a caller that doesn't
/// say, a base read from a real note), unless the person chose Try again.
fn holds_if_removed(
    folder: bool,
    existed: Option<bool>,
    recreate: bool,
    base_hash: Option<&str>,
) -> bool {
    folder
        && !recreate
        && existed.unwrap_or_else(|| base_hash.is_some_and(|base| base != sha256_hex("")))
}

/// Read, transform and replace a note inside the same file coordination and
/// conflict lock every save takes, so the transform always sees the current
/// disk version and no editor save can land between the read and the write.
/// A read failure is returned rather than treated as an empty note. Returns
/// the new raw file, or `None` when `rewrite` left it unchanged.
pub(crate) fn rewrite_note_in_place<F>(path: &Path, rewrite: F) -> Result<Option<String>, String>
where
    F: FnMut(&str) -> Option<String> + Send,
{
    #[cfg(not(test))]
    let root = get_notes_dir()?;
    #[cfg(test)]
    let root = path.parent().ok_or("Invalid note path")?.to_owned();
    rewrite_note_in_forge(&root, path, rewrite)
}

fn rewrite_note_in_forge<F>(
    forge_root: &Path,
    path: &Path,
    mut rewrite: F,
) -> Result<Option<String>, String>
where
    F: FnMut(&str) -> Option<String> + Send,
{
    with_note_write_lock(forge_root, path, || {
        for _ in 0..SAVE_ATTEMPTS {
            let raw = fs::read_to_string(path)
                .map_err(|error| format!("Cannot read the existing note: {error}"))?;
            let Some(updated) = rewrite(&raw).filter(|updated| *updated != raw) else {
                return Ok(None);
            };
            let publish = NotePublish::new(Some(&raw));
            let written = publish.write(path, &updated);
            let stamp = chrono::Local::now().format("%Y-%m-%d %H%M").to_string();
            let body = frontmatter::parse_note(&updated).body;
            if let Some((copy, _)) = publish.keep_displaced(path, &body, &stamp)? {
                log::warn!("[notes] kept a version changed during a rewrite as {copy}");
            }
            match written {
                Ok(()) => return Ok(Some(updated)),
                Err(error) if error == crate::persist::DESTINATION_CHANGED => continue,
                Err(error) => return Err(error),
            }
        }
        Err("The note kept changing on disk".to_string())
    })
}

pub(crate) fn with_note_write_lock<T, F>(
    forge_root: &Path,
    path: &Path,
    operation: F,
) -> Result<T, String>
where
    T: Send,
    F: FnOnce() -> Result<T, String> + Send,
{
    let locked = locked_sibling(path);
    note_file_access::transaction(&[Access::write(path), Access::write(&locked)], || {
        let _forge = crate::persist::lock_forge(forge_root)?;
        validate_path_within_base(path, forge_root).map_err(|_| "Invalid note path".to_string())?;
        validate_path_within_base(&locked, forge_root)
            .map_err(|_| "Invalid note path".to_string())?;
        let _guard = conflict_copy_lock()
            .lock()
            .map_err(|_| "Conflict-copy lock poisoned".to_string())?;
        ensure_note_is_writable(path)?;
        operation()
    })
}

fn ensure_note_is_writable(path: &Path) -> Result<(), String> {
    let name = path.file_name().map(|name| name.to_string_lossy());
    if !name.is_some_and(|name| is_plaintext_note_ref(&name)) || has_locked_sibling(path) {
        return Err("Note is locked".to_string());
    }
    Ok(())
}

pub(crate) fn scan_notes_recursive(dir: &Path, relative_path: &str, notes: &mut Vec<NoteFile>) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            // Skip symlinks so we never recurse outside the notes tree.
            if fs::symlink_metadata(&path)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false)
            {
                continue;
            }
            let Some(filename) = path.file_name().map(|f| f.to_string_lossy().to_string()) else {
                continue;
            };

            if path.is_dir() {
                if filename.starts_with('.') {
                    continue;
                }

                let new_relative_path = if relative_path.is_empty() {
                    filename.clone()
                } else {
                    format!("{}/{}", relative_path, filename)
                };
                scan_notes_recursive(&path, &new_relative_path, notes);
            } else if path.is_file() {
                let folder_path = if relative_path.is_empty() {
                    None
                } else {
                    Some(relative_path.to_string())
                };

                let modified_at = file_modified_unix(&path);
                let created_at = file_created_unix(&path);

                if let Some((base_name, is_locked)) = classify_note_entry(&path) {
                    let note_path = if relative_path.is_empty() {
                        format!("notes/{}", base_name)
                    } else {
                        format!("notes/{}/{}", relative_path, base_name)
                    };
                    notes.push(NoteFile {
                        name: base_name,
                        path: note_path,
                        is_daily: false,
                        is_weekly: false,
                        date: None,
                        week: None,
                        is_locked,
                        folder_path,
                        modified_at,
                        created_at,
                        not_downloaded: false,
                    });
                }
            }
        }
    }
}

#[tauri::command]
pub(crate) fn list_notes() -> Result<Vec<NoteFile>, String> {
    let root = get_notes_dir()?;
    let folder = crate::folder_forges::is_active();
    if folder {
        check_listing_complete(&root)?;
    }
    let mut notes = list_notes_in(&root);
    crate::cloud_forge::merge_notes(&mut notes)?;
    if folder {
        mark_evicted(&root, &mut notes);
    }
    Ok(notes)
}

/// A picked folder's provider can list a note whose contents it hasn't
/// delivered; it opens as a placeholder instead of being read.
fn mark_evicted(root: &Path, notes: &mut [NoteFile]) {
    for note in notes.iter_mut() {
        let file = if note.is_locked {
            root.join(format!("{}.locked", note.path))
        } else {
            root.join(&note.path)
        };
        note.not_downloaded |= crate::cloud_forge::is_evicted(&file);
    }
}

/// Whether every folder of the Forge could be read. A picked folder's
/// provider or a drive can fail one, and a list that silently left it out
/// would read as its notes having been deleted.
fn check_listing_complete(forge_root: &Path) -> Result<(), String> {
    fn walk(dir: &Path, recurse: bool) -> Result<(), String> {
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(format!("Moldavite couldn't list a folder: {error}")),
        };
        for entry in entries {
            let entry =
                entry.map_err(|error| format!("Moldavite couldn't list a folder: {error}"))?;
            let hidden = entry.file_name().to_string_lossy().starts_with('.');
            if recurse && !hidden && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                walk(&entry.path(), true)?;
            }
        }
        Ok(())
    }
    walk(&forge_root.join("daily"), false)?;
    walk(&forge_root.join("weekly"), false)?;
    walk(&forge_root.join("notes"), true)
}

pub(crate) fn list_notes_in(forge_root: &Path) -> Vec<NoteFile> {
    let mut notes = Vec::new();

    // List daily notes (non-recursive, daily notes are only at root level)
    let category = |name| crate::paths::category_dir(forge_root, name).ok();
    if let Some(daily_dir) = category("daily").filter(|dir| dir.exists()) {
        if let Ok(entries) = fs::read_dir(&daily_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let modified_at = file_modified_unix(&path);
                let created_at = file_created_unix(&path);

                if let Some((base_name, is_locked)) = classify_note_entry(&path) {
                    let date = base_name
                        .strip_suffix(".md")
                        .filter(|s| is_date_stem(s))
                        .map(|s| s.to_string());
                    notes.push(NoteFile {
                        name: base_name.clone(),
                        path: format!("daily/{}", base_name),
                        is_daily: true,
                        is_weekly: false,
                        date,
                        week: None,
                        is_locked,
                        folder_path: None,
                        modified_at,
                        created_at,
                        not_downloaded: false,
                    });
                }
            }
        }
    }

    // List weekly notes (non-recursive, weekly notes are only at root level)
    if let Some(weekly_dir) = category("weekly").filter(|dir| dir.exists()) {
        if let Ok(entries) = fs::read_dir(&weekly_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let modified_at = file_modified_unix(&path);
                let created_at = file_created_unix(&path);

                if let Some((base_name, is_locked)) = classify_note_entry(&path) {
                    let week = base_name
                        .strip_suffix(".md")
                        .filter(|s| is_week_stem(s))
                        .map(|s| s.to_string());
                    notes.push(NoteFile {
                        name: base_name.clone(),
                        path: format!("weekly/{}", base_name),
                        is_daily: false,
                        is_weekly: true,
                        date: None,
                        week,
                        is_locked,
                        folder_path: None,
                        modified_at,
                        created_at,
                        not_downloaded: false,
                    });
                }
            }
        }
    }

    // List standalone notes (recursive to support folders)
    if let Some(standalone_dir) = category("notes").filter(|dir| dir.exists()) {
        scan_notes_recursive(&standalone_dir, "", &mut notes);
    }

    // A crash between the two steps of locking or unlocking leaves `<name>.md`
    // beside `<name>.md.locked`. The pair is one note, listed as locked: an
    // unlock settles it once the password proves what the ciphertext holds.
    let locked: std::collections::HashSet<String> = notes
        .iter()
        .filter(|note| note.is_locked)
        .map(|note| note.path.clone())
        .collect();
    notes.retain(|note| note.is_locked || !locked.contains(&note.path));
    notes
}

/// Read one addressed note body plus the hash used for optimistic conflict checks.
///
/// A missing file is represented as empty content and its empty-content hash;
/// callers use that stable base when creating a note through the write path.
#[tauri::command]
pub(crate) fn read_note(
    filename: String,
    is_daily: bool,
    is_weekly: bool,
) -> Result<NoteRead, String> {
    // Prevent path traversal attacks; standalone notes may include a folder path.
    if !is_valid_existing_note_ref(&filename, is_daily, is_weekly) {
        return Err("Invalid filename".to_string());
    }

    let dir = if is_weekly {
        get_weekly_dir()?
    } else if is_daily {
        get_daily_dir()?
    } else {
        get_standalone_dir()?
    };
    read_note_in(&dir, &filename, is_daily, is_weekly)
}

fn read_note_in(
    dir: &Path,
    filename: &str,
    is_daily: bool,
    is_weekly: bool,
) -> Result<NoteRead, String> {
    let path = dir.join(filename);
    // Its folder may not be on this device yet, which path validation rejects.
    if crate::cloud_forge::is_remote_only(&path) {
        return Err(crate::cloud_forge::NOT_DOWNLOADED.to_string());
    }
    if !path.exists() && !is_valid_new_note_ref(dir, filename, is_daily, is_weekly) {
        return Err("Invalid filename".to_string());
    }
    read_note_within_base(dir, &path)
}

/// The path a save of `filename` may replace. A note still in iCloud is refused:
/// without its contents there is nothing to merge with or preserve. Its
/// download is requested, so a held save of a note evicted while it was open
/// succeeds on a later retry.
fn note_write_target(
    dir: &Path,
    filename: &str,
    is_daily: bool,
    is_weekly: bool,
) -> Result<PathBuf, String> {
    let path = dir.join(filename);
    if crate::cloud_forge::is_remote_only(&path) {
        if let Err(error) = crate::cloud_forge::download(&path) {
            log::warn!("[icloud] could not request {filename}: {error}");
        }
        return Err(crate::cloud_forge::NOT_DOWNLOADED.to_string());
    }
    if !note_name_is_taken(&path)
        && (!is_valid_new_note_ref(dir, filename, is_daily, is_weekly)
            || !is_linkable_note_name(note_ref_stem(filename)))
    {
        return Err("Invalid filename".to_string());
    }
    Ok(path)
}

/// Ask iCloud to download a note listed in the synced Forge.
#[tauri::command]
pub(crate) fn icloud_download_note(
    filename: String,
    is_daily: bool,
    is_weekly: bool,
) -> Result<crate::cloud_forge::CloudDownload, String> {
    if !is_valid_existing_note_ref(&filename, is_daily, is_weekly) {
        return Err("Invalid filename".to_string());
    }
    let dir = if is_weekly {
        get_weekly_dir()?
    } else if is_daily {
        get_daily_dir()?
    } else {
        get_standalone_dir()?
    };
    if crate::commands::forges::active_folder_forge()?.is_some() {
        return crate::folder_forges::download(&dir.join(&filename));
    }
    crate::cloud_forge::download(&dir.join(&filename))
}

const MOVED_NOTE_PREFIX: &str = "Note moved to: ";

/// The error `write_note` returns instead of bringing back a note that was
/// renamed away; the frontend follows the note there and saves again.
fn moved_note_error(new_filename: &str) -> String {
    format!("{MOVED_NOTE_PREFIX}{new_filename}")
}

#[cfg(test)]
fn moved_note_target(error: &str) -> Option<&str> {
    error.strip_prefix(MOVED_NOTE_PREFIX)
}

/// How recently a rename must have touched a file for it to be the one a
/// vanished note went to. A rename updates the inode change time only, which
/// Windows doesn't expose, so there every unique match counts.
#[cfg(unix)]
const MOVED_NOTE_WINDOW: std::time::Duration = std::time::Duration::from_secs(120);

/// Where a standalone note that vanished since it was last read went: the one
/// note under `notes_dir`, renamed recently, whose body is exactly the body the
/// editor last read or wrote (`base_hash`). `None` when no note, or more than
/// one, matches; the save then recreates the note as before.
fn find_moved_note(notes_dir: &Path, gone: &Path, base_hash: &str) -> Option<String> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                walk(&entry.path(), out);
            } else if kind.is_file() && name.ends_with(".md") {
                out.push(entry.path());
            }
        }
    }
    fn renamed_recently(path: &Path) -> bool {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let Ok(meta) = fs::metadata(path) else {
                return false;
            };
            let changed =
                std::time::UNIX_EPOCH + std::time::Duration::from_secs(meta.ctime().max(0) as u64);
            changed
                .elapsed()
                .map_or(true, |age| age <= MOVED_NOTE_WINDOW)
        }
        #[cfg(not(unix))]
        {
            let _ = path;
            true
        }
    }
    let mut files = Vec::new();
    walk(notes_dir, &mut files);
    let mut matches = files.into_iter().filter(|path| {
        path != gone
            && renamed_recently(path)
            && fs::read_to_string(path)
                .is_ok_and(|raw| sha256_hex(&frontmatter::parse_note(&raw).body) == base_hash)
    });
    let found = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    let rel = found.strip_prefix(notes_dir).ok()?;
    Some(
        rel.components()
            .map(|part| part.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/"),
    )
}

/// Where the standalone note `filename`, now gone, was renamed to: the one note
/// changed recently whose body hashes to `content_hash`, the body Moldavite
/// last read or saved. Lets the watcher follow a rename whose new name reached
/// a later batch than the old name's removal.
#[tauri::command]
pub(crate) fn find_renamed_note(
    filename: String,
    content_hash: String,
) -> Result<Option<String>, String> {
    if !is_valid_existing_note_ref(&filename, false, false) {
        return Err("Invalid filename".to_string());
    }
    let dir = get_standalone_dir()?;
    let path = note_write_target(&dir, &filename, false, false)?;
    if note_name_is_taken(&path) {
        return Ok(None);
    }
    Ok(find_moved_note(&dir, &path, &content_hash))
}

// Tauri command parameters map 1:1 to the IPC payload; grouping them into a
// struct would change the wire shape for every existing caller.
/// Atomically save a note, preserving an externally changed disk copy on hash mismatch.
///
/// `content` is the note body; frontmatter is never parsed out of it.
/// `base_hash` must be the hash returned by the caller's latest read or save.
/// Successful writes return the new base hash and any conflict-copy address.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub(crate) fn write_note(
    filename: String,
    content: String,
    is_daily: bool,
    is_weekly: bool,
    color: Option<String>,
    base_hash: Option<String>,
    existed: Option<bool>,
    recreate: Option<bool>,
    index: State<'_, Arc<BacklinksIndex>>,
    recent: State<'_, Arc<RecentWrites>>,
) -> Result<NoteWriteResult, String> {
    // Prevent path traversal attacks; standalone notes may include a folder path.
    if !is_valid_existing_note_ref(&filename, is_daily, is_weekly) {
        return Err("Invalid filename".to_string());
    }

    let dir = if is_weekly {
        get_weekly_dir()?
    } else if is_daily {
        get_daily_dir()?
    } else {
        get_standalone_dir()?
    };

    let path = note_write_target(&dir, &filename, is_daily, is_weekly)?;
    let on_disk = note_name_is_taken(&path);
    // A note renamed elsewhere while an edit to it was still owed: saving
    // here would bring the old name back beside the renamed one.
    if !on_disk && !is_daily && !is_weekly && !has_locked_sibling(&path) {
        if let Some(moved) = base_hash
            .as_deref()
            .and_then(|base| find_moved_note(&dir, &path, base))
        {
            return Err(moved_note_error(&moved));
        }
    }
    let hold_if_absent = holds_if_removed(
        crate::folder_forges::is_active(),
        existed,
        recreate.unwrap_or(false),
        base_hash.as_deref(),
    );
    // External-edit conflict safety: if the disk copy changed since the
    // frontend last read it (and differs from what we're about to write),
    // preserve the disk version as a sibling conflict copy first so the
    // save below can never silently destroy it.
    let saved = save_note_in(
        &dir,
        &path,
        base_hash.as_deref(),
        &content,
        color.as_deref(),
        hold_if_absent,
    )?;
    let mut copies = Vec::new();
    for (conflict_name, disk_body) in saved.conflicts {
        if let Some(parent) = path.parent() {
            // The copy is our own write — suppress the watcher echo.
            recent.record(&parent.join(&conflict_name), &sha256_hex(&disk_body));
        }
        // Echo back the same folder-relative shape we were addressed with.
        let rel = match filename.rsplit_once('/') {
            Some((folder, _)) => format!("{}/{}", folder, conflict_name),
            None => conflict_name,
        };
        index.update_note(
            &crate::semantic::note_rel_path(&rel, is_daily, is_weekly),
            &disk_body,
        );
        copies.push(rel);
    }

    let content_hash = saved.content_hash;
    recent.record(&path, &content_hash);

    // The backlinks index only cares about the body, not frontmatter.
    index.update_note(
        &crate::semantic::note_rel_path(&filename, is_daily, is_weekly),
        &content,
    );

    // Keep the semantic index fresh (debounced, async; no-op when disabled).
    crate::semantic::note_changed(&crate::semantic::note_rel_path(
        &filename, is_daily, is_weekly,
    ));
    crate::search_index::note_changed(&crate::semantic::note_rel_path(
        &filename, is_daily, is_weekly,
    ));
    crate::activity_log::record(
        if on_disk {
            crate::activity_log::Action::Edited
        } else {
            crate::activity_log::Action::Created
        },
        &crate::semantic::note_rel_path(&filename, is_daily, is_weekly),
    );
    for rel in &copies {
        crate::semantic::note_changed(&crate::semantic::note_rel_path(rel, is_daily, is_weekly));
        crate::search_index::note_changed(&crate::semantic::note_rel_path(
            rel, is_daily, is_weekly,
        ));
        crate::activity_log::record(
            crate::activity_log::Action::Created,
            &crate::semantic::note_rel_path(rel, is_daily, is_weekly),
        );
    }

    Ok(NoteWriteResult {
        content_hash,
        // The frontend names one copy; the newest is the one it has not seen.
        conflict_copy: copies.pop(),
    })
}

#[tauri::command]
pub(crate) fn delete_note(
    filename: String,
    is_daily: bool,
    is_weekly: bool,
    base_hash: Option<String>,
    index: State<'_, Arc<BacklinksIndex>>,
) -> Result<(), String> {
    // Prevent path traversal attacks; standalone notes may include a folder path.
    if !is_valid_existing_note_ref(&filename, is_daily, is_weekly) {
        return Err("Invalid filename".to_string());
    }

    let dir = if is_weekly {
        get_weekly_dir()?
    } else if is_daily {
        get_daily_dir()?
    } else {
        get_standalone_dir()?
    };

    let path = dir.join(&filename);

    delete_note_within_base(&dir, &path, base_hash.as_deref())?;
    index.remove_note(&crate::semantic::note_rel_path(
        &filename, is_daily, is_weekly,
    ));
    crate::semantic::note_removed(&crate::semantic::note_rel_path(
        &filename, is_daily, is_weekly,
    ));
    crate::search_index::note_removed(&crate::semantic::note_rel_path(
        &filename, is_daily, is_weekly,
    ));
    crate::activity_log::record(
        crate::activity_log::Action::Deleted,
        &crate::semantic::note_rel_path(&filename, is_daily, is_weekly),
    );
    Ok(())
}

#[tauri::command]
pub(crate) fn preserve_buffer_copy(
    filename: String,
    is_daily: bool,
    is_weekly: bool,
    content: String,
    index: State<'_, Arc<BacklinksIndex>>,
    recent: State<'_, Arc<RecentWrites>>,
) -> Result<String, String> {
    if !is_valid_existing_note_ref(&filename, is_daily, is_weekly) {
        return Err("Invalid filename".to_string());
    }

    let dir = if is_weekly {
        get_weekly_dir()?
    } else if is_daily {
        get_daily_dir()?
    } else {
        get_standalone_dir()?
    };
    let path = dir.join(&filename);
    validate_path_within_base(&path, &dir).map_err(|_| "Invalid note path".to_string())?;

    let stamp = chrono::Local::now().format("%Y-%m-%d %H%M").to_string();
    let conflict_name = {
        let _guard = conflict_copy_lock()
            .lock()
            .map_err(|_| "Conflict-copy lock poisoned".to_string())?;
        // Save as a copy is the person's choice, even into another folder.
        crate::folder_forges::explicitly(|| preserve_buffer_copy_unlocked(&path, &content, &stamp))?
    };
    let conflict_path = path
        .parent()
        .ok_or_else(|| "Invalid note path".to_string())?
        .join(&conflict_name);
    recent.record(&conflict_path, &sha256_hex(&content));

    let relative = match filename.rsplit_once('/') {
        Some((folder, _)) => format!("{}/{}", folder, conflict_name),
        None => conflict_name,
    };
    index.update_note(
        &crate::semantic::note_rel_path(&relative, is_daily, is_weekly),
        &content,
    );
    crate::semantic::note_changed(&crate::semantic::note_rel_path(
        &relative, is_daily, is_weekly,
    ));
    crate::search_index::note_changed(&crate::semantic::note_rel_path(
        &relative, is_daily, is_weekly,
    ));
    crate::activity_log::record(
        crate::activity_log::Action::Created,
        &crate::semantic::note_rel_path(&relative, is_daily, is_weekly),
    );
    Ok(relative)
}

#[tauri::command]
pub(crate) fn create_note(
    title: String,
    folder_path: Option<String>,
    index: State<'_, Arc<BacklinksIndex>>,
) -> Result<String, String> {
    let base_dir = get_standalone_dir()?;
    let (_, relative_path) = create_note_in(&base_dir, &title, folder_path.as_deref())?;
    index.update_note(&format!("notes/{relative_path}"), "");
    crate::activity_log::record(
        crate::activity_log::Action::Created,
        &format!("notes/{relative_path}"),
    );
    Ok(relative_path)
}

fn create_note_in(
    base_dir: &Path,
    title: &str,
    folder_path: Option<&str>,
) -> Result<(String, String), String> {
    if !is_safe_filename(title) || !is_linkable_note_name(title) {
        return Err("Invalid title".to_string());
    }
    if let Some(folder) = folder_path {
        if !is_safe_existing_note_path(folder) {
            return Err("Invalid folder path".to_string());
        }
    }

    let dir = match folder_path {
        Some(folder) => base_dir.join(folder),
        None => base_dir.to_path_buf(),
    };
    if folder_path.is_some() {
        validate_path_within_base(&dir, base_dir).map_err(|_| "Invalid folder path".to_string())?;
    }

    if !dir.exists() {
        return Err("Folder does not exist".to_string());
    }

    let filename = publish_new_note(base_dir, &dir, title, b"")?;

    match folder_path {
        Some(folder) => Ok((filename.clone(), format!("{}/{}", folder, filename))),
        None => Ok((filename.clone(), filename)),
    }
}

/// Write `content` as a new standalone note named after `title` at the
/// `notes/` root, stepping past taken names. Returns its `notes/`-relative path.
pub(crate) fn create_note_with_content(
    title: &str,
    content: &str,
    index: &BacklinksIndex,
) -> Result<String, String> {
    let dir = get_standalone_dir()?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let filename = publish_new_note(
        &dir,
        &dir,
        &sanitize_note_name(title, "Untitled"),
        content.as_bytes(),
    )?;

    let rel = crate::semantic::note_rel_path(&filename, false, false);
    index.update_note(&rel, &frontmatter::parse_note(content).body);
    crate::semantic::note_changed(&rel);
    crate::search_index::note_changed(&rel);
    crate::activity_log::record(crate::activity_log::Action::Created, &rel);
    Ok(filename)
}

#[tauri::command]
pub(crate) fn duplicate_note(
    filename: String,
    is_daily: bool,
    is_weekly: bool,
    index: State<'_, Arc<BacklinksIndex>>,
) -> Result<String, String> {
    if !is_valid_existing_note_ref(&filename, is_daily, is_weekly) {
        return Err("Invalid filename".to_string());
    }
    let dir = if is_weekly {
        get_weekly_dir()?
    } else if is_daily {
        get_daily_dir()?
    } else {
        get_standalone_dir()?
    };
    let (new_filename, content) = duplicate_note_in(&dir, &filename)?;

    index.update_note(
        &crate::semantic::note_rel_path(&new_filename, is_daily, is_weekly),
        &content,
    );

    crate::semantic::note_changed(&crate::semantic::note_rel_path(
        &new_filename,
        is_daily,
        is_weekly,
    ));
    crate::search_index::note_changed(&crate::semantic::note_rel_path(
        &new_filename,
        is_daily,
        is_weekly,
    ));
    crate::activity_log::record(
        crate::activity_log::Action::Created,
        &crate::semantic::note_rel_path(&new_filename, is_daily, is_weekly),
    );

    Ok(new_filename)
}

/// Copy `filename` to a free `(copy)` name beside it. Returns the copy's
/// address and contents.
fn duplicate_note_in(dir: &Path, filename: &str) -> Result<(String, String), String> {
    let source_path = dir.join(filename);
    validate_path_within_base(&source_path, dir).map_err(|_| "Invalid note path".to_string())?;

    let content = note_file_access::read(&source_path, |coordinated| {
        if crate::cloud_forge::is_dataless_file(coordinated) {
            return Err(crate::folder_forges::NOT_DOWNLOADED.to_string());
        }
        read_unlocked_plaintext(coordinated)
    })?
    .ok_or("Note not found")?;

    let source_parent = source_path
        .parent()
        .ok_or_else(|| "Invalid note path".to_string())?;
    let source_stem = source_path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| "Invalid note path".to_string())?;
    let new_base = portable_derived_stem(source_stem, " (copy)");
    let new_leaf = unique_unlocked_filename(source_parent, &new_base);
    let new_leaf =
        create_note_exclusively(dir, source_parent, &new_leaf, content.as_bytes(), true)?
            .ok_or("Cannot find a free name for the note")?;
    let new_filename = match filename.rsplit_once('/') {
        Some((parent, _)) => format!("{parent}/{new_leaf}"),
        None => new_leaf,
    };
    Ok((new_filename, content))
}

#[tauri::command]
pub(crate) fn export_single_note(
    filename: String,
    destination: String,
    is_daily: bool,
    is_weekly: bool,
) -> Result<String, String> {
    if !is_valid_existing_note_ref(&filename, is_daily, is_weekly) {
        return Err("Invalid filename".to_string());
    }
    let dir = if is_weekly {
        get_weekly_dir()?
    } else if is_daily {
        get_daily_dir()?
    } else {
        get_standalone_dir()?
    };

    export_note_file(&dir, &filename, destination)
}

pub(super) fn export_note_file(
    dir: &Path,
    filename: &str,
    destination: String,
) -> Result<String, String> {
    let source_path = dir.join(filename);
    validate_path_within_base(&source_path, dir).map_err(|_| "Invalid note path".to_string())?;

    let content = super::export_import::read_export_source(&source_path)?;

    let extension = Path::new(&destination)
        .extension()
        .and_then(|s| s.to_str())
        .map(str::to_ascii_lowercase)
        .filter(|extension| matches!(extension.as_str(), "md" | "markdown" | "txt"))
        .ok_or_else(|| "Destination must have a .md, .markdown, or .txt extension".to_string())?;
    super::export_import::write_export(&destination, &extension, content.as_bytes())?;

    Ok(destination)
}

fn note_ref_stem(filename: &str) -> &str {
    let name = filename.rsplit('/').next().unwrap_or(filename);
    name.strip_suffix(".md").unwrap_or(name)
}

fn rename_note_in(
    dir: &Path,
    old_filename: &str,
    new_filename: &str,
    is_daily: bool,
    is_weekly: bool,
) -> Result<PathBuf, String> {
    // The old name addresses something already on disk, so it uses the
    // permissive rules; the new name is being created and must be portable.
    if !is_valid_existing_note_ref(old_filename, is_daily, is_weekly)
        || !is_valid_new_note_ref(dir, new_filename, is_daily, is_weekly)
        || !is_linkable_note_name(note_ref_stem(new_filename))
    {
        return Err("Invalid filename".to_string());
    }

    let old_path = dir.join(old_filename);
    let new_path = dir.join(new_filename);

    validate_path_within_base(&old_path, dir)?;
    validate_path_within_base(&new_path, dir)?;
    note_file_access::transaction(
        &[Access::moving(&old_path, 1), Access::write(&new_path)],
        || {
            if !old_path.exists() {
                return Err("Note not found".to_string());
            }
            validate_path_within_base(&old_path, dir)?;
            validate_path_within_base(&new_path, dir)?;

            if note_name_is_taken(&new_path)
                && !crate::persist::is_case_only_rename(&old_path, &new_path)
            {
                return Err("A note with this name already exists".to_string());
            }

            fs::rename(&old_path, &new_path).map_err(|e| e.to_string())?;
            Ok(())
        },
    )?;

    Ok(new_path)
}

/// Rename a note and rewrite inbound wiki-link targets after the disk rename succeeds.
#[tauri::command]
pub(crate) fn rename_note(
    old_filename: String,
    new_filename: String,
    is_daily: bool,
    is_weekly: bool,
    index: State<'_, Arc<BacklinksIndex>>,
) -> Result<(), String> {
    let dir = if is_weekly {
        get_weekly_dir()?
    } else if is_daily {
        get_daily_dir()?
    } else {
        get_standalone_dir()?
    };

    let new_path = rename_note_in(&dir, &old_filename, &new_filename, is_daily, is_weekly)?;

    rewrite_inbound_links_in_roots(
        &[get_daily_dir()?, get_weekly_dir()?, get_standalone_dir()?],
        &crate::semantic::note_rel_path(&old_filename, is_daily, is_weekly),
        &crate::semantic::note_rel_path(&new_filename, is_daily, is_weekly),
        &fs::read_to_string(&new_path).unwrap_or_default(),
        &index,
        None,
    );

    crate::semantic::note_removed(&crate::semantic::note_rel_path(
        &old_filename,
        is_daily,
        is_weekly,
    ));
    crate::semantic::note_changed(&crate::semantic::note_rel_path(
        &new_filename,
        is_daily,
        is_weekly,
    ));
    crate::search_index::note_renamed(
        &crate::semantic::note_rel_path(&old_filename, is_daily, is_weekly),
        &crate::semantic::note_rel_path(&new_filename, is_daily, is_weekly),
    );
    crate::activity_log::record_move(
        &crate::semantic::note_rel_path(&old_filename, is_daily, is_weekly),
        &crate::semantic::note_rel_path(&new_filename, is_daily, is_weekly),
    );

    Ok(())
}

/// Rewrite `[[old]]` links across the whole vault after a note rename.
/// Failures on individual files are logged and skipped so one unreadable
/// note doesn't abort the rename that already happened.
///
/// Rewrites are deliberately not recorded as the app's own writes: the
/// watcher event is what reloads, or prompts about, a rewritten note that is
/// open in the editor. Suppressing it leaves the editor on the old link and
/// the old base hash, and its next autosave writes a conflict copy.
fn rewrite_inbound_links_in_roots(
    roots: &[PathBuf],
    old: &str,
    new: &str,
    content: &str,
    index: &Arc<BacklinksIndex>,
    resolver: Option<&crate::backlinks_index::Resolver>,
) {
    let old_stem = note_ref_stem(old);
    let new_stem = note_ref_stem(new);
    let (slug_shared, mut name_owners) = old_name_owners_in_roots(roots, old_stem);
    if crate::wiki::same_note_name(new_stem, old_stem) {
        name_owners = name_owners.saturating_sub(1);
    }
    // Another note still answers to the old name, so a link naming it may mean
    // that note, and rewriting it would repoint links the rename never owned.
    index.rename_note(old, new, &frontmatter::parse_note(content).body);
    if name_owners > 0 {
        return;
    }
    for root in roots {
        if !root.exists() {
            continue;
        }
        for entry in walkdir::WalkDir::new(root)
            .follow_root_links(false)
            .into_iter()
            .filter_entry(|e| !e.file_name().to_string_lossy().starts_with('.'))
            .flatten()
        {
            let path = entry.path();
            // An evicted note's links stay as they are: reading it would
            // download it, and a rename must not download the whole Forge.
            if !entry.file_type().is_file()
                || path.extension().and_then(|s| s.to_str()) != Some("md")
                || crate::cloud_forge::is_evicted(path)
                || has_locked_sibling(path)
            {
                continue;
            }
            // Most notes do not link to the renamed one. Checking without the
            // lock keeps a rename from taking file coordination and the save
            // lock once per note in the Forge; the rewrite re-checks under it.
            let links_to_old = fs::read_to_string(path).is_ok_and(|raw| {
                crate::wiki::rewrite_links_for_rename(&raw, old_stem, new_stem, slug_shared)
                    .is_some()
            });
            if !links_to_old {
                continue;
            }
            let Some(forge_root) = root.parent() else {
                continue;
            };
            let rewritten = match rewrite_note_in_forge(forge_root, path, |raw| {
                crate::wiki::rewrite_links_for_rename(raw, old_stem, new_stem, slug_shared)
            }) {
                Ok(Some(rewritten)) => rewritten,
                Ok(None) => continue,
                Err(e) => {
                    log::warn!("rename: failed to rewrite links in {:?}: {}", path, e);
                    continue;
                }
            };
            let body = crate::frontmatter::parse_note(&rewritten).body;
            if let Some(source) = crate::backlinks_index::source_path_under(root, path) {
                // The rename's own row covers this; the watcher must not log
                // every linking note as edited.
                crate::activity_log::quiet_in(forge_root, &source);
                if let Some(resolver) = resolver {
                    index.update_note_with(&source, &body, resolver);
                } else {
                    index.update_note(&source, &body);
                }
            }
        }
    }
}

/// Whether a note still on disk, locked or not, has a name that slugifies to
/// `old_stem`'s, and how many carry `old_stem` itself. Runs after the rename, so
/// the renamed note counts only when its new name keeps the slug, and then the
/// slug-only links still reach it.
fn old_name_owners_in_roots(roots: &[PathBuf], old_stem: &str) -> (bool, usize) {
    let old_slug = crate::wiki::stem_to_filename(old_stem);
    let mut slug_shared = false;
    let mut name_owners = 0;
    for root in roots.iter().filter(|root| root.exists()) {
        for entry in walkdir::WalkDir::new(root)
            .follow_root_links(false)
            .into_iter()
            .filter_entry(|e| !e.file_name().to_string_lossy().starts_with('.'))
            .flatten()
            .filter(|entry| entry.file_type().is_file())
        {
            let name = entry.file_name().to_string_lossy();
            let Some(stem) = name
                .strip_suffix(".md")
                .or_else(|| name.strip_suffix(".md.locked"))
            else {
                continue;
            };
            slug_shared |= crate::wiki::stem_to_filename(stem) == old_slug;
            if crate::wiki::same_note_name(stem, old_stem) {
                name_owners += 1;
            }
        }
    }
    (slug_shared, name_owners)
}

#[tauri::command]
pub(crate) fn clear_all_notes(index: State<'_, Arc<BacklinksIndex>>) -> Result<(), String> {
    let forge = get_notes_dir()?;
    clear_all_notes_in(&forge)?;

    index.remove_all();
    crate::semantic::all_notes_removed();
    crate::search_index::all_notes_removed_in(forge);

    Ok(())
}

/// Delete every note, once none is waiting on a provider or iCloud: deleting a
/// file whose bytes aren't here removes it everywhere, unseen.
fn clear_all_notes_in(forge: &Path) -> Result<(), String> {
    for tree in ["daily", "weekly", "notes"] {
        if crate::cloud_forge::undelivered_within(&forge.join(tree))? {
            return Err(
                "Some notes aren't on this device yet. Download them, then try again.".into(),
            );
        }
    }
    visit_note_files(forge, |path| {
        note_file_access::transaction(&[Access::deleting(path)], || {
            fs::remove_file(path).map_err(|e| e.to_string())
        })
    })?;
    Ok(())
}

fn visit_note_files(
    forge: &Path,
    mut operation: impl FnMut(&Path) -> Result<(), String>,
) -> Result<u32, String> {
    let roots = ["daily", "weekly", "notes"].map(|name| forge.join(name));
    for root in &roots {
        validate_path_within_base(root, forge)?;
    }
    let mut count = 0;
    for root in roots {
        if !root.try_exists().map_err(|e| e.to_string())? {
            continue;
        }
        for entry in walkdir::WalkDir::new(root)
            .follow_root_links(false)
            .follow_links(false)
            .into_iter()
            .filter_entry(|entry| {
                entry.depth() == 0
                    || !entry.file_type().is_dir()
                    || !entry.file_name().to_string_lossy().starts_with('.')
            })
        {
            let entry = entry.map_err(|e| super::walk_error(&e))?;
            if !entry.file_type().is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy();
            if !name.ends_with(".md") && !name.ends_with(".md.locked") {
                continue;
            }
            operation(entry.path())?;
            count += 1;
        }
    }
    Ok(count)
}

/// What the walk saw at a name, compared with what the opened descriptor holds
/// before any chmod.
#[cfg(unix)]
#[derive(Clone, Copy, PartialEq, Debug)]
struct Seen {
    dev: u64,
    ino: u64,
    dir: bool,
}

#[cfg(unix)]
impl From<&fs::Metadata> for Seen {
    fn from(metadata: &fs::Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self {
            dev: metadata.dev(),
            ino: metadata.ino(),
            dir: metadata.is_dir(),
        }
    }
}

/// Open `name` relative to `dir` (or the working directory) without
/// following a final link. Non-blocking so a FIFO swapped in can't hang it.
#[cfg(unix)]
fn open_no_follow(
    dir: Option<&fs::File>,
    name: &std::ffi::CStr,
    directory: bool,
) -> std::io::Result<fs::File> {
    use std::os::fd::{AsRawFd, FromRawFd};
    let mut flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC;
    if directory {
        flags |= libc::O_DIRECTORY;
    }
    let base = dir.map_or(libc::AT_FDCWD, |dir| dir.as_raw_fd());
    // SAFETY: `name` is NUL-terminated and `base` is AT_FDCWD or a live descriptor.
    let fd = unsafe { libc::openat(base, name.as_ptr(), flags) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: the descriptor was just opened and nothing else owns it.
    Ok(unsafe { fs::File::from_raw_fd(fd) })
}

/// Set `mode` through the open descriptor, only when it still holds what the
/// walk saw: the same device and inode, a regular file or a directory.
#[cfg(unix)]
fn fix_mode(file: &fs::File, seen: Seen, mode: u32) -> Result<bool, String> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let now = file.metadata().map_err(|e| e.to_string())?;
    if Seen::from(&now) != seen || !(now.is_file() || now.is_dir()) {
        return Err("changed during the permission check".to_string());
    }
    if now.mode() & 0o7777 == mode {
        return Ok(false);
    }
    file.set_permissions(fs::Permissions::from_mode(mode))
        .map_err(|e| e.to_string())?;
    Ok(true)
}

#[cfg(all(unix, test))]
fn repair_mode(path: &Path, seen: &fs::Metadata, mode: u32) -> Result<bool, String> {
    use std::os::unix::ffi::OsStrExt;
    let name = std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    let file = open_no_follow(None, &name, seen.is_dir()).map_err(|e| e.to_string())?;
    fix_mode(&file, Seen::from(seen), mode)
}

#[cfg(unix)]
fn list_dir(dir: &fs::File) -> std::io::Result<Vec<std::ffi::CString>> {
    use std::os::fd::AsRawFd;
    // SAFETY: duplicating a live descriptor; the copy is handed to the stream.
    let fd = unsafe { libc::dup(dir.as_raw_fd()) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `fd` is an owned directory descriptor; on success the stream owns it.
    let stream = unsafe { libc::fdopendir(fd) };
    if stream.is_null() {
        let error = std::io::Error::last_os_error();
        // SAFETY: the stream did not take the descriptor.
        unsafe { libc::close(fd) };
        return Err(error);
    }
    let mut names = Vec::new();
    loop {
        // SAFETY: `stream` is open until closedir below.
        let entry = unsafe { libc::readdir(stream) };
        if entry.is_null() {
            break;
        }
        // SAFETY: readdir returns a valid entry whose name is NUL-terminated.
        let name = unsafe { std::ffi::CStr::from_ptr((*entry).d_name.as_ptr()) };
        if name.to_bytes() != b"." && name.to_bytes() != b".." {
            names.push(name.to_owned());
        }
    }
    // SAFETY: closes the stream and the duplicated descriptor it owns.
    unsafe { libc::closedir(stream) };
    Ok(names)
}

/// The entry at `name` in `dir`, without following a link: what it is, and
/// whether its contents are still in iCloud.
#[cfg(unix)]
fn stat_at(dir: &fs::File, name: &std::ffi::CStr) -> std::io::Result<(Seen, bool, bool)> {
    use std::os::fd::AsRawFd;
    let mut stat = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `name` is NUL-terminated, `dir` is live and `stat` is writable.
    let status = unsafe {
        libc::fstatat(
            dir.as_raw_fd(),
            name.as_ptr(),
            stat.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if status != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: fstatat succeeded, so the buffer is initialized.
    let stat = unsafe { stat.assume_init() };
    let kind = stat.st_mode & libc::S_IFMT;
    // SF_DATALESS: opening such a file would download it from iCloud.
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    let dataless = stat.st_flags & 0x4000_0000 != 0;
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    let dataless = false;
    // `st_dev` and `st_ino` are u64 on Linux but narrower on Apple platforms.
    #[allow(clippy::unnecessary_cast)]
    let seen = Seen {
        dev: stat.st_dev as u64,
        ino: stat.st_ino as u64,
        dir: kind == libc::S_IFDIR,
    };
    Ok((seen, kind == libc::S_IFREG, dataless))
}

/// Notes from older versions or other tools become 0600 and note folders
/// 0700. Only `daily/`, `weekly/` and `notes/` are walked, through directory
/// descriptors opened without following links, and every chmod goes through
/// a descriptor checked against what the walk saw, so neither a link nor a
/// rename during the walk can point it outside the Forge. Failures are logged
/// and skipped; returns how many modes changed.
#[cfg(unix)]
fn repair_permissions(forge: &Path) -> u32 {
    use std::os::unix::ffi::OsStrExt;
    let mut fixed = 0;
    for name in ["daily", "weekly", "notes"] {
        let root = forge.join(name);
        let Ok(seen) = fs::symlink_metadata(&root) else {
            continue;
        };
        if !seen.is_dir() {
            continue;
        }
        let Ok(path) = std::ffi::CString::new(root.as_os_str().as_bytes()) else {
            continue;
        };
        match open_no_follow(None, &path, true) {
            Ok(dir) => repair_dir(&dir, Seen::from(&seen), name, &mut fixed),
            Err(error) => log::warn!("[permissions] skipped {name}: {error}"),
        }
    }
    fixed
}

#[cfg(unix)]
fn repair_dir(dir: &fs::File, seen: Seen, shown: &str, fixed: &mut u32) {
    match fix_mode(dir, seen, 0o700) {
        Ok(changed) => *fixed += u32::from(changed),
        Err(error) => {
            log::warn!("[permissions] skipped {shown}: {error}");
            return;
        }
    }
    let names = match list_dir(dir) {
        Ok(names) => names,
        Err(error) => {
            log::warn!("[permissions] could not list {shown}: {error}");
            return;
        }
    };
    for name in names {
        let text = name.to_string_lossy();
        let child = format!("{shown}/{text}");
        let Ok((seen, regular, dataless)) = stat_at(dir, &name) else {
            continue;
        };
        if seen.dir {
            if text.starts_with('.') {
                continue;
            }
            match open_no_follow(Some(dir), &name, true) {
                Ok(sub) => repair_dir(&sub, seen, &child, fixed),
                Err(error) => log::warn!("[permissions] skipped {child}: {error}"),
            }
        } else if regular && !dataless && (text.ends_with(".md") || text.ends_with(".md.locked")) {
            let result = open_no_follow(Some(dir), &name, false)
                .map_err(|e| e.to_string())
                .and_then(|file| fix_mode(&file, seen, 0o600));
            match result {
                Ok(changed) => *fixed += u32::from(changed),
                Err(error) => log::warn!("[permissions] skipped {child}: {error}"),
            }
        }
    }
}

/// Whether the permission repair may touch `forge`: the iCloud container
/// Forge, or a real folder directly under the app's Forges root. There is no
/// marker on main for a folder the user picked elsewhere, so living under the
/// Forges root is what makes a Forge app-managed here.
fn is_app_managed_forge_in(forge: &Path, forges_root: &Path, synced: bool) -> bool {
    if synced {
        return true;
    }
    if !fs::symlink_metadata(forge).is_ok_and(|metadata| metadata.is_dir()) {
        return false;
    }
    match (
        forge.parent().and_then(|parent| parent.canonicalize().ok()),
        forges_root.canonicalize().ok(),
    ) {
        (Some(parent), Some(root)) => parent == root,
        _ => false,
    }
}

/// Never a folder picked in Files, even one picked inside the Forges root:
/// it belongs to the person and their provider.
fn may_repair_permissions(forge: &Path, forges_root: &Path, synced: bool, folder: bool) -> bool {
    !folder && is_app_managed_forge_in(forge, forges_root, synced)
}

/// Startup hardening of an app-managed Forge's notes and note folders; see
/// [`repair_permissions`]. Runs on the blocking pool (`waits_on_forge_scan`).
#[tauri::command]
pub(crate) fn fix_note_permissions() -> Result<u32, String> {
    let config = crate::persist::try_read_config()?;
    let synced = config.active_synced_forge;
    let folder = crate::commands::forges::folder_forge_in(&config).is_some();
    let forge = get_notes_dir()?;
    if !may_repair_permissions(&forge, &crate::paths::get_forges_root()?, synced, folder) {
        return Ok(0);
    }
    #[cfg(unix)]
    {
        Ok(repair_permissions(&forge))
    }
    #[cfg(not(unix))]
    Ok(0)
}

/// Move a standalone note within `notes/` and return its new relative address.
#[tauri::command]
pub(crate) fn move_note(
    note_path: String,
    to_folder: Option<String>,
    base_hash: Option<String>,
    index: State<'_, Arc<BacklinksIndex>>,
    recent: State<'_, Arc<RecentWrites>>,
) -> Result<String, String> {
    let standalone_dir = get_standalone_dir()?;
    let source_path = standalone_dir.join(&note_path);
    let (_, _, new_relative_path, dest_path) =
        move_note_in(&standalone_dir, &note_path, to_folder.as_deref())?;

    index.remove_note(&format!("notes/{note_path}"));
    let content = fs::read_to_string(&dest_path).unwrap_or_default();
    index.update_note(&format!("notes/{new_relative_path}"), &content);

    if note_path != new_relative_path {
        recent.record_missing(&source_path);
        let body = frontmatter::parse_note(&content).body;
        let content_hash = sha256_hex(&body);
        if base_hash.as_deref() == Some(content_hash.as_str()) {
            recent.record(&dest_path, &content_hash);
        }
    }

    crate::semantic::note_removed(&format!("notes/{}", note_path));
    crate::semantic::note_changed(&format!("notes/{}", new_relative_path));
    crate::search_index::note_renamed(
        &format!("notes/{}", note_path),
        &format!("notes/{}", new_relative_path),
    );
    crate::activity_log::record_move(
        &format!("notes/{}", note_path),
        &format!("notes/{}", new_relative_path),
    );

    Ok(format!("notes/{}", new_relative_path))
}

fn move_note_in(
    standalone_dir: &Path,
    note_path: &str,
    to_folder: Option<&str>,
) -> Result<(String, String, String, PathBuf), String> {
    if has_locked_suffix(note_path) {
        return Err("Unlock this note before moving it".into());
    }
    if !is_plaintext_note_ref(note_path) || !is_safe_existing_note_path(note_path) {
        return Err("Invalid note path".to_string());
    }
    if let Some(folder) = to_folder {
        if !is_safe_existing_note_path(folder) {
            return Err("Invalid folder path".to_string());
        }
    }

    let source_path = standalone_dir.join(note_path);
    validate_path_within_base(&source_path, standalone_dir)
        .map_err(|_| "Invalid note path".to_string())?;

    let filename = source_path
        .file_name()
        .ok_or_else(|| "Invalid note path".to_string())?
        .to_string_lossy()
        .to_string();

    let dest_dir = match to_folder {
        Some(folder) => standalone_dir.join(folder),
        None => standalone_dir.to_path_buf(),
    };
    if to_folder.is_some() {
        validate_path_within_base(&dest_dir, standalone_dir)
            .map_err(|_| "Invalid folder path".to_string())?;
    }

    if !dest_dir.exists() {
        return Err("Destination folder does not exist".to_string());
    }

    // A note already living in the destination is not a conflict — it is its
    // own only match.
    // Deduplicating there renamed the note to "name (2).md" ON TOP OF itself,
    // so dropping a root note back onto the root list (or re-picking its own
    // folder in Move to Folder…) appeared to duplicate it and delete the
    // original. `move_folder` has always short-circuited this case.
    let base_name = filename.trim_end_matches(".md");
    let is_same_folder = source_path.parent() == Some(dest_dir.as_path());
    let final_filename = if is_same_folder {
        filename.clone()
    } else {
        unique_unlocked_filename(&dest_dir, base_name)
    };
    let dest_path = dest_dir.join(&final_filename);
    validate_path_within_base(&dest_path, standalone_dir)
        .map_err(|_| "Invalid note path".to_string())?;

    // Move the file. Same-folder is a no-op rename; skip it rather than trust
    // every platform to treat "rename a path onto itself" as harmless.
    if is_same_folder {
        note_file_access::transaction(&[Access::read(&source_path)], || {
            if source_path.exists() {
                Ok(())
            } else {
                Err("Note not found".into())
            }
        })?;
    } else {
        note_file_access::transaction(
            &[Access::moving(&source_path, 1), Access::write(&dest_path)],
            || {
                validate_path_within_base(&source_path, standalone_dir)?;
                validate_path_within_base(&dest_path, standalone_dir)?;
                if !source_path.exists() {
                    return Err("Note not found".into());
                }
                if note_name_is_taken(&dest_path) {
                    return Err("A note with this name already exists. Try the move again.".into());
                }
                fs::rename(&source_path, &dest_path)
                    .map_err(|e| format!("Failed to move note: {}", e))
            },
        )?;
    }

    let new_relative_path = match to_folder {
        Some(folder) => format!("{}/{}", folder, final_filename),
        None => final_filename.clone(),
    };

    Ok((filename, final_filename, new_relative_path, dest_path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn using_the_other_version_swaps_it_with_the_saved_edit_in_its_copy() {
        let tmp = TempDir::new("swap-copy");
        let notes = tmp.path().join("notes");
        fs::create_dir_all(&notes).unwrap();
        let mine = "---\ncolor: red\n---\n# Shared\n\nmy edit\n";
        let theirs = "# Shared\n\ntheir text\n";
        fs::write(notes.join("Shared.md"), mine).unwrap();
        fs::write(notes.join("Shared (conflict 2026-12-21 1603).md"), theirs).unwrap();
        let saved = sha256_hex(&frontmatter::parse_note(mine).body);

        let swapped = swap_conflict_copy_in(
            &notes,
            "Shared.md",
            "Shared (conflict 2026-12-21 1603).md",
            &saved,
        )
        .unwrap();

        assert_eq!(fs::read_to_string(notes.join("Shared.md")).unwrap(), theirs);
        assert_eq!(
            fs::read_to_string(notes.join("Shared (conflict 2026-12-21 1603).md")).unwrap(),
            mine
        );
        assert_eq!(
            swapped.note_hash,
            sha256_hex(&frontmatter::parse_note(theirs).body)
        );
        assert_eq!(swapped.copy_body, frontmatter::parse_note(mine).body);
        let names: Vec<_> = fs::read_dir(&notes)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(
            names.len(),
            2,
            "no staging file or extra copy is left: {names:?}"
        );
    }

    #[test]
    fn using_the_other_version_swaps_nothing_once_the_note_changed_again() {
        let tmp = TempDir::new("swap-stale");
        let notes = tmp.path().join("notes");
        fs::create_dir_all(&notes).unwrap();
        fs::write(notes.join("Shared.md"), "newer").unwrap();
        fs::write(notes.join("Shared (conflict 2026-12-21 1603).md"), "theirs").unwrap();

        let result = swap_conflict_copy_in(
            &notes,
            "Shared.md",
            "Shared (conflict 2026-12-21 1603).md",
            "old-hash",
        );

        assert!(result.is_err());
        assert_eq!(
            fs::read_to_string(notes.join("Shared.md")).unwrap(),
            "newer"
        );
        assert_eq!(
            fs::read_to_string(notes.join("Shared (conflict 2026-12-21 1603).md")).unwrap(),
            "theirs"
        );
    }

    #[test]
    fn using_the_other_version_only_swaps_with_a_conflict_copy_beside_the_note() {
        let tmp = TempDir::new("swap-guard");
        let notes = tmp.path().join("notes");
        fs::create_dir_all(notes.join("Other")).unwrap();
        fs::write(notes.join("Shared.md"), "mine").unwrap();
        fs::write(notes.join("Plan.md"), "plan").unwrap();
        fs::write(
            notes.join("Other/Shared (conflict 2026-12-21 1603).md"),
            "x",
        )
        .unwrap();
        let saved = sha256_hex("mine");
        for copy in [
            "Plan.md",
            "Other/Shared (conflict 2026-12-21 1603).md",
            "../Shared (conflict 2026-12-21 1603).md",
        ] {
            assert!(
                swap_conflict_copy_in(&notes, "Shared.md", copy, &saved).is_err(),
                "{copy}"
            );
        }
        assert_eq!(fs::read_to_string(notes.join("Plan.md")).unwrap(), "plan");
    }

    #[test]
    fn a_save_to_a_note_renamed_away_finds_where_it_went() {
        let tmp = TempDir::new("moved-note");
        let notes = tmp.path().join("notes");
        fs::create_dir_all(notes.join("Trips")).unwrap();
        fs::write(notes.join("Other.md"), "# Other\n\nsomething else").unwrap();
        fs::write(notes.join("Trips/Lisbon.md"), "# Plan\n\nthe body").unwrap();
        let base = sha256_hex(&frontmatter::parse_note("# Plan\n\nthe body").body);

        let found = find_moved_note(&notes, &notes.join("Plan.md"), &base);

        assert_eq!(found.as_deref(), Some("Trips/Lisbon.md"));
    }

    #[test]
    fn a_save_to_a_vanished_note_finds_nothing_when_the_match_is_ambiguous_or_absent() {
        let tmp = TempDir::new("moved-none");
        let notes = tmp.path().join("notes");
        fs::create_dir_all(&notes).unwrap();
        let base = sha256_hex("the body");
        assert_eq!(find_moved_note(&notes, &notes.join("Plan.md"), &base), None);
        fs::write(notes.join("A.md"), "the body").unwrap();
        fs::write(notes.join("B.md"), "the body").unwrap();
        assert_eq!(find_moved_note(&notes, &notes.join("Plan.md"), &base), None);
    }

    #[test]
    fn a_moved_note_error_names_the_new_file_and_parses_back() {
        let error = moved_note_error("Trips/Lisbon.md");
        assert_eq!(moved_note_target(&error), Some("Trips/Lisbon.md"));
        assert_eq!(moved_note_target("Invalid filename"), None);
    }

    #[test]
    fn safety_rename_moves_only_rewritten_backlinks() {
        let tmp = TempDir::new("rename-code");
        let notes = tmp.path().join("notes");
        fs::create_dir_all(&notes).unwrap();
        let index = Arc::new(BacklinksIndex::new());
        let resolve = &crate::wiki::note_name_to_filename;
        for (name, body) in [
            ("code.md", "`[[plan]]`"),
            ("prose.md", "[[plan]]"),
            ("plan.md", "[[target]]"),
        ] {
            fs::write(notes.join(name), body).unwrap();
            index.update_note_with(&format!("notes/{name}"), body, resolve);
        }
        rename_note_in(&notes, "plan.md", "cost.md", false, false).unwrap();
        rewrite_inbound_links_in_roots(
            std::slice::from_ref(&notes),
            "notes/plan.md",
            "notes/cost.md",
            "[[target]]",
            &index,
            Some(resolve),
        );
        assert_eq!(
            fs::read_to_string(notes.join("code.md")).unwrap(),
            "`[[plan]]`"
        );
        assert_eq!(
            fs::read_to_string(notes.join("prose.md")).unwrap(),
            "[[cost]]"
        );
        let incoming = index.get("cost.md", "cost");
        assert_eq!(incoming.len(), 1);
        assert_eq!(incoming[0].from_path, "notes/prose.md");
        assert_eq!(index.get("plan.md", "plan")[0].from_path, "notes/code.md");
        assert_eq!(
            index.get("target.md", "target")[0].from_path,
            "notes/cost.md"
        );
    }

    #[test]
    fn safety_shared_name_keeps_incoming_backlinks() {
        let tmp = TempDir::new("rename-shared");
        let notes = tmp.path().join("notes");
        fs::create_dir_all(notes.join("Home")).unwrap();
        fs::write(notes.join("Home/plan.md"), "other").unwrap();
        let index = Arc::new(BacklinksIndex::new());
        index.update_note_with(
            "notes/inbound.md",
            "[[plan]]",
            &crate::wiki::note_name_to_filename,
        );
        rewrite_inbound_links_in_roots(
            &[notes],
            "notes/Work/plan.md",
            "notes/Work/renamed.md",
            "body",
            &index,
            None,
        );
        assert!(index.get("renamed.md", "renamed").is_empty());
        assert_eq!(index.get("plan.md", "plan").len(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn safety_bulk_checks_every_root_before_visiting_any_file() {
        let tmp = TempDir::new("bulk-link");
        let daily = tmp.path().join("daily");
        let outside = TempDir::new("outside");
        fs::create_dir(&daily).unwrap();
        fs::write(daily.join("today.md"), "inside").unwrap();
        fs::write(outside.path().join("other.md"), "outside").unwrap();
        let notes = tmp.path().join("notes");
        std::os::unix::fs::symlink(outside.path(), &notes).unwrap();
        let mut visited = Vec::new();
        let result = visit_note_files(tmp.path(), |path| {
            visited.push(path.to_owned());
            Ok(())
        });
        assert!(visited.is_empty(), "{visited:?}");
        assert!(result.is_err());
    }

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let base = std::env::temp_dir().join(format!(
                "moldavite-conflict-{}-{}",
                tag,
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir_all(&base).unwrap();
            Self(base)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn save_note_with_conflict(
        path: &Path,
        base_hash: Option<&str>,
        body: &str,
        color: Option<&str>,
    ) -> Result<SavedNote, String> {
        save_note_with_conflict_in(path.parent().unwrap(), path, base_hash, body, color)
    }

    const STAMP: &str = "2026-07-12 1015";

    #[cfg(target_os = "macos")]
    #[test]
    fn the_note_list_reports_when_a_note_was_created_and_a_save_keeps_it() {
        use std::os::macos::fs::FileTimesExt;
        let tmp = TempDir::new("created-at");
        let note = tmp.path().join("Plan.md");
        write_atomic(&note, b"", Some(0o600)).unwrap();
        let created = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
        fs::OpenOptions::new()
            .write(true)
            .open(&note)
            .unwrap()
            .set_times(fs::FileTimes::new().set_created(created))
            .unwrap();

        save_note_with_conflict(&note, None, "Edited", None).unwrap();

        let mut notes = Vec::new();
        scan_notes_recursive(tmp.path(), "", &mut notes);
        assert_eq!(notes[0].created_at, Some(1_600_000_000));
        assert!(notes[0].modified_at.unwrap() > 1_600_000_000);
    }

    #[test]
    fn a_note_still_in_icloud_is_reported_before_its_missing_folder_fails_validation() {
        let tmp = TempDir::new("remote-folder");
        let notes = tmp.path().join("notes");
        fs::create_dir_all(&notes).unwrap();
        let filename = "Remote Folder/Plan.md";

        let error = read_note_in(&notes, filename, false, false).unwrap_err();
        assert_eq!(error, "Invalid note path");

        let _snapshot = crate::cloud_forge::test_snapshot::install(
            tmp.path(),
            &["notes/Remote Folder/Plan.md"],
        );
        let error = read_note_in(&notes, filename, false, false).unwrap_err();
        assert_eq!(error, crate::cloud_forge::NOT_DOWNLOADED);
        // Unlisted names in missing folders stay invalid, and traversal is
        // rejected before any lookup.
        assert_eq!(
            read_note_in(&notes, "Other Folder/Plan.md", false, false).unwrap_err(),
            "Invalid note path"
        );
        assert!(!is_valid_existing_note_ref(
            "../notes/Remote Folder/Plan.md",
            false,
            false
        ));

        // Once the contents arrive the note reads normally.
        fs::create_dir_all(notes.join("Remote Folder")).unwrap();
        fs::write(notes.join(filename), "downloaded body").unwrap();
        assert_eq!(
            read_note_in(&notes, filename, false, false)
                .unwrap()
                .content,
            "downloaded body"
        );
    }

    #[test]
    fn a_save_never_replaces_a_note_still_in_icloud() {
        let tmp = TempDir::new("remote-save");
        let daily = tmp.path().join("daily");
        let notes = tmp.path().join("notes");
        fs::create_dir_all(&daily).unwrap();
        fs::create_dir_all(&notes).unwrap();
        let _snapshot = crate::cloud_forge::test_snapshot::install(
            tmp.path(),
            &["daily/2026-09-20.md", "notes/Remote Folder/Plan.md"],
        );
        for (dir, filename, is_daily) in [
            (&daily, "2026-09-20.md", true),
            (&notes, "Remote Folder/Plan.md", false),
        ] {
            assert_eq!(
                note_write_target(dir, filename, is_daily, false).unwrap_err(),
                crate::cloud_forge::NOT_DOWNLOADED
            );
            assert!(!dir.join(filename).exists());
        }
        assert!(note_write_target(&daily, "2026-09-21.md", true, false).is_ok());
    }

    #[test]
    fn a_new_note_takes_no_bracketed_name() {
        let tmp = TempDir::new("bracket-new");
        let notes = tmp.path().join("notes");
        fs::create_dir_all(notes.join("Drafts [old]")).unwrap();
        fs::write(notes.join("Plan.md"), "body").unwrap();

        assert_eq!(
            create_note_in(&notes, "Plan [v2]", None).unwrap_err(),
            "Invalid title"
        );
        assert!(note_write_target(&notes, "Plan [v2].md", false, false).is_err());
        assert!(rename_note_in(&notes, "Plan.md", "Plan [v2].md", false, false).is_err());
        assert!(notes.join("Plan.md").exists());
        assert!(!notes.join("Plan [v2].md").exists());

        assert!(note_write_target(&notes, "Drafts [old]/Plan.md", false, false).is_ok());
        assert_eq!(
            portable_derived_stem("[PDF] Report", " (copy)"),
            "(PDF) Report (copy)"
        );
    }

    #[test]
    fn a_note_already_named_with_brackets_still_saves_renames_and_locks() {
        let tmp = TempDir::new("bracket-existing");
        let notes = tmp.path().join("notes");
        fs::create_dir_all(&notes).unwrap();
        fs::write(notes.join("Plan [v1].md"), "body").unwrap();

        assert!(read_note_in(&notes, "Plan [v1].md", false, false).is_ok());
        assert_eq!(
            note_write_target(&notes, "Plan [v1].md", false, false).unwrap(),
            notes.join("Plan [v1].md")
        );

        crate::commands::locking::lock_note_in(
            tmp.path(),
            "Plan [v1].md".into(),
            "correct horse".into(),
            false,
            false,
            &BacklinksIndex::new(),
        )
        .unwrap();
        assert_eq!(
            note_write_target(&notes, "Plan [v1].md", false, false).unwrap(),
            notes.join("Plan [v1].md")
        );
        assert_eq!(
            crate::commands::locking::unlock_note_in(
                tmp.path(),
                "Plan [v1].md".into(),
                "correct horse".into(),
                false,
                false,
                &BacklinksIndex::new(),
            )
            .unwrap()
            .content,
            "body"
        );

        fs::write(notes.join("Other [x].md"), "other").unwrap();
        rename_note_in(&notes, "Other [x].md", "Other.md", false, false).unwrap();
        assert_eq!(fs::read_to_string(notes.join("Other.md")).unwrap(), "other");
    }

    #[test]
    fn new_note_names_step_past_notes_still_in_icloud() {
        let tmp = TempDir::new("remote-names");
        let notes = tmp.path().join("notes");
        fs::create_dir_all(&notes).unwrap();
        let _snapshot = crate::cloud_forge::test_snapshot::install(
            tmp.path(),
            &["notes/Meeting.md", "notes/Meeting (2).md.locked"],
        );
        assert!(crate::persist::name_is_taken(&notes, "Meeting.md"));
        assert!(crate::persist::name_is_taken(&notes, "Meeting (2).md"));
        assert!(note_name_is_taken(&notes.join("Meeting.md")));
        let (filename, _) = create_note_in(&notes, "Meeting", None).unwrap();
        assert_eq!(filename, "Meeting (3).md");
        assert!(!notes.join("Meeting.md").exists());
        let (copy, name) = conflict_copy_destination(&notes.join("Meeting.md"), STAMP).unwrap();
        assert_eq!(name, format!("Meeting (conflict {STAMP}).md"));
        assert!(!copy.exists());
    }

    #[test]
    fn icloud_conflict_versions_become_conflict_copies() {
        let tmp = TempDir::new("conflict-versions");
        let note = tmp.path().join("note.md");
        fs::write(&note, "mine").unwrap();
        let same = tmp.path().join("version-same");
        let theirs = tmp.path().join("version-theirs");
        fs::write(&same, "mine").unwrap();
        fs::write(&theirs, "---\ncolor: red\n---\ntheirs").unwrap();

        let copies = preserve_conflict_versions(&note, &[same, theirs]).unwrap();

        assert_eq!(copies.len(), 1);
        let (name, body) = &copies[0];
        assert!(name.starts_with("note (conflict "), "{name}");
        assert_eq!(body, "theirs");
        assert_eq!(
            fs::read_to_string(tmp.path().join(name)).unwrap(),
            "---\ncolor: red\n---\ntheirs"
        );
        assert_eq!(fs::read_to_string(&note).unwrap(), "mine");
    }

    #[test]
    fn failed_existing_note_read_never_becomes_an_empty_save_base() {
        let tmp = TempDir::new("unreadable-note");
        let path = tmp.path().join("note.md");
        let invalid_utf8 = [0xff, 0xfe, 0x41];
        fs::write(&path, invalid_utf8).unwrap();
        for hash in [None, Some(sha256_hex("old body"))] {
            let error =
                save_note_with_conflict(&path, hash.as_deref(), "overwrite", None).unwrap_err();
            assert!(error.contains("Cannot read the existing note"), "{error}");
            assert_eq!(fs::read(&path).unwrap(), invalid_utf8);
        }
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    #[test]
    fn cloud_placeholder_cannot_be_read_as_empty_or_overwritten() {
        let tmp = TempDir::new("cloud-placeholder");
        let base = tmp.path().canonicalize().unwrap();
        let path = base.join("pending.md");
        let marker = base.join(".pending.md.icloud");
        fs::write(&marker, "remote placeholder metadata").unwrap();
        let error = read_note_within_base(&base, &path).unwrap_err();
        assert!(error.contains("hasn't downloaded"), "{error}");
        let error =
            save_note_with_conflict_in(&base, &path, Some(&sha256_hex("")), "overwrite", None)
                .unwrap_err();
        assert!(error.contains("hasn't downloaded"), "{error}");
        assert!(!path.exists());
        assert_eq!(
            fs::read_to_string(&marker).unwrap(),
            "remote placeholder metadata"
        );

        // A download completing makes the real note readable; its text and
        // frontmatter participate in the normal conflict-copy policy again.
        fs::remove_file(marker).unwrap();
        fs::write(&path, "---\ncustom: keep\n---\nremote text").unwrap();
        let read = read_note_within_base(&base, &path).unwrap();
        assert_eq!(read.content, "remote text");
        let (copy, _) =
            save_note_with_conflict_in(&base, &path, Some(&sha256_hex("")), "my text", None)
                .unwrap()
                .conflicts
                .pop()
                .unwrap();
        assert_eq!(
            fs::read_to_string(base.join(copy)).unwrap(),
            "---\ncustom: keep\n---\nremote text"
        );
        assert!(fs::read_to_string(path).unwrap().contains("custom: keep"));
    }

    #[test]
    fn classify_note_entry_strips_locked_suffix_and_skips_other_files() {
        assert_eq!(
            classify_note_entry(Path::new("2026-01-01.md")),
            Some(("2026-01-01.md".to_string(), false))
        );
        assert_eq!(
            classify_note_entry(Path::new("2026-01-01.md.locked")),
            Some(("2026-01-01.md".to_string(), true))
        );
        assert_eq!(classify_note_entry(Path::new("notes.txt")), None);
        assert_eq!(classify_note_entry(Path::new(".DS_Store")), None);
    }

    #[cfg(unix)]
    #[test]
    fn security_regression_note_io_rejects_symlinked_components() {
        use std::os::unix::fs::symlink;

        let tmp = TempDir::new("symlink-io");
        let notes = tmp.path().join("notes");
        let outside = tmp.path().join("outside");
        fs::create_dir_all(&notes).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("read.md"), "read secret").unwrap();
        fs::write(outside.join("write.md"), "write secret").unwrap();
        fs::write(outside.join("delete.md"), "delete secret").unwrap();
        symlink(&outside, notes.join("link")).unwrap();

        let read = read_note_within_base(&notes, &notes.join("link/read.md"));
        let write = save_note_with_conflict_in(
            &notes,
            &notes.join("link/write.md"),
            None,
            "attacker overwrite",
            None,
        );
        let delete = delete_note_within_base(&notes, &notes.join("link/delete.md"), None);

        assert!(read.is_err(), "symlinked read escaped the notes tree");
        assert!(write.is_err(), "symlinked write escaped the notes tree");
        assert!(delete.is_err(), "symlinked delete escaped the notes tree");
        assert_eq!(
            fs::read_to_string(outside.join("write.md")).unwrap(),
            "write secret"
        );
        assert!(outside.join("delete.md").is_file());
    }

    #[test]
    fn conflict_creates_copy_and_both_versions_survive() {
        let tmp = TempDir::new("basic");
        let path = tmp.path().join("note.md");
        // Frontend last read "original"; an external tool wrote "external".
        fs::write(&path, "external").unwrap();
        let base = sha256_hex("original");

        let result = preserve_conflict_copy_at(&path, Some(&base), "mine", STAMP)
            .unwrap()
            .expect("conflict copy should be created");
        assert_eq!(result.0, format!("note (conflict {}).md", STAMP));
        assert_eq!(result.1, "external");

        // Simulate the main write that follows the copy.
        write_atomic(&path, b"mine", Some(0o600)).unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), "mine");
        assert_eq!(
            fs::read_to_string(tmp.path().join(&result.0)).unwrap(),
            "external"
        );
    }

    #[test]
    fn conflict_copy_preserves_frontmatter_byte_for_byte() {
        let tmp = TempDir::new("frontmatter");
        let path = tmp.path().join("note.md");
        let raw = "---\ncolor: blue\ncustom: kept\n---\nexternal body";
        fs::write(&path, raw).unwrap();
        let base = sha256_hex("original body");

        let (name, body) = preserve_conflict_copy_at(&path, Some(&base), "mine", STAMP)
            .unwrap()
            .expect("conflict copy should be created");
        assert_eq!(body, "external body");
        assert_eq!(fs::read_to_string(tmp.path().join(&name)).unwrap(), raw);
    }

    #[test]
    fn write_does_not_stack_frontmatter_when_content_carries_its_own() {
        // An MCP agent passes complete Markdown whose body already begins
        // with a frontmatter block. The save must not prepend a second block
        // built from the existing file's keys.
        let tmp = TempDir::new("stack");
        let path = tmp.path().join("note.md");
        fs::write(&path, "---\nkind: note\n---\nold body").unwrap();

        let content = "---\nkind: note\naliases:\n- x\n---\nnew body";
        save_markdown_with_conflict_using(
            tmp.path(),
            &path,
            None,
            content,
            |path, serialized, publish| publish.write(path, serialized),
        )
        .unwrap();

        let written = fs::read_to_string(&path).unwrap();
        assert_eq!(
            written.matches("\n---\n").count() + usize::from(written.starts_with("---\n")),
            2,
            "exactly one frontmatter block (an opening and a closing fence), got:\n{written}"
        );
        let parsed = frontmatter::parse_note(&written);
        assert_eq!(parsed.body, "new body");
        assert!(
            !parsed.body.starts_with("---"),
            "body still carries a fence"
        );
        assert!(
            parsed.extra.contains_key("aliases"),
            "caller frontmatter kept"
        );
    }

    #[test]
    fn a_note_that_is_not_there_reads_as_missing_and_an_empty_one_does_not() {
        let tmp = TempDir::new("missing-vs-empty");
        let missing = read_note_at(&tmp.path().join("gone.md")).unwrap();
        assert!(missing.missing);
        assert_eq!(missing.content, "");

        fs::write(tmp.path().join("empty.md"), "").unwrap();
        let empty = read_note_at(&tmp.path().join("empty.md")).unwrap();
        assert!(!empty.missing);
        assert_eq!(empty.content, "");
    }

    #[cfg(unix)]
    #[test]
    fn a_note_that_cannot_be_checked_is_an_error_not_an_empty_note() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = TempDir::new("unreadable-parent");
        let sub = tmp.path().join("sub");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("plan.md"), "body").unwrap();
        fs::set_permissions(&sub, fs::Permissions::from_mode(0o000)).unwrap();
        let read = read_note_at(&sub.join("plan.md"));
        fs::set_permissions(&sub, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(read.is_err(), "{read:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_forge_list_that_could_not_read_a_folder_fails_instead_of_dropping_it() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = TempDir::new("incomplete-list");
        let sub = tmp.path().join("notes/Projects");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("plan.md"), "body").unwrap();
        fs::create_dir_all(tmp.path().join("daily")).unwrap();
        assert!(check_listing_complete(tmp.path()).is_ok());

        fs::set_permissions(&sub, fs::Permissions::from_mode(0o000)).unwrap();
        let checked = check_listing_complete(tmp.path());
        fs::set_permissions(&sub, fs::Permissions::from_mode(0o700)).unwrap();
        assert!(checked.is_err());
    }

    #[test]
    fn regression_a_body_opening_with_a_rule_block_is_saved_as_body() {
        let tmp = TempDir::new("rule-block");
        let path = tmp.path().join("note.md");
        let body = "---\n\nOwner: Mauro\n\n---\n\nThe rest\n";

        let saved = save_note_with_conflict(&path, Some(&sha256_hex("")), body, None).unwrap();

        let read = read_note_at(&path).unwrap();
        assert_eq!(read.content, body);
        assert_eq!(saved.content_hash, read.content_hash);

        fs::write(&path, "---\ncolor: blue\ncustom: kept\n---\nold").unwrap();
        let saved = save_note_with_conflict(&path, None, body, None).unwrap();
        let read = read_note_at(&path).unwrap();
        assert_eq!(read.content, body);
        assert_eq!(read.color.as_deref(), Some("blue"));
        assert_eq!(saved.content_hash, read.content_hash);
        assert!(fs::read_to_string(&path).unwrap().contains("custom: kept"));
    }

    #[test]
    fn regression_consecutive_saves_never_conflict_with_themselves() {
        let tmp = TempDir::new("consecutive");
        let path = tmp.path().join("note.md");
        let mut base = sha256_hex("");
        for body in [
            "---\nOwner: Mauro\n---\nfirst",
            "---\nOwner: Mauro\n---\nsecond",
            "\u{FEFF}third",
            "fourth",
        ] {
            let saved = save_note_with_conflict(&path, Some(&base), body, None).unwrap();
            assert!(
                saved.conflicts.is_empty(),
                "{body:?} conflicted with itself"
            );
            base = saved.content_hash;
        }
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    }

    #[test]
    fn no_conflict_when_base_hash_matches_disk() {
        let tmp = TempDir::new("match");
        let path = tmp.path().join("note.md");
        fs::write(&path, "same content").unwrap();
        let base = sha256_hex("same content");

        let result = preserve_conflict_copy_at(&path, Some(&base), "mine", STAMP).unwrap();
        assert!(result.is_none());
        // No stray conflict files.
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    }

    #[test]
    fn no_conflict_when_base_hash_is_none() {
        let tmp = TempDir::new("none");
        let path = tmp.path().join("note.md");
        fs::write(&path, "external").unwrap();

        let result = preserve_conflict_copy_at(&path, None, "mine", STAMP).unwrap();
        assert!(result.is_none());
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    }

    #[test]
    fn no_conflict_when_incoming_content_equals_disk() {
        let tmp = TempDir::new("identical");
        let path = tmp.path().join("note.md");
        fs::write(&path, "external").unwrap();
        // Base is stale, but we're writing the exact disk content anyway.
        let base = sha256_hex("original");

        let result = preserve_conflict_copy_at(&path, Some(&base), "external", STAMP).unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn no_conflict_when_file_is_missing() {
        let tmp = TempDir::new("missing");
        let path = tmp.path().join("nope.md");
        let base = sha256_hex("anything");

        let result = preserve_conflict_copy_at(&path, Some(&base), "mine", STAMP).unwrap();
        assert!(result.is_none());
    }

    #[test]
    fn regression_173_an_interrupted_lock_is_listed_once_as_locked() {
        let tmp = TempDir::new("list-pair");
        for folder in ["daily", "weekly", "notes/Projects"] {
            fs::create_dir_all(tmp.path().join(folder)).unwrap();
        }
        for pair in [
            "daily/2026-10-05.md",
            "weekly/2026-W40.md",
            "notes/Plan.md",
            "notes/Projects/Plan.md",
        ] {
            fs::write(tmp.path().join(pair), "plaintext").unwrap();
            fs::write(tmp.path().join(format!("{pair}.locked")), "ciphertext").unwrap();
        }
        fs::write(tmp.path().join("notes/Open.md"), "open").unwrap();
        fs::write(tmp.path().join("notes/Shut.md.locked"), "ciphertext").unwrap();

        let mut listed: Vec<(String, bool)> = list_notes_in(tmp.path())
            .into_iter()
            .map(|note| (note.path, note.is_locked))
            .collect();
        listed.sort();
        assert_eq!(
            listed,
            [
                ("daily/2026-10-05.md", true),
                ("notes/Open.md", false),
                ("notes/Plan.md", true),
                ("notes/Projects/Plan.md", true),
                ("notes/Shut.md", true),
                ("weekly/2026-W40.md", true),
            ]
            .map(|(path, locked)| (path.to_string(), locked))
        );
    }

    #[test]
    fn locked_sibling_prevents_plaintext_recreation() {
        let tmp = TempDir::new("locked");
        let path = tmp.path().join("secret.md");
        fs::write(tmp.path().join("secret.md.locked"), "ciphertext").unwrap();

        assert_eq!(
            ensure_note_is_writable(&path),
            Err("Note is locked".to_string())
        );
        assert!(!path.exists());
    }

    #[test]
    fn guarded_delete_removes_matching_disk_body() {
        let tmp = TempDir::new("guarded-delete-match");
        let path = tmp.path().join("note.md");
        fs::write(&path, "---\ncolor: blue\n---\nbody").unwrap();

        assert_eq!(delete_note_at(&path, Some(&sha256_hex("body"))), Ok(true));
        assert!(!path.exists());
    }

    #[test]
    fn guarded_delete_rejects_changed_disk_body() {
        let tmp = TempDir::new("guarded-delete-mismatch");
        let path = tmp.path().join("note.md");
        fs::write(&path, "external body").unwrap();

        assert_eq!(
            delete_note_at(&path, Some(&sha256_hex("previous body"))),
            Err("Note changed on disk since it was last read — not deleting".to_string())
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "external body");
    }

    #[test]
    fn guarded_delete_waits_for_a_writer_holding_the_forge_lock() {
        let tmp = TempDir::new("guarded-delete-forge-lock");
        let daily = tmp.path().join("daily");
        fs::create_dir_all(&daily).unwrap();
        let path = daily.join("2026-01-01.md");
        fs::write(&path, "A").unwrap();

        let forge = crate::persist::lock_forge(tmp.path()).unwrap();
        let deleting = {
            let (daily, path) = (daily.clone(), path.clone());
            std::thread::spawn(move || {
                delete_note_within_base(&daily, &path, Some(&sha256_hex("A")))
            })
        };
        std::thread::sleep(std::time::Duration::from_millis(300));
        fs::write(&path, "A\nB").unwrap();
        drop(forge);

        assert!(deleting.join().unwrap().is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "A\nB");
    }

    #[test]
    fn unguarded_delete_keeps_legacy_behavior() {
        let tmp = TempDir::new("unguarded-delete");
        let path = tmp.path().join("note.md");
        fs::write(&path, "external body").unwrap();

        assert_eq!(delete_note_at(&path, None), Ok(true));
        assert!(!path.exists());
    }

    #[test]
    fn conflict_filename_is_uniquified_with_counter() {
        let tmp = TempDir::new("unique");
        let path = tmp.path().join("note.md");
        fs::write(&path, "external one").unwrap();
        let base = sha256_hex("original");

        let (first, _) = preserve_conflict_copy_at(&path, Some(&base), "mine", STAMP)
            .unwrap()
            .unwrap();
        assert_eq!(first, format!("note (conflict {}).md", STAMP));

        // Same minute, still-diverged disk: the second copy must not clobber
        // the first.
        fs::write(&path, "external two").unwrap();
        let (second, _) = preserve_conflict_copy_at(&path, Some(&base), "mine", STAMP)
            .unwrap()
            .unwrap();
        assert_eq!(second, format!("note (conflict {}) (2).md", STAMP));
        assert_eq!(
            fs::read_to_string(tmp.path().join(&first)).unwrap(),
            "external one"
        );
        assert_eq!(
            fs::read_to_string(tmp.path().join(&second)).unwrap(),
            "external two"
        );
    }

    #[test]
    fn preserved_buffer_copy_uses_unique_conflict_names() {
        let tmp = TempDir::new("buffer-copy-unique");
        let path = tmp.path().join("note.md");

        let first = preserve_buffer_copy_at(&path, "first buffer", STAMP).unwrap();
        let second = preserve_buffer_copy_at(&path, "second buffer", STAMP).unwrap();

        assert_eq!(first, format!("note (conflict {}).md", STAMP));
        assert_eq!(second, format!("note (conflict {}) (2).md", STAMP));
        assert_eq!(
            fs::read_to_string(tmp.path().join(first)).unwrap(),
            "first buffer"
        );
        assert_eq!(
            fs::read_to_string(tmp.path().join(second)).unwrap(),
            "second buffer"
        );
    }

    #[test]
    fn conflict_filename_uniquifies_twelve_same_minute_collisions() {
        let tmp = TempDir::new("many-collisions");
        let path = tmp.path().join("note.md");
        let base = sha256_hex("original");
        for i in 0..12 {
            fs::write(&path, format!("external {i}")).unwrap();
            let (name, body) = preserve_conflict_copy_at(&path, Some(&base), "mine", STAMP)
                .unwrap()
                .unwrap();
            assert_eq!(body, format!("external {i}"));
            assert_eq!(fs::read_to_string(tmp.path().join(name)).unwrap(), body);
        }
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 13);
    }

    #[test]
    fn concurrent_conflict_copies_never_clobber_each_other() {
        let tmp = TempDir::new("threaded-collisions");
        let path = tmp.path().join("nested/Projects/note.md");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "external").unwrap();
        let base = sha256_hex("original");
        std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for _ in 0..16 {
                let path = path.clone();
                let base = base.clone();
                handles.push(scope.spawn(move || {
                    preserve_conflict_copy_at(&path, Some(&base), "mine", STAMP)
                        .unwrap()
                        .unwrap()
                        .0
                }));
            }
            let mut names: Vec<String> = handles
                .into_iter()
                .map(|handle| handle.join().unwrap())
                .collect();
            names.sort();
            names.dedup();
            assert_eq!(names.len(), 16);
            assert!(names.iter().all(|name| {
                fs::read_to_string(path.parent().unwrap().join(name)).unwrap() == "external"
            }));
        });
    }

    #[test]
    fn concurrent_app_saves_preserve_external_and_both_app_versions() {
        let tmp = TempDir::new("external-app-race");
        let path = tmp.path().join("note.md");
        fs::write(&path, "external version").unwrap();
        let base = sha256_hex("original version");
        let barrier = Arc::new(std::sync::Barrier::new(3));
        std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for content in ["app version A", "app version B"] {
                let path = path.clone();
                let base = base.clone();
                let barrier = barrier.clone();
                handles.push(scope.spawn(move || {
                    barrier.wait();
                    save_note_with_conflict(&path, Some(&base), content, None)
                        .unwrap()
                        .conflicts
                        .pop()
                        .unwrap()
                        .0
                }));
            }
            barrier.wait();
            let conflict_names: Vec<String> = handles
                .into_iter()
                .map(|handle| handle.join().unwrap())
                .collect();
            assert_ne!(conflict_names[0], conflict_names[1]);
            let mut versions = vec![fs::read_to_string(&path).unwrap()];
            versions.extend(
                conflict_names
                    .iter()
                    .map(|name| fs::read_to_string(tmp.path().join(name)).unwrap()),
            );
            versions.sort();
            assert_eq!(
                versions,
                vec!["app version A", "app version B", "external version"]
            );
        });
    }

    #[test]
    fn nested_conflict_copy_survives_followup_rename() {
        let tmp = TempDir::new("nested-rename");
        let dir = tmp.path().join("Área/日本語");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("café.md");
        fs::write(&path, "external version").unwrap();
        let base = sha256_hex("original");
        let (conflict, _) = preserve_conflict_copy_at(&path, Some(&base), "app version", STAMP)
            .unwrap()
            .unwrap();
        write_atomic(&path, b"app version", Some(0o600)).unwrap();
        let renamed = dir.join("résumé.md");
        fs::rename(&path, &renamed).unwrap();
        assert_eq!(fs::read_to_string(renamed).unwrap(), "app version");
        assert_eq!(
            fs::read_to_string(dir.join(conflict)).unwrap(),
            "external version"
        );
    }

    #[test]
    fn conflict_filename_passes_path_validation() {
        let tmp = TempDir::new("valid-name");
        let path = tmp.path().join("note.md");
        fs::write(&path, "external").unwrap();
        let base = sha256_hex("original");

        let (name, _) = preserve_conflict_copy_at(&path, Some(&base), "mine", STAMP)
            .unwrap()
            .unwrap();
        assert!(is_safe_filename(&name));
        assert!(crate::validation::is_safe_note_path(&name));
    }

    #[test]
    fn sha256_hex_matches_known_vector() {
        assert_eq!(
            sha256_hex(""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn date_and_week_stems_are_strictly_validated() {
        assert!(is_date_stem("2025-01-01"));
        assert!(!is_date_stem("2025-01-01 (conflict 2026-07-12 1015)"));
        assert!(!is_date_stem("2025-1-1"));
        assert!(!is_date_stem("notes"));

        assert!(is_week_stem("2024-W52"));
        assert!(!is_week_stem("2024-W52 (conflict 2026-07-12 1015)"));
        assert!(!is_week_stem("2024-52"));
    }

    #[test]
    fn rename_note_inside_folder_keeps_its_folder_relative_path() {
        let tmp = TempDir::new("rename-foldered");
        let folder = tmp.path().join("Projects");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("old-name.md"), "body").unwrap();

        let renamed = rename_note_in(
            tmp.path(),
            "Projects/old-name.md",
            "Projects/new-name.md",
            false,
            false,
        )
        .unwrap();

        assert_eq!(renamed, folder.join("new-name.md"));
        assert_eq!(fs::read_to_string(renamed).unwrap(), "body");
        assert!(!folder.join("old-name.md").exists());
    }

    #[test]
    fn rename_note_inside_folder_rewrites_inbound_wiki_links_by_name() {
        let tmp = TempDir::new("rename-foldered-links");
        let notes = tmp.path().join("notes");
        let folder = notes.join("Projects");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("meeting-notes.md"), "# Meeting notes").unwrap();
        fs::write(
            notes.join("inbound.md"),
            "See [[Meeting Notes]] and [[agenda|meeting-notes]].",
        )
        .unwrap();

        rename_note_in(
            &notes,
            "Projects/meeting-notes.md",
            "Projects/q3-planning.md",
            false,
            false,
        )
        .unwrap();
        let index = Arc::new(BacklinksIndex::new());
        rewrite_inbound_links_in_roots(
            std::slice::from_ref(&notes),
            "notes/Projects/meeting-notes.md",
            "notes/Projects/q3-planning.md",
            "",
            &index,
            Some(&crate::wiki::note_name_to_filename),
        );

        assert_eq!(
            fs::read_to_string(notes.join("inbound.md")).unwrap(),
            "See [[q3-planning]] and [[agenda|q3-planning]]."
        );
    }

    #[test]
    fn wiki_rename_keeps_explicit_links_to_a_different_note() {
        let tmp = TempDir::new("rename-extension");
        let notes = tmp.path().join("notes");
        fs::create_dir_all(&notes).unwrap();
        fs::write(notes.join("target.md"), "original").unwrap();
        fs::write(notes.join("targetmd.md"), "other").unwrap();
        let source = notes.join("source.md");
        fs::write(&source, "[[target.md]] [[Label| target.MD ]] [[targetmd]]").unwrap();

        rename_note_in(&notes, "targetmd.md", "elsewhere.md", false, false).unwrap();
        let index = Arc::new(BacklinksIndex::new());
        rewrite_inbound_links_in_roots(
            &[notes],
            "notes/targetmd.md",
            "notes/elsewhere.md",
            "",
            &index,
            Some(&crate::wiki::note_name_to_filename),
        );

        assert_eq!(
            fs::read_to_string(source).unwrap(),
            "[[target.md]] [[Label| target.MD ]] [[elsewhere]]"
        );
        assert_eq!(index.get("target.md", "target").len(), 1);
        assert_eq!(index.get("elsewhere.md", "elsewhere").len(), 1);
    }

    #[test]
    fn rename_leaves_links_to_another_note_with_the_same_slug() {
        let tmp = TempDir::new("rename-shared-slug");
        let notes = tmp.path().join("notes");
        fs::create_dir_all(&notes).unwrap();
        fs::write(notes.join("Plan (copy).md"), "the copy").unwrap();
        fs::write(notes.join("Plan copy.md"), "a different note").unwrap();
        fs::write(
            notes.join("inbound.md"),
            "See [[Plan copy]] and [[Plan (copy)]].",
        )
        .unwrap();

        rename_note_in(&notes, "Plan (copy).md", "Roadmap.md", false, false).unwrap();
        rewrite_inbound_links_in_roots(
            std::slice::from_ref(&notes),
            "notes/Plan (copy).md",
            "notes/Roadmap.md",
            "",
            &Arc::new(BacklinksIndex::new()),
            Some(&crate::wiki::note_name_to_filename),
        );

        assert_eq!(
            fs::read_to_string(notes.join("inbound.md")).unwrap(),
            "See [[Plan copy]] and [[Roadmap]]."
        );
    }

    #[test]
    fn renaming_one_of_two_same_named_notes_leaves_links_to_the_name_alone() {
        let tmp = TempDir::new("rename-same-name");
        let notes = tmp.path().join("notes");
        for folder in ["Work", "Home"] {
            fs::create_dir_all(notes.join(folder)).unwrap();
            fs::write(notes.join(folder).join("Plan.md"), folder).unwrap();
        }
        fs::write(notes.join("inbound.md"), "See [[Plan]] and [[x|plan]].").unwrap();

        rename_note_in(&notes, "Work/Plan.md", "Work/Roadmap.md", false, false).unwrap();
        rewrite_inbound_links_in_roots(
            std::slice::from_ref(&notes),
            "notes/Work/Plan.md",
            "notes/Work/Roadmap.md",
            "",
            &Arc::new(BacklinksIndex::new()),
            Some(&crate::wiki::note_name_to_filename),
        );

        assert_eq!(
            fs::read_to_string(notes.join("inbound.md")).unwrap(),
            "See [[Plan]] and [[x|plan]]."
        );
    }

    #[test]
    fn rename_rewrites_only_the_notes_that_link_to_the_old_name() {
        let tmp = TempDir::new("rename-rewrite-scope");
        let notes = tmp.path().join("notes");
        fs::create_dir_all(&notes).unwrap();
        let inbound = notes.join("inbound.md");
        let untouched = notes.join("untouched.md");
        let unreadable = notes.join("unreadable.md");
        fs::write(&inbound, "---\ncolor: blue\n---\nSee [[old-name]].").unwrap();
        fs::write(&untouched, "No links here.").unwrap();
        fs::write(&unreadable, [0xff, 0xfe, b'x']).unwrap();
        let untouched_modified = fs::metadata(&untouched).unwrap().modified().unwrap();

        rewrite_inbound_links_in_roots(
            std::slice::from_ref(&notes),
            "old-name",
            "new-name",
            "",
            &Arc::new(BacklinksIndex::new()),
            Some(&crate::wiki::note_name_to_filename),
        );

        assert_eq!(
            fs::read_to_string(&inbound).unwrap(),
            "---\ncolor: blue\n---\nSee [[new-name]]."
        );
        assert_eq!(
            fs::metadata(&untouched).unwrap().modified().unwrap(),
            untouched_modified
        );
        assert_eq!(fs::read(&unreadable).unwrap(), [0xff, 0xfe, b'x']);
    }

    #[test]
    fn rename_daily_note_rejects_a_separator() {
        let tmp = TempDir::new("rename-daily-separator");
        fs::write(tmp.path().join("2026-08-14.md"), "daily").unwrap();

        let result = rename_note_in(
            tmp.path(),
            "2026-08-14.md",
            "Archive/2026-08-15.md",
            true,
            false,
        );

        assert_eq!(result, Err("Invalid filename".to_string()));
        assert!(tmp.path().join("2026-08-14.md").exists());
    }

    #[test]
    fn rename_note_rejects_an_existing_destination() {
        let tmp = TempDir::new("rename-existing");
        fs::write(tmp.path().join("old.md"), "old").unwrap();
        fs::write(tmp.path().join("existing.md"), "existing").unwrap();

        let result = rename_note_in(tmp.path(), "old.md", "existing.md", false, false);

        assert_eq!(
            result,
            Err("A note with this name already exists".to_string())
        );
        assert_eq!(
            fs::read_to_string(tmp.path().join("old.md")).unwrap(),
            "old"
        );
        assert_eq!(
            fs::read_to_string(tmp.path().join("existing.md")).unwrap(),
            "existing"
        );
    }

    #[test]
    fn rename_uses_existing_path_rules_only_for_the_old_name() {
        let tmp = TempDir::new("rename-existing-path-rules");
        fs::write(tmp.path().join("legacy..name.md"), "legacy").unwrap();

        rename_note_in(
            tmp.path(),
            "legacy..name.md",
            "current-name.md",
            false,
            false,
        )
        .unwrap();
        let result = rename_note_in(tmp.path(), "current-name.md", "new..name.md", false, false);

        assert_eq!(result, Err("Invalid filename".to_string()));
        assert!(tmp.path().join("current-name.md").exists());
    }

    #[test]
    fn create_steps_past_a_name_another_writer_claims_first() {
        let tmp = TempDir::new("create-claimed");
        let notes = tmp.path().join("notes");
        fs::create_dir_all(&notes).unwrap();
        BEFORE_NEW_NOTE.set(Some(|path| fs::write(path, "agent").unwrap()));

        let filename = publish_new_note(&notes, &notes, "Plan", b"").unwrap();
        BEFORE_NEW_NOTE.set(None);

        assert_eq!(filename, "Plan (2).md");
        assert_eq!(fs::read_to_string(notes.join("Plan.md")).unwrap(), "agent");
        assert_eq!(fs::read_to_string(notes.join("Plan (2).md")).unwrap(), "");
    }

    #[test]
    fn create_note_rejects_absolute_inputs_and_accepts_valid_nested_folder() {
        let tmp = TempDir::new("create-validation");
        let notes = tmp.path().join("notes");
        let projects = notes.join("Projects/Active");
        fs::create_dir_all(&projects).unwrap();

        assert!(create_note_in(&notes, "/tmp/escaped", None).is_err());
        assert!(create_note_in(&notes, "Safe title", Some(tmp.path().to_str().unwrap())).is_err());
        assert!(!tmp.path().join("escaped.md").exists());

        let (filename, relative) =
            create_note_in(&notes, "Project plan", Some("Projects/Active")).unwrap();
        assert_eq!(filename, "Project plan.md");
        assert_eq!(relative, "Projects/Active/Project plan.md");
        assert!(projects.join("Project plan.md").is_file());
    }

    #[test]
    fn move_note_rejects_absolute_source_and_destination_and_accepts_nested_paths() {
        let tmp = TempDir::new("move-validation");
        let notes = tmp.path().join("notes");
        fs::create_dir_all(notes.join("Projects")).unwrap();
        fs::create_dir_all(notes.join("Archive")).unwrap();
        fs::write(notes.join("Projects/note.md"), "body").unwrap();
        let outside = tmp.path().join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("keep.md"), "keep").unwrap();

        assert!(move_note_in(&notes, outside.join("keep.md").to_str().unwrap(), None).is_err());
        assert!(move_note_in(&notes, "Projects/note.md", Some(outside.to_str().unwrap())).is_err());
        assert!(outside.join("keep.md").exists());
        assert!(notes.join("Projects/note.md").exists());

        let (_, final_filename, relative, destination) =
            move_note_in(&notes, "Projects/note.md", Some("Archive")).unwrap();
        assert_eq!(final_filename, "note.md");
        assert_eq!(relative, "Archive/note.md");
        assert_eq!(fs::read_to_string(destination).unwrap(), "body");
    }

    #[test]
    fn a_locked_note_is_never_addressable_by_its_ciphertext_name() {
        // `ensure_note_is_writable` looks for `<ref>.locked`, which does not
        // exist when the ref already IS the ciphertext — so a save addressed
        // that way would replace an encrypted note with plaintext.
        for (is_daily, is_weekly) in [(false, false), (true, false), (false, true)] {
            assert!(!is_valid_existing_note_ref(
                "secret.md.locked",
                is_daily,
                is_weekly
            ));
        }
        assert!(!is_valid_existing_note_ref(
            "Projects/secret.md.locked",
            false,
            false
        ));
        assert!(is_valid_existing_note_ref("secret.md", false, false));
        assert!(is_valid_existing_note_ref("2026-01-01.md", true, false));
    }

    fn files_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn finding_5_an_external_edit_written_during_the_save_is_kept() {
        let tmp = TempDir::new("late-update");
        let path = tmp.path().join("note.md");
        fs::write(&path, "base").unwrap();
        let mut late = true;
        let saved = save_markdown_with_conflict_using(
            tmp.path(),
            &path,
            Some(&sha256_hex("base")),
            "mine",
            |path, text, publish| {
                if std::mem::take(&mut late) {
                    fs::write(path, "theirs").unwrap();
                }
                publish.write(path, text)
            },
        )
        .unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "mine");
        let [(copy, body)] = saved.conflicts.as_slice() else {
            panic!("expected one conflict copy, got {:?}", saved.conflicts);
        };
        assert_eq!(body, "theirs");
        assert_eq!(fs::read_to_string(tmp.path().join(copy)).unwrap(), "theirs");
        assert_eq!(files_in(tmp.path()).len(), 2);
    }

    #[test]
    fn finding_5_an_external_edit_after_the_last_check_is_kept() {
        for no_swap in [false, true] {
            crate::persist::NO_SWAP.set(no_swap);
            let tmp = TempDir::new("after-check");
            let path = tmp.path().join("note.md");
            fs::write(&path, "base").unwrap();
            let saved = save_markdown_with_conflict_using(
                tmp.path(),
                &path,
                Some(&sha256_hex("base")),
                "mine",
                |path, text, publish| {
                    let displaced = crate::persist::write_atomic_guarded(
                        path,
                        Some(0o600),
                        |file| {
                            use std::io::Write;
                            file.write_all(text.as_bytes()).map_err(|e| e.to_string())
                        },
                        || {
                            fs::write(path, "theirs").unwrap();
                            Ok(())
                        },
                    )?;
                    *publish.displaced.lock().unwrap() = Some(displaced);
                    Ok(())
                },
            )
            .unwrap();
            crate::persist::NO_SWAP.set(false);
            assert_eq!(fs::read_to_string(&path).unwrap(), "mine");
            let [(copy, _)] = saved.conflicts.as_slice() else {
                panic!("no_swap={no_swap}: {:?}", saved.conflicts);
            };
            assert_eq!(fs::read_to_string(tmp.path().join(copy)).unwrap(), "theirs");
            assert_eq!(files_in(tmp.path()).len(), 2, "no_swap={no_swap}");
        }
    }

    fn save_with_late_write(
        dir: &Path,
        late: impl Fn(&Path) + Send + Sync,
    ) -> Result<SavedNote, String> {
        let path = dir.join("note.md");
        save_markdown_with_conflict_using(
            dir,
            &path,
            Some(&sha256_hex("base")),
            "mine",
            |path, text, publish| publish.write_then(path, text, &late),
        )
    }

    #[test]
    fn finding_4_a_late_edit_survives_without_swap_or_hard_links() {
        crate::persist::NO_SWAP.set(true);
        crate::persist::NO_HARD_LINKS.set(true);
        let tmp = TempDir::new("no-swap-no-link");
        fs::write(tmp.path().join("note.md"), "base").unwrap();
        let saved = save_with_late_write(tmp.path(), |path| fs::write(path, "theirs").unwrap());
        crate::persist::NO_SWAP.set(false);
        crate::persist::NO_HARD_LINKS.set(false);
        let saved = saved.unwrap();
        assert_eq!(
            fs::read_to_string(tmp.path().join("note.md")).unwrap(),
            "mine"
        );
        let [(copy, body)] = saved.conflicts.as_slice() else {
            panic!("expected one conflict copy, got {:?}", saved.conflicts);
        };
        assert_eq!(body, "theirs");
        assert_eq!(fs::read_to_string(tmp.path().join(copy)).unwrap(), "theirs");
        assert_eq!(files_in(tmp.path()).len(), 2);
    }

    #[test]
    fn finding_4_a_note_recreated_while_set_aside_keeps_both_versions() {
        crate::persist::NO_SWAP.set(true);
        let tmp = TempDir::new("recreated-aside");
        fs::write(tmp.path().join("note.md"), "base").unwrap();
        crate::persist::AFTER_SET_ASIDE.set(Some(|path: &Path| {
            if !path.exists() {
                fs::write(path, "theirs").unwrap();
            }
        }));
        let saved = save_with_late_write(tmp.path(), |_| {});
        crate::persist::AFTER_SET_ASIDE.set(None);
        crate::persist::NO_SWAP.set(false);
        let saved = saved.unwrap();
        assert_eq!(
            fs::read_to_string(tmp.path().join("note.md")).unwrap(),
            "mine"
        );
        let [(copy, _)] = saved.conflicts.as_slice() else {
            panic!("expected one conflict copy, got {:?}", saved.conflicts);
        };
        assert_eq!(fs::read_to_string(tmp.path().join(copy)).unwrap(), "theirs");
        assert_eq!(files_in(tmp.path()).len(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn finding_4_an_unreadable_displaced_file_is_kept() {
        use std::os::unix::fs::PermissionsExt;
        for no_swap in [false, true] {
            crate::persist::NO_SWAP.set(no_swap);
            let tmp = TempDir::new("unreadable-displaced");
            fs::write(tmp.path().join("note.md"), "base").unwrap();
            let saved = save_with_late_write(tmp.path(), |path| {
                fs::write(path, "theirs").unwrap();
                fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
            });
            crate::persist::NO_SWAP.set(false);
            let saved = saved.unwrap();
            let [(copy, _)] = saved.conflicts.as_slice() else {
                panic!("no_swap={no_swap}: {:?}", saved.conflicts);
            };
            let copy = tmp.path().join(copy);
            fs::set_permissions(&copy, fs::Permissions::from_mode(0o600)).unwrap();
            assert_eq!(fs::read_to_string(copy).unwrap(), "theirs");
            assert_eq!(files_in(tmp.path()).len(), 2, "no_swap={no_swap}");
        }
    }

    #[test]
    fn finding_13_a_locked_pair_never_reads_its_plaintext() {
        let tmp = TempDir::new("locked-pair-read");
        let notes = tmp.path().join("notes");
        fs::create_dir_all(notes.join("Work")).unwrap();
        for name in ["work.md", "Work/plan.md"] {
            fs::write(notes.join(name), "old body").unwrap();
            fs::write(notes.join(format!("{name}.locked")), "ciphertext").unwrap();
            assert_eq!(
                read_note_in(&notes, name, false, false).unwrap_err(),
                NOTE_LOCKED_PAIR
            );
            assert_eq!(
                duplicate_note_in(&notes, name).unwrap_err(),
                NOTE_LOCKED_PAIR
            );
        }
        assert_eq!(files_in(&notes), ["Work", "work.md", "work.md.locked"]);
        assert_eq!(files_in(&notes.join("Work")), ["plan.md", "plan.md.locked"]);

        fs::remove_file(notes.join("work.md.locked")).unwrap();
        assert_eq!(
            read_note_in(&notes, "work.md", false, false)
                .unwrap()
                .content,
            "old body"
        );
        let (copy, body) = duplicate_note_in(&notes, "work.md").unwrap();
        assert_eq!(
            (copy.as_str(), body.as_str()),
            ("work (copy).md", "old body")
        );
    }

    #[test]
    fn finding_2_a_duplicate_never_replaces_a_note_that_appears_first() {
        let tmp = TempDir::new("duplicate-race");
        let notes = tmp.path().join("notes");
        fs::create_dir_all(&notes).unwrap();
        fs::write(notes.join("plan.md"), "mine").unwrap();
        BEFORE_NEW_NOTE.set(Some(|path| fs::write(path, "theirs").unwrap()));

        let (copy, body) = duplicate_note_in(&notes, "plan.md").unwrap();
        BEFORE_NEW_NOTE.set(None);

        assert_eq!(
            fs::read_to_string(notes.join("plan (copy).md")).unwrap(),
            "theirs"
        );
        assert_ne!(copy, "plan (copy).md");
        assert_eq!(body, "mine");
        assert_eq!(fs::read_to_string(notes.join(&copy)).unwrap(), "mine");
        assert_eq!(files_in(&notes).len(), 3);
    }

    #[cfg(unix)]
    #[test]
    fn finding_2_a_linked_category_folder_is_neither_listed_nor_used() {
        let tmp = TempDir::new("linked-category");
        let other = tmp.path().join("Other");
        for category in ["notes", "daily", "weekly"] {
            fs::create_dir_all(other.join(category)).unwrap();
        }
        fs::write(other.join("notes/secret.md"), "other forge").unwrap();
        fs::write(other.join("daily/2026-01-01.md"), "other forge").unwrap();
        fs::write(other.join("weekly/2026-W01.md"), "other forge").unwrap();
        let forge = tmp.path().join("Forge");
        fs::create_dir_all(&forge).unwrap();
        for category in ["notes", "daily", "weekly"] {
            std::os::unix::fs::symlink(other.join(category), forge.join(category)).unwrap();
            assert!(crate::paths::category_dir(&forge, category).is_err());
        }
        assert!(list_notes_in(&forge).is_empty());

        let plain = tmp.path().join("Plain");
        fs::create_dir_all(plain.join("notes")).unwrap();
        assert_eq!(
            crate::paths::category_dir(&plain, "notes").unwrap(),
            plain.join("notes")
        );
        assert_eq!(
            crate::paths::category_dir(&plain, "daily").unwrap(),
            plain.join("daily")
        );
    }

    #[test]
    fn finding_13_a_locked_twin_in_another_letter_case_still_guards_the_plaintext() {
        let tmp = TempDir::new("locked-pair-case");
        fs::write(tmp.path().join("work.md"), "old body").unwrap();
        fs::write(tmp.path().join("WORK.md.LOCKED"), "ciphertext").unwrap();
        if !tmp.path().join("work.md.locked").exists() {
            return; // A case-sensitive volume: these are two unrelated names.
        }
        assert_eq!(
            read_note_in(tmp.path(), "work.md", false, false).unwrap_err(),
            NOTE_LOCKED_PAIR
        );
    }

    #[test]
    fn a_read_during_a_set_aside_save_waits_and_never_sees_the_note_missing() {
        static READER: Mutex<Option<std::thread::JoinHandle<Result<NoteRead, String>>>> =
            Mutex::new(None);
        let tmp = TempDir::new("read-in-gap");
        let path = tmp.path().join("note.md");
        fs::write(&path, "base").unwrap();
        crate::persist::NO_SWAP.set(true);
        crate::persist::AFTER_SET_ASIDE.set(Some(|path| {
            let path = path.to_path_buf();
            *READER.lock().unwrap() = Some(std::thread::spawn(move || read_note_at(&path)));
            // Long enough for a read that doesn't wait to land in the gap.
            std::thread::sleep(std::time::Duration::from_millis(100));
        }));
        let saved =
            save_note_with_conflict_in(tmp.path(), &path, Some(&sha256_hex("base")), "mine", None);
        crate::persist::NO_SWAP.set(false);
        saved.unwrap();
        let reader = READER
            .lock()
            .unwrap()
            .take()
            .expect("the save set the note aside");
        assert_eq!(reader.join().unwrap().unwrap().content, "mine");
    }

    #[cfg(windows)]
    #[test]
    fn a_clean_save_on_windows_replaces_in_one_step_and_leaves_no_backup() {
        let tmp = TempDir::new("replacefile-clean");
        let path = tmp.path().join("note.md");
        fs::write(&path, "base").unwrap();
        // Only the set-aside fallback runs this hook, so the save must have
        // gone through ReplaceFileW.
        crate::persist::AFTER_SET_ASIDE.set(Some(|_| panic!("took the set-aside fallback")));
        let saved =
            save_note_with_conflict_in(tmp.path(), &path, Some(&sha256_hex("base")), "mine", None);
        crate::persist::AFTER_SET_ASIDE.set(None);
        assert!(saved.unwrap().conflicts.is_empty());
        assert_eq!(fs::read_to_string(&path).unwrap(), "mine");
        assert_eq!(files_in(tmp.path()), ["note.md"]);
    }

    #[test]
    fn finding_5_an_unchanged_save_leaves_no_copy_or_hidden_file() {
        let tmp = TempDir::new("guarded-clean");
        let path = tmp.path().join("note.md");
        fs::write(&path, "base").unwrap();
        let saved =
            save_note_with_conflict_in(tmp.path(), &path, Some(&sha256_hex("base")), "mine", None)
                .unwrap();
        assert!(saved.conflicts.is_empty());
        assert_eq!(files_in(tmp.path()), ["note.md"]);
        let fresh = tmp.path().join("new.md");
        save_note_with_conflict_in(tmp.path(), &fresh, None, "new", None).unwrap();
        assert_eq!(fs::read_to_string(fresh).unwrap(), "new");
        assert_eq!(files_in(tmp.path()), ["new.md", "note.md"]);
    }

    #[test]
    fn finding_5_a_note_removed_during_the_save_holds_the_edit() {
        let tmp = TempDir::new("vanished");
        let path = tmp.path().join("note.md");
        fs::write(&path, "base").unwrap();
        let error = save_markdown_with_conflict_using(
            tmp.path(),
            &path,
            Some(&sha256_hex("base")),
            "mine",
            |path, text, publish| {
                let _ = fs::remove_file(path);
                publish.write(path, text)
            },
        )
        .unwrap_err();
        assert_eq!(error, NOTE_VANISHED_DURING_SAVE);
        assert!(files_in(tmp.path()).is_empty());
    }

    #[test]
    fn finding_9_no_letter_case_of_the_locked_suffix_addresses_the_ciphertext() {
        for alias in [
            "secret.md.LOCKED",
            "secret.md.Locked",
            "Projects/secret.md.lockeD",
            "secret.md.loc\u{212A}ed",
            "secret.txt",
        ] {
            assert!(!is_valid_existing_note_ref(alias, false, false), "{alias}");
            assert!(
                !is_valid_new_note_ref(Path::new("."), alias, false, false),
                "{alias}"
            );
        }
        assert!(!is_valid_existing_note_ref(
            "2026-01-01.md.LOCKED",
            true,
            false
        ));
        assert!(move_note_in(Path::new("."), "secret.md.LOCKED", None)
            .unwrap_err()
            .contains("Unlock"));

        // Below the command checks, the write itself refuses such a path, and
        // on a case-insensitive volume it would otherwise reach the ciphertext.
        let tmp = TempDir::new("case-alias-locked");
        let notes = tmp.path().join("notes");
        fs::create_dir_all(&notes).unwrap();
        fs::write(notes.join("secret.md.locked"), "ciphertext").unwrap();
        let alias = notes.join("secret.md.LOCKED");
        assert!(save_note_with_conflict_in(&notes, &alias, None, "plain", None).is_err());
        assert_eq!(
            fs::read_to_string(notes.join("secret.md.locked")).unwrap(),
            "ciphertext"
        );
    }

    #[test]
    fn a_new_note_never_takes_a_locked_note_s_name() {
        // `secret.md` is absent while the note is locked, so an existence
        // check that only looks at the plaintext name reports it as free and
        // leaves both forms of the same note on disk.
        let tmp = TempDir::new("create-onto-locked");
        let notes = tmp.path().join("notes");
        fs::create_dir_all(&notes).unwrap();
        fs::write(notes.join("secret.md.locked"), "ciphertext").unwrap();

        let (filename, relative) = create_note_in(&notes, "secret", None).unwrap();

        assert_eq!(filename, "secret (2).md");
        assert_eq!(relative, "secret (2).md");
        assert!(!notes.join("secret.md").exists());
        assert_eq!(
            fs::read_to_string(notes.join("secret.md.locked")).unwrap(),
            "ciphertext"
        );
    }

    #[test]
    fn moving_a_note_never_takes_a_locked_note_s_name() {
        let tmp = TempDir::new("move-onto-locked");
        let notes = tmp.path().join("notes");
        fs::create_dir_all(notes.join("Archive")).unwrap();
        fs::write(notes.join("plan.md"), "plaintext body").unwrap();
        fs::write(notes.join("Archive/plan.md.locked"), "ciphertext").unwrap();

        let (_, final_filename, relative, _) =
            move_note_in(&notes, "plan.md", Some("Archive")).unwrap();

        assert_eq!(final_filename, "plan (2).md");
        assert_eq!(relative, "Archive/plan (2).md");
        assert_eq!(
            fs::read_to_string(notes.join("Archive/plan.md.locked")).unwrap(),
            "ciphertext"
        );
    }

    #[test]
    fn renaming_onto_a_locked_note_is_refused() {
        let tmp = TempDir::new("rename-onto-locked");
        let notes = tmp.path().join("notes");
        fs::create_dir_all(&notes).unwrap();
        fs::write(notes.join("draft.md"), "plaintext body").unwrap();
        fs::write(notes.join("secret.md.locked"), "ciphertext").unwrap();

        let error = rename_note_in(&notes, "draft.md", "secret.md", false, false).unwrap_err();

        assert_eq!(error, "A note with this name already exists");
        assert!(notes.join("draft.md").exists());
        assert!(!notes.join("secret.md").exists());
    }

    #[test]
    fn a_case_only_rename_is_not_refused_on_a_case_insensitive_volume() {
        let tmp = TempDir::new("rename-case-only");
        fs::write(tmp.path().join("Plan.md"), "body").unwrap();
        if !tmp.path().join("plan.md").exists() {
            return;
        }

        rename_note_in(tmp.path(), "Plan.md", "plan.md", false, false).unwrap();

        let names: Vec<String> = fs::read_dir(tmp.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["plan.md"]);
        assert_eq!(
            fs::read_to_string(tmp.path().join("plan.md")).unwrap(),
            "body"
        );
    }

    #[test]
    fn moving_a_locked_note_keeps_its_encryption_identity() {
        let tmp = TempDir::new("move-locked-note");
        let notes = tmp.path().join("notes");
        fs::create_dir_all(notes.join("Archive")).unwrap();
        fs::write(notes.join("Secret.md.locked"), "encrypted bytes").unwrap();

        assert!(move_note_in(&notes, "Secret.md.locked", Some("Archive"))
            .unwrap_err()
            .contains("Unlock"));
        assert_eq!(
            fs::read_to_string(notes.join("Secret.md.locked")).unwrap(),
            "encrypted bytes"
        );
        assert_eq!(fs::read_dir(notes.join("Archive")).unwrap().count(), 0);
    }

    #[test]
    fn move_note_into_its_current_folder_is_a_no_op() {
        // Dropping a note back where it already lives used to dedupe against
        // itself: "pw.md" was renamed to "pw (2).md", which reads as a
        // duplicate that ate the original.
        let tmp = TempDir::new("move-same-folder");
        let notes = tmp.path().join("notes");
        fs::create_dir_all(notes.join("Projects")).unwrap();
        fs::write(notes.join("pw.md"), "root body").unwrap();
        fs::write(notes.join("Projects/note.md"), "nested body").unwrap();

        let (_, final_filename, relative, _) = move_note_in(&notes, "pw.md", None).unwrap();
        assert_eq!(final_filename, "pw.md");
        assert_eq!(relative, "pw.md");
        assert!(notes.join("pw.md").is_file());
        assert!(!notes.join("pw (2).md").exists());
        assert_eq!(
            fs::read_to_string(notes.join("pw.md")).unwrap(),
            "root body"
        );

        let (_, final_filename, relative, _) =
            move_note_in(&notes, "Projects/note.md", Some("Projects")).unwrap();
        assert_eq!(final_filename, "note.md");
        assert_eq!(relative, "Projects/note.md");
        assert!(notes.join("Projects/note.md").is_file());
        assert!(!notes.join("Projects/note (2).md").exists());

        // A genuine collision in a different folder still dedupes.
        fs::write(notes.join("Projects/pw.md"), "other").unwrap();
        let (_, final_filename, _, _) = move_note_in(&notes, "pw.md", Some("Projects")).unwrap();
        assert_eq!(final_filename, "pw (2).md");
        assert!(!notes.join("pw.md").exists());
    }

    #[test]
    fn clearing_all_notes_waits_until_every_note_is_on_this_device() {
        let tmp = TempDir::new("clear-undelivered");
        let notes = tmp.path().join("notes/Projects");
        fs::create_dir_all(&notes).unwrap();
        fs::write(notes.join("here.md"), "here").unwrap();
        fs::write(notes.join(".later.md.icloud"), "meta").unwrap();

        assert!(clear_all_notes_in(tmp.path()).is_err());
        assert!(notes.join("here.md").exists());

        fs::remove_file(notes.join(".later.md.icloud")).unwrap();
        clear_all_notes_in(tmp.path()).unwrap();
        assert!(!notes.join("here.md").exists());
    }

    #[test]
    fn clear_all_notes_recursively_removes_weekly_nested_and_locked_files() {
        let tmp = TempDir::new("clear-recursive");
        let daily = tmp.path().join("daily");
        let weekly = tmp.path().join("weekly");
        let notes = tmp.path().join("notes");
        for dir in [
            daily.join("Nested"),
            weekly.join("Nested"),
            notes.join("Projects/Deep"),
            notes.join(".hidden"),
        ] {
            fs::create_dir_all(dir).unwrap();
        }
        for path in [
            daily.join("today.md"),
            daily.join("Nested/today.md.locked"),
            weekly.join("week.md"),
            weekly.join("Nested/week.md.locked"),
            notes.join("Projects/Deep/note.md"),
            notes.join("Projects/Deep/secret.md.locked"),
        ] {
            fs::write(path, "note").unwrap();
        }
        fs::write(notes.join("Projects/Deep/keep.txt"), "keep").unwrap();
        fs::write(notes.join(".hidden/keep.md"), "hidden").unwrap();

        let removed = visit_note_files(tmp.path(), |path| {
            fs::remove_file(path).map_err(|e| e.to_string())
        })
        .unwrap();
        assert_eq!(removed, 6);
        assert!(notes.join("Projects/Deep/keep.txt").exists());
        assert!(notes.join(".hidden/keep.md").exists());
    }

    #[cfg(unix)]
    fn mode_of(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[cfg(unix)]
    fn set_mode(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn permission_repair_secures_notes_and_note_folders_inside_the_forge() {
        let tmp = TempDir::new("permissions-recursive");
        let forge = tmp.path().join("Forge");
        let nested = forge.join("weekly/Nested");
        let projects = forge.join("notes/Projects");
        for dir in [&forge.join("daily"), &nested, &projects] {
            fs::create_dir_all(dir).unwrap();
        }
        let files = [
            forge.join("daily/today.md"),
            nested.join("week.md"),
            nested.join("secret.md.locked"),
            projects.join("note.md"),
        ];
        for path in &files {
            fs::write(path, "note").unwrap();
            set_mode(path, 0o644);
        }
        let dirs = [
            forge.join("daily"),
            forge.join("weekly"),
            forge.join("notes"),
            nested.clone(),
            projects.clone(),
        ];
        for dir in &dirs {
            set_mode(dir, 0o755);
        }
        let image = projects.join("photo.png");
        fs::write(&image, "png").unwrap();
        set_mode(&image, 0o644);

        assert_eq!(
            repair_permissions(&forge),
            files.len() as u32 + dirs.len() as u32
        );
        for path in &files {
            assert_eq!(mode_of(path), 0o600, "{path:?}");
        }
        for dir in &dirs {
            assert_eq!(mode_of(dir), 0o700, "{dir:?}");
        }
        assert_eq!(mode_of(&image), 0o644, "only notes are repaired");
        assert_eq!(
            repair_permissions(&forge),
            0,
            "a second pass changes nothing"
        );
    }

    #[cfg(unix)]
    #[test]
    fn finding_2_permission_repair_never_follows_a_link() {
        let tmp = TempDir::new("permissions-links");
        let forge = tmp.path().join("Forge");
        let outside = tmp.path().join("Outside");
        fs::create_dir_all(forge.join("notes")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("other.md"), "outside").unwrap();
        fs::write(outside.join("linked-file.md"), "outside").unwrap();
        set_mode(&outside, 0o755);
        set_mode(&outside.join("other.md"), 0o644);
        set_mode(&outside.join("linked-file.md"), 0o644);
        std::os::unix::fs::symlink(&outside, forge.join("notes/Linked")).unwrap();
        std::os::unix::fs::symlink(outside.join("linked-file.md"), forge.join("notes/l.md"))
            .unwrap();
        // A linked note root is skipped whole, not walked.
        std::os::unix::fs::symlink(&outside, forge.join("daily")).unwrap();

        repair_permissions(&forge);

        assert_eq!(mode_of(&outside), 0o755);
        assert_eq!(mode_of(&outside.join("other.md")), 0o644);
        assert_eq!(mode_of(&outside.join("linked-file.md")), 0o644);
    }

    #[cfg(unix)]
    #[test]
    fn finding_2_permission_repair_refuses_an_entry_swapped_after_the_walk_saw_it() {
        let tmp = TempDir::new("permissions-race");
        let seen = tmp.path().join("seen.md");
        let swapped = tmp.path().join("swapped.md");
        fs::write(&seen, "a").unwrap();
        fs::write(&swapped, "b").unwrap();
        set_mode(&swapped, 0o644);
        let walked = fs::symlink_metadata(&seen).unwrap();
        // The walk saw `seen`; by the time of the chmod another file sits at
        // the name. Its device and inode differ, so it is left alone.
        fs::rename(&swapped, &seen).unwrap();
        assert!(repair_mode(&seen, &walked, 0o600).is_err());
        assert_eq!(mode_of(&seen), 0o644);

        // A link swapped in is refused by O_NOFOLLOW before any check.
        let target = tmp.path().join("target.md");
        fs::write(&target, "t").unwrap();
        set_mode(&target, 0o644);
        let walked = fs::symlink_metadata(&seen).unwrap();
        fs::remove_file(&seen).unwrap();
        std::os::unix::fs::symlink(&target, &seen).unwrap();
        assert!(repair_mode(&seen, &walked, 0o600).is_err());
        assert_eq!(mode_of(&target), 0o644);
    }

    #[test]
    fn permission_repair_runs_only_on_app_managed_forges() {
        let tmp = TempDir::new("permissions-managed");
        let root = tmp.path().join("Forges");
        let forge = root.join("Work");
        let elsewhere = tmp.path().join("Picked/Folder");
        fs::create_dir_all(&forge).unwrap();
        fs::create_dir_all(&elsewhere).unwrap();
        assert!(is_app_managed_forge_in(&forge, &root, false));
        assert!(!is_app_managed_forge_in(&elsewhere, &root, false));
        assert!(!is_app_managed_forge_in(
            &root.join("Missing"),
            &root,
            false
        ));
        // The iCloud container Forge is the app's own.
        assert!(is_app_managed_forge_in(&elsewhere, &root, true));
        #[cfg(unix)]
        {
            let linked = root.join("Linked");
            std::os::unix::fs::symlink(&elsewhere, &linked).unwrap();
            assert!(!is_app_managed_forge_in(&linked, &root, false));
        }
    }

    #[test]
    fn high_3_a_removed_note_is_held_inside_the_save_and_a_returning_one_is_a_conflict() {
        let tmp = TempDir::new("held-if-absent");
        let path = tmp.path().join("Plan.md");
        let base = sha256_hex("before");
        assert_eq!(
            save_note_in(tmp.path(), &path, Some(&base), "mine", None, true).unwrap_err(),
            NOTE_REMOVED_OUTSIDE
        );
        assert!(!path.exists());

        // The provider brought a version back before Try again.
        fs::write(&path, "external").unwrap();
        let saved = save_note_in(tmp.path(), &path, Some(&base), "mine", None, false).unwrap();
        assert_eq!(saved.conflicts.len(), 1);
        assert_eq!(saved.conflicts[0].1, "external");
        assert_eq!(read_note_at(&path).unwrap().content, "mine");
    }

    #[test]
    fn high_3_whether_the_note_existed_decides_not_an_empty_body() {
        let empty = sha256_hex("");
        let read = sha256_hex("body");
        assert!(holds_if_removed(true, Some(true), false, Some(&empty)));
        assert!(!holds_if_removed(true, Some(false), false, Some(&read)));
        assert!(!holds_if_removed(true, Some(true), true, Some(&read)));
        assert!(!holds_if_removed(false, Some(true), false, Some(&read)));
        // A caller that doesn't say falls back to the base it read.
        assert!(holds_if_removed(true, None, false, Some(&read)));
        assert!(!holds_if_removed(true, None, false, Some(&empty)));
        assert!(!holds_if_removed(true, None, false, None));
    }

    #[test]
    fn permission_repair_skips_a_folder_forge_even_directly_under_the_forges_root() {
        let tmp = TempDir::new("permissions-folder-forge");
        let root = tmp.path().join("Forges");
        let picked = root.join("Picked");
        fs::create_dir_all(&picked).unwrap();

        assert!(may_repair_permissions(&picked, &root, false, false));
        assert!(!may_repair_permissions(&picked, &root, false, true));
    }

    #[test]
    fn existing_and_new_note_names_use_different_validation_contracts() {
        // A colon can't be in a Windows file name, and NTFS would read it as a
        // stream of another file, so only other systems have such legacy notes.
        let legacy: &[&str] = if cfg!(windows) {
            &["Reports..md"]
        } else {
            &["Q3: Roadmap.md", "Reports..md"]
        };
        for name in legacy {
            assert!(is_valid_existing_note_ref(name, false, false));
            assert!(!is_valid_new_note_ref(Path::new("."), name, false, false));
        }
        assert_eq!(
            is_valid_existing_note_ref("Q3: Roadmap.md", false, false),
            !cfg!(windows)
        );
    }

    #[cfg(unix)]
    #[test]
    fn legacy_nonportable_note_can_be_read_saved_and_conflict_copied() {
        let tmp = TempDir::new("legacy-read-save");
        let notes = tmp.path().join("notes");
        let folder = notes.join("Q3: Roadmap.");
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("Reports..md");
        fs::write(&path, "---\ncolor: blue\n---\noriginal").unwrap();

        let relative = "Q3: Roadmap./Reports..md";
        assert!(is_valid_existing_note_ref(relative, false, false));
        assert!(!is_valid_new_note_ref(&notes, relative, false, false));

        let read = read_note_at(&path).unwrap();
        assert_eq!(read.content, "original");
        assert_eq!(read.color.as_deref(), Some("blue"));

        save_note_with_conflict(&path, Some(&read.content_hash), "saved", Some("green")).unwrap();
        let saved = read_note_at(&path).unwrap();
        assert_eq!(saved.content, "saved");
        assert_eq!(saved.color.as_deref(), Some("green"));

        fs::write(&path, "external").unwrap();
        let (conflict_name, disk_body) =
            save_note_with_conflict(&path, Some(&sha256_hex("saved")), "mine", None)
                .unwrap()
                .conflicts
                .pop()
                .expect("external edit must create a conflict copy");
        assert_eq!(disk_body, "external");
        assert!(is_safe_filename(&conflict_name));
        assert_eq!(
            fs::read_to_string(folder.join(conflict_name)).unwrap(),
            "external"
        );
        assert_eq!(read_note_at(&path).unwrap().content, "mine");
    }

    #[cfg(unix)]
    #[test]
    fn new_note_creation_allows_legacy_parent_but_rejects_legacy_leaf() {
        let tmp = TempDir::new("legacy-parent-create");
        let notes = tmp.path().join("notes");
        fs::create_dir_all(notes.join("Q3: Roadmap.")).unwrap();

        assert!(is_valid_new_note_ref(
            &notes,
            "Q3: Roadmap./Portable title.md",
            false,
            false
        ));
        assert!(!is_valid_new_note_ref(
            &notes,
            "New: Folder/Portable title.md",
            false,
            false
        ));

        let (_, relative) = create_note_in(&notes, "Portable title", Some("Q3: Roadmap.")).unwrap();
        assert_eq!(relative, "Q3: Roadmap./Portable title.md");

        assert_eq!(
            create_note_in(&notes, "Q3: Roadmap", None),
            Err("Invalid title".to_string())
        );
        assert_eq!(
            create_note_in(&notes, "Reports.", None),
            Err("Invalid title".to_string())
        );
    }

    #[test]
    fn stress_rewrite_500_inbound_links_across_folders_unicode_and_locked_notes() {
        let tmp = TempDir::new("rewrite-large-unicode");
        let daily = tmp.path().join("daily");
        let weekly = tmp.path().join("weekly");
        let original_notes = tmp.path().join("notes/Original/深い");
        for dir in [&daily, &weekly, &original_notes] {
            fs::create_dir_all(dir).unwrap();
        }
        for i in 0..550 {
            fs::write(
                original_notes.join(format!("inbound-{i}.md")),
                format!("# Inbound {i}\nSee [[Café]] and [[label|café]]."),
            )
            .unwrap();
        }
        fs::write(
            original_notes.join("locked.md.locked"),
            "ciphertext containing [[café]] must stay byte-identical",
        )
        .unwrap();
        fs::rename(
            tmp.path().join("notes/Original"),
            tmp.path().join("notes/Moved"),
        )
        .unwrap();
        let notes = tmp.path().join("notes/Moved/深い");
        let locked = notes.join("locked.md.locked");
        let index = Arc::new(BacklinksIndex::new());
        let started = std::time::Instant::now();
        rewrite_inbound_links_in_roots(
            &[daily, weekly, tmp.path().join("notes")],
            "café",
            "日本語ノート",
            "",
            &index,
            Some(&crate::wiki::note_name_to_filename),
        );
        let elapsed = started.elapsed();
        for i in 0..550 {
            let body = fs::read_to_string(notes.join(format!("inbound-{i}.md"))).unwrap();
            assert!(body.contains("[[日本語ノート]]"));
            assert!(body.contains("[[label|日本語ノート]]"));
            assert!(!body.contains("[[Café]]"));
        }
        assert_eq!(
            fs::read_to_string(locked).unwrap(),
            "ciphertext containing [[café]] must stay byte-identical"
        );
        eprintln!("[stress] rewrote 550 foldered Unicode backlinks in {elapsed:?}");
        assert!(
            elapsed.as_secs() < crate::stress_test::REGRESSION_BUDGET_SECS,
            "link rewrite took {elapsed:?}"
        );
    }
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    #[test]
    fn a_pending_locked_counterpart_prevents_a_plaintext_save() {
        let tmp = TempDir::new("pending-lock-save");
        let path = tmp.0.join("Note.md");
        let marker = tmp.0.join(".Note.md.locked.icloud");
        fs::write(&marker, "cloud metadata").unwrap();
        let result = save_note_with_conflict(&path, None, "must not save", None);
        assert!(result.unwrap_err().contains("download"));
        assert!(!path.exists());
        assert!(marker.exists());
    }
}
