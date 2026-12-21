//! Recycle-bin moves, restores, permanent deletion, and expiry cleanup.
//!
//! A metadata record is the authoritative map from opaque trash id to original
//! note path and type. Moves persist the file and metadata together as closely as
//! possible; restores validate the recorded destination, choose a collision-free
//! name when needed, and then repair backlinks and semantic-index state. Trash
//! ids, not caller-supplied paths, address items after deletion.

use std::fs;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use tauri::State;

use crate::backlinks_index::BacklinksIndex;
use crate::paths::{
    ensure_trash_dir, get_daily_dir, get_standalone_dir, get_trash_dir, get_weekly_dir,
};
use crate::persist::{read_trash_metadata, write_trash_metadata};
use crate::types::{TrashMetadata, TrashedNote, TrashedNoteMetadata};
use crate::validation::{
    is_safe_existing_filename, is_safe_existing_note_path, validate_path_within_base,
};

/// Trash retention window before an item is eligible for expiry cleanup.
const TRASH_RETENTION_SECS: i64 = 7 * 24 * 60 * 60;

fn next_trash_id() -> String {
    static LAST_ID: AtomicI64 = AtomicI64::new(0);
    let now = chrono::Utc::now().timestamp_millis();
    let mut previous = LAST_ID.load(Ordering::Relaxed);
    loop {
        let next = now.max(previous.saturating_add(1));
        match LAST_ID.compare_exchange_weak(previous, next, Ordering::SeqCst, Ordering::Relaxed) {
            Ok(_) => return next.to_string(),
            Err(actual) => previous = actual,
        }
    }
}

fn trash_item_filename(id: &str, original_path: &str) -> String {
    #[cfg(windows)]
    {
        // Valid Windows note paths contain none of these characters, so their
        // existing trash filenames are unchanged. Only malformed persisted
        // metadata needs the NTFS-safe mapping.
        windows_safe_trash_item_filename(id, original_path)
    }
    #[cfg(not(windows))]
    {
        // Colons and backslashes are legal filename characters on Unix. Keep
        // the original mapping there so existing trash remains addressable.
        format!("{}_{}", id, original_path.replace('/', "_"))
    }
}

#[cfg(any(windows, test))]
fn windows_safe_trash_item_filename(id: &str, original_path: &str) -> String {
    const MAX_WINDOWS_FILENAME_UNITS: usize = 255;

    let flatten = |value: &str| {
        value
            .chars()
            .map(|character| {
                if character.is_control()
                    || matches!(
                        character,
                        '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
                    )
                {
                    '_'
                } else {
                    character
                }
            })
            .collect::<String>()
    };
    let mut filename = format!("{}_{}", flatten(id), flatten(original_path));

    if filename.encode_utf16().count() > MAX_WINDOWS_FILENAME_UNITS {
        let mut units = 0;
        filename = filename
            .chars()
            .take_while(|character| {
                let next = units + character.len_utf16();
                if next > MAX_WINDOWS_FILENAME_UNITS {
                    false
                } else {
                    units = next;
                    true
                }
            })
            .collect();
    }
    if matches!(filename.chars().last(), Some(' ' | '.')) {
        filename.pop();
        filename.push('_');
    }

    filename
}

fn trash_item_path(trash_dir: &std::path::Path, item: &TrashedNoteMetadata) -> std::path::PathBuf {
    trash_dir.join(trash_item_filename(&item.id, &item.original_path))
}

fn restore_item_on_disk(
    trash_dir: &std::path::Path,
    daily_dir: &std::path::Path,
    weekly_dir: &std::path::Path,
    standalone_dir: &std::path::Path,
    item: &TrashedNoteMetadata,
) -> Result<std::path::PathBuf, String> {
    let source = trash_item_path(trash_dir, item);
    validate_path_within_base(&source, trash_dir)
        .map_err(|_| "Invalid trash source".to_string())?;
    if !source.exists() {
        return Err("Trash file not found on disk".to_string());
    }
    let root = if item.is_weekly {
        weekly_dir
    } else if item.is_daily {
        daily_dir
    } else {
        standalone_dir
    };
    let valid_original_path = if item.is_daily || item.is_weekly {
        is_safe_existing_filename(&item.original_path)
    } else {
        is_safe_existing_note_path(&item.original_path)
    };
    if !valid_original_path {
        return Err("Invalid original path in trash metadata".to_string());
    }
    let destination = root.join(&item.original_path);
    let parent = destination
        .parent()
        .ok_or_else(|| "Invalid restore destination".to_string())?;
    create_restore_parents(root, parent)?;
    validate_path_within_base(&destination, root)
        .map_err(|_| "Invalid restore destination".to_string())?;
    // The name may have been reused since the delete. Renaming onto it would
    // destroy the newer note without a trace, so land beside it instead. A
    // locked note occupies both spellings of its address, so the plaintext
    // twin counts as taken even though this exact filename is free.
    let taken = destination
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| crate::persist::name_is_taken(parent, name));
    // A locked note's ciphertext authenticates the path it was locked at, so
    // under any other name it could never be unlocked again.
    if taken && is_locked_item(item) {
        let name = std::path::Path::new(&item.original_path)
            .file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.strip_suffix(".md.locked"))
            .unwrap_or(&item.original_path);
        return Err(format!(
            "A note named \"{name}\" already exists. Rename it, then restore this locked note."
        ));
    }
    // Renaming the folder would move every locked note inside it off the path
    // its ciphertext authenticates.
    if taken && item.is_folder && holds_locked_note(&source) {
        let name = std::path::Path::new(&item.original_path)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(&item.original_path);
        return Err(format!(
            "A folder named \"{name}\" already exists. Rename it, then restore this folder: the locked notes in it only unlock under its name."
        ));
    }
    let destination = if taken {
        let free = collision_free_restore_name(parent, &destination, item.is_folder)?;
        let destination = parent.join(free);
        validate_path_within_base(&destination, root)
            .map_err(|_| "Invalid restore destination".to_string())?;
        destination
    } else {
        destination
    };
    fs::rename(&source, &destination).map_err(|e| format!("Failed to restore: {e}"))?;
    Ok(destination)
}

fn is_locked_item(item: &TrashedNoteMetadata) -> bool {
    !item.is_folder && item.original_path.ends_with(".md.locked")
}

/// Create the missing directories between `root` and `parent`, refusing to
/// pass through a symlink or a file.
fn create_restore_parents(root: &std::path::Path, parent: &std::path::Path) -> Result<(), String> {
    let relative_parent = parent
        .strip_prefix(root)
        .map_err(|_| "Invalid restore destination".to_string())?;
    let mut current = root.to_path_buf();
    for component in relative_parent.components() {
        current.push(component);
        match fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Err("Invalid restore destination".to_string())
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&current).map_err(|e| format!("Failed to create directory: {e}"))?;
            }
            Err(error) => return Err(format!("Failed to inspect restore directory: {error}")),
        }
    }
    Ok(())
}

fn holds_locked_note(dir: &std::path::Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_dir() => holds_locked_note(&path),
            Ok(metadata) if metadata.is_file() => path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with(".md.locked")),
            _ => false,
        }
    })
}

/// Pick a free sibling name for a restore whose recorded name is taken.
fn collision_free_restore_name(
    parent: &std::path::Path,
    destination: &std::path::Path,
    is_folder: bool,
) -> Result<String, String> {
    let leaf = destination
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "Invalid restore destination".to_string())?;
    if is_folder {
        return Ok(crate::persist::generate_unique_folder_name(parent, leaf));
    }
    let (stem, extension) = match leaf.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, extension),
        _ => return Ok(crate::persist::generate_unique_folder_name(parent, leaf)),
    };
    Ok(crate::persist::generate_unique_filename(
        parent, stem, extension,
    ))
}

fn reject_interrupted_lock(path: &std::path::Path) -> Result<(), String> {
    let plain = if path.extension().is_some_and(|ext| ext == "locked") {
        path.with_extension("")
    } else {
        path.to_owned()
    };
    if plain.extension().is_some_and(|ext| ext == "md")
        && plain.is_file()
        && super::notes::has_locked_sibling(&plain)
    {
        return Err(
            "Both copies of this note exist. Please unlock it once before moving it.".into(),
        );
    }
    Ok(())
}

