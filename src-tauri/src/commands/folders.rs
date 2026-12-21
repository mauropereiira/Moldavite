//! Standalone-note folder enumeration and mutation commands.
//!
//! Folder arguments are always relative to `notes/`; daily and weekly trees are
//! outside this module's ownership. Mutations reject traversal and symlink
//! escapes, preserve nested contents on moves, and return relative paths for the
//! frontend addressing model.

use std::fs;
use std::path::Path;
use std::sync::Arc;

use tauri::State;

use crate::backlinks_index::BacklinksIndex;
use crate::note_file_access::{self, Access};
use crate::paths::{get_notes_dir, get_standalone_dir};
use crate::persist::generate_unique_folder_name;
use crate::types::FolderInfo;
use crate::validation::{
    is_safe_existing_filename, is_safe_existing_note_path, is_safe_filename, is_safe_note_path,
    is_windows_reserved, sanitize_path_segment, validate_path_within_base,
    MAX_PORTABLE_FILENAME_LENGTH,
};

fn validate_new_folder_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("Folder name cannot be empty".to_string());
    }
    let stem = name.split('.').next().unwrap_or(name);
    if is_windows_reserved(stem) {
        return Err("Folder name is reserved by Windows".to_string());
    }
    if name.chars().count() > MAX_PORTABLE_FILENAME_LENGTH {
        return Err(format!(
            "Folder names must be {MAX_PORTABLE_FILENAME_LENGTH} characters or fewer"
        ));
    }
    if name.ends_with('.') {
        return Err("Folder names cannot end with a dot".to_string());
    }
    if name.chars().any(char::is_control) {
        return Err("Folder names cannot contain control characters".to_string());
    }
    if name.chars().any(|character| {
        matches!(
            character,
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
        )
    }) {
        return Err("Folder names cannot contain /, \\, :, *, ?, quotes, <, >, or |".to_string());
    }
    if name.starts_with('.') {
        return Err("Folder names cannot start with a dot".to_string());
    }
    if name.contains("..") {
        return Err("Folder names cannot contain \"..\"".to_string());
    }
    if name.trim() != name {
        return Err("Folder names cannot start or end with whitespace".to_string());
    }
    if sanitize_path_segment(name, "") != name || !is_safe_filename(name) {
        return Err("Invalid folder name".to_string());
    }
    Ok(())
}

fn validate_new_folder_path(path: &str) -> Result<(), String> {
    if path.is_empty() || path.starts_with('/') || path.contains('\\') || path.contains('\0') {
        return Err("Invalid folder path".to_string());
    }
    for name in path.split('/') {
        if name.is_empty() {
            return Err("Invalid folder path".to_string());
        }
        validate_new_folder_name(name)?;
    }
    if !is_safe_note_path(path) {
        return Err("Invalid folder path".to_string());
    }
    Ok(())
}

fn create_folder_in(standalone_dir: &Path, path: &str) -> Result<(), String> {
    let forge_root = standalone_dir.parent().ok_or("Invalid notes directory")?;
    validate_path_within_base(standalone_dir, forge_root)?;
    if !is_safe_existing_note_path(path) {
        return Err("Invalid folder path".to_string());
    }

    // Keep the strict whole-path check active for ordinary creation. If it
    // fails, the component walk below permits only components that already
    // exist on disk; every component it creates still receives the strict rule.
    let path_is_strict = validate_new_folder_path(path).is_ok();
    let mut current = standalone_dir.to_path_buf();
    for name in path.split('/') {
        if !is_safe_existing_filename(name) {
            return Err("Invalid folder path".to_string());
        }
        current.push(name);
        note_file_access::transaction(&[Access::write(&current)], || {
            match fs::symlink_metadata(&current) {
                Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                    return Err("Folder path contains an unsafe item".to_string())
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    if !path_is_strict {
                        validate_new_folder_name(name)?;
                    }
                    #[cfg_attr(not(unix), allow(unused_mut))]
                    let mut builder = fs::DirBuilder::new();
                    #[cfg(unix)]
                    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
                    builder
                        .create(&current)
                        .map_err(|error| format!("Failed to create folder: {error}"))?;
                }
                Err(error) => return Err(format!("Failed to inspect folder path: {error}")),
            }
            Ok(())
        })?;
    }

    Ok(())
}

