//! Idempotent startup migrations for legacy Forge layout and note color metadata.
//!
//! The layout migration moves the former single-vault trees into the default
//! Forge only when legacy content exists and the destination does not. The color
//! migration preserves note bodies and unknown frontmatter, then renames
//! `.note-metadata.json` to `.note-metadata.json.migrated`. Both are safe to call
//! on every start and must never overwrite an already-migrated destination.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::commands::forges::scaffold_forge;
use crate::frontmatter;
use crate::paths::{get_notes_dir, DEFAULT_FORGE_NAME};
use crate::persist::{try_read_config, write_config};

/// Wrap a legacy single-Forge directory into the new multi-Forge layout.
///
/// On first launch after the multi-Forge update, users have a config that
/// lacks `forges_root`/`active_forge`. If their notes_directory points at a
/// dir that already contains a notes tree (`daily/`, `notes/`, etc.), we
/// move that tree into a `Default` subdirectory and write the new config:
///
///   forges_root  = <old notes_directory>
///   active_forge = "Default"
///
/// Idempotent. Safe to call on every launch.
pub fn migrate_legacy_single_forge_to_multi() -> Result<bool, String> {
    let mut cfg = try_read_config()?;
    if cfg.forges_root.is_some() && cfg.active_forge.is_some() {
        return Ok(false);
    }

    let legacy_dir = match cfg.notes_directory.as_deref() {
        Some(s) if !s.is_empty() => PathBuf::from(s),
        _ => crate::paths::get_default_notes_dir(),
    };

    if !legacy_dir.is_dir() {
        let default_forge = legacy_dir.join(DEFAULT_FORGE_NAME);
        if let Err(e) = scaffold_forge(&default_forge) {
            log::warn!("[forge migration] failed to scaffold Default Forge: {}", e);
        }
        cfg.forges_root = Some(legacy_dir.to_string_lossy().to_string());
        cfg.active_forge = Some(DEFAULT_FORGE_NAME.to_string());
        cfg.notes_directory = None;
        write_config(&cfg)?;
        return Ok(false);
    }

    let has_forge_layout = ["daily", "notes", "weekly", "templates"]
        .iter()
        .any(|s| legacy_dir.join(s).is_dir());

    if !has_forge_layout {
        let default_forge = legacy_dir.join(DEFAULT_FORGE_NAME);
        if let Err(e) = scaffold_forge(&default_forge) {
            log::warn!("[forge migration] failed to scaffold Default Forge: {}", e);
        }
        cfg.forges_root = Some(legacy_dir.to_string_lossy().to_string());
        cfg.active_forge = Some(DEFAULT_FORGE_NAME.to_string());
        cfg.notes_directory = None;
        write_config(&cfg)?;
        return Ok(false);
    }

    let default_forge = legacy_dir.join(DEFAULT_FORGE_NAME);
    if default_forge.exists() {
        cfg.forges_root = Some(legacy_dir.to_string_lossy().to_string());
        cfg.active_forge = Some(DEFAULT_FORGE_NAME.to_string());
        cfg.notes_directory = None;
        write_config(&cfg)?;
        return Ok(true);
    }
    fs::create_dir_all(&default_forge)
        .map_err(|e| format!("Failed to create Default Forge: {}", e))?;

    let entries =
        fs::read_dir(&legacy_dir).map_err(|e| format!("Failed to read legacy dir: {}", e))?;
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name() else {
            continue;
        };
        if name == std::ffi::OsStr::new(DEFAULT_FORGE_NAME) {
            continue;
        }
        let dest = default_forge.join(name);
        if let Err(e) = fs::rename(&path, &dest) {
            log::warn!(
                "[forge migration] failed to move {:?} → {:?}: {}",
                path,
                dest,
                e
            );
        }
    }

    cfg.forges_root = Some(legacy_dir.to_string_lossy().to_string());
    cfg.active_forge = Some(DEFAULT_FORGE_NAME.to_string());
    cfg.notes_directory = None;
    write_config(&cfg)?;
    log::info!(
        "[forge migration] wrapped legacy Forge into {:?}",
        default_forge
    );
    Ok(true)
}

pub(crate) fn adopt_stray_root_layout() -> Result<bool, String> {
    let cfg = try_read_config()?;
    let Some(root) = cfg.forges_root.as_deref().filter(|root| !root.is_empty()) else {
        return Ok(false);
    };
    let Some(active) = cfg
        .active_forge
        .as_deref()
        .filter(|active| !active.is_empty())
    else {
        return Ok(false);
    };
    adopt_stray_root_layout_at(Path::new(root), active)
}