fn move_to_trash(
    source: &std::path::Path,
    trash_dir: &std::path::Path,
    item: TrashedNoteMetadata,
) -> Result<TrashedNoteMetadata, String> {
    let trash_path = trash_item_path(trash_dir, &item);
    validate_path_within_base(&trash_path, trash_dir)
        .map_err(|_| "Invalid trash destination".to_string())?;
    let path = trash_dir.join("metadata.json");
    validate_path_within_base(&path, trash_dir)?;
    let mut metadata = crate::persist::read_trash_metadata_at(&path)?;
    metadata.items.push(item.clone());
    crate::persist::write_trash_metadata_at(&path, &metadata)?;
    if let Err(error) = fs::rename(source, &trash_path) {
        metadata.items.pop();
        crate::persist::write_trash_metadata_at(&path, &metadata)
            .map_err(|rollback| trash_rollback_error(source, &error, &rollback))?;
        return Err(format!("Failed to move to trash: {error}"));
    }
    Ok(item)
}

fn trash_rollback_error(
    source: &std::path::Path,
    error: &std::io::Error,
    rollback: &str,
) -> String {
    format!(
        "Failed to move {} to Trash: {error}. Failed to undo the Trash entry: {rollback}",
        crate::persist::display_name(source)
    )
}

#[allow(clippy::too_many_arguments)]
fn trash_note_on_disk(
    source_dir: &std::path::Path,
    trash_dir: &std::path::Path,
    filename: &str,
    bare_filename: bool,
    is_daily: bool,
    is_weekly: bool,
    id: &str,
    trashed_at: i64,
) -> Result<TrashedNoteMetadata, String> {
    let valid_source = crate::validation::is_plaintext_note_ref(filename)
        && if bare_filename {
            is_safe_existing_filename(filename)
        } else {
            is_safe_existing_note_path(filename)
        };
    if !valid_source {
        return Err("Invalid filename".to_string());
    }

    let mut source_path = source_dir.join(filename);
    validate_path_within_base(&source_path, source_dir)
        .map_err(|_| "Invalid filename".to_string())?;
    reject_interrupted_lock(&source_path)?;
    // Callers address a locked note by its plaintext name, but it exists on
    // disk only as `<name>.md.locked`. The ciphertext moves as it is, under
    // that spelling, so a restore puts it back locked.
    let mut filename = filename.to_string();
    if !source_path.is_file() && filename.ends_with(".md") {
        let locked = source_dir.join(format!("{filename}.locked"));
        if locked.is_file() {
            validate_path_within_base(&locked, source_dir)
                .map_err(|_| "Invalid filename".to_string())?;
            filename.push_str(".locked");
            source_path = locked;
        }
    }
    if !source_path.is_file() {
        return Err("Note does not exist".to_string());
    }

    move_to_trash(
        &source_path,
        trash_dir,
        TrashedNoteMetadata {
            id: id.to_string(),
            filename: filename.clone(),
            original_path: filename,
            is_daily,
            is_weekly,
            is_folder: false,
            contained_files: Vec::new(),
            trashed_at,
        },
    )
}

#[tauri::command]
pub(crate) fn trash_note(
    filename: String,
    is_daily: bool,
    is_weekly: bool,
    index: State<'_, Arc<BacklinksIndex>>,
) -> Result<String, String> {
    let source_dir = if is_weekly {
        get_weekly_dir()?
    } else if is_daily {
        get_daily_dir()?
    } else {
        get_standalone_dir()?
    };

    let id = next_trash_id();

    ensure_trash_dir()?;

    let trash_dir = get_trash_dir()?;
    trash_note_on_disk(
        &source_dir,
        &trash_dir,
        &filename,
        is_daily || is_weekly,
        is_daily,
        is_weekly,
        &id,
        chrono::Utc::now().timestamp(),
    )?;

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
        crate::activity_log::Action::Trashed,
        &crate::semantic::note_rel_path(&filename, is_daily, is_weekly),
    );

    Ok(id)
}

#[tauri::command]
pub(crate) fn list_trash() -> Result<Vec<TrashedNote>, String> {
    let metadata = read_trash_metadata()?;
    let now = chrono::Utc::now().timestamp();
    let seven_days_secs = TRASH_RETENTION_SECS;

    let items: Vec<TrashedNote> = metadata
        .items
        .iter()
        .map(|item| {
            let elapsed_secs = now - item.trashed_at;
            let remaining_secs = seven_days_secs - elapsed_secs;
            let days_remaining = (remaining_secs as f64 / (24.0 * 60.0 * 60.0)).ceil() as i32;

            TrashedNote {
                id: item.id.clone(),
                filename: item.filename.clone(),
                original_path: item.original_path.clone(),
                is_daily: item.is_daily,
                is_weekly: item.is_weekly,
                is_folder: item.is_folder,
                contained_files: item.contained_files.clone(),
                trashed_at: item.trashed_at,
                days_remaining: days_remaining.max(0),
            }
        })
        .collect();

    Ok(items)
}

/// Read the raw contents of a trashed note for read-only preview.
///
/// Returns an empty string for trashed folders (their contents live on disk
/// but there is no single "file" to preview).
#[tauri::command]
pub(crate) fn read_trashed_note(trash_id: String) -> Result<String, String> {
    let metadata = read_trash_metadata()?;
    let item = metadata
        .items
        .iter()
        .find(|item| item.id == trash_id)
        .ok_or("Trash item not found")?;

    if item.is_folder {
        return Ok(String::new());
    }

    let trash_dir = get_trash_dir()?;
    let trash_path = trash_item_path(&trash_dir, item);
    validate_path_within_base(&trash_path, &trash_dir)?;

    if !trash_path.exists() {
        return Err("Trash file not found on disk".to_string());
    }

    // Refuse to read locked notes from trash (ciphertext is not useful for preview).
    if trash_path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.ends_with(".md.locked"))
    {
        return Err("Locked notes cannot be previewed from trash".to_string());
    }

    fs::read_to_string(&trash_path).map_err(|e| format!("Failed to read trashed note: {}", e))
}

#[tauri::command]
pub(crate) fn restore_note(
    trash_id: String,
    index: State<'_, Arc<BacklinksIndex>>,
) -> Result<String, String> {
    let mut metadata = read_trash_metadata()?;

    let item_index = metadata
        .items
        .iter()
        .position(|item| item.id == trash_id)
        .ok_or("Trash item not found")?;

    let item = metadata.items[item_index].clone();

    let trash_path = trash_item_path(&get_trash_dir()?, &item);

    if !trash_path.exists() {
        metadata.items.remove(item_index);
        write_trash_metadata(&metadata)?;
        return Err("Trash file not found on disk".to_string());
    }

    let daily_dir = get_daily_dir()?;
    let weekly_dir = get_weekly_dir()?;
    let standalone_dir = get_standalone_dir()?;
    let dest_path = restore_item_on_disk(
        &get_trash_dir()?,
        &daily_dir,
        &weekly_dir,
        &standalone_dir,
        &item,
    )?;

    // A taken name makes the restore land beside the newer note, so every
    // address below has to come from where it actually landed.
    let root = if item.is_weekly {
        &weekly_dir
    } else if item.is_daily {
        &daily_dir
    } else {
        &standalone_dir
    };
    let relative = dest_path
        .strip_prefix(root)
        .map(|rel| rel.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| item.original_path.clone());

    let restored_path = if item.is_folder {
        reindex_folder(&dest_path, &format!("notes/{relative}"), &index);
        crate::semantic::notes_changed(
            item.contained_files
                .iter()
                .map(|f| format!("notes/{relative}/{f}"))
                .collect(),
        );
        for f in &item.contained_files {
            crate::search_index::note_changed(&format!("notes/{relative}/{f}"));
            crate::activity_log::record(
                crate::activity_log::Action::Restored,
                &format!("notes/{relative}/{f}"),
            );
        }
        format!("notes/{relative}")
    } else if is_locked_item(&item) {
        // Ciphertext is never indexed; the note's id is its plaintext name.
        let relative = relative.strip_suffix(".locked").unwrap_or(&relative);
        let restored = if item.is_weekly {
            format!("weekly/{relative}")
        } else if item.is_daily {
            format!("daily/{relative}")
        } else {
            format!("notes/{relative}")
        };
        crate::activity_log::record(crate::activity_log::Action::Restored, &restored);
        restored
    } else {
        let content = fs::read_to_string(&dest_path).unwrap_or_default();
        index.update_note(
            &crate::semantic::note_rel_path(&relative, item.is_daily, item.is_weekly),
            &content,
        );
        crate::semantic::note_changed(&crate::semantic::note_rel_path(
            &relative,
            item.is_daily,
            item.is_weekly,
        ));
        crate::search_index::note_changed(&crate::semantic::note_rel_path(
            &relative,
            item.is_daily,
            item.is_weekly,
        ));
        crate::activity_log::record(
            crate::activity_log::Action::Restored,
            &crate::semantic::note_rel_path(&relative, item.is_daily, item.is_weekly),
        );
        if item.is_weekly {
            format!("weekly/{relative}")
        } else if item.is_daily {
            format!("daily/{relative}")
        } else {
            format!("notes/{relative}")
        }
    };

    metadata.items.remove(item_index);
    write_trash_metadata(&metadata)?;

    Ok(restored_path)
}

