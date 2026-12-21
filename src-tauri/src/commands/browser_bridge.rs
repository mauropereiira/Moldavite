//! Native-messaging pairing for the browser clipper.
//!
//! The only thing standing between a browser extension and the Forge is the
//! extension ID pinned in these manifests, so nothing here is written
//! implicitly: the user presses Connect in Settings, the same way plugins are
//! never installed or enabled silently.

use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{json, Value};

use crate::browser_host::GECKO_EXTENSION_ID;
use crate::persist::write_atomic;

pub(crate) const HOST_NAME: &str = "com.moldavite.clipper";

/// Every Chromium extension id the bridge will talk to.
///
/// An id is the hash of the packaging key, so the unpacked build and the Web
/// Store build of the *same* extension have different ones: the store re-signs
/// with its own key. Pinning a single id therefore means whichever build is not
/// pinned gets refused by the browser with no error the user can act on.
///
/// The first entry is the unpacked build, derived from `extension/key.pem`.
/// Regenerating that key changes it and unpairs every unpacked install.
pub(crate) const CHROME_EXTENSION_IDS: &[&str] = &[
    // Unpacked, from extension/key.pem.
    "dgidmimgcpmanonfbijebppdmfhnhhem",
    // Chrome Web Store, item "Moldavite Clipper".
    "ngdbcbhchiifacekdkjpjbjmegkeodig",
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flavor {
    Chromium,
    Firefox,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BridgeTarget {
    pub(crate) label: String,
    pub(crate) connected: bool,
}

fn manifest_body(flavor: Flavor, binary: &Path) -> Value {
    let mut body = json!({
        "name": HOST_NAME,
        "description": "Moldavite page clipper",
        "path": binary.to_string_lossy(),
        "type": "stdio",
    });
    match flavor {
        Flavor::Chromium => {
            body["allowed_origins"] = json!(CHROME_EXTENSION_IDS
                .iter()
                .map(|id| format!("chrome-extension://{id}/"))
                .collect::<Vec<_>>());
        }
        Flavor::Firefox => {
            body["allowed_extensions"] = json!([GECKO_EXTENSION_ID]);
        }
    }
    body
}

fn manifest_path(dir: &Path) -> PathBuf {
    dir.join(format!("{HOST_NAME}.json"))
}

fn write_manifest(dir: &Path, flavor: Flavor, binary: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir)
        .map_err(|error| format!("Cannot create {}: {error}", dir.display()))?;
    let body = serde_json::to_vec_pretty(&manifest_body(flavor, binary))
        .map_err(|error| format!("Cannot encode the host manifest: {error}"))?;
    write_atomic(&manifest_path(dir), &body, Some(0o600))
}

fn manifest_matches(dir: &Path, flavor: Flavor, binary: &Path) -> bool {
    std::fs::read(manifest_path(dir))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .is_some_and(|body| body == manifest_body(flavor, binary))
}

fn refresh_manifest_at(dir: &Path, flavor: Flavor, binary: &Path) -> Result<(), String> {
    if manifest_path(dir).exists() && !manifest_matches(dir, flavor, binary) {
        write_manifest(dir, flavor, binary)?;
    }
    Ok(())
}

#[cfg(any(windows, test))]
fn legacy_firefox(dir: &Path, flavor: Flavor, registered: &Path) -> bool {
    flavor == Flavor::Firefox
        && dir
            .parent()
            .is_some_and(|shared| registered == manifest_path(shared))
}

/// Per-user manifest directories, paired with the label the UI shows.
#[cfg(target_os = "macos")]
fn targets(home: &Path) -> Vec<(&'static str, PathBuf, Flavor)> {
    let support = home.join("Library/Application Support");
    vec![
        (
            "Chrome",
            support.join("Google/Chrome/NativeMessagingHosts"),
            Flavor::Chromium,
        ),
        (
            "Edge",
            support.join("Microsoft Edge/NativeMessagingHosts"),
            Flavor::Chromium,
        ),
        (
            "Brave",
            support.join("BraveSoftware/Brave-Browser/NativeMessagingHosts"),
            Flavor::Chromium,
        ),
        (
            "Firefox",
            support.join("Mozilla/NativeMessagingHosts"),
            Flavor::Firefox,
        ),
    ]
}

#[cfg(target_os = "linux")]
fn targets(home: &Path) -> Vec<(&'static str, PathBuf, Flavor)> {
    vec![
        (
            "Chrome",
            home.join(".config/google-chrome/NativeMessagingHosts"),
            Flavor::Chromium,
        ),
        (
            "Chromium",
            home.join(".config/chromium/NativeMessagingHosts"),
            Flavor::Chromium,
        ),
        (
            "Firefox",
            home.join(".mozilla/native-messaging-hosts"),
            Flavor::Firefox,
        ),
    ]
}

#[cfg(target_os = "windows")]
use windows_targets as targets;

#[cfg(any(target_os = "windows", test))]
fn windows_targets(home: &Path) -> Vec<(&'static str, PathBuf, Flavor)> {
    let dir = home.join("AppData/Roaming/Moldavite/NativeMessagingHosts");
    vec![
        ("Firefox", dir.join("Firefox"), Flavor::Firefox),
        ("Chrome", dir.clone(), Flavor::Chromium),
        ("Edge", dir.clone(), Flavor::Chromium),
        ("Brave", dir, Flavor::Chromium),
    ]
}

/// Whether this browser looks installed. On macOS and Linux the manifest
/// directory's parent is the browser's own profile root, so its absence means
/// the browser is not there; on Windows the directory is ours, so pair all four.
#[cfg(not(target_os = "windows"))]
fn browser_present(dir: &Path) -> bool {
    dir.parent().map(Path::exists).unwrap_or(false)
}

#[cfg(target_os = "windows")]
fn browser_present(_dir: &Path) -> bool {
    true
}

#[cfg(target_os = "windows")]
fn registry_key(label: &str) -> String {
    let root = match label {
        "Edge" => r"Software\Microsoft\Edge\NativeMessagingHosts",
        "Brave" => r"Software\BraveSoftware\Brave-Browser\NativeMessagingHosts",
        "Firefox" => r"Software\Mozilla\NativeMessagingHosts",
        _ => r"Software\Google\Chrome\NativeMessagingHosts",
    };
    format!(r"{root}\{HOST_NAME}")
}

#[cfg(windows)]
fn registered_manifest(label: &str) -> Result<Option<PathBuf>, String> {
    match winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(registry_key(label))
        .and_then(|key| key.get_value::<String, _>(""))
    {
        Ok(path) => Ok(Some(PathBuf::from(path))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("Cannot read the {label} registry value: {error}")),
    }
}

#[cfg(any(windows, test))]
fn verify_registration(label: &str, dir: &Path, registered: Option<PathBuf>) -> Result<(), String> {
    if registered != Some(manifest_path(dir)) {
        return Err(format!("Cannot verify the {label} registry value"));
    }
    Ok(())
}

#[cfg(windows)]
fn register_manifest(label: &str, dir: &Path) -> Result<(), String> {
    let (key, _) = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .create_subkey(registry_key(label))
        .map_err(|error| format!("Cannot write the {label} registry key: {error}"))?;
    key.set_value("", &manifest_path(dir).to_string_lossy().to_string())
        .map_err(|error| format!("Cannot write the {label} registry value: {error}"))
}

fn home_dir() -> Result<PathBuf, String> {
    dirs::home_dir().ok_or_else(|| "Cannot locate the home directory".to_string())
}

fn binary_path() -> Result<PathBuf, String> {
    crate::paths::app_binary_path()
}

#[cfg(any(windows, test))]
fn windows_connected(
    dir: &Path,
    flavor: Flavor,
    binary: &Path,
    registered: Option<PathBuf>,
) -> bool {
    let Some(registered) = registered else {
        return false;
    };
    if legacy_firefox(dir, flavor, &registered) {
        return dir
            .parent()
            .is_some_and(|shared| manifest_matches(shared, flavor, binary));
    }
    registered == manifest_path(dir) && manifest_matches(dir, flavor, binary)
}

#[tauri::command]
pub(crate) fn browser_bridge_status() -> Result<Vec<BridgeTarget>, String> {
    let home = home_dir()?;
    let binary = binary_path()?;
    Ok(targets(&home)
        .into_iter()
        .map(|(label, dir, flavor)| {
            #[cfg(not(windows))]
            let connected = manifest_matches(&dir, flavor, &binary);
            #[cfg(windows)]
            let connected = windows_connected(
                &dir,
                flavor,
                &binary,
                registered_manifest(label).ok().flatten(),
            );
            BridgeTarget {
                label: label.to_string(),
                connected,
            }
        })
        .collect())
}

#[tauri::command]
pub(crate) fn connect_browser_bridge() -> Result<Vec<String>, String> {
    let home = home_dir()?;
    let binary = binary_path()?;
    connect_targets(
        targets(&home)
            .into_iter()
            .filter(|(_, dir, _)| browser_present(dir)),
        &binary,
        #[cfg(windows)]
        |label, dir| {
            register_manifest(label, dir)?;
            verify_registration(label, dir, registered_manifest(label)?)
        },
        #[cfg(not(windows))]
        |_, _| Ok(()),
    )
}

fn connect_targets(
    targets: impl Iterator<Item = (&'static str, PathBuf, Flavor)>,
    binary: &Path,
    register: impl Fn(&str, &Path) -> Result<(), String>,
) -> Result<Vec<String>, String> {
    let mut connected = Vec::new();
    for (label, dir, flavor) in targets {
        write_manifest(&dir, flavor, binary)?;
        register(label, &dir)?;
        connected.push(label.to_string());
    }

    if connected.is_empty() {
        return Err("No supported browser was found on this machine.".to_string());
    }
    Ok(connected)
}

#[tauri::command]
pub(crate) fn disconnect_browser_bridge() -> Result<(), String> {
    let home = home_dir()?;
    for (_label, dir, _) in targets(&home) {
        let manifest = manifest_path(&dir);
        if manifest.exists() {
            std::fs::remove_file(&manifest)
                .map_err(|error| format!("Cannot remove {}: {error}", manifest.display()))?;
        }

        #[cfg(target_os = "windows")]
        {
            use winreg::enums::HKEY_CURRENT_USER;
            use winreg::RegKey;

            // Absent keys are fine: this is the state we are trying to reach.
            let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(registry_key(_label));
        }
    }
    Ok(())
}

/// Called once on launch. A moved app bundle must not silently stop clipping.
pub(crate) fn refresh_paired_manifests() {
    let (Ok(home), Ok(binary)) = (home_dir(), binary_path()) else {
        return;
    };
    #[cfg(windows)]
    if let Err(error) =
        refresh_windows_manifests(&home, &binary, registered_manifest, register_manifest)
    {
        log::warn!("[clipper] could not refresh a host manifest: {error}");
    }
    #[cfg(not(windows))]
    for (_, dir, flavor) in targets(&home) {
        if let Err(error) = refresh_manifest_at(&dir, flavor, &binary) {
            log::warn!("[clipper] could not refresh a host manifest: {error}");
        }
    }
}

#[cfg(any(windows, test))]
fn refresh_windows_manifests(
    home: &Path,
    binary: &Path,
    registered_manifest: impl Fn(&str) -> Result<Option<PathBuf>, String>,
    register_manifest: impl Fn(&str, &Path) -> Result<(), String>,
) -> Result<(), String> {
    for (label, dir, flavor) in windows_targets(home) {
        let registered = match registered_manifest(label) {
            Ok(Some(path)) => path,
            Ok(None) => continue,
            Err(error) if flavor == Flavor::Firefox => return Err(error),
            Err(error) => {
                log::warn!("[clipper] {error}");
                continue;
            }
        };
        if legacy_firefox(&dir, flavor, &registered) {
            if !registered.is_file() {
                return Ok(());
            }
            write_manifest(&dir, flavor, binary)?;
            register_manifest(label, &dir)?;
            verify_registration(label, &dir, registered_manifest(label)?)?;
        } else if registered == manifest_path(&dir) {
            if let Err(error) = refresh_manifest_at(&dir, flavor, binary) {
                log::warn!("[clipper] could not refresh a host manifest: {error}");
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_home(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "moldavite-bridge-{label}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    fn written(dir: &Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(manifest_path(dir)).unwrap()).unwrap()
    }

    #[test]
    fn status_rejects_a_manifest_for_another_browser() {
        let home = temp_home("status-type");
        let binary = home.join("moldavite.exe");
        write_manifest(&home, Flavor::Firefox, &binary).unwrap();
        assert!(!manifest_matches(&home, Flavor::Chromium, &binary));
        assert!(manifest_matches(&home, Flavor::Firefox, &binary));
        std::fs::remove_dir_all(home).unwrap();
    }

    fn windows_dirs(home: &Path) -> (PathBuf, PathBuf) {
        let targets = windows_targets(home);
        let dir = |name| targets.iter().find(|t| t.0 == name).unwrap().1.clone();
        (dir("Chrome"), dir("Firefox"))
    }

    #[test]
    fn windows_status_keeps_a_working_legacy_firefox_pairing_visible() {
        let home = temp_home("legacy-status");
        let binary = home.join("moldavite.exe");
        let (shared, firefox) = &windows_dirs(&home);
        write_manifest(shared, Flavor::Firefox, &binary).unwrap();
        let connected = windows_connected(
            firefox,
            Flavor::Firefox,
            &binary,
            Some(manifest_path(shared)),
        );
        std::fs::remove_dir_all(home).unwrap();
        assert!(connected);
    }

    #[test]
    fn windows_reconnect_preserves_legacy_pairing_on_registration_failure() {
        let home = temp_home("reconnect");
        let binary = home.join("moldavite.exe");
        let targets = windows_targets(&home);
        let (shared, _) = windows_dirs(&home);
        write_manifest(&shared, Flavor::Firefox, &binary).unwrap();
        let result = connect_targets(targets.into_iter(), &binary, |label, _| {
            if label == "Firefox" {
                return Err("denied".into());
            }
            Ok(())
        });
        assert!(result.is_err());
        let preserved = manifest_matches(&shared, Flavor::Firefox, &binary);
        std::fs::remove_dir_all(home).unwrap();
        assert!(preserved);
    }

    #[test]
    fn windows_startup_preserves_legacy_pairing_when_firefox_migration_fails() {
        for failure in ["directory", "registry", "readback", "unreadable"] {
            let home = temp_home(failure);
            let binary = home.join("moldavite.exe");
            let (shared, firefox) = &windows_dirs(&home);
            write_manifest(shared, Flavor::Firefox, &binary).unwrap();
            let legacy = std::fs::read(manifest_path(shared)).unwrap();
            if failure == "directory" {
                std::fs::write(firefox, "blocked").unwrap();
            }
            let result = refresh_windows_manifests(
                &home,
                &binary,
                |label| {
                    if label == "Firefox" && failure == "unreadable" {
                        return Err("denied".into());
                    }
                    Ok(Some(manifest_path(shared)))
                },
                |_, _| {
                    if failure == "registry" {
                        return Err("denied".into());
                    }
                    Ok(())
                },
            );
            assert!(result.is_err());
            let after = std::fs::read(manifest_path(shared)).unwrap();
            std::fs::remove_dir_all(home).unwrap();
            assert!(after == legacy, "{failure} changed the shared manifest");
        }
    }

    #[test]
    fn windows_startup_refreshes_edge_even_when_chrome_is_unreadable() {
        let home = temp_home("edge");
        let binary = home.join("moldavite.exe");
        let (shared, _) = &windows_dirs(&home);
        write_manifest(shared, Flavor::Chromium, &home.join("old.exe")).unwrap();
        let _ = refresh_windows_manifests(
            &home,
            &binary,
            |label| match label {
                "Chrome" => Err("denied".into()),
                "Edge" => Ok(Some(manifest_path(shared))),
                _ => Ok(None),
            },
            |_, _| panic!("unpaired browsers must stay unpaired"),
        );
        let updated = manifest_matches(shared, Flavor::Chromium, &binary);
        std::fs::remove_dir_all(home).unwrap();
        assert!(updated);
    }

    #[test]
    fn windows_startup_publishes_firefox_before_chromium() {
        let home = temp_home("migration");
        let binary = home.join("moldavite.exe");
        let (shared, firefox) = &windows_dirs(&home);
        write_manifest(shared, Flavor::Firefox, &binary).unwrap();
        let published = std::cell::Cell::new(false);
        refresh_windows_manifests(
            &home,
            &binary,
            |label| {
                Ok(Some(manifest_path(
                    if label == "Firefox" && published.get() {
                        firefox
                    } else {
                        shared
                    },
                )))
            },
            |label, dir| {
                assert_eq!(label, "Firefox");
                assert_eq!(dir, firefox);
                assert!(manifest_matches(dir, Flavor::Firefox, &binary));
                assert!(manifest_matches(shared, Flavor::Firefox, &binary));
                published.set(true);
                Ok(())
            },
        )
        .unwrap();
        assert!(published.get());
        assert!(manifest_matches(shared, Flavor::Chromium, &binary));
        assert!(manifest_matches(firefox, Flavor::Firefox, &binary));
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn only_a_paired_firefox_moves_off_the_shared_windows_manifest() {
        let home = temp_home("legacy");
        let binary = home.join("moldavite.exe");
        let (shared, firefox) = &windows_dirs(&home);
        write_manifest(shared, Flavor::Firefox, &binary).unwrap();
        for registered in [None, Some(binary.clone()), Some(manifest_path(firefox))] {
            refresh_windows_manifests(
                &home,
                &binary,
                |label| {
                    Ok(if label == "Firefox" {
                        registered.clone()
                    } else {
                        None
                    })
                },
                |_, _| panic!("unexpected registration"),
            )
            .unwrap();
            assert!(!manifest_path(firefox).exists());
        }
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn windows_pairing_keeps_both_manifest_types() {
        let home = temp_home("windows");
        let binary = home.join("moldavite.exe");
        for (_, dir, flavor) in windows_targets(&home) {
            write_manifest(&dir, flavor, &binary).unwrap();
        }
        for (label, dir, flavor) in windows_targets(&home) {
            assert_eq!(written(&dir), manifest_body(flavor, &binary), "{label}");
        }
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn refresh_repairs_the_wrong_type_even_when_the_binary_matches() {
        let home = temp_home("wrong-type");
        let binary = home.join("moldavite.exe");
        write_manifest(&home, Flavor::Firefox, &binary).unwrap();
        refresh_manifest_at(&home, Flavor::Chromium, &binary).unwrap();
        assert_eq!(written(&home), manifest_body(Flavor::Chromium, &binary));
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn writes_a_chrome_manifest_that_pins_our_extension() {
        let home = temp_home("chrome");
        let dir = home.join("Google/Chrome/NativeMessagingHosts");

        write_manifest(&dir, Flavor::Chromium, Path::new("/Applications/M.app/M")).unwrap();

        let manifest = written(&dir);
        assert_eq!(manifest["name"], HOST_NAME);
        assert_eq!(manifest["type"], "stdio");
        assert_eq!(manifest["path"], "/Applications/M.app/M");
        let origins = manifest["allowed_origins"].as_array().unwrap();
        assert_eq!(origins.len(), CHROME_EXTENSION_IDS.len());
        // Every id the app claims to support has to reach the manifest, or the
        // browser refuses that build and the user sees only a dead button.
        for id in CHROME_EXTENSION_IDS {
            assert!(
                origins
                    .iter()
                    .any(|origin| origin == &format!("chrome-extension://{id}/")),
                "{id} is missing from allowed_origins"
            );
        }
        assert!(manifest.get("allowed_extensions").is_none());

        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn writes_a_firefox_manifest_that_pins_the_addon_id() {
        let home = temp_home("firefox");
        let dir = home.join("Mozilla/NativeMessagingHosts");

        write_manifest(&dir, Flavor::Firefox, Path::new("/Applications/M.app/M")).unwrap();

        let manifest = written(&dir);
        assert_eq!(manifest["allowed_extensions"][0], GECKO_EXTENSION_ID);
        assert!(manifest.get("allowed_origins").is_none());

        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_stale_binary_path_is_rewritten_not_left_broken() {
        let home = temp_home("stale");
        let dir = home.join("Google/Chrome/NativeMessagingHosts");
        write_manifest(&dir, Flavor::Chromium, Path::new("/old/path/M")).unwrap();

        refresh_manifest_at(&dir, Flavor::Chromium, Path::new("/new/path/M")).unwrap();

        assert_eq!(written(&dir)["path"], "/new/path/M");

        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn refresh_does_not_pair_a_browser_the_user_never_connected() {
        let home = temp_home("unpaired");
        let dir = home.join("Google/Chrome/NativeMessagingHosts");
        std::fs::create_dir_all(&dir).unwrap();

        refresh_manifest_at(&dir, Flavor::Chromium, Path::new("/new/path/M")).unwrap();

        assert!(!manifest_path(&dir).exists());

        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn status_reports_a_directory_without_a_manifest_as_disconnected() {
        let home = temp_home("status");
        let targets = targets(&home);
        assert!(!targets.is_empty());
        for (_label, dir, _) in targets {
            assert!(!manifest_path(&dir).exists());
        }
    }
}