pub(crate) fn scan_folders_recursive(dir: &Path, relative_path: &str) -> Vec<FolderInfo> {
    let mut folders = Vec::new();

    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            // Skip symlinks so we can't be redirected out of the notes tree.
            if fs::symlink_metadata(&path)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false)
            {
                continue;
            }
            if path.is_dir() {
                let name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();

                if name.starts_with('.') {
                    continue;
                }

                let folder_relative_path = if relative_path.is_empty() {
                    name.clone()
                } else {
                    format!("{}/{}", relative_path, name)
                };

                let children = scan_folders_recursive(&path, &folder_relative_path);

                folders.push(FolderInfo {
                    name,
                    path: folder_relative_path,
                    children,
                });
            }
        }
    }

    folders.sort_by_key(|a| a.name.to_lowercase());

    folders
}

#[tauri::command]
pub(crate) fn list_folders() -> Result<Vec<FolderInfo>, String> {
    let standalone_dir = get_standalone_dir()?;

    let mut folders = scan_folders_recursive(&standalone_dir, "");
    crate::cloud_forge::merge_folders(&mut folders)?;
    Ok(folders)
}

#[tauri::command]
pub(crate) fn create_folder(path: String) -> Result<(), String> {
    let standalone_dir = get_standalone_dir()?;
    create_folder_in(&standalone_dir, &path)
}

#[tauri::command]
pub(crate) fn rename_folder(
    old_path: String,
    new_name: String,
    index: State<'_, Arc<BacklinksIndex>>,
) -> Result<String, String> {
    let forge_root = get_notes_dir()?;
    let new_path = rename_folder_from(&forge_root.join("notes"), &old_path, &new_name)?;
    reindex_moved_folder(&forge_root, &old_path, &new_path, &index);
    Ok(new_path)
}

/// Locked note encryption is bound to its notes-relative path. Changing an
/// ancestor without the password would make the ciphertext unreadable.
fn ensure_folder_notes_can_move(dir: &Path) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let kind = entry.file_type().map_err(|error| error.to_string())?;
        if kind.is_dir() {
            ensure_folder_notes_can_move(&entry.path())?;
        } else if kind.is_file() && entry.file_name().to_string_lossy().ends_with(".md.locked") {
            return Err("Unlock the notes in this folder before moving or renaming it.".into());
        }
    }
    Ok(())
}

fn rename_folder_from(
    standalone_dir: &Path,
    old_path: &str,
    new_name: &str,
) -> Result<String, String> {
    let old_folder_path = standalone_dir.join(old_path);

    // The source may use a legacy macOS-only name; only the new name must meet
    // the portable rules.
    if !is_safe_existing_note_path(old_path) {
        return Err("Invalid folder path".to_string());
    }
    validate_new_folder_name(new_name)?;
    validate_path_within_base(&old_folder_path, standalone_dir)
        .map_err(|_| "Invalid folder path".to_string())?;

    let parent = old_folder_path
        .parent()
        .ok_or_else(|| "Cannot rename root folder".to_string())?;
    let new_folder_path = parent.join(new_name);

    validate_path_within_base(&new_folder_path, standalone_dir)?;
    note_file_access::transaction(
        &[
            Access::moving(&old_folder_path, 1),
            Access::write(&new_folder_path),
        ],
        || {
            validate_path_within_base(&old_folder_path, standalone_dir)?;
            validate_path_within_base(&new_folder_path, standalone_dir)?;
            if !old_folder_path.exists() {
                return Err("Folder not found".into());
            }
            if new_folder_path.exists()
                && !crate::persist::is_case_only_rename(&old_folder_path, &new_folder_path)
            {
                return Err("A folder with this name already exists".to_string());
            }

            ensure_folder_notes_can_move(&old_folder_path)?;
            fs::rename(&old_folder_path, &new_folder_path)
                .map_err(|e| format!("Failed to rename folder: {}", e))?;

            Ok(())
        },
    )?;

    let new_relative_path = new_folder_path
        .strip_prefix(standalone_dir)
        .map_err(|_| "Failed to compute new path".to_string())?
        .to_string_lossy()
        .replace('\\', "/");

    Ok(new_relative_path)
}

#[tauri::command]
pub(crate) fn delete_folder(
    path: String,
    force: bool,
    index: State<'_, Arc<BacklinksIndex>>,
) -> Result<(), String> {
    let forge_root = get_notes_dir()?;
    let standalone_dir = forge_root.join("notes");
    let notes = if is_safe_existing_note_path(&path) {
        notes_under(&standalone_dir.join(&path))
    } else {
        Vec::new()
    };
    delete_folder_from(&standalone_dir, &path, force)?;
    unindex_deleted_folder(&forge_root, &path, &notes, &index);
    Ok(())
}