fn reindex_folder(dir: &std::path::Path, rel_dir: &str, index: &BacklinksIndex) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if fs::symlink_metadata(&path)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
        {
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if path.is_dir() {
            reindex_folder(&path, &format!("{rel_dir}/{name}"), index);
        } else if path.extension().and_then(|s| s.to_str()) == Some("md")
            && !super::notes::has_locked_sibling(&path)
        {
            let content = fs::read_to_string(&path).unwrap_or_default();
            index.update_note(&format!("{rel_dir}/{name}"), &content);
        }
    }
}

/// Remove a trashed note or folder unless any of it isn't on this device yet:
/// its record must outlive a file a provider or iCloud hasn't delivered, or
/// that file would come back with nothing to list or restore it. `Ok(false)`
/// when it was kept for that reason.
fn remove_trashed(path: &std::path::Path, is_folder: bool) -> Result<bool, String> {
    if crate::cloud_forge::undelivered_within(path)? {
        return Ok(false);
    }
    crate::note_file_access::transaction(&[crate::note_file_access::Access::deleting(path)], || {
        if crate::cloud_forge::undelivered_within(path)? {
            return Ok(false);
        }
        if path.exists() {
            let removed = if is_folder {
                fs::remove_dir_all(path)
            } else {
                fs::remove_file(path)
            };
            removed.map_err(|e| format!("Failed to delete: {e}"))?;
        }
        Ok(true)
    })
}

const NOT_ON_DEVICE: &str =
    "This item isn't on this device yet. Download it in Files, then try again.";

#[tauri::command]
pub(crate) fn permanently_delete_trash(trash_id: String) -> Result<(), String> {
    let mut metadata = read_trash_metadata()?;
    permanently_delete_trash_in(&get_trash_dir()?, &mut metadata, &trash_id)?;
    write_trash_metadata(&metadata)?;
    Ok(())
}

fn permanently_delete_trash_in(
    trash_dir: &std::path::Path,
    metadata: &mut TrashMetadata,
    trash_id: &str,
) -> Result<(), String> {
    let item_index = metadata
        .items
        .iter()
        .position(|item| item.id == trash_id)
        .ok_or("Trash item not found")?;

    let item = &metadata.items[item_index];

    let trash_path = trash_item_path(trash_dir, item);
    validate_path_within_base(&trash_path, trash_dir)
        .map_err(|_| "Invalid trash item path".to_string())?;

    if !remove_trashed(&trash_path, item.is_folder)? {
        return Err(NOT_ON_DEVICE.into());
    }

    metadata.items.remove(item_index);
    Ok(())
}

#[tauri::command]
pub(crate) fn empty_trash() -> Result<(), String> {
    let metadata = read_trash_metadata()?;
    let remaining = empty_trash_in(&get_trash_dir()?, &metadata);
    write_trash_metadata(&remaining)?;
    match remaining.items.len() {
        0 => Ok(()),
        1 => Err("1 item could not be removed from the Trash".to_string()),
        n => Err(format!("{n} items could not be removed from the Trash")),
    }
}

/// Returns the entries it could not remove, so their files stay recorded.
fn empty_trash_in(trash_dir: &std::path::Path, metadata: &TrashMetadata) -> TrashMetadata {
    let mut remaining = TrashMetadata::default();
    for item in &metadata.items {
        let trash_path = trash_item_path(trash_dir, item);
        if validate_path_within_base(&trash_path, trash_dir).is_err() {
            // Tampered or sync-mangled metadata pointing outside the trash
            // dir — skip it rather than deleting whatever it resolves to.
            continue;
        }
        match remove_trashed(&trash_path, item.is_folder) {
            Ok(true) => {}
            Ok(false) => remaining.items.push(item.clone()),
            Err(error) => {
                log::warn!("[trash] could not remove {trash_path:?}: {error}");
                remaining.items.push(item.clone());
            }
        }
    }
    remaining
}

#[tauri::command]
pub(crate) fn cleanup_old_trash() -> Result<Vec<String>, String> {
    get_trash_dir()?;
    let path = crate::paths::trusted_trash_metadata_path()?;
    cleanup_old_trash_at(&path, chrono::Utc::now().timestamp())
}

/// Remove expired items, then drop just those from the metadata in one
/// coordinated update, which leaves the file alone when nothing went.
fn cleanup_old_trash_at(path: &std::path::Path, now: i64) -> Result<Vec<String>, String> {
    let trash_dir = path.parent().ok_or("Invalid trash directory")?;
    crate::persist::refuse_undelivered_trash_metadata(path)?;
    let mut metadata = crate::persist::read_trash_metadata_at(path)?;
    let deleted_ids = cleanup_old_trash_in(trash_dir, &mut metadata, now)?;
    if !deleted_ids.is_empty() {
        crate::persist::update_trash_metadata_at(path, |metadata| {
            metadata
                .items
                .retain(|item| !deleted_ids.contains(&item.id));
        })?;
    }
    Ok(deleted_ids)
}

fn cleanup_old_trash_in(
    trash_dir: &std::path::Path,
    metadata: &mut TrashMetadata,
    now: i64,
) -> Result<Vec<String>, String> {
    let seven_days_secs = TRASH_RETENTION_SECS;
    let mut deleted_ids = Vec::new();

    let expired_items: Vec<(usize, bool, String)> = metadata
        .items
        .iter()
        .enumerate()
        .filter(|(_, item)| now - item.trashed_at >= seven_days_secs)
        .map(|(i, item)| (i, item.is_folder, item.id.clone()))
        .collect();

    // Delete files/folders and remove from metadata (in reverse to maintain indices)
    for (i, is_folder, id) in expired_items.into_iter().rev() {
        let item = &metadata.items[i];
        let trash_path = trash_item_path(trash_dir, item);

        if validate_path_within_base(&trash_path, trash_dir).is_err() {
            // Tampered or sync-mangled metadata pointing outside the trash
            // dir — leave the entry in place rather than deleting whatever
            // it resolves to.
            continue;
        }

        // Kept until it is on this device; a later cleanup removes it.
        if !remove_trashed(&trash_path, is_folder)
            .map_err(|e| format!("Failed to delete expired trash item: {e}"))?
        {
            continue;
        }

        metadata.items.remove(i);
        deleted_ids.push(id);
    }

    deleted_ids.reverse();
    Ok(deleted_ids)
}

fn collect_folder_files(dir: &std::path::Path, relative_path: &str, files: &mut Vec<String>) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if fs::symlink_metadata(&path)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false)
            {
                continue;
            }
            let Some(name) = path.file_name().map(|f| f.to_string_lossy().to_string()) else {
                continue;
            };
            if path.is_dir() {
                let sub_path = if relative_path.is_empty() {
                    name.clone()
                } else {
                    format!("{}/{}", relative_path, name)
                };
                collect_folder_files(&path, &sub_path, files);
            } else if path.extension().is_some_and(|ext| ext == "md") {
                let file_path = if relative_path.is_empty() {
                    name
                } else {
                    format!("{}/{}", relative_path, name)
                };
                files.push(file_path);
            }
        }
    }
}

fn trash_folder_on_disk(
    standalone_dir: &std::path::Path,
    trash_dir: &std::path::Path,
    path: &str,
    id: &str,
    trashed_at: i64,
) -> Result<TrashedNoteMetadata, String> {
    if !is_safe_existing_note_path(path) {
        return Err("Invalid folder path".to_string());
    }

    let source_path = standalone_dir.join(path);
    validate_path_within_base(&source_path, standalone_dir)
        .map_err(|_| "Invalid folder path".to_string())?;

    if !source_path.exists() {
        return Err("Folder does not exist".to_string());
    }

    if !source_path.is_dir() {
        return Err("Path is not a folder".to_string());
    }

    let mut contained_files = Vec::new();
    collect_folder_files(&source_path, "", &mut contained_files);

    let folder_name = source_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(path)
        .to_string();
    move_to_trash(
        &source_path,
        trash_dir,
        TrashedNoteMetadata {
            id: id.to_string(),
            filename: folder_name,
            original_path: path.to_string(),
            is_daily: false,
            is_weekly: false,
            is_folder: true,
            contained_files,
            trashed_at,
        },
    )
}

