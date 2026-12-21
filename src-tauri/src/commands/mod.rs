//! Tauri command surface, partitioned by the user-data domain each module owns.
//!
//! Commands are the IPC trust boundary: path-shaped arguments are validated by
//! their domain before access, user-data writes go through atomic persistence,
//! and stateful indexes are updated only after the corresponding disk operation.

pub mod activity;
pub mod backlinks;
/// Pairs desktop browsers with the clipper's native-messaging host; a phone
/// has no browser extension to pair.
#[cfg(desktop)]
pub mod browser_bridge;
#[cfg(desktop)]
pub mod default_app;
pub mod export_import;
pub mod folders;
pub mod forges;
pub mod graph;
// Imports from a vault folder picked in a native dialog anywhere on disk; a
// phone has no such picker, so the commands are not registered there at all.
#[cfg(desktop)]
pub mod import_obsidian;
pub mod locking;
#[cfg(desktop)]
pub mod mcp_settings;
pub mod misc;
pub mod notes;
#[cfg(desktop)]
pub mod plugin_package;
#[cfg(desktop)]
pub mod plugins;
#[cfg(desktop)]
pub mod root_files;
pub mod search;
pub mod semantic;
pub mod templates;
pub mod trash;

/// A directory walk error with the OS reason. walkdir 3's own message names
/// only the path, so this keeps the wording walkdir 2 gave users.
pub(crate) fn walk_error(error: &walkdir::Error) -> String {
    match (error.path(), error.io_error()) {
        (Some(path), Some(io)) => format!(
            "IO error for operation on {}: {io}",
            crate::persist::display_name(path)
        ),
        (None, Some(io)) => io.to_string(),
        _ => error.to_string(),
    }
}

#[cfg(all(test, unix))]
mod walk_error_tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn keeps_the_os_reason() {
        let dir = std::env::temp_dir().join(format!("moldavite-walk-error-{}", std::process::id()));
        let locked = dir.join("locked");
        fs::create_dir_all(&locked).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let blocked = fs::read_dir(&locked).is_err();
        let error = walkdir::WalkDir::new(&dir)
            .into_iter()
            .find_map(Result::err);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        // Root reads anything, so there is no error to check.
        if !blocked {
            return;
        }
        let message = super::walk_error(&error.expect("an unreadable folder is an error"));
        assert!(
            message.starts_with("IO error for operation on "),
            "{message}"
        );
        assert!(message.contains("Permission denied"), "{message}");
    }
}