pub(crate) fn adopt_stray_root_layout_at(root: &Path, active: &str) -> Result<bool, String> {
    let forge = root.join(active);
    if forge.exists()
        || !["daily", "notes", "weekly"]
            .iter()
            .any(|entry| root.join(entry).is_dir())
    {
        return Ok(false);
    }

    let entries = [
        "daily",
        "notes",
        "weekly",
        "templates",
        "images",
        ".trash",
        ".note-metadata.json",
    ];
    for entry in entries {
        let candidate = root.join(entry);
        if crate::commands::forges::looks_like_forge(&candidate) || candidate.is_symlink() {
            log::warn!("[forge migration] leaving ambiguous layout at {candidate:?} in place");
            return Ok(false);
        }
    }

    fs::create_dir_all(&forge)
        .map_err(|e| format!("Failed to create active Forge for stray layout: {}", e))?;
    for entry in entries {
        let source = root.join(entry);
        if !source.exists() {
            continue;
        }
        let destination = forge.join(entry);
        if let Err(e) = fs::rename(&source, &destination) {
            log::warn!(
                "[forge migration] failed to move {:?} → {:?}: {}",
                source,
                destination,
                e
            );
        }
    }
    Ok(true)
}

#[derive(Debug, Default, Deserialize)]
struct MetadataFile {
    #[serde(default)]
    colors: std::collections::HashMap<String, String>,
}

/// Resolve a `notePath` (e.g. `daily/2024-01-01.md`, `notes/foo.md`,
/// `notes/sub/bar.md`) to an absolute on-disk path under the configured
/// Forge directory.
fn resolve_note_path(notes_dir: &Path, note_path: &str) -> Option<PathBuf> {
    // Reject anything that tries to escape the notes_dir. The shared syntax
    // check also covers backslash separators and `C:` drive prefixes, which
    // `Path::join` would otherwise treat as absolute and let out of the Forge.
    if note_path.contains("..") || !crate::validation::has_safe_relative_path_syntax(note_path) {
        return None;
    }
    Some(notes_dir.join(note_path))
}

/// [`resolve_note_path`] checked against the disk from the Forge root: a note
/// in one of the three note trees, reached without a link. A sidecar from
/// another machine or tool could otherwise name a path whose parent is a link
/// out of the Forge, and the migration would rewrite the file it points at.
fn migration_target(notes_dir: &Path, note_path: &str) -> Option<PathBuf> {
    let abs = resolve_note_path(notes_dir, note_path)?;
    let (category, relative) = note_path.split_once('/')?;
    if !matches!(category, "daily" | "weekly" | "notes")
        || !crate::validation::is_plaintext_note_ref(relative)
    {
        return None;
    }
    crate::validation::validate_path_within_base(&abs, &notes_dir.join(category)).ok()?;
    Some(abs)
}

/// Run the migration. Returns the number of notes that had a color stamped
/// into their frontmatter. Errors during individual files are logged but do
/// not abort the whole migration.
pub fn migrate_metadata_to_frontmatter() -> Result<u32, String> {
    migrate_metadata_to_frontmatter_in(&get_notes_dir()?)
}