#[tauri::command]
pub(crate) fn trash_folder(
    path: String,
    index: State<'_, Arc<BacklinksIndex>>,
) -> Result<(), String> {
    let standalone_dir = get_standalone_dir()?;
    ensure_trash_dir()?;
    let trash_dir = get_trash_dir()?;
    let id = next_trash_id();
    let item = trash_folder_on_disk(
        &standalone_dir,
        &trash_dir,
        &path,
        &id,
        chrono::Utc::now().timestamp(),
    )?;

    // Forge-relative paths of every trashed note, for the indexes.
    let semantic_paths: Vec<String> = item
        .contained_files
        .iter()
        .map(|rel| format!("notes/{}/{}", path, rel))
        .collect();

    for path in &semantic_paths {
        index.remove_note(path);
        crate::search_index::note_removed(path);
        crate::activity_log::record(crate::activity_log::Action::Trashed, path);
    }
    crate::semantic::notes_removed(semantic_paths);

    Ok(())
}

#[tauri::command]
pub(crate) fn restore_note_from_folder(
    trash_id: String,
    note_filename: String,
    index: State<'_, Arc<BacklinksIndex>>,
) -> Result<(), String> {
    if !is_safe_existing_note_path(&note_filename) {
        return Err("Invalid note filename".to_string());
    }
    let mut metadata = read_trash_metadata()?;

    let item_index = metadata
        .items
        .iter()
        .position(|item| item.id == trash_id && item.is_folder)
        .ok_or("Trashed folder not found")?;

    let item = &metadata.items[item_index];

    let trash_dir = get_trash_dir()?;
    let trash_folder_path = trash_item_path(&trash_dir, item);
    validate_path_within_base(&trash_folder_path, &trash_dir)
        .map_err(|_| "Invalid trashed folder path".to_string())?;

    if !trash_folder_path.exists() {
        return Err("Trashed folder not found on disk".to_string());
    }

    let standalone_dir = get_standalone_dir()?;
    let (dest_path, source) = restore_note_from_folder_on_disk(
        &trash_folder_path,
        &standalone_dir,
        &item.original_path,
        &note_filename,
    )?;

    // Ciphertext is never indexed.
    if !note_filename.ends_with(".md.locked") {
        let content = fs::read_to_string(&dest_path).unwrap_or_default();
        index.update_note(&source, &content);
        crate::semantic::note_changed(&source);
        crate::search_index::note_changed(&source);
    }
    crate::activity_log::record(crate::activity_log::Action::Restored, &source);

    let item = &mut metadata.items[item_index];
    item.contained_files.retain(|f| f != &note_filename);

    let remaining_files = fs::read_dir(&trash_folder_path)
        .map(|entries| entries.flatten().count())
        .unwrap_or(0);

    if remaining_files == 0 {
        let _ = fs::remove_dir_all(&trash_folder_path);
        metadata.items.remove(item_index);
    }

    write_trash_metadata(&metadata)?;

    Ok(())
}

