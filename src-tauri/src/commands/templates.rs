//! Built-in and user template CRUD plus note creation from templates.
//!
//! Built-in templates are immutable defaults; user templates live as JSON in
//! the active Forge. Template ids and target note paths are validated before
//! access, variable expansion happens at application time, and created notes use
//! the same daily/weekly/standalone addressing rules as ordinary note commands.

use std::fs;
use std::path::{Path, PathBuf};

use crate::paths::{
    ensure_templates_dir, get_daily_dir, get_standalone_dir, get_templates_dir, get_weekly_dir,
};
use crate::templates_data::{
    dated_note_day, generate_template_id, get_default_templates, replace_template_variables,
    replace_template_variables_on,
};
use crate::types::{SaveTemplateInput, Template};
use crate::validation::{
    is_linkable_note_name, is_safe_existing_filename, is_safe_existing_note_path, is_safe_filename,
    validate_path_within_base,
};

fn validated_existing_template_path(templates_dir: &Path, id: &str) -> Result<PathBuf, String> {
    if !is_safe_existing_filename(id) || generate_template_id(id) != id {
        return Err("Invalid template id".to_string());
    }
    let path = templates_dir.join(format!("{}.json", id));
    validate_path_within_base(&path, templates_dir)
        .map_err(|_| "Invalid template id".to_string())?;
    Ok(path)
}

fn validated_new_template_path(templates_dir: &Path, id: &str) -> Result<PathBuf, String> {
    if !is_safe_filename(id) || generate_template_id(id) != id {
        return Err("Invalid template name".to_string());
    }
    let path = templates_dir.join(format!("{}.json", id));
    validate_path_within_base(&path, templates_dir)
        .map_err(|_| "Invalid template name".to_string())?;
    Ok(path)
}

#[tauri::command]
pub(crate) fn list_templates() -> Result<Vec<Template>, String> {
    let mut templates = get_default_templates();

    let templates_dir = get_templates_dir()?;
    if templates_dir.exists() {
        if let Ok(entries) = fs::read_dir(&templates_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().is_some_and(|ext| ext == "json") {
                    if let Ok(content) = fs::read_to_string(&path) {
                        if let Ok(template) = serde_json::from_str::<Template>(&content) {
                            templates.push(template);
                        }
                    }
                }
            }
        }
    }

    Ok(templates)
}

#[tauri::command]
pub(crate) fn get_template(id: String) -> Result<Template, String> {
    let defaults = get_default_templates();
    if let Some(template) = defaults.into_iter().find(|t| t.id == id) {
        return Ok(template);
    }

    ensure_templates_dir()?;
    let templates_dir = get_templates_dir()?;
    let template_path = validated_existing_template_path(&templates_dir, &id)?;

    if template_path.exists() {
        let content = fs::read_to_string(&template_path).map_err(|e| e.to_string())?;
        let template: Template = serde_json::from_str(&content).map_err(|e| e.to_string())?;
        return Ok(template);
    }

    Err(format!("Template '{}' not found", id))
}

#[tauri::command]
pub(crate) fn save_template(input: SaveTemplateInput) -> Result<Template, String> {
    ensure_templates_dir()?;

    let id = generate_template_id(&input.name);
    let templates_dir = get_templates_dir()?;
    let template_path = validated_new_template_path(&templates_dir, &id)?;

    if template_path.exists() {
        return Err(format!(
            "A template with the name '{}' already exists",
            input.name
        ));
    }

    let defaults = get_default_templates();
    if defaults.iter().any(|t| t.id == id) {
        return Err("Cannot overwrite a default template".to_string());
    }

    let template = Template {
        id: id.clone(),
        name: input.name,
        description: input.description,
        icon: input.icon,
        is_default: false,
        content: input.content,
    };

    let json = serde_json::to_string_pretty(&template).map_err(|e| e.to_string())?;
    crate::note_file_access::write(&template_path, |coordinated| {
        crate::persist::write_atomic(coordinated, json.as_bytes(), Some(0o600))
    })?;

    Ok(template)
}

#[tauri::command]
pub(crate) fn update_template(id: String, input: SaveTemplateInput) -> Result<Template, String> {
    let defaults = get_default_templates();
    if defaults.iter().any(|t| t.id == id) {
        return Err("Cannot modify a default template".to_string());
    }

    ensure_templates_dir()?;
    let templates_dir = get_templates_dir()?;
    let template_path = validated_existing_template_path(&templates_dir, &id)?;

    if !template_path.exists() {
        return Err(format!("Template '{}' not found", id));
    }

    let template = Template {
        id: id.clone(),
        name: input.name,
        description: input.description,
        icon: input.icon,
        is_default: false,
        content: input.content,
    };

    let json = serde_json::to_string_pretty(&template).map_err(|e| e.to_string())?;
    crate::note_file_access::write(&template_path, |coordinated| {
        crate::persist::write_atomic(coordinated, json.as_bytes(), Some(0o600))
    })?;

    Ok(template)
}