fn delete_folder_from(standalone_dir: &Path, path: &str, force: bool) -> Result<(), String> {
    if !is_safe_existing_note_path(path) {
        return Err("Invalid folder path".to_string());
    }
    let folder_path = standalone_dir.join(path);
    validate_path_within_base(&folder_path, standalone_dir)
        .map_err(|_| "Invalid folder path".to_string())?;

    note_file_access::transaction(&[Access::deleting(&folder_path)], || {
        validate_path_within_base(&folder_path, standalone_dir)?;
        if !folder_path.exists() {
            return Ok(()); // Already deleted
        }

        if !force {
            let has_contents = fs::read_dir(&folder_path)
                .map(|mut entries| entries.next().is_some())
                .unwrap_or(false);

            if has_contents {
                return Err("Folder is not empty. Use force=true to delete anyway.".to_string());
            }
        }

        if force && crate::cloud_forge::undelivered_within(&folder_path)? {
            return Err(
                "Some notes in this folder aren't on this device yet. Download them in Files, then try again."
                    .to_string(),
            );
        }
        if force {
            fs::remove_dir_all(&folder_path)
                .map_err(|e| format!("Failed to delete folder: {}", e))?;
        } else {
            fs::remove_dir(&folder_path).map_err(|e| format!("Failed to delete folder: {}", e))?;
        }

        Ok(())
    })
}

/// Move a folder (and all its contents) to another folder or to root.
/// Handles naming conflicts by appending (2), (3), etc.
#[tauri::command]
pub(crate) fn move_folder(
    folder_path: String,
    to_folder: Option<String>,
    index: State<'_, Arc<BacklinksIndex>>,
) -> Result<String, String> {
    let forge_root = get_notes_dir()?;
    let new_path = move_folder_from(
        &forge_root.join("notes"),
        &folder_path,
        to_folder.as_deref(),
    )?;
    reindex_moved_folder(&forge_root, &folder_path, &new_path, &index);
    Ok(new_path)
}

fn move_folder_from(
    standalone_dir: &Path,
    folder_path: &str,
    to_folder: Option<&str>,
) -> Result<String, String> {
    if !is_safe_existing_note_path(folder_path) {
        return Err("Invalid folder path".to_string());
    }
    if let Some(dest) = to_folder {
        if !is_safe_existing_note_path(dest) {
            return Err("Invalid destination path".to_string());
        }
    }

    let source_path = standalone_dir.join(folder_path);
    validate_path_within_base(&source_path, standalone_dir)
        .map_err(|_| "Invalid folder path".to_string())?;

    let folder_name = source_path
        .file_name()
        .ok_or_else(|| "Invalid folder path".to_string())?
        .to_string_lossy()
        .to_string();

    let dest_parent = match to_folder {
        Some(dest) => standalone_dir.join(dest),
        None => standalone_dir.to_path_buf(),
    };
    if to_folder.is_some() {
        validate_path_within_base(&dest_parent, standalone_dir)
            .map_err(|_| "Invalid destination path".to_string())?;
    }

    if !dest_parent.exists() {
        return Err("Destination folder does not exist".to_string());
    }

    // Prevent moving folder into itself or its descendants
    if let Some(dest) = to_folder {
        if dest == folder_path || dest.starts_with(&format!("{}/", folder_path)) {
            return Err("Cannot move folder into itself or its subfolder".to_string());
        }
    }

    let source_parent = source_path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| standalone_dir.to_path_buf());
    if source_parent == dest_parent {
        return note_file_access::transaction(&[Access::read(&source_path)], || {
            if source_path.is_dir() {
                Ok(folder_path.to_string())
            } else {
                Err("Source folder is unavailable".into())
            }
        });
    }

    let final_name = generate_unique_folder_name(&dest_parent, &folder_name);
    let dest_path = dest_parent.join(&final_name);
    validate_path_within_base(&dest_path, standalone_dir)
        .map_err(|_| "Invalid destination path".to_string())?;

    note_file_access::transaction(
        &[Access::moving(&source_path, 1), Access::write(&dest_path)],
        || {
            validate_path_within_base(&source_path, standalone_dir)?;
            validate_path_within_base(&dest_path, standalone_dir)?;
            if !source_path.is_dir() {
                return Err("Source folder is unavailable".into());
            }
            if dest_path.exists() {
                return Err("A folder with this name already exists. Try the move again.".into());
            }
            ensure_folder_notes_can_move(&source_path)?;
            fs::rename(&source_path, &dest_path)
                .map_err(|e| format!("Failed to move folder: {}", e))
        },
    )?;

    let new_relative_path = match to_folder {
        Some(dest) => format!("{}/{}", dest, final_name),
        None => final_name,
    };

    Ok(new_relative_path)
}

