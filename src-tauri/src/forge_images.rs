//! The `forge-image:` protocol: images of the Forge open right now, on iPhone
//! and iPad.
//!
//! Tauri's asset scope can only gain grants, so every folder from Files that
//! was ever open would stay readable through `asset:`. This protocol keeps no
//! grant: each request resolves against the Forge open at that moment and
//! serves one image file directly inside its `images/` folder.

use std::fs;
use std::path::Path;
#[cfg(target_os = "ios")]
use std::path::PathBuf;

#[cfg(target_os = "ios")]
pub(crate) const SCHEME: &str = "forge-image";

const NOT_FOUND: u16 = 404;

/// The image named by a request's path, read from the open Forge.
#[cfg(target_os = "ios")]
pub(crate) fn serve(request_path: &str) -> Result<(Vec<u8>, &'static str), u16> {
    let root = open_forge_root().ok_or(NOT_FOUND)?;
    serve_image_in(&root, request_path)
}

#[cfg(target_os = "ios")]
fn open_forge_root() -> Option<PathBuf> {
    let config = crate::persist::try_read_config().ok()?;
    if crate::commands::forges::folder_forge_in(&config).is_some() {
        return crate::folder_forges::open_dir();
    }
    crate::paths::get_notes_dir().ok()
}

fn media_type(name: &str) -> Option<&'static str> {
    let extension = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
    Some(match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "heif" => "image/heif",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        // Shown through <img>, which never runs its scripts.
        "svg" => "image/svg+xml",
        _ => return None,
    })
}

/// `%XX` escapes decoded, as `encodeURIComponent` writes them.
fn percent_decoded(encoded: &str) -> Option<String> {
    let mut bytes = Vec::with_capacity(encoded.len());
    let mut rest = encoded.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        if byte == b'%' {
            let hex = std::str::from_utf8(tail.get(..2)?).ok()?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            rest = &tail[2..];
        } else {
            bytes.push(byte);
            rest = tail;
        }
    }
    String::from_utf8(bytes).ok()
}

fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_symlink())
}

/// One image file directly inside `root`'s `images/`, never through a link,
/// and only once it is on this device.
pub(crate) fn serve_image_in(
    root: &Path,
    request_path: &str,
) -> Result<(Vec<u8>, &'static str), u16> {
    let name = percent_decoded(request_path.trim_start_matches('/')).ok_or(NOT_FOUND)?;
    if name.starts_with('.') || !crate::validation::is_safe_filename(&name) {
        return Err(NOT_FOUND);
    }
    let media = media_type(&name).ok_or(NOT_FOUND)?;
    let images = root.join("images");
    let path = images.join(&name);
    if is_link(&images) || is_link(&path) {
        return Err(NOT_FOUND);
    }
    if !fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_file())
        || crate::cloud_forge::is_dataless_file(&path)
    {
        return Err(NOT_FOUND);
    }
    let bytes = crate::note_file_access::read(&path, |coordinated| {
        if coordinated != path || is_link(coordinated) {
            return Err("moved".to_string());
        }
        fs::read(coordinated).map_err(|error| error.to_string())
    })
    .map_err(|_| NOT_FOUND)?;
    Ok((bytes, media))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn forge(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "moldavite-forge-image-{tag}-{}",
            rand::random::<u64>()
        ));
        fs::create_dir_all(root.join("images")).unwrap();
        fs::create_dir_all(root.join("notes")).unwrap();
        fs::write(root.join("images/pasted photo.png"), b"png bytes").unwrap();
        fs::write(root.join("images/secret.md"), b"note").unwrap();
        fs::write(root.join("notes/plan.md"), b"plan").unwrap();
        root
    }

    fn img_src(config: &serde_json::Value) -> String {
        let csp = config["app"]["security"]["csp"].as_str().unwrap();
        csp.split(';')
            .map(str::trim)
            .find_map(|directive| directive.strip_prefix("img-src "))
            .unwrap()
            .to_string()
    }

    /// RFC 7396, as Tauri applies `tauri.ios.conf.json` over `tauri.conf.json`.
    fn merge_patch(target: &mut serde_json::Value, patch: &serde_json::Value) {
        let Some(patch) = patch.as_object() else {
            *target = patch.clone();
            return;
        };
        if !target.is_object() {
            *target = serde_json::json!({});
        }
        let target = target.as_object_mut().unwrap();
        for (key, value) in patch {
            if value.is_null() {
                target.remove(key);
            } else {
                merge_patch(target.entry(key).or_insert(serde_json::Value::Null), value);
            }
        }
    }

    #[test]
    fn item_3_images_may_come_from_forge_image_and_nothing_wider() {
        let desktop: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(
            img_src(&desktop),
            "'self' data: blob: asset: http://asset.localhost forge-image:"
        );
        assert_eq!(desktop["app"]["security"]["assetProtocol"]["enable"], true);

        let mut ios = desktop.clone();
        let patch: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.ios.conf.json")).unwrap();
        merge_patch(&mut ios, &patch);
        assert_eq!(img_src(&ios), "'self' data: blob: forge-image:");
        // Still compiled in: the CLI ties the Cargo feature to `enable` and would
        // rewrite Cargo.toml per platform. Nothing is in scope on iOS instead.
        assert_eq!(ios["app"]["security"]["assetProtocol"]["enable"], true);
        assert_eq!(
            ios["app"]["security"]["assetProtocol"]["scope"]["allow"],
            serde_json::json!([])
        );
        let without_images = |config: &serde_json::Value| {
            config["app"]["security"]["csp"]
                .as_str()
                .unwrap()
                .split(';')
                .map(str::trim)
                .filter(|directive| !directive.starts_with("img-src "))
                .map(String::from)
                .collect::<Vec<_>>()
        };
        assert_eq!(without_images(&ios), without_images(&desktop));
    }

    #[test]
    fn item_3_serves_an_image_of_the_open_forge() {
        let root = forge("serve");
        assert_eq!(
            serve_image_in(&root, "/pasted%20photo.png").unwrap(),
            (b"png bytes".to_vec(), "image/png")
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn item_3_serves_every_type_save_image_writes() {
        let root = forge("types");
        for name in ["a.png", "b.jpg", "c.jpeg", "d.gif", "e.webp", "f.svg"] {
            fs::write(root.join("images").join(name), b"x").unwrap();
            assert!(serve_image_in(&root, &format!("/{name}")).is_ok(), "{name}");
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn item_3_serves_nothing_but_an_image_directly_in_images() {
        let root = forge("refuse");
        for request in [
            "/secret.md",
            "/..%2Fnotes%2Fplan.md",
            "/../notes/plan.md",
            "/sub%2Fpasted%20photo.png",
            "/.hidden.png",
            "/missing.png",
            "/",
        ] {
            assert_eq!(serve_image_in(&root, request), Err(404), "{request}");
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn item_3_never_follows_a_link() {
        let root = forge("links");
        let other = forge("other");
        std::os::unix::fs::symlink(
            other.join("images/pasted photo.png"),
            root.join("images/linked.png"),
        )
        .unwrap();
        assert_eq!(serve_image_in(&root, "/linked.png"), Err(404));
        fs::remove_dir_all(root.join("images")).unwrap();
        std::os::unix::fs::symlink(other.join("images"), root.join("images")).unwrap();
        assert_eq!(serve_image_in(&root, "/pasted%20photo.png"), Err(404));
        fs::remove_dir_all(root).unwrap();
        fs::remove_dir_all(other).unwrap();
    }
}
