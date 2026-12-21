//! Canonical configuration and active-Forge path derivation.
//!
//! All domain paths descend from the persisted Forges root plus active Forge;
//! callers must not reconstruct these paths independently. Helpers only resolve
//! locations (or create their one owned directory) and do not validate untrusted
//! leaf names. Daily, weekly, standalone, images, trash, templates, and internal
//! metadata roots remain distinct.

use std::fs;
use std::path::{Path, PathBuf};

use crate::persist::try_read_config;

/// Resolve an OS directory lookup that can return `None` on an unusual
/// system, falling back to the home directory and finally the current
/// working directory rather than panicking on the app's first note
/// operation. The happy path (`primary` is `Some`) is unchanged.
fn os_dir_or_fallback(primary: Option<PathBuf>, label: &str) -> PathBuf {
    if let Some(dir) = primary {
        return dir;
    }
    log::error!("{label} unavailable from the OS; falling back to the home directory");
    if let Some(home) = dirs::home_dir() {
        return home;
    }
    log::error!("{label}: home directory also unavailable; falling back to the current directory");
    std::env::current_dir().unwrap_or_else(|error| {
        log::error!("{label}: current directory also unavailable ({error}); using \".\"");
        PathBuf::from(".")
    })
}

pub(crate) fn get_config_path() -> PathBuf {
    os_dir_or_fallback(dirs::config_dir(), "Config directory")
        .join("Moldavite")
        .join("config.json")
}

pub(crate) fn get_default_notes_dir() -> PathBuf {
    os_dir_or_fallback(dirs::document_dir(), "Documents directory").join("Moldavite")
}

/// Default name for the Forge that legacy single-Forge users get migrated
/// into on first launch after the multi-Forge update.
pub(crate) const DEFAULT_FORGE_NAME: &str = "Default";

/// Returns the parent directory that holds all Forges. Falls back to the
/// legacy `notes_directory.parent()` if `forges_root` is unset.
pub(crate) fn get_forges_root() -> Result<PathBuf, String> {
    // iOS moves the app's data container on every reinstall and update, so an
    // absolute path persisted last week names a directory that no longer
    // exists. There the root is always the current container's Documents.
    if cfg!(target_os = "ios") {
        return Ok(get_default_notes_dir());
    }
    Ok(forges_root_from(&try_read_config()?))
}

fn forges_root_from(config: &crate::types::AppConfig) -> PathBuf {
    if let Some(root) = config.forges_root.as_deref() {
        let p = PathBuf::from(root);
        if !p.as_os_str().is_empty() {
            return p;
        }
    }
    // Fallback: derive from legacy notes_directory parent.
    if let Some(legacy) = config.notes_directory.as_deref() {
        let p = PathBuf::from(legacy);
        if let Some(parent) = p.parent() {
            return parent.to_path_buf();
        }
    }
    os_dir_or_fallback(dirs::document_dir(), "Documents directory").join("Moldavite")
}

/// Returns the active Forge name (a directory under `forges_root`).
pub(crate) fn get_active_forge_name() -> Result<String, String> {
    Ok(active_forge_name_from(&try_read_config()?))
}

fn active_forge_name_from(config: &crate::types::AppConfig) -> String {
    if let Some(name) = config.active_forge.as_deref() {
        if !name.is_empty() {
            return name.to_string();
        }
    }
    // Fallback: pull the leaf name off legacy notes_directory.
    if let Some(legacy) = config.notes_directory.as_deref() {
        if let Some(name) = PathBuf::from(legacy)
            .file_name()
            .and_then(|n| n.to_str())
            .map(|s| s.to_string())
        {
            return name;
        }
    }
    DEFAULT_FORGE_NAME.to_string()
}

/// Never the app's own storage in place of a Forge that can't be reached: an
/// unavailable iCloud or folder Forge is an error.
pub(crate) fn get_notes_dir() -> Result<PathBuf, String> {
    let config = try_read_config()?;
    if config.active_synced_forge {
        return crate::cloud_forge::root();
    }
    if let Some(id) = crate::commands::forges::folder_forge_in(&config) {
        return crate::folder_forges::root_for(&id);
    }
    Ok(local_notes_dir_from(config))
}