/// Notes under `dir`, as `/`-separated paths relative to it.
fn notes_under(dir: &Path) -> Vec<String> {
    walkdir::WalkDir::new(dir)
        .follow_links(false)
        .into_iter()
        .filter_entry(|entry| {
            entry.depth() == 0 || !entry.file_name().to_string_lossy().starts_with('.')
        })
        .flatten()
        .filter(|entry| {
            entry.file_type().is_file() && entry.file_name().to_string_lossy().ends_with(".md")
        })
        .filter_map(|entry| {
            let relative = entry.path().strip_prefix(dir).ok()?;
            Some(relative.to_string_lossy().replace('\\', "/"))
        })
        .collect()
}

/// A folder moves in one rename. The watcher reconciles the folder too, but
/// only after its debounce, so every note inside is re-keyed here at once.
fn reindex_moved_folder(
    forge_root: &Path,
    old_folder: &str,
    new_folder: &str,
    index: &BacklinksIndex,
) {
    if old_folder == new_folder {
        return;
    }
    index.move_folder(
        &format!("notes/{old_folder}"),
        &format!("notes/{new_folder}"),
    );
    let mut old_paths = Vec::new();
    for relative in notes_under(&forge_root.join("notes").join(new_folder)) {
        let old_path = format!("notes/{old_folder}/{relative}");
        let new_path = format!("notes/{new_folder}/{relative}");
        crate::search_index::note_renamed_in(&old_path, &new_path, forge_root.to_path_buf());
        crate::activity_log::record_move_in(forge_root, &old_path, &new_path);
        crate::semantic::note_changed_in(&new_path, forge_root.to_path_buf());
        old_paths.push(old_path);
    }
    crate::semantic::notes_removed(old_paths);
}

