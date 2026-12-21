//! Colors of named notes, so an outside change refreshes the color cache
//! without reading every note in the Forge.

use std::collections::HashMap;
use std::path::Path;

/// Each call runs synchronously; the frontend sends larger sets in batches.
const MAX_PATHS: usize = 200;

/// `None` for a note that is gone or has no color. A note whose contents are
/// still in iCloud, or that is not a regular file, is left out rather than
/// read, so its cached color stays.
#[tauri::command]
pub(crate) fn get_note_colors(
    paths: Vec<String>,
) -> Result<HashMap<String, Option<String>>, String> {
    let root = crate::paths::get_notes_dir()?;
    note_colors_in(&root, &paths)
}

fn note_colors_in(
    root: &Path,
    paths: &[String],
) -> Result<HashMap<String, Option<String>>, String> {
    if paths.len() > MAX_PATHS {
        return Err(format!("At most {MAX_PATHS} notes per request"));
    }
    Ok(paths
        .iter()
        .filter_map(|rel| {
            let (category, relative) = rel.split_once('/')?;
            if !matches!(category, "daily" | "weekly" | "notes")
                || !relative.ends_with(".md")
                || !crate::validation::is_safe_existing_note_path(relative)
            {
                return None;
            }
            let path = root.join(category).join(relative);
            let metadata = match std::fs::symlink_metadata(&path) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Some((rel.clone(), None));
                }
                Err(_) => return None,
                Ok(metadata) => metadata,
            };
            if !metadata.is_file()
                || crate::validation::validate_path_within_base(&path, root).is_err()
                || !crate::cloud_forge::has_local_bytes(&path)
            {
                return None;
            }
            let raw = std::fs::read_to_string(&path).ok()?;
            Some((rel.clone(), crate::frontmatter::parse_note(&raw).color))
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_over_the_batch_limit_is_refused_rather_than_cut_short() {
        let root = std::env::temp_dir().join("moldavite-note-colors-limit");
        let paths: Vec<String> = (0..=MAX_PATHS).map(|n| format!("notes/n{n}.md")).collect();
        assert!(note_colors_in(&root, &paths).is_err());
        assert_eq!(
            note_colors_in(&root, &paths[..MAX_PATHS]).map(|colors| colors.len()),
            Ok(MAX_PATHS)
        );
    }

    #[test]
    fn reads_only_the_named_notes_and_reports_the_ones_that_are_gone() {
        let root = std::env::temp_dir().join(format!(
            "moldavite-note-colors-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(root.join("notes/Folder")).unwrap();
        std::fs::create_dir_all(root.join("daily")).unwrap();
        std::fs::write(
            root.join("notes/Folder/a.md"),
            "---\ncolor: blue\n---\nbody",
        )
        .unwrap();
        std::fs::write(root.join("daily/2026-09-01.md"), "no color").unwrap();
        std::fs::write(root.join("notes/other.md"), "---\ncolor: red\n---\n").unwrap();
        #[cfg(unix)]
        {
            let outside = root.with_extension("outside.md");
            std::fs::write(&outside, "---\ncolor: green\n---\n").unwrap();
            std::os::unix::fs::symlink(&outside, root.join("notes/link.md")).unwrap();
        }

        let paths: Vec<String> = [
            "notes/Folder/a.md",
            "daily/2026-09-01.md",
            "notes/gone.md",
            "notes/link.md",
            "notes/../outside.md",
            "templates/t.json",
            "notes/Folder",
        ]
        .iter()
        .map(|path| path.to_string())
        .collect();
        let colors = note_colors_in(&root, &paths).unwrap();

        let mut expected = HashMap::from([
            ("notes/Folder/a.md".to_string(), Some("blue".to_string())),
            ("daily/2026-09-01.md".to_string(), None),
            ("notes/gone.md".to_string(), None),
        ]);
        if !cfg!(unix) {
            expected.insert("notes/link.md".to_string(), None);
        }
        assert_eq!(colors, expected);
        let _ = std::fs::remove_file(root.with_extension("outside.md"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