pub(crate) fn migrate_metadata_to_frontmatter_in(notes_dir: &Path) -> Result<u32, String> {
    let metadata_path = notes_dir.join(".note-metadata.json");
    match fs::symlink_metadata(&metadata_path) {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => {
            log::warn!("[forge migration] .note-metadata.json is not a plain file; skipping");
            return Ok(0);
        }
        Err(_) => return Ok(0),
    }

    let raw = match fs::read_to_string(&metadata_path) {
        Ok(s) => s,
        Err(e) => {
            log::warn!(
                "[forge migration] could not read {:?}: {}",
                metadata_path,
                e
            );
            return Ok(0);
        }
    };
    let meta: MetadataFile = match serde_json::from_str(&raw) {
        Ok(m) => m,
        Err(e) => {
            log::warn!("[forge migration] malformed metadata json: {}", e);
            // Still rename so we don't keep retrying on every boot.
            let _ = fs::rename(
                &metadata_path,
                metadata_path.with_extension("json.migrated"),
            );
            return Ok(0);
        }
    };

    let mut migrated = 0u32;

    for (note_path, color) in &meta.colors {
        let Some(abs) = migration_target(notes_dir, note_path) else {
            log::warn!("[forge migration] skipping unsafe path: {}", note_path);
            continue;
        };
        if !abs.exists() {
            log::info!(
                "[forge migration] note no longer exists, skipping: {}",
                note_path
            );
            continue;
        }
        // Don't touch encrypted files.
        if abs
            .file_name()
            .and_then(|f| f.to_str())
            .is_some_and(|n| n.ends_with(".md.locked"))
        {
            continue;
        }
        let existing = match fs::read_to_string(&abs) {
            Ok(s) => s,
            Err(e) => {
                log::warn!("[forge migration] read failed for {}: {}", note_path, e);
                continue;
            }
        };
        // If frontmatter already carries a color, leave it alone.
        let parsed = frontmatter::parse_note(&existing);
        if parsed.color.is_some() {
            continue;
        }
        let new_content = frontmatter::write_with_color(&existing, Some(color), &parsed.body);
        if let Err(e) = crate::persist::write_atomic(&abs, new_content.as_bytes(), Some(0o600)) {
            log::warn!("[forge migration] write failed for {}: {}", note_path, e);
            continue;
        }
        migrated += 1;
        log::info!(
            "[forge migration] stamped color={} into {}",
            color,
            note_path
        );
    }

    // Rename the JSON so the migration is idempotent. Keep the `.migrated`
    // suffix as a breadcrumb so users (or a recovery script) can find the
    // original payload if something went wrong.
    let renamed = metadata_path.with_extension("json.migrated");
    if let Err(e) = fs::rename(&metadata_path, &renamed) {
        log::warn!("[forge migration] could not rename metadata file: {}", e);
    }

    Ok(migrated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safety_adoption_leaves_ambiguous_layout_intact() {
        let root = temp_root("ambiguous");
        fs::create_dir_all(root.join("daily")).unwrap();
        fs::create_dir_all(root.join("notes/notes")).unwrap();
        fs::write(root.join("notes/notes/mine.md"), "keep").unwrap();
        let result = adopt_stray_root_layout_at(&root, "Missing");
        let intact = root.join("notes/notes/mine.md").is_file()
            && root.join("daily").is_dir()
            && !root.join("Missing").is_dir();
        fs::remove_dir_all(root).unwrap();
        assert!(intact);
        assert_eq!(result, Ok(false));
    }

    fn temp_root(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "moldavite-{label}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn resolve_rejects_traversal() {
        let base = PathBuf::from("/tmp/forge");
        assert!(resolve_note_path(&base, "../etc/passwd").is_none());
        assert!(resolve_note_path(&base, "/etc/passwd").is_none());
        assert!(resolve_note_path(&base, "notes/foo\0.md").is_none());
    }

    #[test]
    fn security_regression_resolve_rejects_windows_absolute_forms() {
        // A `.note-metadata.json` can arrive from another machine or another
        // tool. On Windows `Path::join` treats these as absolute and replaces
        // the Forge prefix outright, so the migration would rewrite a file
        // outside the Forge.
        let base = PathBuf::from("/tmp/forge");
        assert!(resolve_note_path(&base, r"C:\Windows\system.ini").is_none());
        assert!(resolve_note_path(&base, "C:/Windows/system.ini").is_none());
        assert!(resolve_note_path(&base, r"\\server\share\note.md").is_none());
        assert!(resolve_note_path(&base, r"notes\sub\foo.md").is_none());
        assert!(resolve_note_path(&base, "").is_none());
    }

    #[test]
    fn resolve_accepts_normal_paths() {
        let base = PathBuf::from("/tmp/forge");
        assert_eq!(
            resolve_note_path(&base, "notes/foo.md"),
            Some(base.join("notes/foo.md"))
        );
        assert_eq!(
            resolve_note_path(&base, "daily/2024-01-01.md"),
            Some(base.join("daily/2024-01-01.md"))
        );
    }

    #[test]
    fn adopts_stray_root_layout_and_preserves_files() {
        let root = temp_root("adopt-strays");
        fs::create_dir_all(root.join("daily")).unwrap();
        fs::create_dir_all(root.join("notes")).unwrap();
        fs::create_dir_all(root.join("templates")).unwrap();
        fs::write(root.join("daily/2026-07-31.md"), "daily").unwrap();
        fs::write(root.join("notes/idea.md"), "idea").unwrap();
        fs::write(root.join(".note-metadata.json"), "{}").unwrap();

        assert_eq!(adopt_stray_root_layout_at(&root, "Default"), Ok(true));
        assert_eq!(
            fs::read_to_string(root.join("Default/daily/2026-07-31.md")).unwrap(),
            "daily"
        );
        assert_eq!(
            fs::read_to_string(root.join("Default/notes/idea.md")).unwrap(),
            "idea"
        );
        assert!(root.join("Default/templates").is_dir());
        assert!(root.join("Default/.note-metadata.json").is_file());
        assert!(!root.join("daily").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn existing_active_forge_leaves_strays_untouched() {
        let root = temp_root("adopt-existing");
        fs::create_dir_all(root.join("Default")).unwrap();
        fs::create_dir_all(root.join("daily")).unwrap();
        fs::write(root.join("daily/keep.md"), "keep").unwrap();

        assert_eq!(adopt_stray_root_layout_at(&root, "Default"), Ok(false));
        assert_eq!(
            fs::read_to_string(root.join("daily/keep.md")).unwrap(),
            "keep"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn adoption_leaves_sibling_forges_untouched() {
        let root = temp_root("adopt-sibling");
        fs::create_dir_all(root.join("daily")).unwrap();
        fs::create_dir_all(root.join("Work/notes")).unwrap();
        fs::write(root.join("Work/notes/project.md"), "project").unwrap();

        assert_eq!(adopt_stray_root_layout_at(&root, "Default"), Ok(true));
        assert_eq!(
            fs::read_to_string(root.join("Work/notes/project.md")).unwrap(),
            "project"
        );
        assert!(root.join("Work").is_dir());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn adoption_is_idempotent() {
        let root = temp_root("adopt-idempotent");
        fs::create_dir_all(root.join("weekly")).unwrap();

        assert_eq!(adopt_stray_root_layout_at(&root, "Default"), Ok(true));
        assert_eq!(adopt_stray_root_layout_at(&root, "Default"), Ok(false));

        let _ = fs::remove_dir_all(&root);
    }
}
