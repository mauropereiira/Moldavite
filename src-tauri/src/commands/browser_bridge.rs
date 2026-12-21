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
fn refresh_windows_manifest(
    dir: &Path,
    flavor: Flavor,
    binary: &Path,
    registered: Option<&Path>,
) -> Result<bool, String> {
    let Some(registered) = registered else {
        return Ok(false);
    };
    if registered == manifest_path(dir) {
        refresh_manifest_at(dir, flavor, binary)?;
    } else if flavor == Flavor::Firefox
        && dir
            .parent()
            .is_some_and(|parent| registered == manifest_path(parent))
        && registered.is_file()
    {
        write_manifest(dir, flavor, binary)?;
        return Ok(true);
    }
    Ok(false)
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
        ("Chrome", dir.clone(), Flavor::Chromium),
        ("Edge", dir.clone(), Flavor::Chromium),
        ("Brave", dir.clone(), Flavor::Chromium),
        ("Firefox", dir.join("Firefox"), Flavor::Firefox),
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
fn registered_manifest(label: &str) -> Option<PathBuf> {
    winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(registry_key(label))
        .ok()?
        .get_value::<String, _>("")
        .ok()
        .map(PathBuf::from)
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

#[tauri::command]
pub(crate) fn browser_bridge_status() -> Result<Vec<BridgeTarget>, String> {
    let home = home_dir()?;
    let binary = binary_path()?;
    Ok(targets(&home)
        .into_iter()
        .map(|(label, dir, flavor)| {
            let connected = manifest_matches(&dir, flavor, &binary);
            #[cfg(windows)]
            let connected = connected && registered_manifest(label) == Some(manifest_path(&dir));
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
    let mut connected = Vec::new();

    for (label, dir, flavor) in targets(&home) {
        if !browser_present(&dir) {
            continue;
        }
        write_manifest(&dir, flavor, &binary)?;

        #[cfg(windows)]
        register_manifest(label, &dir)?;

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
    for (_label, dir, flavor) in targets(&home) {
        #[cfg(windows)]
        let result = refresh_windows_manifest(
            &dir,
            flavor,
            &binary,
            registered_manifest(_label).as_deref(),
        )
        .and_then(|migrate| {
            if migrate {
                register_manifest(_label, &dir)
            } else {
                Ok(())
            }
        });
        #[cfg(not(windows))]
        let result = refresh_manifest_at(&dir, flavor, &binary);
        if let Err(error) = result {
            log::warn!("[clipper] could not refresh a host manifest: {error}");
        }
    }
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

    #[test]
    fn only_a_paired_firefox_moves_off_the_shared_windows_manifest() {
        let home = temp_home("legacy");
        let binary = home.join("moldavite.exe");
        let targets = windows_targets(&home);
        let shared = &targets[0].1;
        let firefox = &targets[3].1;
        write_manifest(shared, Flavor::Firefox, &binary).unwrap();
        let refresh = |registered| {
            refresh_windows_manifest(firefox, Flavor::Firefox, &binary, registered).unwrap()
        };
        let legacy = manifest_path(shared);
        assert!(!refresh(None));
        assert!(!refresh(Some(&binary)));
        assert!(refresh(Some(&legacy)));
        assert!(manifest_matches(firefox, Flavor::Firefox, &binary));
        assert!(!refresh(Some(&manifest_path(firefox))));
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