/// [`get_notes_dir`] for a long job, with the folder session that directory
/// belongs to taken in the same step.
pub(crate) fn get_notes_dir_for_job() -> Result<(PathBuf, crate::folder_forges::Pin), String> {
    let config = try_read_config()?;
    if config.active_synced_forge {
        return Ok((
            crate::cloud_forge::root()?,
            crate::folder_forges::Pin::none(),
        ));
    }
    if let Some(id) = crate::commands::forges::folder_forge_in(&config) {
        return crate::folder_forges::dir_and_pin_for(&id);
    }
    Ok((
        local_notes_dir_from(config),
        crate::folder_forges::Pin::none(),
    ))
}

fn local_notes_dir_from(config: crate::types::AppConfig) -> PathBuf {
    if cfg!(target_os = "ios") {
        return get_default_notes_dir().join(active_forge_name_from(&config));
    }
    // Preferred: forges_root + active_forge.
    if let (Some(root), Some(name)) = (
        config.forges_root.as_deref(),
        config.active_forge.as_deref(),
    ) {
        if !root.is_empty() && !name.is_empty() {
            return PathBuf::from(root).join(name);
        }
    }
    // Back-compat: legacy `notes_directory` field.
    if let Some(custom_dir) = config.notes_directory {
        let path = PathBuf::from(&custom_dir);
        if path.exists() {
            return path;
        }
    }
    get_default_notes_dir()
}

/// A Forge's `notes`, `daily` or `weekly` folder. A link there is refused: it
/// would list and create notes in whatever folder it points at, another
/// Forge's included.
pub(crate) fn category_dir(forge_root: &Path, category: &str) -> Result<PathBuf, String> {
    let dir = forge_root.join(category);
    if is_link(&dir) {
        return Err(format!(
            "This Forge's {category} folder is a link to another folder, which Moldavite doesn't follow"
        ));
    }
    Ok(dir)
}

pub(crate) fn get_daily_dir() -> Result<PathBuf, String> {
    category_dir(&get_notes_dir()?, "daily")
}

pub(crate) fn get_standalone_dir() -> Result<PathBuf, String> {
    category_dir(&get_notes_dir()?, "notes")
}

pub(crate) fn get_weekly_dir() -> Result<PathBuf, String> {
    category_dir(&get_notes_dir()?, "weekly")
}

pub(crate) fn get_images_dir() -> Result<PathBuf, String> {
    Ok(get_notes_dir()?.join("images"))
}

/// Let the webview load images from `forge_root`'s images directory.
///
/// `tauri.conf.json` can only express a static asset scope, and it names
/// `$DOCUMENT/Moldavite` because that is where Forges live by default. A
/// `forges_root` pointed elsewhere, or the iCloud Forge under Mobile Documents,
/// falls outside it, and every embedded image 404s at the asset protocol. The
/// active Forge therefore has to be granted at runtime, on startup and on every
/// switch.
///
/// Only `images/` is granted, never the Forge root: notes must stay unreadable
/// through `asset:` even though the process can read them.
pub(crate) fn grant_forge_asset_access<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    forge_root: &Path,
) {
    use tauri::Manager;

    // iPhone and iPad load Forge images through `forge-image:`, which serves
    // only the Forge open now; a grant here would outlive the folder it names.
    if cfg!(target_os = "ios") {
        return;
    }
    let images = forge_root.join("images");
    // Tauri grants the canonical target of the folder, so a linked `images`
    // would open whatever it points at, notes of another Forge included.
    if is_link(&images) {
        log::warn!("[paths] the Forge's images folder is a link; its images will not load");
        return;
    }
    if let Err(error) = app.asset_protocol_scope().allow_directory(&images, true) {
        log::warn!("[paths] could not grant asset access to {images:?}: {error}");
    }
}

pub(crate) fn get_trash_dir() -> Result<PathBuf, String> {
    Ok(get_notes_dir()?.join(".trash"))
}

pub(crate) fn get_templates_dir() -> Result<PathBuf, String> {
    let path = get_notes_dir()?.join("templates");
    Ok(path)
}