#[tauri::command]
pub(crate) fn delete_template(id: String) -> Result<(), String> {
    let defaults = get_default_templates();
    if defaults.iter().any(|t| t.id == id) {
        return Err("Cannot delete a default template".to_string());
    }

    ensure_templates_dir()?;
    let templates_dir = get_templates_dir()?;
    let template_path = validated_existing_template_path(&templates_dir, &id)?;

    if template_path.exists() {
        fs::remove_file(&template_path).map_err(|e| e.to_string())?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_from_a_template_takes_no_bracketed_name() {
        assert!(is_valid_template_note_name("Plan.md", false));
        assert!(is_valid_template_note_name("Drafts [old]/Plan.md", false));
        assert!(!is_valid_template_note_name("Plan [v2].md", false));
        assert!(!is_valid_template_note_name("Drafts/Plan ]v2.md", false));
        assert!(!is_valid_template_note_name("a/b.md", true));
        assert!(is_valid_template_note_name("2026-09-23.md", true));
    }

    #[test]
    fn template_crud_path_validation_rejects_traversal_and_accepts_generated_ids() {
        let templates_dir = std::env::temp_dir().join(format!(
            "moldavite-templates-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&templates_dir).unwrap();

        for malicious in [
            "../../../../foo",
            "/tmp/foo",
            "",
            "My Template",
            "not--a-slug",
        ] {
            assert!(validated_existing_template_path(&templates_dir, malicious).is_err());
        }

        let id = generate_template_id("My Template");
        let path = validated_existing_template_path(&templates_dir, &id).unwrap();
        assert_eq!(id, "my-template");
        assert_eq!(path, templates_dir.join("my-template.json"));

        assert_eq!(
            validated_existing_template_path(&templates_dir, "nul").unwrap(),
            templates_dir.join("nul.json")
        );
        assert_eq!(
            validated_new_template_path(&templates_dir, "nul"),
            Err("Invalid template name".to_string())
        );

        let _ = fs::remove_dir_all(templates_dir);
    }

    #[test]
    fn a_template_note_never_takes_a_locked_note_s_name() {
        let dir = std::env::temp_dir().join(format!(
            "moldavite-template-locked-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("secret.md.locked"), "ciphertext").unwrap();

        let error = template_note_destination(&dir, "secret.md").unwrap_err();

        assert_eq!(error, "A note with this name already exists");
        assert!(!dir.join("secret.md").exists());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn a_template_note_never_takes_the_name_of_a_note_still_in_icloud() {
        let root = std::env::temp_dir().join(format!(
            "moldavite-template-remote-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let daily = root.join("daily");
        fs::create_dir_all(&daily).unwrap();
        let _snapshot = crate::cloud_forge::test_snapshot::install(&root, &["daily/2026-09-20.md"]);

        let error = template_note_destination(&daily, "2026-09-20.md").unwrap_err();

        assert_eq!(error, "A note with this name already exists");
        assert!(template_note_destination(&daily, "2026-09-21.md").is_ok());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_standalone_template_note_steps_past_a_taken_name() {
        let dir = std::env::temp_dir().join(format!(
            "moldavite-template-unique-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(dir.join("Work")).unwrap();
        fs::write(dir.join("Plan.md"), "mine").unwrap();
        fs::write(dir.join("Work/Plan.md.locked"), "ciphertext").unwrap();

        assert_eq!(unique_standalone_name(&dir, "Plan.md"), "Plan (2).md");
        assert_eq!(
            unique_standalone_name(&dir, "Work/Plan.md"),
            "Work/Plan (2).md"
        );
        assert_eq!(unique_standalone_name(&dir, "Fresh.md"), "Fresh.md");

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn finding_2_a_template_note_never_replaces_a_note_that_appears_first() {
        let dir = std::env::temp_dir().join(format!(
            "moldavite-template-race-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let notes = dir.join("notes");
        let daily = dir.join("daily");
        fs::create_dir_all(&notes).unwrap();
        fs::create_dir_all(&daily).unwrap();
        let appear: fn(&Path) = |path| fs::write(path, "theirs").unwrap();

        crate::commands::notes::BEFORE_NEW_NOTE.set(Some(appear));
        let name = create_template_note_in(&notes, "Plan.md", "template", false).unwrap();
        assert_eq!(fs::read_to_string(notes.join("Plan.md")).unwrap(), "theirs");
        assert_eq!(name, "Plan (2).md");
        assert_eq!(fs::read_to_string(notes.join(&name)).unwrap(), "template");

        crate::commands::notes::BEFORE_NEW_NOTE.set(Some(appear));
        assert!(create_template_note_in(&daily, "2026-01-01.md", "template", true).is_err());
        assert_eq!(
            fs::read_to_string(daily.join("2026-01-01.md")).unwrap(),
            "theirs"
        );
        crate::commands::notes::BEFORE_NEW_NOTE.set(None);

        let _ = fs::remove_dir_all(dir);
    }
}

#[tauri::command]
pub(crate) fn apply_template(template_id: String) -> Result<String, String> {
    let template = get_template(template_id)?;
    let content = replace_template_variables(template.content);
    Ok(content)
}

/// Resolve where a template-created note lands, refusing a name already in use.
fn template_note_destination(dir: &Path, filename: &str) -> Result<PathBuf, String> {
    let path = dir.join(filename);
    let parent = path
        .parent()
        .ok_or_else(|| "Invalid note path".to_string())?;
    if !parent.is_dir() {
        return Err("Destination folder does not exist".to_string());
    }
    validate_path_within_base(&path, dir).map_err(|_| "Invalid note path".to_string())?;
    // A locked note is absent under its plaintext name, and a note still in
    // iCloud is not on disk at all; either would be shadowed by the new note.
    let leaf = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| "Invalid note path".to_string())?;
    if crate::persist::name_is_taken(parent, leaf) {
        return Err("A note with this name already exists".to_string());
    }
    Ok(path)
}

/// Daily/weekly notes are bare filenames; standalone notes may include a
/// folder path. Both forms must be traversal-safe, and the note is new.
fn is_valid_template_note_name(filename: &str, dated: bool) -> bool {
    let (parent, leaf) = match filename.rsplit_once('/') {
        Some((parent, leaf)) if !dated => (Some(parent), leaf),
        _ => (None, filename),
    };
    parent.is_none_or(is_safe_existing_note_path)
        && crate::validation::is_plaintext_note_ref(leaf)
        && is_safe_filename(leaf)
        && is_linkable_note_name(leaf)
}

#[tauri::command]
pub(crate) fn create_note_from_template(
    filename: String,
    template_id: String,
    is_daily: bool,
    is_weekly: Option<bool>,
) -> Result<String, String> {
    let is_weekly = is_weekly.unwrap_or(false);
    if !is_valid_template_note_name(&filename, is_daily || is_weekly) {
        return Err("Invalid filename".to_string());
    }

    let dir = if is_daily {
        get_daily_dir()?
    } else if is_weekly {
        get_weekly_dir()?
    } else {
        get_standalone_dir()?
    };

    // Weekly notes are created lazily, so the directory may not exist yet.
    if is_weekly && !dir.exists() {
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    }

    let template = get_template(template_id)?;
    let day = dated_note_day(&filename, is_daily, is_weekly);
    let content = replace_template_variables_on(template.content, day);

    let filename = create_template_note_in(&dir, &filename, &content, is_daily || is_weekly)?;
    crate::activity_log::record(
        crate::activity_log::Action::Created,
        &crate::semantic::note_rel_path(&filename, is_daily, is_weekly),
    );

    Ok(filename)
}

/// Write `content` as the new note `filename` under `dir`. A dated note's name
/// is its date, so a taken one stays a refusal; a standalone note steps to the
/// next free name. Returns the name used.
fn create_template_note_in(
    dir: &Path,
    filename: &str,
    content: &str,
    dated: bool,
) -> Result<String, String> {
    let filename = if dated {
        filename.to_string()
    } else {
        unique_standalone_name(dir, filename)
    };
    let path = template_note_destination(dir, &filename)?;
    let (parent, leaf) = path
        .parent()
        .zip(path.file_name().and_then(|leaf| leaf.to_str()))
        .ok_or_else(|| "Invalid note path".to_string())?;
    let leaf = crate::commands::notes::create_note_exclusively(
        dir,
        parent,
        leaf,
        content.as_bytes(),
        !dated,
    )?
    .ok_or_else(|| "A note with this name already exists".to_string())?;
    Ok(match filename.rsplit_once('/') {
        Some((folder, _)) => format!("{folder}/{leaf}"),
        None => leaf,
    })
}

fn unique_standalone_name(dir: &Path, filename: &str) -> String {
    let (folder, leaf) = match filename.rsplit_once('/') {
        Some((folder, leaf)) => (Some(folder), leaf),
        None => (None, filename),
    };
    let parent = folder.map_or_else(|| dir.to_path_buf(), |folder| dir.join(folder));
    if !crate::persist::name_is_taken(&parent, leaf) {
        return filename.to_string();
    }
    let stem = leaf.strip_suffix(".md").unwrap_or(leaf);
    let leaf = crate::persist::generate_unique_filename(&parent, stem, "md");
    match folder {
        Some(folder) => format!("{folder}/{leaf}"),
        None => leaf,
    }
}