/// `notes` is what [`notes_under`] listed before the folder was deleted.
fn unindex_deleted_folder(
    forge_root: &Path,
    folder: &str,
    notes: &[String],
    index: &BacklinksIndex,
) {
    let mut paths = Vec::with_capacity(notes.len());
    for relative in notes {
        let path = format!("notes/{folder}/{relative}");
        crate::search_index::note_removed_in(&path, forge_root.to_path_buf());
        crate::activity_log::record_in(
            forge_root,
            crate::activity_log::Action::Deleted,
            &path,
            None,
            crate::activity_log::Source::App,
        );
        index.remove_note(&path);
        paths.push(path);
    }
    crate::semantic::notes_removed(paths);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "moldavite-folders-{tag}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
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

    #[cfg(unix)]
    #[test]
    fn finding_2_creating_a_folder_never_changes_an_existing_folder_s_mode() {
        use std::os::unix::fs::PermissionsExt;
        let forge = TempDir::new("existing-mode");
        let notes = forge.0.join("notes");
        fs::create_dir_all(notes.join("Shared")).unwrap();
        fs::set_permissions(notes.join("Shared"), fs::Permissions::from_mode(0o755)).unwrap();
        create_folder_in(&notes, "Shared").unwrap();
        create_folder_in(&notes, "Shared/New").unwrap();
        let mode = |path: PathBuf| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(notes.join("Shared")), 0o755);
        assert_eq!(mode(notes.join("Shared/New")), 0o700);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_note_roots_cannot_receive_new_folders() {
        let forge = TempDir::new("symlinked-root");
        let outside = TempDir::new("symlinked-root-outside");
        let notes = forge.0.join("notes");
        std::os::unix::fs::symlink(&outside.0, &notes).unwrap();
        assert!(create_folder_in(&notes, "New").is_err());
        assert!(!outside.0.join("New").exists());
        fs::remove_file(&notes).unwrap();
        let internal = forge.0.join("real-notes");
        fs::create_dir(&internal).unwrap();
        std::os::unix::fs::symlink(&internal, &notes).unwrap();
        assert!(create_folder_in(&notes, "New").is_err());
        assert!(!internal.join("New").exists());
    }

    #[test]
    fn delete_folder_rejects_absolute_and_empty_paths_but_deletes_valid_nested_folder() {
        let tmp = TempDir::new("delete-validation");
        let notes = tmp.0.join("notes");
        let outside = tmp.0.join("outside");
        fs::create_dir_all(notes.join("Projects/Old")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("keep.txt"), "keep").unwrap();

        assert!(delete_folder_from(&notes, outside.to_str().unwrap(), true).is_err());
        assert!(delete_folder_from(&notes, "", true).is_err());
        assert!(outside.join("keep.txt").exists());

        delete_folder_from(&notes, "Projects/Old", true).unwrap();
        assert!(!notes.join("Projects/Old").exists());
        assert!(notes.join("Projects").exists());
    }

    #[test]
    fn deleting_a_folder_with_notes_not_on_this_device_is_refused() {
        let tmp = TempDir::new("delete-undelivered");
        let notes = tmp.0.join("notes");
        fs::create_dir_all(notes.join("Projects/Old")).unwrap();
        fs::write(notes.join("Projects/Old/.later.md.icloud"), "meta").unwrap();

        assert!(delete_folder_from(&notes, "Projects/Old", true).is_err());
        assert!(notes.join("Projects/Old/.later.md.icloud").exists());
    }

    #[test]
    fn move_folder_rejects_absolute_paths_and_moves_valid_nested_folder() {
        let tmp = TempDir::new("move-validation");
        let notes = tmp.0.join("notes");
        let outside = tmp.0.join("outside");
        fs::create_dir_all(notes.join("Projects/Active")).unwrap();
        fs::create_dir_all(notes.join("Archive")).unwrap();
        fs::create_dir_all(&outside).unwrap();

        assert!(move_folder_from(&notes, outside.to_str().unwrap(), None).is_err());
        assert!(
            move_folder_from(&notes, "Projects/Active", Some(outside.to_str().unwrap())).is_err()
        );
        assert!(notes.join("Projects/Active").exists());

        let moved = move_folder_from(&notes, "Projects/Active", Some("Archive")).unwrap();
        assert_eq!(moved, "Archive/Active");
        assert!(notes.join("Archive/Active").is_dir());
    }

    #[test]
    fn rename_nested_folder_returns_a_forward_slash_address() {
        let tmp = TempDir::new("rename-nested");
        let notes = tmp.0.join("notes");
        fs::create_dir_all(notes.join("Projects/Old")).unwrap();
        fs::write(notes.join("Projects/Old/note.md"), "x").unwrap();

        let renamed = rename_folder_from(&notes, "Projects/Old", "New").unwrap();

        assert_eq!(renamed, "Projects/New");
        assert!(notes.join("Projects/New/note.md").is_file());
    }

    #[test]
    fn new_folder_validation_rejects_nonportable_names_with_helpful_errors() {
        assert!(validate_new_folder_path("Projects/2026").is_ok());
        assert!(validate_new_folder_path("Área/日本語").is_ok());

        assert_eq!(
            validate_new_folder_name("NUL").unwrap_err(),
            "Folder name is reserved by Windows"
        );
        assert_eq!(
            validate_new_folder_name("COM1.archive").unwrap_err(),
            "Folder name is reserved by Windows"
        );
        assert_eq!(
            validate_new_folder_name("Reports.").unwrap_err(),
            "Folder names cannot end with a dot"
        );
        assert!(validate_new_folder_name("Q3: Roadmap")
            .unwrap_err()
            .contains("cannot contain"));
        assert!(validate_new_folder_name("bad\u{7}name")
            .unwrap_err()
            .contains("control"));
        assert!(validate_new_folder_path("C:/notes").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn folder_creation_accepts_legacy_parent_but_rejects_new_legacy_name() {
        let tmp = TempDir::new("legacy-parent-create");
        let notes = tmp.0.join("notes");
        fs::create_dir_all(notes.join("Q3: Roadmap.")).unwrap();

        create_folder_in(&notes, "Q3: Roadmap./Portable").unwrap();
        assert!(notes.join("Q3: Roadmap./Portable").is_dir());

        let colon_error = create_folder_in(&notes, "Q3: Roadmap./2027: Plans").unwrap_err();
        assert!(colon_error.contains("cannot contain"));
        assert!(!notes.join("Q3: Roadmap./2027: Plans").exists());

        let dot_error = create_folder_in(&notes, "Q3: Roadmap./Reports.").unwrap_err();
        assert_eq!(dot_error, "Folder names cannot end with a dot");
        assert!(!notes.join("Q3: Roadmap./Reports.").exists());
    }

    #[cfg(unix)]
    #[test]
    fn folder_rename_accepts_legacy_source_but_rejects_legacy_destination() {
        let tmp = TempDir::new("legacy-rename");
        let notes = tmp.0.join("notes");
        fs::create_dir_all(notes.join("Q3: Roadmap.")).unwrap();

        let error = rename_folder_from(&notes, "Q3: Roadmap.", "Reports.").unwrap_err();
        assert_eq!(error, "Folder names cannot end with a dot");
        assert!(notes.join("Q3: Roadmap.").is_dir());
        assert!(!notes.join("Reports.").exists());

        let renamed = rename_folder_from(&notes, "Q3: Roadmap.", "Portable").unwrap();
        assert_eq!(renamed, "Portable");
        assert!(notes.join("Portable").is_dir());
    }

    #[test]
    fn a_case_only_folder_rename_is_not_refused_on_a_case_insensitive_volume() {
        let tmp = TempDir::new("case-only-rename");
        let notes = tmp.0.join("notes");
        fs::create_dir_all(notes.join("Projects")).unwrap();
        fs::write(notes.join("Projects/note.md"), "body").unwrap();
        if !notes.join("projects").exists() {
            return;
        }

        assert_eq!(
            rename_folder_from(&notes, "Projects", "projects").unwrap(),
            "projects"
        );

        let names: Vec<String> = fs::read_dir(&notes)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["projects"]);
        assert_eq!(
            fs::read_to_string(notes.join("projects/note.md")).unwrap(),
            "body"
        );
    }

    #[test]
    fn the_search_index_follows_a_folder_through_rename_move_and_delete() {
        let tmp = TempDir::new("reindex-moved");
        let forge = tmp.0.clone();
        let notes = forge.join("notes");
        for dir in ["notes/Projects/Deep", "notes/Archive", "daily", "weekly"] {
            fs::create_dir_all(forge.join(dir)).unwrap();
        }
        fs::write(notes.join("Projects/alpha.md"), "zephyrine alpha").unwrap();
        fs::write(notes.join("Projects/Deep/beta.md"), "zephyrine beta").unwrap();
        crate::search_index::reconcile(&forge).unwrap();
        let paths = || {
            let mut paths: Vec<String> =
                crate::search_index::query(&forge, &forge, "zephyrine", 10)
                    .unwrap_or_default()
                    .into_iter()
                    .map(|hit| hit.path)
                    .collect();
            paths.sort();
            paths
        };
        let wait_for = |expected: &[&str]| {
            for _ in 0..200 {
                if paths() == expected {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
            assert_eq!(paths(), expected);
        };

        let renamed = rename_folder_from(&notes, "Projects", "Plans").unwrap();
        reindex_moved_folder(&forge, "Projects", &renamed, &BacklinksIndex::new());
        wait_for(&["notes/Plans/Deep/beta.md", "notes/Plans/alpha.md"]);

        let moved = move_folder_from(&notes, "Plans", Some("Archive")).unwrap();
        reindex_moved_folder(&forge, "Plans", &moved, &BacklinksIndex::new());
        wait_for(&[
            "notes/Archive/Plans/Deep/beta.md",
            "notes/Archive/Plans/alpha.md",
        ]);

        let listed = notes_under(&notes.join("Archive/Plans"));
        delete_folder_from(&notes, "Archive/Plans", true).unwrap();
        unindex_deleted_folder(&forge, "Archive/Plans", &listed, &BacklinksIndex::new());
        wait_for(&[]);

        crate::search_index::delete_for(&forge);
    }

    #[test]
    fn moving_or_renaming_a_folder_keeps_locked_notes_at_their_encryption_identity() {
        let tmp = TempDir::new("locked-tree");
        let notes = tmp.0.join("notes");
        fs::create_dir_all(notes.join("Project/Nested")).unwrap();
        fs::create_dir_all(notes.join("Destination")).unwrap();
        let locked = notes.join("Project/Nested/Secret.md.locked");
        fs::write(&locked, "encrypted payload").unwrap();
        assert!(rename_folder_from(&notes, "Project", "Renamed")
            .unwrap_err()
            .contains("Unlock"));
        assert!(move_folder_from(&notes, "Project", Some("Destination"))
            .unwrap_err()
            .contains("Unlock"));
        assert_eq!(fs::read_to_string(locked).unwrap(), "encrypted payload");
        assert!(!notes.join("Renamed").exists());
        assert!(!notes.join("Destination/Project").exists());
    }
}