/// Create `path` and any missing parents. On Unix a directory the app creates
/// is owner-only from the start, and nothing is ever chmodded afterwards: an
/// existing directory, or whatever a link there points at, keeps the mode its
/// owner gave it.
pub(crate) fn create_private_dir_all(path: &Path) -> std::io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

/// [`create_private_dir_all`], or for a folder picked in Files (`external`)
/// the mode that folder gives new directories: it belongs to the person and
/// their provider.
pub(crate) fn create_forge_dir_all(path: &Path, external: bool) -> std::io::Result<()> {
    if external {
        fs::create_dir_all(path)
    } else {
        create_private_dir_all(path)
    }
}

const LINKED_TRASH: &str =
    "The Forge's .trash folder is a link to another location, so Moldavite won't use it";

pub(crate) fn ensure_trash_dir() -> Result<(), String> {
    let trash_dir = get_trash_dir()?;
    create_private_dir_all(&trash_dir)
        .map_err(|e| format!("Failed to create trash directory: {}", e))?;
    if is_link(&trash_dir) {
        return Err(LINKED_TRASH.to_string());
    }
    Ok(())
}

/// The trash metadata file, refused when it or `.trash` is a link: a write
/// or a corrupt-file rename there would land wherever the link points.
pub(crate) fn trusted_trash_metadata_path() -> Result<PathBuf, String> {
    trusted_trash_metadata_path_in(&get_notes_dir()?)
}

pub(crate) fn trusted_trash_metadata_path_in(forge: &Path) -> Result<PathBuf, String> {
    let trash_dir = forge.join(".trash");
    let metadata = trash_dir.join("metadata.json");
    if is_link(&trash_dir) || is_link(&metadata) {
        return Err(LINKED_TRASH.to_string());
    }
    Ok(metadata)
}

fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_symlink())
}

pub(crate) fn ensure_templates_dir() -> Result<(), String> {
    let templates_dir = get_templates_dir()?;
    fs::create_dir_all(&templates_dir).map_err(|e| e.to_string())?;
    Ok(())
}

pub(crate) fn file_modified_unix(path: &Path) -> Option<i64> {
    unix_seconds(fs::metadata(path).ok()?.modified().ok()?)
}

pub(crate) fn file_created_unix(path: &Path) -> Option<i64> {
    unix_seconds(fs::metadata(path).ok()?.created().ok()?)
}

fn unix_seconds(time: std::time::SystemTime) -> Option<i64> {
    time.duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs() as i64)
}

/// The path another program should launch to reach this Moldavite binary:
/// the MCP client config and the browser clipper's native-messaging manifest
/// both persist it.
///
/// Inside an AppImage `current_exe` points into a FUSE mount that exists only
/// while the app runs, so a config written with it is dead after the first
/// quit. The AppImage runtime exports the real file as `APPIMAGE`; prefer it.
#[cfg(desktop)]
pub(crate) fn app_binary_path() -> Result<PathBuf, String> {
    let current = std::env::current_exe()
        .map_err(|error| format!("Cannot locate the Moldavite binary: {error}"))?;
    Ok(app_binary_path_from(std::env::var_os("APPIMAGE"), current))
}

#[cfg(desktop)]
fn app_binary_path_from(appimage: Option<std::ffi::OsString>, current_exe: PathBuf) -> PathBuf {
    match appimage.map(PathBuf::from) {
        Some(path) if path.is_absolute() => path,
        _ => current_exe,
    }
}