/// A plain note comes back to the top of `notes/`. A locked note comes back to
/// the exact path it was locked at, `<folder>/<note>`, because its ciphertext
/// authenticates that path and could not be unlocked anywhere else.
fn restore_note_from_folder_on_disk(
    trash_folder_path: &std::path::Path,
    standalone_dir: &std::path::Path,
    folder_original_path: &str,
    note_filename: &str,
) -> Result<(std::path::PathBuf, String), String> {
    let note_path_in_trash = trash_folder_path.join(note_filename);
    validate_path_within_base(&note_path_in_trash, trash_folder_path)
        .map_err(|_| "Invalid note filename".to_string())?;
    reject_interrupted_lock(&note_path_in_trash)
        .map_err(|_| "Restore the whole folder, then unlock this note once.".to_string())?;
    if !note_path_in_trash.exists() {
        return Err("Note not found in trashed folder".to_string());
    }

    let leaf = note_path_in_trash
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "Invalid note filename".to_string())?;
    let locked_name = leaf.strip_suffix(".md.locked");
    let dest_path = if locked_name.is_some() {
        if !is_safe_existing_note_path(folder_original_path) {
            return Err("Invalid original path in trash metadata".to_string());
        }
        standalone_dir
            .join(folder_original_path)
            .join(note_filename)
    } else {
        standalone_dir.join(leaf)
    };
    let parent = dest_path
        .parent()
        .ok_or_else(|| "Invalid restore destination".to_string())?;
    if crate::persist::name_is_taken(parent, leaf) {
        return Err(match locked_name {
            Some(name) => format!(
                "A note named \"{name}\" already exists. Rename it, then restore this locked note."
            ),
            None => "A note with this name already exists in the notes folder".to_string(),
        });
    }
    create_restore_parents(standalone_dir, parent)?;

    validate_path_within_base(&note_path_in_trash, trash_folder_path)
        .map_err(|_| "Invalid note filename".to_string())?;
    validate_path_within_base(&dest_path, standalone_dir)
        .map_err(|_| "Invalid restore destination".to_string())?;
    let source = crate::backlinks_index::source_path_under(standalone_dir, &dest_path)
        .ok_or_else(|| "Invalid restore destination".to_string())?;
    fs::rename(&note_path_in_trash, &dest_path)
        .map_err(|e| format!("Failed to restore note: {e}"))?;
    Ok((dest_path, source))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::path::PathBuf;

    #[test]
    fn finding_17_a_failed_trash_rollback_names_only_the_note() {
        let source = std::path::Path::new("/Users/alice/Private Clients/O'Brien/Plan.md");
        let error = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        let message = trash_rollback_error(source, &error, "disk full");
        assert!(
            message.starts_with("Failed to move Plan.md to Trash: "),
            "{message}"
        );
        assert!(
            !message.contains("alice") && !message.contains("Brien"),
            "{message}"
        );
    }
    #[test]
    fn safety_folder_restore_keeps_both_forms_together() {
        let tmp = TempDir::new("folder-twin");
        let folder = tmp.0.join("trash/Work");
        fs::create_dir(&folder).unwrap();
        for name in ["plan.md", "plan.md.locked"] {
            fs::write(folder.join(name), "keep").unwrap();
        }
        for name in ["plan.md", "plan.md.locked"] {
            assert!(
                restore_note_from_folder_on_disk(&folder, &tmp.0.join("notes"), "Work", name)
                    .is_err()
            );
        }
    }

    #[test]
    fn safety_failed_move_leaves_no_trash_record() {
        let tmp = TempDir::new("trash-rollback");
        let trash = tmp.0.join("trash");
        let missing = tmp.0.join("notes/missing.md");
        let record = item("1".into(), "missing.md".into(), 0);
        assert!(move_to_trash(&missing, &trash, record).is_err());
        assert!(
            crate::persist::read_trash_metadata_at(&trash.join("metadata.json"))
                .unwrap()
                .items
                .is_empty()
        );
    }

    #[test]
    fn safety_metadata_read_failure_keeps_the_note_in_place() {
        let tmp = TempDir::new("metadata-read");
        let notes = tmp.0.join("notes");
        let trash = tmp.0.join("trash");
        fs::create_dir(trash.join("metadata.json")).unwrap();
        fs::write(notes.join("plan.md"), "keep").unwrap();
        assert!(
            trash_note_on_disk(&notes, &trash, "plan.md", false, false, false, "1", 0).is_err()
        );
        assert_eq!(fs::read_to_string(notes.join("plan.md")).unwrap(), "keep");
    }

    #[cfg(unix)]
    #[test]
    fn safety_metadata_write_failure_keeps_the_folder_in_place() {
        let tmp = TempDir::new("metadata-write");
        let notes = tmp.0.join("notes");
        let trash = tmp.0.join("trash");
        let target = tmp.0.join("target.json");
        fs::write(&target, r#"{"items":[]}"#).unwrap();
        std::os::unix::fs::symlink(&target, trash.join("metadata.json")).unwrap();
        fs::create_dir(notes.join("Work")).unwrap();
        fs::write(notes.join("Work/plan.md"), "keep").unwrap();
        assert!(trash_folder_on_disk(&notes, &trash, "Work", "1", 0).is_err());
        assert_eq!(
            fs::read_to_string(notes.join("Work/plan.md")).unwrap(),
            "keep"
        );
    }

    #[test]
    fn safety_reindex_omits_interrupted_locks() {
        let tmp = TempDir::new("reindex-twin");
        let notes = tmp.0.join("notes");
        fs::write(notes.join("plan.md"), "private [[target]]").unwrap();
        fs::write(notes.join("plan.md.locked"), "locked").unwrap();
        let index = BacklinksIndex::new();
        reindex_folder(&notes, "notes", &index);
        assert!(index.get("target.md", "target").is_empty());
    }

    #[test]
    fn safety_trash_refuses_either_form_of_an_interrupted_lock() {
        let tmp = TempDir::new("trash-twin");
        let notes = tmp.0.join("notes");
        let trash = tmp.0.join("trash");
        fs::write(notes.join("plan.md"), "private").unwrap();
        fs::write(notes.join("plan.md.locked"), "locked").unwrap();
        let result = trash_note_on_disk(&notes, &trash, "plan.md", false, false, false, "1", 0);
        assert!(result.unwrap_err().contains("unlock"));
        // The ciphertext's own name is never a plaintext note address.
        for name in ["plan.md.locked", "plan.md.LOCKED"] {
            let result = trash_note_on_disk(&notes, &trash, name, false, false, false, "1", 0);
            assert_eq!(result.unwrap_err(), "Invalid filename");
        }
        assert!(notes.join("plan.md").is_file());
        assert!(notes.join("plan.md.locked").is_file());
        assert_eq!(fs::read_dir(trash).unwrap().count(), 0);
    }

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "moldavite-trash-{tag}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            for subdir in ["trash", "daily", "weekly", "notes"] {
                fs::create_dir_all(path.join(subdir)).unwrap();
            }
            Self(path)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn item(id: String, original_path: String, trashed_at: i64) -> TrashedNoteMetadata {
        TrashedNoteMetadata {
            id,
            filename: original_path.clone(),
            original_path,
            is_daily: false,
            is_weekly: false,
            is_folder: false,
            contained_files: Vec::new(),
            trashed_at,
        }
    }

    #[cfg(unix)]
    #[test]
    fn emptying_the_trash_keeps_the_entries_it_could_not_remove() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = TempDir::new("empty-partial");
        let trash = tmp.0.join("trash");
        let gone = item("1".into(), "gone.md".into(), 0);
        let mut stuck = item("2".into(), "Stuck".into(), 0);
        stuck.is_folder = true;
        fs::write(trash_item_path(&trash, &gone), "x").unwrap();
        let stuck_path = trash_item_path(&trash, &stuck);
        fs::create_dir_all(stuck_path.join("sealed")).unwrap();
        fs::write(stuck_path.join("sealed/note.md"), "x").unwrap();
        fs::set_permissions(stuck_path.join("sealed"), fs::Permissions::from_mode(0o500)).unwrap();
        let metadata = TrashMetadata {
            items: vec![gone.clone(), stuck],
        };

        let remaining = empty_trash_in(&trash, &metadata);

        fs::set_permissions(stuck_path.join("sealed"), fs::Permissions::from_mode(0o700)).unwrap();
        assert!(!trash_item_path(&trash, &gone).exists());
        let ids: Vec<&str> = remaining
            .items
            .iter()
            .map(|item| item.id.as_str())
            .collect();
        assert_eq!(ids, ["2"]);
    }

    #[test]
    fn valid_trash_items_keep_the_legacy_storage_name() {
        assert_eq!(
            trash_item_filename("123", "Projects/Deep/note.md"),
            "123_Projects_Deep_note.md"
        );
    }

    #[test]
    fn windows_trash_storage_names_flatten_untrusted_metadata() {
        assert_eq!(
            windows_safe_trash_item_filename("7", r"C:\Users\Mauro\note.md"),
            "7_C__Users_Mauro_note.md"
        );

        let invalid = windows_safe_trash_item_filename(
            r#"bad:id\part"#,
            "bad/name<with>|invalid?chars*.\u{0001}",
        );
        assert!(!invalid.chars().any(|character| {
            character.is_control()
                || matches!(
                    character,
                    '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
                )
        }));

        let long_path = format!(r"C:\{}.", "a".repeat(300));
        let long = windows_safe_trash_item_filename("8", &long_path);
        assert!(long.encode_utf16().count() <= 255);
        assert!(!long.ends_with([' ', '.']));
    }

    #[cfg(unix)]
    #[test]
    fn legacy_nonportable_note_can_be_trashed_and_restored() {
        let tmp = TempDir::new("legacy-note");
        let trash = tmp.0.join("trash");
        let daily = tmp.0.join("daily");
        let notes = tmp.0.join("notes");
        let folder = notes.join("Q3: Roadmap.");
        fs::create_dir_all(&folder).unwrap();
        let relative = "Q3: Roadmap./Reports..md";
        fs::write(folder.join("Reports..md"), "legacy body").unwrap();

        let metadata = trash_note_on_disk(
            &notes,
            &trash,
            relative,
            false,
            false,
            false,
            "legacy-id",
            123,
        )
        .unwrap();
        assert!(!notes.join(relative).exists());
        assert_eq!(
            fs::read_to_string(trash_item_path(&trash, &metadata)).unwrap(),
            "legacy body"
        );

        let restored =
            restore_item_on_disk(&trash, &daily, &tmp.0.join("weekly"), &notes, &metadata).unwrap();
        assert_eq!(restored, notes.join(relative));
        assert_eq!(fs::read_to_string(restored).unwrap(), "legacy body");
    }

    #[test]
    fn weekly_note_restores_to_weekly_directory() {
        let tmp = TempDir::new("weekly-note");
        let trash = tmp.0.join("trash");
        let daily = tmp.0.join("daily");
        let weekly = tmp.0.join("weekly");
        let notes = tmp.0.join("notes");
        let filename = "2026-W34.md";
        fs::write(weekly.join(filename), "weekly body").unwrap();

        let metadata = trash_note_on_disk(
            &weekly,
            &trash,
            filename,
            true,
            false,
            true,
            "weekly-id",
            123,
        )
        .unwrap();

        assert!(metadata.is_weekly);
        let restored = restore_item_on_disk(&trash, &daily, &weekly, &notes, &metadata).unwrap();
        assert_eq!(restored, weekly.join(filename));
        assert_eq!(fs::read_to_string(restored).unwrap(), "weekly body");
    }

    #[test]
    fn legacy_trash_metadata_defaults_to_non_weekly() {
        let metadata: TrashMetadata = serde_json::from_str(
            r#"{"items":[{"id":"legacy","filename":"note.md","original_path":"note.md","is_daily":false,"trashed_at":123}]}"#,
        )
        .unwrap();

        assert!(!metadata.items[0].is_weekly);
    }

    #[test]
    fn rapid_trash_ids_are_unique_and_monotonic() {
        let ids: Vec<i64> = (0..1000)
            .map(|_| next_trash_id().parse::<i64>().unwrap())
            .collect();
        assert_eq!(ids.iter().copied().collect::<HashSet<_>>().len(), 1000);
        assert!(ids.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn stress_restore_all_205_notes_preserves_every_file() {
        let tmp = TempDir::new("restore-all");
        let trash = tmp.0.join("trash");
        let daily = tmp.0.join("daily");
        let notes = tmp.0.join("notes");
        let mut items = Vec::new();
        for i in 0..205 {
            let metadata = item(next_trash_id(), format!("Batch/note-{i}.md"), 0);
            fs::write(trash_item_path(&trash, &metadata), format!("body {i}")).unwrap();
            items.push(metadata);
        }
        for metadata in &items {
            restore_item_on_disk(&trash, &daily, &tmp.0.join("weekly"), &notes, metadata).unwrap();
        }
        assert_eq!(fs::read_dir(&trash).unwrap().count(), 0);
        for i in 0..205 {
            assert_eq!(
                fs::read_to_string(notes.join(format!("Batch/note-{i}.md"))).unwrap(),
                format!("body {i}")
            );
        }
    }

    fn undelivered_note(trash: &std::path::Path, id: &str) -> TrashedNoteMetadata {
        let entry = item(id.into(), format!("{id}.md"), 0);
        let path = trash_item_path(trash, &entry);
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        fs::create_dir_all(trash).unwrap();
        fs::write(trash.join(format!(".{name}.icloud")), "meta").unwrap();
        entry
    }

    fn undelivered_folder(trash: &std::path::Path, id: &str) -> TrashedNoteMetadata {
        let mut entry = item(id.into(), format!("Folder{id}"), 0);
        entry.is_folder = true;
        let path = trash_item_path(trash, &entry);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join(".later.md.icloud"), "meta").unwrap();
        entry
    }

    #[test]
    fn trash_keeps_entries_whose_files_are_not_on_this_device() {
        let tmp = TempDir::new("undelivered");
        let trash = tmp.0.join("trash");
        let note = undelivered_note(&trash, "12");
        let folder = undelivered_folder(&trash, "13");
        let both = || TrashMetadata {
            items: vec![note.clone(), folder.clone()],
        };

        let mut expiring = both();
        assert!(
            cleanup_old_trash_in(&trash, &mut expiring, TRASH_RETENTION_SECS * 2)
                .unwrap()
                .is_empty()
        );
        assert_eq!(expiring.items.len(), 2);

        assert_eq!(empty_trash_in(&trash, &both()).items.len(), 2);
        assert!(trash_item_path(&trash, &folder).exists());

        let mut deleting = both();
        assert!(permanently_delete_trash_in(&trash, &mut deleting, "13").is_err());
        assert_eq!(deleting.items.len(), 2);
    }

    #[test]
    fn medium_11_cleanup_never_writes_over_trash_metadata_not_on_this_device() {
        let tmp = TempDir::new("cleanup-pending");
        let trash = tmp.0.join("trash");
        let metadata = trash.join("metadata.json");
        fs::write(trash.join(".metadata.json.icloud"), "").unwrap();
        assert!(cleanup_old_trash_at(&metadata, 2_000_000_000).is_err());
        assert!(!metadata.exists());
        assert!(
            crate::persist::write_trash_metadata_at(&metadata, &TrashMetadata::default()).is_err()
        );
        assert!(!metadata.exists());
    }

    #[test]
    fn medium_11_cleanup_drops_only_what_it_deleted_and_skips_an_unchanged_file() {
        let tmp = TempDir::new("cleanup-update");
        let trash = tmp.0.join("trash");
        let path = trash.join("metadata.json");
        let now = 2_000_000_000_i64;
        let fresh = item("fresh".into(), "fresh.md".into(), now);
        fs::write(trash_item_path(&trash, &fresh), "new").unwrap();
        crate::persist::write_trash_metadata_at(
            &path,
            &TrashMetadata {
                items: vec![fresh.clone()],
            },
        )
        .unwrap();
        let written = fs::read(&path).unwrap();
        fs::write(&path, b"{ \"items\": [ ] , \"untouched\": true }").unwrap();
        // Nothing expired: the file isn't rewritten.
        assert!(cleanup_old_trash_at(&path, now).unwrap().is_empty());
        assert!(String::from_utf8(fs::read(&path).unwrap())
            .unwrap()
            .contains("untouched"));
        fs::write(&path, &written).unwrap();

        let expired = item(
            "expired".into(),
            "expired.md".into(),
            now - TRASH_RETENTION_SECS,
        );
        fs::write(trash_item_path(&trash, &expired), "old").unwrap();
        crate::persist::write_trash_metadata_at(
            &path,
            &TrashMetadata {
                items: vec![expired, fresh.clone()],
            },
        )
        .unwrap();
        assert_eq!(cleanup_old_trash_at(&path, now).unwrap(), ["expired"]);
        let left = crate::persist::read_trash_metadata_at(&path).unwrap();
        assert_eq!(left.items.len(), 1);
        assert_eq!(left.items[0].id, "fresh");
    }

    #[test]
    fn cleanup_honors_exact_seven_day_boundary() {
        let tmp = TempDir::new("cleanup-boundary");
        let trash = tmp.0.join("trash");
        let now = 2_000_000_000_i64;
        let seven_days = TRASH_RETENTION_SECS;
        let expired = item("expired".into(), "expired.md".into(), now - seven_days);
        let fresh = item("fresh".into(), "fresh.md".into(), now - seven_days + 1);
        fs::write(trash_item_path(&trash, &expired), "old").unwrap();
        fs::write(trash_item_path(&trash, &fresh), "new").unwrap();
        let mut metadata = TrashMetadata {
            items: vec![expired, fresh.clone()],
        };
        assert_eq!(
            cleanup_old_trash_in(&trash, &mut metadata, now).unwrap(),
            vec!["expired"]
        );
        assert_eq!(metadata.items.len(), 1);
        assert_eq!(metadata.items[0].id, fresh.id);
        assert!(trash_item_path(&trash, &fresh).exists());
    }

    #[test]
    fn restore_rejects_untrusted_absolute_metadata_and_accepts_nested_path() {
        let tmp = TempDir::new("restore-validation");
        let trash = tmp.0.join("trash");
        let daily = tmp.0.join("daily");
        let notes = tmp.0.join("notes");
        let outside = tmp.0.join("outside.md");
        fs::write(&outside, "keep").unwrap();

        let malicious = item("malicious".into(), outside.to_string_lossy().to_string(), 0);
        fs::write(trash_item_path(&trash, &malicious), "stolen").unwrap();
        assert!(
            restore_item_on_disk(&trash, &daily, &tmp.0.join("weekly"), &notes, &malicious)
                .is_err()
        );
        assert_eq!(fs::read_to_string(&outside).unwrap(), "keep");
        assert!(trash_item_path(&trash, &malicious).exists());

        let legitimate = item("legitimate".into(), "Projects/Deep/note.md".into(), 0);
        fs::write(trash_item_path(&trash, &legitimate), "restored").unwrap();
        let restored =
            restore_item_on_disk(&trash, &daily, &tmp.0.join("weekly"), &notes, &legitimate)
                .unwrap();
        assert_eq!(restored, notes.join("Projects/Deep/note.md"));
        assert_eq!(fs::read_to_string(restored).unwrap(), "restored");
    }

    #[test]
    fn restore_never_overwrites_a_note_written_since_the_delete() {
        let tmp = TempDir::new("restore-collision");
        let trash = tmp.0.join("trash");
        let daily = tmp.0.join("daily");
        let notes = tmp.0.join("notes");

        let trashed = item("collide".into(), "Plan.md".into(), 0);
        fs::write(trash_item_path(&trash, &trashed), "the deleted version").unwrap();
        fs::write(notes.join("Plan.md"), "the note written afterwards").unwrap();

        let restored =
            restore_item_on_disk(&trash, &daily, &tmp.0.join("weekly"), &notes, &trashed).unwrap();

        assert_eq!(
            fs::read_to_string(notes.join("Plan.md")).unwrap(),
            "the note written afterwards"
        );
        assert_eq!(restored, notes.join("Plan (2).md"));
        assert_eq!(
            fs::read_to_string(&restored).unwrap(),
            "the deleted version"
        );
    }

    /// A locked note owns both spellings of its name, and its ciphertext
    /// authenticates the path it was locked at: restored under another name it
    /// could never be unlocked. Either spelling being taken refuses the
    /// restore and leaves the trashed ciphertext where it is.
    #[test]
    fn restoring_a_locked_note_onto_either_spelling_of_a_taken_name_is_refused() {
        for existing in ["Secret.md", "Secret.md.locked"] {
            let tmp = TempDir::new("restore-collision-locked");
            let trash = tmp.0.join("trash");
            let notes = tmp.0.join("notes");

            let trashed = item("collide".into(), "Secret.md.locked".into(), 0);
            fs::write(trash_item_path(&trash, &trashed), "ciphertext").unwrap();
            fs::write(notes.join(existing), "the newer note").unwrap();

            let error = restore_item_on_disk(
                &trash,
                &tmp.0.join("daily"),
                &tmp.0.join("weekly"),
                &notes,
                &trashed,
            )
            .unwrap_err();

            assert!(error.contains("\"Secret\" already exists"), "{error}");
            assert_eq!(
                fs::read_to_string(notes.join(existing)).unwrap(),
                "the newer note"
            );
            assert_eq!(
                fs::read_to_string(trash_item_path(&trash, &trashed)).unwrap(),
                "ciphertext"
            );
            assert_eq!(fs::read_dir(&notes).unwrap().count(), 1);
        }
    }

    /// Issue #146: the Index and the footer address a locked note by its
    /// plaintext name, which has no file behind it.
    #[test]
    fn trashing_a_locked_note_by_its_plaintext_name_moves_the_ciphertext_as_is() {
        let tmp = TempDir::new("trash-locked");
        let trash = tmp.0.join("trash");
        let daily = tmp.0.join("daily");
        let notes = tmp.0.join("notes");
        fs::create_dir_all(notes.join("Projects")).unwrap();
        fs::write(notes.join("Projects/Secret.md.locked"), "v3$ciphertext").unwrap();
        fs::write(daily.join("2026-09-23.md.locked"), "v3$daily").unwrap();

        let standalone = trash_note_on_disk(
            &notes,
            &trash,
            "Projects/Secret.md",
            false,
            false,
            false,
            "locked-id",
            123,
        )
        .unwrap();
        let day = trash_note_on_disk(
            &daily,
            &trash,
            "2026-09-23.md",
            true,
            true,
            false,
            "locked-day",
            123,
        )
        .unwrap();

        assert_eq!(standalone.original_path, "Projects/Secret.md.locked");
        assert_eq!(day.original_path, "2026-09-23.md.locked");
        assert!(!notes.join("Projects/Secret.md.locked").exists());
        assert!(!notes.join("Projects/Secret.md").exists());
        assert_eq!(
            fs::read_to_string(trash_item_path(&trash, &standalone)).unwrap(),
            "v3$ciphertext"
        );
        assert_eq!(
            fs::read_to_string(trash_item_path(&trash, &day)).unwrap(),
            "v3$daily"
        );

        let restored =
            restore_item_on_disk(&trash, &daily, &tmp.0.join("weekly"), &notes, &standalone)
                .unwrap();
        assert_eq!(restored, notes.join("Projects/Secret.md.locked"));
        assert_eq!(fs::read_to_string(restored).unwrap(), "v3$ciphertext");
        assert!(!notes.join("Projects/Secret.md").exists());
        let restored_day =
            restore_item_on_disk(&trash, &daily, &tmp.0.join("weekly"), &notes, &day).unwrap();
        assert_eq!(restored_day, daily.join("2026-09-23.md.locked"));
        assert!(!trash_item_path(&trash, &standalone).is_file());
        assert!(!trash_item_path(&trash, &day).is_file());
    }

    #[test]
    fn trashing_a_note_with_no_file_under_either_spelling_still_fails() {
        let tmp = TempDir::new("trash-missing");
        let error = trash_note_on_disk(
            &tmp.0.join("notes"),
            &tmp.0.join("trash"),
            "Missing.md",
            false,
            false,
            false,
            "missing",
            0,
        )
        .unwrap_err();
        assert_eq!(error, "Note does not exist");
    }

    #[test]
    fn a_locked_note_survives_the_trash_and_still_unlocks() {
        let tmp = TempDir::new("trash-locked-roundtrip");
        let trash = tmp.0.join("trash");
        let notes = tmp.0.join("notes");
        let index = BacklinksIndex::new();
        fs::write(notes.join("Diary.md"), "the secret body").unwrap();
        crate::commands::locking::lock_note_in(
            &tmp.0,
            "Diary.md".into(),
            "correct horse".into(),
            false,
            false,
            &index,
        )
        .unwrap();

        let trashed =
            trash_note_on_disk(&notes, &trash, "Diary.md", false, false, false, "diary", 0)
                .unwrap();
        restore_item_on_disk(
            &trash,
            &tmp.0.join("daily"),
            &tmp.0.join("weekly"),
            &notes,
            &trashed,
        )
        .unwrap();

        assert!(!notes.join("Diary.md").exists());
        assert_eq!(
            crate::commands::locking::unlock_note_in(
                &tmp.0,
                "Diary.md".into(),
                "correct horse".into(),
                false,
                false,
                &BacklinksIndex::new(),
            )
            .unwrap()
            .content,
            "the secret body"
        );
    }

    #[test]
    fn a_note_already_named_with_brackets_goes_to_the_trash_and_back() {
        let tmp = TempDir::new("trash-brackets");
        let trash = tmp.0.join("trash");
        let notes = tmp.0.join("notes");
        fs::write(notes.join("Plan [v1].md"), "body").unwrap();

        let trashed =
            trash_note_on_disk(&notes, &trash, "Plan [v1].md", false, false, false, "br", 0)
                .unwrap();
        assert!(!notes.join("Plan [v1].md").exists());
        restore_item_on_disk(
            &trash,
            &tmp.0.join("daily"),
            &tmp.0.join("weekly"),
            &notes,
            &trashed,
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(notes.join("Plan [v1].md")).unwrap(),
            "body"
        );
    }

    #[test]
    fn expired_locked_notes_are_purged_with_the_rest() {
        let tmp = TempDir::new("cleanup-locked");
        let trash = tmp.0.join("trash");
        let now = 2_000_000_000_i64;
        let locked = item(
            "locked".into(),
            "Secret.md.locked".into(),
            now - TRASH_RETENTION_SECS,
        );
        fs::write(trash_item_path(&trash, &locked), "ciphertext").unwrap();
        let mut metadata = TrashMetadata {
            items: vec![locked.clone()],
        };

        assert_eq!(
            cleanup_old_trash_in(&trash, &mut metadata, now).unwrap(),
            vec!["locked"]
        );
        assert!(metadata.items.is_empty());
        assert!(!trash_item_path(&trash, &locked).exists());
    }

    #[test]
    fn trash_folder_rejects_absolute_path_and_records_valid_relative_path() {
        let tmp = TempDir::new("folder-validation");
        let trash = tmp.0.join("trash");
        let notes = tmp.0.join("notes");
        let outside = tmp.0.join("outside");
        fs::create_dir_all(notes.join("Projects/Deep")).unwrap();
        fs::write(notes.join("Projects/Deep/note.md"), "note").unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("keep.md"), "keep").unwrap();

        assert!(trash_folder_on_disk(&notes, &trash, outside.to_str().unwrap(), "bad", 0).is_err());
        assert!(outside.join("keep.md").exists());

        let metadata = trash_folder_on_disk(&notes, &trash, "Projects/Deep", "valid", 123).unwrap();
        assert_eq!(metadata.original_path, "Projects/Deep");
        assert_eq!(metadata.contained_files, vec!["note.md"]);
        assert!(!notes.join("Projects/Deep").exists());
        assert!(trash_item_path(&trash, &metadata).is_dir());
    }

    #[test]
    fn folder_tree_restore_preserves_locked_and_conflict_copy_notes() {
        let tmp = TempDir::new("folder-tree");
        let trash = tmp.0.join("trash");
        let source = trash.join("folder-id_Projects_Deep");
        fs::create_dir_all(source.join("Nested")).unwrap();
        fs::write(source.join("Nested/secret.md.locked"), "ciphertext").unwrap();
        fs::write(
            source.join("Nested/note (conflict 2026-07-13 1200).md"),
            "external version",
        )
        .unwrap();
        let folder = TrashedNoteMetadata {
            id: "folder-id".into(),
            filename: "Deep".into(),
            original_path: "Projects/Deep".into(),
            is_daily: false,
            is_weekly: false,
            is_folder: true,
            contained_files: vec!["Nested/note (conflict 2026-07-13 1200).md".into()],
            trashed_at: 0,
        };
        let restored = restore_item_on_disk(
            &trash,
            &tmp.0.join("daily"),
            &tmp.0.join("weekly"),
            &tmp.0.join("notes"),
            &folder,
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(restored.join("Nested/secret.md.locked")).unwrap(),
            "ciphertext"
        );
        assert_eq!(
            fs::read_to_string(restored.join("Nested/note (conflict 2026-07-13 1200).md")).unwrap(),
            "external version"
        );
    }

    fn lock(forge: &std::path::Path, note: &str, body: &str) {
        let notes = forge.join("notes");
        let path = notes.join(note);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, body).unwrap();
        crate::commands::locking::lock_note_in(
            forge,
            note.into(),
            "correct horse".into(),
            false,
            false,
            &BacklinksIndex::new(),
        )
        .unwrap();
    }

    fn unlock(forge: &std::path::Path, note: &str) -> Result<String, String> {
        crate::commands::locking::unlock_note_in(
            forge,
            note.into(),
            "correct horse".into(),
            false,
            false,
            &BacklinksIndex::new(),
        )
        .map(|unlocked| unlocked.content)
    }

    fn trash_projects(forge: &std::path::Path, id: &str) -> TrashedNoteMetadata {
        let trash = forge.join("trash");
        fs::create_dir_all(&trash).unwrap();
        trash_folder_on_disk(&forge.join("notes"), &trash, "Projects", id, 0).unwrap()
    }

    #[test]
    fn a_nested_note_restored_from_a_folder_reports_its_actual_destination() {
        let tmp = TempDir::new("folder-nested-note");
        let notes = tmp.0.join("notes");
        fs::create_dir_all(notes.join("Projects/Sub")).unwrap();
        fs::write(notes.join("Projects/Sub/plan.md"), "the plan").unwrap();
        let folder = trash_projects(&tmp.0, "folder-nested");

        let (restored, source) = restore_note_from_folder_on_disk(
            &trash_item_path(&tmp.0.join("trash"), &folder),
            &notes,
            &folder.original_path,
            "Sub/plan.md",
        )
        .unwrap();

        assert_eq!(restored, notes.join("plan.md"));
        assert_eq!(fs::read_to_string(&restored).unwrap(), "the plan");
        assert_eq!(source, "notes/plan.md");
        assert_eq!(tmp.0.join(&source), restored);
    }

    #[test]
    fn a_locked_note_restored_from_a_trashed_folder_returns_to_its_path_and_unlocks() {
        let tmp = TempDir::new("folder-locked-note");
        lock(&tmp.0, "Projects/Secret.md", "the plan");
        let folder = trash_projects(&tmp.0, "folder-locked");

        let (restored, _) = restore_note_from_folder_on_disk(
            &trash_item_path(&tmp.0.join("trash"), &folder),
            &tmp.0.join("notes"),
            &folder.original_path,
            "Secret.md.locked",
        )
        .unwrap();

        assert_eq!(restored, tmp.0.join("notes/Projects/Secret.md.locked"));
        assert!(!tmp.0.join("notes/Secret.md.locked").exists());
        assert_eq!(unlock(&tmp.0, "Projects/Secret.md").unwrap(), "the plan");
    }

    #[test]
    fn a_locked_note_from_a_trashed_folder_is_not_restored_onto_either_spelling() {
        let tmp = TempDir::new("folder-locked-taken");
        lock(&tmp.0, "Projects/Secret.md", "the plan");
        let folder = trash_projects(&tmp.0, "folder-taken");
        let trashed = trash_item_path(&tmp.0.join("trash"), &folder);
        let notes = tmp.0.join("notes");

        for taken in ["Secret.md", "Secret.md.locked"] {
            fs::create_dir_all(notes.join("Projects")).unwrap();
            fs::write(notes.join("Projects").join(taken), "newer").unwrap();
            let error =
                restore_note_from_folder_on_disk(&trashed, &notes, "Projects", "Secret.md.locked")
                    .unwrap_err();
            assert_eq!(
                error,
                "A note named \"Secret\" already exists. Rename it, then restore this locked note."
            );
            assert_eq!(
                fs::read_to_string(notes.join("Projects").join(taken)).unwrap(),
                "newer"
            );
            assert!(trashed.join("Secret.md.locked").exists());
            fs::remove_file(notes.join("Projects").join(taken)).unwrap();
        }
    }

    #[test]
    fn a_plain_note_from_a_trashed_folder_is_not_restored_beside_a_locked_twin() {
        let tmp = TempDir::new("folder-plain-locked-twin");
        let notes = tmp.0.join("notes");
        fs::create_dir_all(notes.join("Projects")).unwrap();
        fs::write(notes.join("Projects/Plan.md"), "old plan").unwrap();
        let folder = trash_projects(&tmp.0, "folder-twin");
        lock(&tmp.0, "Plan.md", "locked plan");

        let error = restore_note_from_folder_on_disk(
            &trash_item_path(&tmp.0.join("trash"), &folder),
            &notes,
            "Projects",
            "Plan.md",
        )
        .unwrap_err();

        assert_eq!(
            error,
            "A note with this name already exists in the notes folder"
        );
        assert!(!notes.join("Plan.md").exists());
        assert_eq!(unlock(&tmp.0, "Plan.md").unwrap(), "locked plan");
    }

    #[test]
    fn a_trashed_folder_holding_a_locked_note_is_never_restored_under_another_name() {
        let tmp = TempDir::new("folder-locked-rename");
        let notes = tmp.0.join("notes");
        lock(&tmp.0, "Projects/Deep/Secret.md", "the plan");
        let folder = trash_projects(&tmp.0, "folder-rename");
        fs::create_dir_all(notes.join("Projects")).unwrap();

        let error = restore_item_on_disk(
            &tmp.0.join("trash"),
            &tmp.0.join("daily"),
            &tmp.0.join("weekly"),
            &notes,
            &folder,
        )
        .unwrap_err();

        assert_eq!(
            error,
            "A folder named \"Projects\" already exists. Rename it, then restore this folder: the locked notes in it only unlock under its name."
        );
        assert!(!notes.join("Projects (2)").exists());
        assert!(trash_item_path(&tmp.0.join("trash"), &folder)
            .join("Deep/Secret.md.locked")
            .exists());

        fs::remove_dir(notes.join("Projects")).unwrap();
        restore_item_on_disk(
            &tmp.0.join("trash"),
            &tmp.0.join("daily"),
            &tmp.0.join("weekly"),
            &notes,
            &folder,
        )
        .unwrap();
        assert_eq!(
            unlock(&tmp.0, "Projects/Deep/Secret.md").unwrap(),
            "the plan"
        );
    }

    #[test]
    fn a_trashed_folder_of_plain_notes_still_restores_beside_a_taken_name() {
        let tmp = TempDir::new("folder-plain-rename");
        let notes = tmp.0.join("notes");
        fs::create_dir_all(notes.join("Projects")).unwrap();
        fs::write(notes.join("Projects/Plan.md"), "plan").unwrap();
        let folder = trash_projects(&tmp.0, "folder-plain");
        fs::create_dir_all(notes.join("Projects")).unwrap();

        let restored = restore_item_on_disk(
            &tmp.0.join("trash"),
            &tmp.0.join("daily"),
            &tmp.0.join("weekly"),
            &notes,
            &folder,
        )
        .unwrap();

        assert_eq!(restored, notes.join("Projects (2)"));
        assert_eq!(
            fs::read_to_string(restored.join("Plan.md")).unwrap(),
            "plan"
        );
    }

    #[cfg(unix)]
    #[test]
    fn security_regression_folder_restore_rejects_symlinked_note_path() {
        use std::os::unix::fs::symlink;

        let tmp = TempDir::new("folder-note-symlink");
        let trash_folder = tmp.0.join("trash/folder");
        let standalone = tmp.0.join("notes");
        let outside = tmp.0.join("outside");
        fs::create_dir_all(&trash_folder).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("secret.md"), "outside secret").unwrap();
        symlink(&outside, trash_folder.join("link")).unwrap();

        let result = restore_note_from_folder_on_disk(
            &trash_folder,
            &standalone,
            "Projects",
            "link/secret.md",
        );

        assert!(result.is_err());
        assert_eq!(
            fs::read_to_string(outside.join("secret.md")).unwrap(),
            "outside secret"
        );
        assert!(!standalone.join("secret.md").exists());
    }

    #[cfg(unix)]
    #[test]
    fn security_regression_trash_cleanup_never_deletes_outside_the_trash_dir() {
        // `trash_item_filename` only strips `/` out of `original_path`, not
        // `id` — a tampered or sync-mangled id can still carry `..`
        // segments and resolve outside the trash dir.
        let tmp = TempDir::new("trash-outside-escape");
        let trash = tmp.0.join("trash");
        let outside = tmp.0.join("outside-secret_note.md");
        fs::write(&outside, "keep").unwrap();

        let malicious = item("../outside-secret".into(), "note.md".into(), 0);

        // permanently_delete_trash_in: single-item command errors and never deletes.
        let mut single_item_metadata = TrashMetadata {
            items: vec![malicious.clone()],
        };
        assert!(permanently_delete_trash_in(
            &trash,
            &mut single_item_metadata,
            "../outside-secret"
        )
        .is_err());
        assert_eq!(fs::read_to_string(&outside).unwrap(), "keep");

        // empty_trash_in: skips the tampered item.
        let empty_metadata = TrashMetadata {
            items: vec![malicious.clone()],
        };
        empty_trash_in(&trash, &empty_metadata);
        assert_eq!(fs::read_to_string(&outside).unwrap(), "keep");

        // cleanup_old_trash_in: skips the tampered item even once "expired".
        let mut cleanup_metadata = TrashMetadata {
            items: vec![malicious],
        };
        let deleted = cleanup_old_trash_in(&trash, &mut cleanup_metadata, i64::MAX).unwrap();
        assert!(deleted.is_empty());
        assert_eq!(fs::read_to_string(&outside).unwrap(), "keep");
    }
}
