//! Cross-domain commands for directory setup, Forge rescans, note colors, and media writes.
//!
//! Color updates preserve unknown frontmatter, image and binary names are bare
//! validated components, and all note-adjacent writes preserve restrictive
//! permissions. Forge rescans coordinate the watcher and indexes rather than
//! exposing raw filesystem refresh logic to the frontend.

use chrono::Local;
use std::fs;
use std::path::{Path, PathBuf};

use crate::forge_watcher::RecentWrites;
use crate::frontmatter;
use crate::paths::{
    get_daily_dir, get_images_dir, get_notes_dir, get_standalone_dir, get_weekly_dir,
};
use crate::validation::{is_safe_filename, is_safe_note_path};
use std::sync::Arc;
use tauri::State;
use walkdir::WalkDir;

/// Public help destinations only. The shell plugin's JS command uses its
/// desktop opener even on iOS; its Rust method dispatches to UIApplication.
#[cfg(mobile)]
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum SupportPage {
    Privacy,
    Support,
}

#[cfg(mobile)]
#[tauri::command]
pub(crate) async fn open_support_page(
    app: tauri::AppHandle,
    page: SupportPage,
) -> Result<(), String> {
    let url = match page {
        SupportPage::Privacy => "https://moldavite.dev/privacy",
        SupportPage::Support => "https://github.com/mauropereiira/Moldavite/issues",
    };
    open_external_link(app, url.to_string()).await
}

#[cfg(any(mobile, test))]
fn validate_external_link(url: &str) -> Result<(), String> {
    let parsed = tauri::Url::parse(url).map_err(|_| "Invalid link".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https" | "mailto") {
        return Err("Unsupported link scheme".to_string());
    }
    Ok(())
}