#[cfg(test)]
mod tests {
    /// The static scope in tauri.conf.json only names `$DOCUMENT/Moldavite`.
    /// A Forge anywhere else, including the iCloud container, must still be
    /// able to serve its images, and must not leak anything but its images.
    #[test]
    #[cfg(not(windows))]
    fn a_forge_outside_the_static_scope_can_still_serve_its_images() {
        use tauri::Manager;

        let app = tauri::test::mock_app();
        let handle = app.handle();
        let forge = std::env::temp_dir().join(format!(
            "moldavite-asset-scope-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let image = forge.join("images").join("pasted.png");
        let note = forge.join("notes").join("secret.md");

        assert!(
            !handle.asset_protocol_scope().is_allowed(&image),
            "precondition: the image is outside the static scope"
        );

        grant_forge_asset_access(handle, &forge);

        assert!(
            handle.asset_protocol_scope().is_allowed(&image),
            "an image in a relocated Forge must load"
        );
        assert!(
            !handle.asset_protocol_scope().is_allowed(&note),
            "granting images must not expose notes over asset://"
        );
    }

    #[test]
    #[cfg(unix)]
    fn finding_3_a_linked_images_folder_is_never_granted() {
        use tauri::Manager;

        let app = tauri::test::mock_app();
        let handle = app.handle();
        let root = std::env::temp_dir().join(format!(
            "moldavite-linked-images-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let forge = root.join("Forge");
        let other = root.join("Other/notes");
        std::fs::create_dir_all(&forge).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("plan.md"), "private").unwrap();
        std::os::unix::fs::symlink(&other, forge.join("images")).unwrap();

        grant_forge_asset_access(handle, &forge);

        let scope = handle.asset_protocol_scope();
        assert!(!scope.is_allowed(other.join("plan.md")));
        assert!(!scope.is_allowed(forge.join("images/plan.md")));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn static_asset_scope_names_only_image_folders() {
        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(
            config["app"]["security"]["assetProtocol"]["scope"]["allow"],
            serde_json::json!([
                "$DOCUMENT/Moldavite/*/images/**",
                "$DOCUMENT/Moldavite/images/**"
            ])
        );
    }

    /// The matcher needs a Documents folder, which a Linux CI machine lacks,
    /// and tauri's mock app, which is not built on Windows.
    #[test]
    #[cfg(target_os = "macos")]
    fn static_asset_scope_allows_only_image_trees_at_the_default_location() {
        use tauri::Manager;

        let config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let scope: tauri::utils::config::FsScope =
            serde_json::from_value(config["app"]["security"]["assetProtocol"]["scope"].clone())
                .unwrap();
        let app = tauri::test::mock_app();
        let scope = tauri::scope::fs::Scope::new(app.handle(), &scope).unwrap();
        let root = app.path().document_dir().unwrap().join("Moldavite");
        for relative in [
            "Default/images/pasted.png",
            "Default/images/sub/folder/photo.png",
            "Work/images/photo with spaces.png",
            "images/legacy.png",
            "images/sub/legacy.png",
        ] {
            assert!(scope.is_allowed(root.join(relative)), "{relative}");
        }
        for relative in [
            "Work/private.txt",
            "private.txt",
            "Default/notes/private.txt",
            "Default/images/secret.md",
            "Default/images/secret.md.locked",
            "Default/images/settings.json",
            "Default/images/.trash/private.png",
        ] {
            assert!(!scope.is_allowed(root.join(relative)), "{relative}");
        }
    }

    use super::*;

    #[test]
    fn os_dir_or_fallback_keeps_the_happy_path_identical() {
        let primary = PathBuf::from("/some/os-provided/dir");
        assert_eq!(
            os_dir_or_fallback(Some(primary.clone()), "Test directory"),
            primary
        );
    }

    #[test]
    fn os_dir_or_fallback_falls_back_instead_of_panicking() {
        // When the OS lookup fails, this must never panic — it should fall
        // back to the home directory (or further, to the current directory)
        // rather than hard-crashing the app's first note operation.
        let fallback = os_dir_or_fallback(None, "Test directory");
        assert!(!fallback.as_os_str().is_empty());
    }

    #[test]
    fn app_binary_path_prefers_the_appimage_file_over_the_mounted_exe() {
        use std::ffi::OsString;
        // Built from temp_dir so the paths are absolute on every platform; a
        // Unix-rooted literal is relative on Windows and the fallback would win.
        let mounted = std::env::temp_dir().join(".mount_MoldavAbc/usr/bin/moldavite");
        let appimage: OsString = std::env::temp_dir()
            .join("Moldavite_2.5.0_amd64.AppImage")
            .into_os_string();
        assert_eq!(
            app_binary_path_from(Some(appimage.clone()), mounted.clone()),
            PathBuf::from(appimage)
        );
        assert_eq!(app_binary_path_from(None, mounted.clone()), mounted);
        assert_eq!(
            app_binary_path_from(Some(OsString::from("relative.AppImage")), mounted.clone()),
            mounted,
            "a relative APPIMAGE is not trusted"
        );
    }
}
