//! Wiki-link scanning, indexed backlink lookup, and create-from-link commands.
//!
//! Link resolution uses the shared slug contract in `wiki`; backlink queries
//! read the shared in-memory index, while note creation validates the resolved
//! filename before touching the standalone notes directory.

use std::path::Path;
use std::sync::Arc;

use tauri::State;

use crate::backlinks_index::BacklinksIndex;
use crate::paths::get_notes_dir;
use crate::types::{BacklinkInfo, WikiLink};
use crate::validation::is_safe_filename;
use crate::wiki::{note_exists, note_name_to_filename, parse_wiki_links};

#[tauri::command]
pub(crate) fn scan_note_links(content: String) -> Result<Vec<WikiLink>, String> {
    let link_names = parse_wiki_links(&content);
    let mut wiki_links = Vec::new();

    for name in link_names {
        let (exists, target) =
            note_exists(&name).map_err(|e| format!("Failed to check note existence: {}", e))?;

        wiki_links.push(WikiLink {
            text: name.clone(),
            target,
            exists,
        });
    }

    Ok(wiki_links)
}

/// Before the startup build finishes, a call waits for it; `lib.rs` runs this
/// command on the blocking pool so that wait never holds the main thread.
#[tauri::command]
pub(crate) fn get_backlinks(
    filename: String,
    index: State<'_, Arc<BacklinksIndex>>,
) -> Result<Vec<BacklinkInfo>, String> {
    Ok(index.query(&filename))
}

#[tauri::command]
pub(crate) fn create_note_from_link(
    note_name: String,
    index: State<'_, Arc<BacklinksIndex>>,
) -> Result<String, String> {
    let notes_dir = get_notes_dir()?;
    let (filename, initial_content) = create_note_from_link_at(&notes_dir, &note_name)?;
    index.update_note(&format!("notes/{filename}"), &initial_content);
    crate::activity_log::record(
        crate::activity_log::Action::Created,
        &format!("notes/{filename}"),
    );
    Ok(filename)
}

fn create_note_from_link_at(notes_dir: &Path, note_name: &str) -> Result<(String, String), String> {
    let filename = note_name_to_filename(note_name);
    // `note_name_to_filename` mirrors the frontend slug contract byte-for-
    // byte and must not change; validate its output instead so a Windows
    // reserved stem like `[[NUL]]` is rejected rather than written to disk.
    if !is_safe_filename(&filename) {
        return Err("Invalid filename".to_string());
    }
    let notes_path = crate::paths::category_dir(notes_dir, "notes")?;

    std::fs::create_dir_all(&notes_path)
        .map_err(|e| format!("Failed to create notes directory: {}", e))?;

    let initial_content = format!("# {}\n\n", note_name);
    // The link names this note, so a taken name is refused rather than
    // stepped past. A locked note or one still in iCloud counts as taken.
    crate::commands::notes::create_note_exclusively(
        &notes_path,
        &notes_path,
        &filename,
        initial_content.as_bytes(),
        false,
    )
    .map_err(|e| format!("Failed to create note: {}", e))?
    .ok_or_else(|| format!("Note '{}' already exists", filename))?;

    Ok((filename, initial_content))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_notes_dir(tag: &str) -> std::path::PathBuf {
        let base = std::env::temp_dir().join(format!(
            "moldavite-backlinks-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).unwrap();
        base
    }

    #[test]
    fn security_regression_create_note_from_link_rejects_windows_reserved_names() {
        let base = tmp_notes_dir("reserved-names");

        for name in ["NUL", "com1"] {
            let result = create_note_from_link_at(&base, name);
            assert!(result.is_err(), "{name} must be rejected");
        }
        assert!(!base.join("notes/nul.md").exists());
        assert!(!base.join("notes/com1.md").exists());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn create_note_from_link_never_shadows_a_locked_note() {
        // A locked note has no `.md` on disk, so a `[[link]]` to it reads as a
        // dead link. Following it must not write a plaintext note beside the
        // ciphertext — that pair can no longer be permanently unlocked.
        let base = tmp_notes_dir("locked-target");
        std::fs::create_dir_all(base.join("notes")).unwrap();
        std::fs::write(base.join("notes/meeting-notes.md.locked"), "ciphertext").unwrap();

        let error = create_note_from_link_at(&base, "Meeting Notes").unwrap_err();

        assert!(error.contains("already exists"), "{error}");
        assert!(!base.join("notes/meeting-notes.md").exists());
        assert_eq!(
            std::fs::read_to_string(base.join("notes/meeting-notes.md.locked")).unwrap(),
            "ciphertext"
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn create_note_from_link_never_shadows_a_note_still_in_icloud() {
        let base = tmp_notes_dir("remote-target");
        std::fs::create_dir_all(base.join("notes")).unwrap();
        let _snapshot =
            crate::cloud_forge::test_snapshot::install(&base, &["notes/meeting-notes.md"]);

        let error = create_note_from_link_at(&base, "Meeting Notes").unwrap_err();

        assert!(error.contains("already exists"), "{error}");
        assert!(!base.join("notes/meeting-notes.md").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn finding_2_a_link_never_replaces_a_note_that_appears_first() {
        let base = tmp_notes_dir("link-race");
        std::fs::create_dir_all(base.join("notes")).unwrap();
        crate::commands::notes::BEFORE_NEW_NOTE
            .set(Some(|path| std::fs::write(path, "theirs").unwrap()));

        let error = create_note_from_link_at(&base, "Fresh").unwrap_err();
        crate::commands::notes::BEFORE_NEW_NOTE.set(None);

        assert!(error.contains("already exists"), "{error}");
        assert_eq!(
            std::fs::read_to_string(base.join("notes/fresh.md")).unwrap(),
            "theirs"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn finding_2_a_link_never_creates_through_a_linked_notes_folder() {
        let base = tmp_notes_dir("linked-root");
        let other = base.join("Other/notes");
        std::fs::create_dir_all(&other).unwrap();
        let forge = base.join("Forge");
        std::fs::create_dir_all(&forge).unwrap();
        std::os::unix::fs::symlink(&other, forge.join("notes")).unwrap();

        assert!(create_note_from_link_at(&forge, "Fresh").is_err());
        assert!(std::fs::read_dir(&other).unwrap().next().is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn create_note_from_link_still_creates_ordinary_notes() {
        let base = tmp_notes_dir("ordinary-note");

        let (filename, content) = create_note_from_link_at(&base, "Meeting Notes").unwrap();
        assert_eq!(filename, "meeting-notes.md");
        assert!(content.starts_with("# Meeting Notes"));
        assert!(base.join("notes/meeting-notes.md").exists());

        let _ = std::fs::remove_dir_all(&base);
    }
}