/// Open a tapped note link through the mobile system handler. Validate here
/// too, since note content and webview command arguments are untrusted.
#[cfg(mobile)]
#[tauri::command]
pub(crate) async fn open_external_link(app: tauri::AppHandle, url: String) -> Result<(), String> {
    use tauri_plugin_shell::ShellExt;
    validate_external_link(&url)?;
    tauri::async_runtime::spawn_blocking(move || {
        #[allow(deprecated)]
        app.shell().open(url, None).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub(crate) fn ensure_directories() -> Result<(), String> {
    let notes_dir = get_notes_dir()?;
    let daily_dir = get_daily_dir()?;
    let standalone_dir = get_standalone_dir()?;
    let weekly_dir = get_weekly_dir()?;
    ensure_directories_in(
        &[&notes_dir, &daily_dir, &standalone_dir, &weekly_dir],
        crate::folder_forges::is_active(),
    )
}

fn ensure_directories_in(dirs: &[&Path], external: bool) -> Result<(), String> {
    for dir in dirs {
        crate::paths::create_forge_dir_all(dir, external).map_err(|e| {
            let name = dir.file_name().unwrap_or_default().to_string_lossy();
            format!("Cannot create the Forge's {name} folder: {e}")
        })?;
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn get_notes_directory() -> Result<String, String> {
    let dir = get_notes_dir()?;
    let folder = crate::commands::forges::active_folder_forge()?;
    Ok(forge_location_for_webview(&dir, folder.as_deref()))
}

/// Where the open Forge is, as the webview may see it: a folder Forge by its
/// id, since where a folder from Files sits on this device names the person's
/// provider and folders. The webview needs no more: its images load by name.
fn forge_location_for_webview(dir: &Path, folder_forge: Option<&str>) -> String {
    match folder_forge {
        Some(id) => id.to_string(),
        None => dir.to_string_lossy().into_owned(),
    }
}

/// A saved image as the webview may see it, by the same rule.
fn saved_image_for_webview(path: &Path, folder_forge: bool) -> String {
    match path.file_name().filter(|_| folder_forge) {
        Some(name) => format!("images/{}", name.to_string_lossy()),
        None => path.to_string_lossy().into_owned(),
    }
}

/// Force a re-scan of the Forge directory: rebuilds the in-memory backlinks
/// index from disk so any externally-added notes show up. The frontend is
/// expected to call `list_notes` afterward to refresh its own state.
#[tauri::command]
pub(crate) fn rescan_forge(
    index: State<'_, std::sync::Arc<crate::backlinks_index::BacklinksIndex>>,
) -> Result<(), String> {
    index.rebuild_from_disk();
    Ok(())
}

/// What [`reconcile_forge_indexes`] did, for logs and measurements.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct IndexReconcile {
    checked: usize,
    reindexed: usize,
    removed: usize,
    backlinks_ms: u64,
    search_ms: u64,
}

/// Catch the backlinks and keyword indexes up with changes nothing watched:
/// on a phone, a local Forge edited by another app while Moldavite was in the
/// background. Only notes whose `(mtime, size)` moved are read, and it runs off
/// the main thread. `None` when the backlinks index was not built yet or a
/// Forge switch overtook the pass; that switch reconciles the new Forge itself.
#[tauri::command]
pub(crate) async fn reconcile_forge_indexes(
    index: State<'_, std::sync::Arc<crate::backlinks_index::BacklinksIndex>>,
) -> Result<Option<IndexReconcile>, String> {
    let index = index.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let started = std::time::Instant::now();
        let report = index.reconcile_with_disk()?;
        let backlinks_ms = started.elapsed().as_millis() as u64;
        let started = std::time::Instant::now();
        if let Err(error) = crate::search_index::reconcile(&report.root) {
            log::warn!("[index] keyword reconcile failed: {error}");
        }
        let search_ms = started.elapsed().as_millis() as u64;
        let stale: Vec<String> = report
            .reindexed
            .iter()
            .chain(&report.removed)
            .cloned()
            .collect();
        let result = IndexReconcile {
            checked: report.checked,
            reindexed: report.reindexed.len(),
            removed: report.removed.len(),
            backlinks_ms,
            search_ms,
        };
        if !stale.is_empty() {
            crate::semantic::service().notes_changed_in(stale, report.root);
        }
        log::info!(
            "[index] reconciled {} notes ({} re-read, {} removed): backlinks {} ms, search {} ms",
            result.checked,
            result.reindexed,
            result.removed,
            result.backlinks_ms,
            result.search_ms
        );
        Some(result)
    })
    .await
    .map_err(|error| error.to_string())
}

/// Open the Forge directory in the system file browser.
#[tauri::command]
#[cfg(desktop)]
pub(crate) fn open_forge_in_finder() -> Result<(), String> {
    let dir = get_notes_dir()?;
    if !dir.exists() {
        return Err("Forge directory does not exist".to_string());
    }

    forge_opener(std::env::consts::OS, &dir)?
        .spawn()
        .map_err(|e| format!("Failed to open the Forge directory: {e}"))?;
    Ok(())
}

#[cfg(desktop)]
fn forge_opener(os: &str, dir: &Path) -> Result<std::process::Command, String> {
    let program = match os {
        "macos" => "open",
        "windows" => "explorer.exe",
        "linux" => "xdg-open",
        _ => {
            return Err("Opening the Forge directory is not supported on this platform".to_string())
        }
    };
    let mut command = std::process::Command::new(program);
    command.arg(dir);
    Ok(command)
}

fn resolve_note_path_from(root: &Path, note_path: &str) -> Option<PathBuf> {
    let (category, relative) = note_path.split_once('/')?;
    if !matches!(category, "daily" | "weekly" | "notes")
        || !is_safe_note_path(relative)
        || !crate::validation::is_plaintext_note_ref(relative)
    {
        return None;
    }
    Some(root.join(category).join(relative))
}

/// Get the color ID for a specific note (reads from YAML frontmatter).
#[tauri::command]
pub(crate) fn get_note_color(note_path: String) -> Result<Option<String>, String> {
    let root = get_notes_dir()?;
    let Some(abs) = resolve_note_path_from(&root, &note_path) else {
        return Ok(None);
    };
    crate::validation::validate_path_within_base(&abs, &root).map_err(|_| "Invalid note path")?;
    if !abs.exists() {
        return Ok(None);
    }
    let raw = fs::read_to_string(&abs).map_err(|error| error.to_string())?;
    Ok(frontmatter::parse_note(&raw).color)
}

/// Set the color ID for a specific note by updating its YAML frontmatter.
#[tauri::command]
pub(crate) fn set_note_color(
    note_path: String,
    color_id: Option<String>,
    recent: State<'_, Arc<RecentWrites>>,
) -> Result<(), String> {
    let (category, relative) = note_path
        .split_once('/')
        .ok_or_else(|| "Invalid note path".to_string())?;
    if crate::validation::has_locked_suffix(relative) {
        return Err("Cannot set color on locked note".to_string());
    }
    if !matches!(category, "daily" | "weekly" | "notes")
        || !crate::validation::is_safe_existing_note_path(relative)
        || !crate::validation::is_plaintext_note_ref(relative)
    {
        return Err("Invalid note path".to_string());
    }
    let notes_dir = get_notes_dir()?;
    let abs = notes_dir.join(category).join(relative);
    crate::validation::validate_path_within_base(&abs, &notes_dir)
        .map_err(|_| "Invalid note path".to_string())?;

    // Locked notes can't carry frontmatter (they're encrypted blobs).
    if abs
        .file_name()
        .and_then(|f| f.to_str())
        .is_some_and(|n| n.ends_with(".md.locked"))
    {
        return Err("Cannot set color on locked note".to_string());
    }
    let mut locked_name = abs.as_os_str().to_os_string();
    locked_name.push(".locked");
    if PathBuf::from(locked_name).exists() {
        return Err("Cannot set color on locked note".to_string());
    }
    if !abs.is_file() {
        return Err("Note not found".to_string());
    }

    crate::validation::validate_path_within_base(&abs, &notes_dir)
        .map_err(|_| "Invalid note path".to_string())?;
    if let Some(written) = set_note_color_at(&abs, color_id.as_deref())? {
        let body = frontmatter::parse_note(&written).body;
        recent.record(&abs, &crate::commands::notes::sha256_hex(&body));
    }
    Ok(())
}

/// Returns the rewritten file, or `None` when the color was already set.
fn set_note_color_at(path: &Path, color_id: Option<&str>) -> Result<Option<String>, String> {
    let new_color = color_id.filter(|c| !c.is_empty() && *c != "default");
    crate::commands::notes::rewrite_note_in_place(path, |existing| {
        let parsed = frontmatter::parse_note(existing);
        Some(frontmatter::serialize_note(
            new_color,
            &parsed.extra,
            &parsed.body,
        ))
    })
}

/// Walk the Forge tree and harvest every note color. Used for the initial
/// load on app start.
#[tauri::command]
pub(crate) fn get_all_note_colors() -> Result<std::collections::HashMap<String, String>, String> {
    let mut out: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let root = get_notes_dir()?;
    if !root.exists() {
        return Ok(out);
    }
    for sub in ["daily", "notes", "weekly"] {
        let dir = root.join(sub);
        if !dir.exists() {
            continue;
        }
        for entry in WalkDir::new(&dir)
            .follow_links(false)
            .into_iter()
            .filter_map(Result::ok)
        {
            let p = entry.path();
            if entry.file_name().to_string_lossy().starts_with('.') && entry.depth() > 0 {
                continue;
            }
            if !entry.file_type().is_file() {
                continue;
            }
            let name = match p.file_name().and_then(|n| n.to_str()) {
                Some(n) => n,
                None => continue,
            };
            // Don't try to parse encrypted blobs.
            if !name.ends_with(".md") {
                continue;
            }
            let Ok(rel) = p.strip_prefix(&root) else {
                continue;
            };
            let rel_str = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join("/");
            if crate::validation::validate_path_within_base(p, &root).is_err()
                || crate::cloud_forge::is_evicted(p)
            {
                continue;
            }
            if let Ok(raw) = fs::read_to_string(p) {
                if let Some(color) = frontmatter::parse_note(&raw).color {
                    out.insert(rel_str, color);
                }
            }
        }
    }
    Ok(out)
}

/// Write binary data to a file (used for PDF / plaintext export).
///
/// Hardened: the target's extension must match `extension` (defaulting to
/// "pdf" for back-compat with existing callers), its parent directory must
/// already exist (so we can canonicalize it), and that canonical parent must
/// not live inside a sensitive dotfile directory like ~/.ssh, ~/.config, or
/// ~/Library. This command is callable from any JS context, so the policy
/// can't rely on the file-save dialog to pick a "sane" path.
#[tauri::command]
#[cfg(desktop)]
pub(crate) fn write_binary_file(
    path: String,
    contents: Vec<u8>,
    extension: Option<String>,
) -> Result<(), String> {
    // Allow only a small explicit list of export targets. Adding here is
    // deliberate — `write_binary_file` is the only generic write helper, so
    // each accepted extension is opt-in.
    let ext = extension.as_deref().unwrap_or("pdf").to_lowercase();
    if !matches!(ext.as_str(), "pdf" | "txt") {
        return Err(format!("Unsupported export extension: {}", ext));
    }
    super::export_import::write_export(&path, &ext, &contents)
}

#[tauri::command]
pub(crate) fn save_image(data: String, filename: String) -> Result<String, String> {
    if !is_safe_filename(&filename) {
        return Err("Invalid filename".to_string());
    }

    let lower_filename = filename.to_lowercase();
    let valid_extensions = [".png", ".jpg", ".jpeg", ".gif", ".webp", ".svg"];
    if !valid_extensions
        .iter()
        .any(|ext| lower_filename.ends_with(ext))
    {
        return Err("Invalid image format".to_string());
    }

    let forge_root = get_notes_dir()?;
    let images_dir = get_images_dir()?;
    crate::validation::validate_path_within_base(&images_dir, &forge_root)
        .map_err(|_| "Invalid images directory".to_string())?;
    crate::paths::create_forge_dir_all(&images_dir, crate::folder_forges::is_active())
        .map_err(|e| format!("Failed to create images directory: {}", e))?;

    // Mix wall-clock readability with OS entropy so synced clients cannot
    // predict and pre-position the destination leaf.
    let timestamp = Local::now().format("%Y%m%d_%H%M%S_%3f").to_string();
    let random_suffix = rand::Rng::next_u64(&mut rand::rand_core::UnwrapErr(rand::rngs::SysRng));
    let extension = filename.rsplit('.').next().unwrap_or("png");
    let stem = filename.trim_end_matches(&format!(".{extension}"));
    let unique_filename = format!("{stem}_{timestamp}_{random_suffix:016x}.{extension}");

    let file_path = images_dir.join(&unique_filename);
    crate::validation::validate_path_within_base(&file_path, &forge_root)
        .map_err(|_| "Invalid image path".to_string())?;

    // Handle data URLs (e.g., "data:image/png;base64,...")
    let base64_data = if data.contains(",") {
        data.split(',').nth(1).unwrap_or(&data)
    } else {
        &data
    };

    use base64::{engine::general_purpose::STANDARD, Engine};
    let image_bytes = STANDARD
        .decode(base64_data)
        .map_err(|e| format!("Failed to decode image data: {}", e))?;

    crate::note_file_access::write(&file_path, |coordinated| {
        crate::persist::write_atomic(coordinated, &image_bytes, Some(0o600))
    })
    .map_err(|e| format!("Failed to write image data: {e}"))?;

    Ok(saved_image_for_webview(
        &file_path,
        crate::folder_forges::is_active(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_15_a_folder_forge_never_reports_where_it_is_on_this_device() {
        let dir = Path::new("/private/var/mobile/Library/CloudStorage/Provider/Client/Forge");
        assert_eq!(
            forge_location_for_webview(dir, Some("folder:0123456789abcdef/Forge")),
            "folder:0123456789abcdef/Forge"
        );
        assert_eq!(forge_location_for_webview(dir, None), dir.to_string_lossy());
        let image = dir.join("images/shot.png");
        assert_eq!(saved_image_for_webview(&image, true), "images/shot.png");
        assert_eq!(
            saved_image_for_webview(&image, false),
            image.to_string_lossy()
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_picked_folder_gets_its_missing_folders_but_keeps_its_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("moldavite-ensure-{}", rand::random::<u64>()));
        fs::create_dir_all(&root).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
        let notes = root.join("notes");
        let sibling = root.join("sibling");
        fs::create_dir_all(&sibling).unwrap();

        ensure_directories_in(&[&root, &notes], true).unwrap();

        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&root), 0o755);
        assert_eq!(mode(&notes), mode(&sibling));
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn finding_2_opening_a_forge_sets_modes_only_on_folders_it_creates() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let root = temp_dir("ensure-modes");
        let forge = root.join("Forge");
        let sibling = root.join("Sibling");
        fs::create_dir_all(&forge).unwrap();
        fs::create_dir_all(&sibling).unwrap();
        fs::set_permissions(&forge, fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(&sibling, fs::Permissions::from_mode(0o755)).unwrap();
        std::os::unix::fs::symlink(&sibling, forge.join("notes")).unwrap();

        let daily = forge.join("daily");
        ensure_directories_in(&[&forge, &daily, &forge.join("notes")], false).unwrap();

        assert_eq!(mode(&forge), 0o755, "an existing Forge keeps its mode");
        assert_eq!(
            mode(&sibling),
            0o755,
            "a linked folder's target is untouched"
        );
        assert_eq!(
            mode(&daily),
            0o700,
            "a folder the app creates is owner-only"
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn finding_2_a_legacy_color_sidecar_cannot_rewrite_through_a_link() {
        let root = temp_dir("sidecar-link");
        let forge = root.join("Forge");
        let outside = root.join("Outside");
        fs::create_dir_all(forge.join("notes")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("plan.md"), "outside").unwrap();
        fs::write(forge.join("notes/mine.md"), "mine").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, forge.join("notes/Linked")).unwrap();
        fs::write(
            forge.join(".note-metadata.json"),
            r#"{"colors":{"notes/Linked/plan.md":"red","notes/mine.md":"blue","images/x.md":"red"}}"#,
        )
        .unwrap();

        assert_eq!(
            crate::migration::migrate_metadata_to_frontmatter_in(&forge),
            Ok(1)
        );
        assert_eq!(
            fs::read_to_string(outside.join("plan.md")).unwrap(),
            "outside"
        );
        assert!(fs::read_to_string(forge.join("notes/mine.md"))
            .unwrap()
            .contains("blue"));
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn finding_2_trash_metadata_is_never_written_through_a_link() {
        let root = temp_dir("trash-link");
        let forge = root.join("Forge");
        let outside = root.join("Outside");
        fs::create_dir_all(&forge).unwrap();
        fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, forge.join(".trash")).unwrap();
        assert!(crate::paths::trusted_trash_metadata_path_in(&forge).is_err());
        fs::remove_file(forge.join(".trash")).unwrap();
        fs::create_dir_all(forge.join(".trash")).unwrap();
        std::os::unix::fs::symlink(outside.join("m.json"), forge.join(".trash/metadata.json"))
            .unwrap();
        assert!(crate::paths::trusted_trash_metadata_path_in(&forge).is_err());
        fs::remove_file(forge.join(".trash/metadata.json")).unwrap();
        assert_eq!(
            crate::paths::trusted_trash_metadata_path_in(&forge),
            Ok(forge.join(".trash/metadata.json"))
        );
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn linux_opens_the_forge_as_one_argument() {
        let dir = Path::new("/home/me/My Forge");
        let command = forge_opener("linux", dir).unwrap();
        assert_eq!(command.get_program(), "xdg-open");
        assert_eq!(command.get_args().collect::<Vec<_>>(), [dir.as_os_str()]);
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "moldavite-misc-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn regression_a_color_change_never_wipes_a_note_it_cannot_read() {
        let dir = temp_dir("color-unreadable");
        let path = dir.join("note.md");
        let not_utf8 = [0xff, 0xfe, b'b', b'o', b'd', b'y'];
        fs::write(&path, not_utf8).unwrap();

        let error = set_note_color_at(&path, Some("blue")).unwrap_err();

        assert!(error.contains("Cannot read the existing note"), "{error}");
        assert_eq!(fs::read(&path).unwrap(), not_utf8);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_color_change_keeps_the_body_and_unknown_frontmatter() {
        let dir = temp_dir("color-keeps");
        let path = dir.join("note.md");
        fs::write(&path, "---\ncustom: kept\n---\nthe body\n").unwrap();

        set_note_color_at(&path, Some("blue")).unwrap();
        let parsed = frontmatter::parse_note(&fs::read_to_string(&path).unwrap());
        assert_eq!(parsed.color.as_deref(), Some("blue"));
        assert!(parsed.extra.contains_key("custom"));
        assert_eq!(parsed.body, "the body\n");

        set_note_color_at(&path, Some("default")).unwrap();
        let parsed = frontmatter::parse_note(&fs::read_to_string(&path).unwrap());
        assert_eq!(parsed.color, None);
        assert_eq!(parsed.body, "the body\n");
        assert_eq!(set_note_color_at(&path, None).unwrap(), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn external_links_only_allow_web_and_mail_handlers() {
        for url in [
            "https://example.com/a?b=c#d",
            "http://example.com",
            "mailto:hello@example.com",
        ] {
            assert!(validate_external_link(url).is_ok(), "{url}");
        }
        for url in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "moldavite://today",
            "tel:+15551234567",
            "relative/path",
            "https://",
        ] {
            assert!(validate_external_link(url).is_err(), "{url}");
        }
    }

    #[test]
    fn resolve_note_path_rejects_internal_trees_and_accepts_note_categories() {
        let root = Path::new("/forge");
        for malicious in [
            ".trash/metadata.json",
            ".plugins/evil/plugin.js",
            "templates/template.json",
            "notes/.hidden.md",
            "notes/Projects/.hidden/note.md",
        ] {
            assert!(resolve_note_path_from(root, malicious).is_none());
        }

        assert_eq!(
            resolve_note_path_from(root, "daily/2026-07-26.md"),
            Some(root.join("daily/2026-07-26.md"))
        );
        assert_eq!(
            resolve_note_path_from(root, "weekly/2026-W30.md"),
            Some(root.join("weekly/2026-W30.md"))
        );
        assert_eq!(
            resolve_note_path_from(root, "notes/Projects/plan.md"),
            Some(root.join("notes/Projects/plan.md"))
        );
    }
}
