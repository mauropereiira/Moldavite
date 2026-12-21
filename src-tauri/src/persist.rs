//! Atomic persistence and collision-free name generation for shared disk state.
//!
//! [`write_atomic`] is the only write primitive for config, metadata, indexes,
//! and note data: it creates a same-directory temporary file, applies restrictive
//! permissions before data becomes visible, writes and `fsync`s the file, renames
//! it over the destination, then `fsync`s the directory so the new entry is as
//! durable as the bytes it names. Same-directory rename provides atomic
//! replacement; unique temp names keep concurrent writers isolated. Failed
//! writes remove their temp file and leave the previous destination intact.

use std::fs;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

use lazy_static::lazy_static;
use rand::rand_core::UnwrapErr;
use rand::rngs::SysRng;
use rand::Rng;
use regex::Regex;

use crate::paths::{ensure_trash_dir, get_config_path, trusted_trash_metadata_path};
use crate::types::{AppConfig, TrashMetadata};

/// Take inside file coordination, before the conflict-copy mutex. The app and
/// MCP must keep locking the same inode, even across a note's atomic replacement.
pub(crate) fn lock_forge(forge_root: &Path) -> Result<fs::File, String> {
    #[cfg(not(test))]
    let dir = dirs::data_dir()
        .ok_or("Cannot find app data for the Forge lock")?
        .join("Moldavite")
        .join("locks");
    #[cfg(test)]
    let dir = std::env::temp_dir().join("moldavite-test-locks");

    fs::create_dir_all(&dir).map_err(|e| format!("Cannot create the Forge lock directory: {e}"))?;
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(crate::search_index::forge_id(forge_root)))
        .map_err(|e| format!("Cannot open the Forge lock: {e}"))?;
    file.lock()
        .map_err(|e| format!("Cannot lock the Forge: {e}"))?;
    Ok(file)
}

lazy_static! {
    /// Matches a trailing " (N)" counter on a name.
    static ref COUNTER_SUFFIX_RE: Regex = Regex::new(r"^(.+) \((\d+)\)$").unwrap();
}

#[cfg(windows)]
const WINDOWS_RENAME_RETRY_DELAYS: [std::time::Duration; 4] = [
    std::time::Duration::from_millis(10),
    std::time::Duration::from_millis(25),
    std::time::Duration::from_millis(50),
    std::time::Duration::from_millis(100),
];

#[cfg(windows)]
const WINDOWS_RENAME_BUSY_MESSAGE: &str =
    "File is busy. Wait for syncing or antivirus scanning to finish, then try again.";

#[cfg(target_os = "linux")]
const O_NOFOLLOW_FLAG: i32 = 0o400000;
#[cfg(all(unix, not(target_os = "linux")))]
const O_NOFOLLOW_FLAG: i32 = 0x0100;

// MoveFileExW can report a non-delete-sharing handle with either code.
#[cfg(windows)]
fn is_transient_windows_rename_error(error: &std::io::Error) -> bool {
    matches!(error.raw_os_error(), Some(5) | Some(32))
}

#[cfg(windows)]
fn retry_windows_rename(
    mut rename: impl FnMut() -> std::io::Result<()>,
    mut sleep: impl FnMut(std::time::Duration),
) -> std::io::Result<()> {
    // Scanners and sync clients normally release handles within tens of
    // milliseconds. Four front-loaded waits give five total attempts while
    // bounding deliberate backoff to 185 ms.
    let mut delays = WINDOWS_RENAME_RETRY_DELAYS.into_iter();
    loop {
        match rename() {
            Ok(()) => return Ok(()),
            Err(error) if is_transient_windows_rename_error(&error) => {
                let Some(delay) = delays.next() else {
                    return Err(std::io::Error::new(
                        error.kind(),
                        WINDOWS_RENAME_BUSY_MESSAGE,
                    ));
                };
                sleep(delay);
            }
            Err(error) => return Err(error),
        }
    }
}

#[cfg(windows)]
fn rename_with_retry(from: &Path, to: &Path) -> std::io::Result<()> {
    retry_windows_rename(|| fs::rename(from, to), std::thread::sleep)
}

/// `fsync` the directory the rename just published into.
///
/// `File::sync_all` on the file makes its bytes durable; it says nothing about
/// the directory entry that now names them, so a crash can leave the previous
/// contents (or, on a freshly created note, nothing at all). Not every
/// filesystem allows it — some network mounts refuse a directory handle — so a
/// failure is logged rather than failing a write that already landed.
#[cfg(unix)]
fn sync_parent_dir(parent: &Path) {
    match fs::File::open(parent) {
        Ok(dir) => {
            if let Err(error) = dir.sync_all() {
                log::debug!("[persist] fsync of {parent:?} failed: {error}");
            }
        }
        Err(error) => log::debug!("[persist] could not open {parent:?} to fsync: {error}"),
    }
}

fn open_atomic_temp(
    parent: &Path,
    file_name: &str,
    mode: Option<u32>,
) -> std::io::Result<(std::path::PathBuf, fs::File)> {
    const MAX_ATTEMPTS: usize = 32;

    for _ in 0..MAX_ATTEMPTS {
        let suffix = UnwrapErr(SysRng).next_u64();
        let tmp_path = parent.join(format!(
            ".{file_name}.{}.{suffix:016x}.tmp",
            std::process::id()
        ));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options
                .mode(mode.unwrap_or(0o600))
                .custom_flags(O_NOFOLLOW_FLAG);
        }
        #[cfg(not(unix))]
        let _ = mode;

        match options.open(&tmp_path) {
            Ok(file) => return Ok((tmp_path, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }

    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "could not reserve a unique atomic temporary file",
    ))
}

/// The rename puts a new file in place, so without this every note's creation
/// time would be its last save and the Index's Created sort would mean Modified.
/// Best effort: a save never fails over a timestamp. Linux has no call that sets
/// a birth time, so there it stays the time of the last save.
#[cfg(any(target_os = "macos", target_os = "ios", windows))]
fn keep_created(file: &fs::File, created: Option<std::time::SystemTime>) {
    #[cfg(target_os = "ios")]
    use std::os::ios::fs::FileTimesExt;
    #[cfg(target_os = "macos")]
    use std::os::macos::fs::FileTimesExt;
    #[cfg(windows)]
    use std::os::windows::fs::FileTimesExt;
    if let Some(created) = created {
        let _ = file.set_times(fs::FileTimes::new().set_created(created));
    }
}

#[cfg(not(any(target_os = "macos", target_os = "ios", windows)))]
fn keep_created(_file: &fs::File, _created: Option<std::time::SystemTime>) {}

#[cfg(target_os = "macos")]
fn copy_xattrs(source: &Path, destination: &fs::File) {
    use xattr::FileExt;
    let Ok(source) = fs::File::open(source) else {
        return;
    };
    let Ok(names) = source.list_xattr() else {
        return;
    };
    for name in names {
        if let Ok(Some(value)) = source.get_xattr(&name) {
            let _ = destination.set_xattr(&name, &value);
        }
    }
}

/// A path's last component, for error text that reaches the webview: the full
/// path would name the user's account and folder layout, and it survives the
/// frontend's redaction when it holds spaces.
pub(crate) fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "the file".to_string())
}

/// Atomically replace `path` after writing a securely created same-directory temp file.
pub(crate) fn write_atomic_with<F>(path: &Path, mode: Option<u32>, write: F) -> Result<(), String>
where
    F: FnOnce(&mut fs::File) -> Result<(), String>,
{
    write_atomic_checked(path, mode, false, write, || Ok(()))
}

pub(crate) fn write_atomic_checked<F>(
    path: &Path,
    mode: Option<u32>,
    preserve_xattrs: bool,
    write: F,
    before_rename: impl FnOnce() -> Result<(), String>,
) -> Result<(), String>
where
    F: FnOnce(&mut fs::File) -> Result<(), String>,
{
    write_atomic_created(
        path,
        mode,
        created_time(path),
        preserve_xattrs,
        write,
        before_rename,
        false,
    )
    .map(|_| ())
}

/// The error [`write_atomic_guarded`] returns when a file appeared at a path
/// that was free when the save began.
pub(crate) const DESTINATION_CHANGED: &str = "The file changed on disk during the save";

/// What a guarded replace pushed out of its destination.
#[derive(Debug, PartialEq)]
pub(crate) enum Displaced {
    /// The destination was free and the new file was created there.
    Nothing,
    /// The file the replace displaced, now at this hidden path beside it.
    Aside(std::path::PathBuf),
    /// Nothing was published, and the file that was at the destination is at
    /// this hidden path: a writer recreated the destination after it was set
    /// aside, or claiming the name failed and the file couldn't be put back.
    Raced(std::path::PathBuf),
    /// An unguarded replace, which keeps nothing.
    Unknown,
}

/// [`write_atomic_checked`] that keeps whatever the final rename displaces.
///
/// `before_rename` can only see the destination before the rename; a writer
/// outside the app's locks (a sync client, another app, a network share) can
/// still replace it in between. Swapping the temp file with the destination
/// in one call leaves exactly the displaced file under the temp name, so the
/// caller can compare it and keep it rather than lose it. A free destination
/// is claimed without replacing anything a writer created meanwhile.
pub(crate) fn write_atomic_guarded<F>(
    path: &Path,
    mode: Option<u32>,
    write: F,
    before_rename: impl FnOnce() -> Result<(), String>,
) -> Result<Displaced, String>
where
    F: FnOnce(&mut fs::File) -> Result<(), String>,
{
    write_atomic_created(
        path,
        mode,
        created_time(path),
        false,
        write,
        before_rename,
        true,
    )
}

#[cfg(test)]
thread_local! {
    /// Turns off the one-step replace (swap, or ReplaceFileW on Windows) so
    /// tests reach the set-aside fallback.
    pub(crate) static NO_SWAP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn one_step_replace_allowed() -> bool {
    #[cfg(test)]
    {
        !NO_SWAP.get()
    }
    #[cfg(not(test))]
    {
        true
    }
}

/// Exchange two existing names in one step.
#[cfg(not(windows))]
fn swap_names(a: &Path, b: &Path) -> std::io::Result<()> {
    #[cfg(any(target_os = "macos", target_os = "ios", target_os = "linux"))]
    {
        use std::os::unix::ffi::OsStrExt;
        let c = |path: &Path| {
            std::ffi::CString::new(path.as_os_str().as_bytes())
                .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))
        };
        let (a, b) = (c(a)?, c(b)?);
        // SAFETY: both pointers are NUL-terminated strings that outlive the call.
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        let status = unsafe { libc::renamex_np(a.as_ptr(), b.as_ptr(), libc::RENAME_SWAP) };
        // SAFETY: as above; AT_FDCWD resolves both relative to the working directory.
        #[cfg(target_os = "linux")]
        let status = unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                a.as_ptr(),
                libc::AT_FDCWD,
                b.as_ptr(),
                libc::RENAME_EXCHANGE,
            )
        };
        if status == 0 {
            Ok(())
        } else {
            Err(std::io::Error::last_os_error())
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "ios", target_os = "linux")))]
    {
        let _ = (a, b);
        Err(std::io::ErrorKind::Unsupported.into())
    }
}

/// `ReplaceFileW(path, tmp, backup)`: `tmp` takes `path`'s name in one step
/// and the file it replaced moves to `backup`, so the note is never missing
/// and a late edit lands in `backup` instead of being destroyed.
#[cfg(windows)]
fn replace_file(tmp: &Path, path: &Path, backup: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{ReplaceFileW, REPLACEFILE_IGNORE_MERGE_ERRORS};
    let wide =
        |path: &Path| -> Vec<u16> { path.as_os_str().encode_wide().chain(Some(0)).collect() };
    let (replaced, replacement, backup) = (wide(path), wide(tmp), wide(backup));
    // SAFETY: three NUL-terminated UTF-16 strings that outlive the call; the
    // two reserved arguments must be null.
    let ok = unsafe {
        ReplaceFileW(
            replaced.as_ptr(),
            replacement.as_ptr(),
            backup.as_ptr(),
            REPLACEFILE_IGNORE_MERGE_ERRORS,
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    if ok != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// Windows has no name swap, so the one-step replace is `ReplaceFileW`, with
/// the displaced file at `aside`. Its documented failures are settled so
/// nothing is lost; a volume that can't do it at all (FAT, some shares) gets
/// the set-aside fallback.
#[cfg(windows)]
fn replace_on_windows(
    tmp: &Path,
    path: &Path,
    aside: &Path,
    file_name: &str,
) -> Result<Displaced, String> {
    // A retry must never reuse a backup name an earlier attempt filled:
    // ReplaceFileW would overwrite it.
    let replaced = retry_windows_rename(
        || {
            if fs::symlink_metadata(aside).is_ok() {
                return Err(std::io::ErrorKind::AlreadyExists.into());
            }
            replace_file(tmp, path, aside)
        },
        std::thread::sleep,
    );
    match replaced {
        Ok(()) => Ok(Displaced::Aside(aside.to_path_buf())),
        Err(error) => settle_replace_failure(&error, tmp, path, aside, file_name),
    }
}

/// Leave nothing lost after `ReplaceFileW` failed with `error`.
#[cfg(windows)]
fn settle_replace_failure(
    error: &std::io::Error,
    tmp: &Path,
    path: &Path,
    aside: &Path,
    file_name: &str,
) -> Result<Displaced, String> {
    use windows_sys::Win32::Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED,
        ERROR_UNABLE_TO_MOVE_REPLACEMENT, ERROR_UNABLE_TO_MOVE_REPLACEMENT_2,
        ERROR_UNABLE_TO_REMOVE_REPLACED,
    };
    let code = error.raw_os_error().map(|code| code as u32);
    // ERROR_UNABLE_TO_MOVE_REPLACEMENT_2: the replaced file is now at `aside`,
    // the note's name is free and `tmp` still holds the save. Any other
    // failure that left a file at `aside` is settled the same way, so what
    // was displaced is always compared and kept.
    if code == Some(ERROR_UNABLE_TO_MOVE_REPLACEMENT_2) || fs::symlink_metadata(aside).is_ok() {
        return if fs::symlink_metadata(path).is_ok() {
            Ok(Displaced::Raced(aside.to_path_buf()))
        } else {
            claim_set_aside_name(tmp, path, aside, file_name)
        };
    }
    match code {
        // Both files keep their names: nothing changed, so the save fails
        // and the editor holds the edit.
        Some(ERROR_UNABLE_TO_MOVE_REPLACEMENT | ERROR_UNABLE_TO_REMOVE_REPLACED) => {
            Err(format!("Failed to write {file_name}: {error}"))
        }
        // The note was removed after `replace_keeping_displaced` found it;
        // a swap reports that the same way.
        Some(ERROR_FILE_NOT_FOUND) => Err(DESTINATION_CHANGED.to_string()),
        Some(ERROR_INVALID_FUNCTION | ERROR_NOT_SUPPORTED | ERROR_INVALID_PARAMETER) => {
            set_aside_and_claim(path, tmp, aside, file_name)
        }
        _ => Err(format!("Failed to write {file_name}: {error}")),
    }
}

fn replace_keeping_displaced(
    tmp: &Path,
    path: &Path,
    parent: &Path,
    file_name: &str,
) -> Result<Displaced, String> {
    let fail = |e: std::io::Error| format!("Failed to write {file_name}: {e}");
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return if move_new(tmp, path).map_err(fail)? {
                Ok(Displaced::Nothing)
            } else {
                Err(DESTINATION_CHANGED.to_string())
            };
        }
        Err(error) => return Err(fail(error)),
        Ok(_) => {}
    }
    let suffix = UnwrapErr(SysRng).next_u64();
    let aside = parent.join(format!(".{file_name}.{suffix:016x}.displaced"));
    if one_step_replace_allowed() {
        #[cfg(windows)]
        return replace_on_windows(tmp, path, &aside, file_name);
        #[cfg(not(windows))]
        match swap_names(tmp, path) {
            Ok(()) => return Ok(Displaced::Aside(tmp.to_path_buf())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(DESTINATION_CHANGED.to_string())
            }
            Err(_) => {}
        }
    }
    set_aside_and_claim(path, tmp, &aside, file_name)
}

/// The fallback where no one-step replace works (FAT, exFAT, some shares).
/// Renaming the destination aside moves whatever is there at that instant,
/// late edits included, and the new file then only claims a free name. A hard
/// link would capture the file only as it was when linked, and a rename over
/// the destination would destroy anything written after that. The note is
/// missing for that moment; hidden names and the watcher's debounce keep the
/// app itself from seeing it.
fn set_aside_and_claim(
    path: &Path,
    tmp: &Path,
    aside: &Path,
    file_name: &str,
) -> Result<Displaced, String> {
    #[cfg(windows)]
    let set_aside = rename_with_retry(path, aside);
    #[cfg(not(windows))]
    let set_aside = fs::rename(path, aside);
    match set_aside {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(DESTINATION_CHANGED.to_string())
        }
        Err(error) => return Err(format!("Failed to write {file_name}: {error}")),
    }
    claim_set_aside_name(tmp, path, aside, file_name)
}

/// Publish `tmp` at `path` now that its previous file is at `aside`. If a
/// writer took the name meanwhile, or claiming fails and the file can't go
/// back, `aside` is handed back as `Raced` so the caller keeps it.
fn claim_set_aside_name(
    tmp: &Path,
    path: &Path,
    aside: &Path,
    file_name: &str,
) -> Result<Displaced, String> {
    #[cfg(test)]
    if let Some(hook) = AFTER_SET_ASIDE.take() {
        hook(path);
    }
    match move_new(tmp, path) {
        Ok(true) => Ok(Displaced::Aside(aside.to_path_buf())),
        Ok(false) => Ok(Displaced::Raced(aside.to_path_buf())),
        Err(error) => {
            if !matches!(move_new(aside, path), Ok(true)) {
                return Ok(Displaced::Raced(aside.to_path_buf()));
            }
            Err(format!("Failed to write {file_name}: {error}"))
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Runs once between setting the destination aside and claiming its name.
    pub(crate) static AFTER_SET_ASIDE: std::cell::Cell<Option<fn(&Path)>> =
        const { std::cell::Cell::new(None) };
}

fn created_time(path: &Path) -> Option<std::time::SystemTime> {
    fs::metadata(path)
        .and_then(|metadata| metadata.created())
        .ok()
}

/// [`write_atomic`] for a note changing spelling (`.md` to or from `.md.locked`):
/// `path` keeps `created_from`'s creation time, as a rename would.
pub(crate) fn write_atomic_as(
    path: &Path,
    contents: &[u8],
    mode: Option<u32>,
    created_from: &Path,
) -> Result<(), String> {
    write_atomic_created(
        path,
        mode,
        created_time(created_from),
        false,
        |file| file.write_all(contents).map_err(|e| e.to_string()),
        || Ok(()),
        false,
    )
    .map(|_| ())
}

fn write_atomic_created<F>(
    path: &Path,
    mode: Option<u32>,
    created: Option<std::time::SystemTime>,
    preserve_xattrs: bool,
    write: F,
    before_rename: impl FnOnce() -> Result<(), String>,
    keep_displaced: bool,
) -> Result<Displaced, String>
where
    F: FnOnce(&mut fs::File) -> Result<(), String>,
{
    crate::folder_forges::check_write(path)?;
    let before_rename = || {
        crate::folder_forges::check_write(path)?;
        before_rename()
    };
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| format!("No parent directory for {}", display_name(path)))?;
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .ok_or_else(|| format!("Invalid file name for {}", display_name(path)))?;
    if fs::symlink_metadata(path)
        .map(|metadata| metadata.file_type().is_symlink())
        .unwrap_or(false)
    {
        return Err(format!(
            "Refusing to replace symlink {}",
            display_name(path)
        ));
    }

    let (tmp_path, mut file) = open_atomic_temp(parent, &file_name, mode)
        .map_err(|e| format!("Failed to write {}: {}", display_name(path), e))?;
    let result = (|| -> Result<(), String> {
        write(&mut file)?;
        #[cfg(target_os = "macos")]
        if preserve_xattrs {
            copy_xattrs(path, &file);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = preserve_xattrs;
        keep_created(&file, created);
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);
        Ok(())
    })()
    .map_err(|e| format!("Failed to write {}: {}", display_name(path), e));
    let result = result.and_then(|()| before_rename()).and_then(|()| {
        if keep_displaced {
            let displaced = replace_keeping_displaced(&tmp_path, path, parent, &file_name)?;
            if matches!(displaced, Displaced::Raced(_)) {
                let _ = fs::remove_file(&tmp_path);
            }
            #[cfg(unix)]
            sync_parent_dir(parent);
            return Ok(displaced);
        }
        #[cfg(windows)]
        {
            rename_with_retry(&tmp_path, path)
                .map_err(|e| format!("Failed to write {}: {e}", display_name(path)))?;
        }
        #[cfg(not(windows))]
        {
            fs::rename(&tmp_path, path)
                .map_err(|e| format!("Failed to write {}: {e}", display_name(path)))?;
            #[cfg(unix)]
            sync_parent_dir(parent);
        }
        Ok(Displaced::Unknown)
    });

    if result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    result
}

/// Atomically replace `path` after a same-directory temp write, a file `fsync`
/// and a directory `fsync`.
///
/// The temporary name has OS entropy, is reserved exclusively without following
/// symlinks, and receives its final mode at creation. On failure the prior
/// destination remains intact and the temporary file is removed.
pub(crate) fn write_atomic(path: &Path, contents: &[u8], mode: Option<u32>) -> Result<(), String> {
    write_atomic_with(path, mode, |file| {
        file.write_all(contents).map_err(|e| e.to_string())
    })
}

#[cfg(test)]
thread_local! {
    pub(crate) static NO_HARD_LINKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(crate) fn hard_link(from: &Path, to: &Path) -> std::io::Result<()> {
    #[cfg(all(test, unix))]
    if NO_HARD_LINKS.get() {
        return Err(std::io::Error::from_raw_os_error(libc::ENOTSUP));
    }
    fs::hard_link(from, to)
}

/// Publish a new file at `path` only if nothing is there yet. Returns
/// `Ok(false)`, leaving the existing file untouched, when the name is taken.
/// Readers see either nothing or the complete contents.
pub(crate) fn write_new(path: &Path, contents: &[u8], mode: Option<u32>) -> Result<bool, String> {
    crate::folder_forges::check_write(path)?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| format!("No parent directory for {}", display_name(path)))?;
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .ok_or_else(|| format!("Invalid file name for {}", display_name(path)))?;
    let fail = |e: std::io::Error| format!("Failed to write {}: {e}", display_name(path));
    let (tmp_path, mut file) = open_atomic_temp(parent, &file_name, mode).map_err(fail)?;
    let written = file.write_all(contents).and_then(|()| file.sync_all());
    drop(file);
    let result = written.and_then(|()| move_new(&tmp_path, path));
    let _ = fs::remove_file(&tmp_path);
    #[cfg(unix)]
    if matches!(result, Ok(true)) {
        sync_parent_dir(parent);
    }
    result.map_err(fail)
}

/// Move `from` to `to` only if `to` is free; `Ok(false)` leaves both untouched.
/// Volumes without hard links (FAT, exFAT, some shares) claim the name with an
/// exclusive create and rename over that empty claim, so `to` only ever holds
/// nothing, an empty file or the complete file.
pub(crate) fn move_new(from: &Path, to: &Path) -> std::io::Result<bool> {
    match hard_link(from, to) {
        Ok(()) => {
            let _ = fs::remove_file(from);
            return Ok(true);
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Ok(false),
        Err(_) => {}
    }
    match OpenOptions::new().write(true).create_new(true).open(to) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Ok(false),
        Err(e) => return Err(e),
    }
    fs::rename(from, to).map(|()| true).inspect_err(|_| {
        if fs::metadata(to).is_ok_and(|claim| claim.len() == 0) {
            let _ = fs::remove_file(to);
        }
    })
}

/// How every settings error begins, so the frontend can show it in place of
/// the note list instead of a generic failure.
pub(crate) const CONFIG_UNREADABLE: &str = "Moldavite's settings file can't be read";

/// The settings, or an error when `config.json` exists but can't be read or
/// parsed. Defaults are only for a missing file: falling back on a damaged
/// one would silently open the default local Forge, and the next settings
/// write would replace the user's real configuration with it.
pub(crate) fn try_read_config() -> Result<AppConfig, String> {
    try_read_config_at(&get_config_path())
}

pub(crate) fn try_read_config_at(path: &Path) -> Result<AppConfig, String> {
    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        // Gone settings aren't a first launch when a folder Forge was chosen.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            #[cfg(any(test, target_os = "ios"))]
            return Ok(AppConfig {
                active_folder_forge: crate::folder_forges::mirrored_selection(),
                ..AppConfig::default()
            });
            #[cfg(not(any(test, target_os = "ios")))]
            return Ok(AppConfig::default());
        }
        Err(error) => {
            return Err(format!(
                "{CONFIG_UNREADABLE} ({error}). Nothing was changed; check its permissions and restart Moldavite."
            ))
        }
    };
    serde_json::from_str(&content).map_err(|error| {
        let kept = match back_up_damaged_config(path, &content) {
            Some(name) => format!(" A copy was kept as {name}."),
            None => String::new(),
        };
        format!(
            "{CONFIG_UNREADABLE}: it is damaged ({error}).{kept} Fix or remove config.json in Moldavite's settings folder, then restart."
        )
    })
}

/// Settings are read by nearly every command, so the copy is named after its
/// contents and written once, not on every read.
fn back_up_damaged_config(path: &Path, content: &str) -> Option<String> {
    let digest = crate::commands::notes::sha256_hex(content);
    let name = format!("config.json.damaged-{}", &digest[..12]);
    let backup = path.with_file_name(&name);
    if backup.exists() || write_atomic(&backup, content.as_bytes(), Some(0o600)).is_ok() {
        Some(name)
    } else {
        None
    }
}

/// Settings that only tune a feature (semantic search, agent writes) and
/// never choose where notes live; a damaged file reads as the defaults here.
/// Anything that selects or rewrites storage must use [`try_read_config`].
pub(crate) fn read_config() -> AppConfig {
    try_read_config().unwrap_or_else(|error| {
        log::debug!("[config] {error}");
        AppConfig::default()
    })
}

pub(crate) fn write_config(config: &AppConfig) -> Result<(), String> {
    let config_path = get_config_path();

    if let Some(parent) = config_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create config directory: {}", e))?;
    }

    let json = serde_json::to_string_pretty(config).map_err(|e| e.to_string())?;
    write_atomic(&config_path, json.as_bytes(), Some(0o600))
        .map_err(|e| format!("Failed to write config: {}", e))?;
    crate::cloud_forge::remember_active(config.active_synced_forge);
    #[cfg(target_os = "ios")]
    if let Err(error) =
        crate::folder_forges::remember_selected(config.active_folder_forge.as_deref())
    {
        log::warn!("[folder forge] {error}");
    }

    Ok(())
}

pub(crate) fn read_trash_metadata() -> Result<TrashMetadata, String> {
    read_trash_metadata_at(&trusted_trash_metadata_path()?)
}

/// Unparseable metadata is renamed aside, since the next write would otherwise
/// orphan every trashed note it records. An unreadable file is an error: it may
/// be perfectly valid.
pub(crate) fn read_trash_metadata_at(metadata_path: &Path) -> Result<TrashMetadata, String> {
    if !metadata_path.exists() {
        return Ok(TrashMetadata::default());
    }
    let content = fs::read_to_string(metadata_path)
        .map_err(|e| format!("Failed to read trash metadata: {e}"))?;
    match serde_json::from_str::<TrashMetadata>(&content) {
        Ok(metadata) => Ok(metadata),
        Err(error) => {
            let stamp = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis();
            let aside = metadata_path.with_file_name(format!("metadata.json.corrupt-{stamp}"));
            fs::rename(metadata_path, &aside).map_err(|e| {
                format!("Trash metadata is unreadable and could not be set aside: {e}")
            })?;
            log::warn!("[trash] unreadable metadata ({error}) moved to {aside:?}");
            Ok(TrashMetadata::default())
        }
    }
}

pub(crate) fn write_trash_metadata(metadata: &TrashMetadata) -> Result<(), String> {
    ensure_trash_dir()?;
    write_trash_metadata_at(&trusted_trash_metadata_path()?, metadata)
}

const TRASH_NOT_ON_DEVICE: &str =
    "The Trash isn't on this device yet. Download the Forge in Files, then try again.";

/// The Trash's record of what it holds must be here, not a provider's
/// stand-in, before anything writes over it: the version elsewhere would be
/// lost. A folder that can't be checked counts as not here.
pub(crate) fn refuse_undelivered_trash_metadata(metadata_path: &Path) -> Result<(), String> {
    if crate::cloud_forge::undelivered_within(metadata_path)? {
        return Err(TRASH_NOT_ON_DEVICE.into());
    }
    Ok(())
}

/// Read, change and write the Trash metadata under its coordination. An
/// unchanged record isn't written.
pub(crate) fn update_trash_metadata_at(
    metadata_path: &Path,
    change: impl FnOnce(&mut TrashMetadata) + Send,
) -> Result<(), String> {
    let access = [crate::note_file_access::Access::write(metadata_path)];
    crate::note_file_access::transaction(&access, || {
        refuse_undelivered_trash_metadata(metadata_path)?;
        let mut metadata = read_trash_metadata_at(metadata_path)?;
        let before = serde_json::to_string(&metadata).map_err(|e| e.to_string())?;
        change(&mut metadata);
        if serde_json::to_string(&metadata).map_err(|e| e.to_string())? == before {
            return Ok(());
        }
        write_trash_metadata_at(metadata_path, &metadata)
    })
}

pub(crate) fn write_trash_metadata_at(
    metadata_path: &Path,
    metadata: &TrashMetadata,
) -> Result<(), String> {
    refuse_undelivered_trash_metadata(metadata_path)?;
    let json = serde_json::to_string_pretty(metadata).map_err(|e| e.to_string())?;
    write_atomic(metadata_path, json.as_bytes(), Some(0o600))
        .map_err(|e| format!("Failed to write trash metadata: {}", e))?;
    Ok(())
}

/// Build the full on-disk name (file or folder) from a base name and
/// optional extension.
fn build_name(base: &str, counter: Option<u32>, extension: Option<&str>) -> String {
    let with_counter = match counter {
        Some(n) => format!("{} ({})", base, n),
        None => base.to_string(),
    };
    match extension {
        Some(ext) => format!("{}.{}", with_counter, ext),
        None => with_counter,
    }
}

/// The other spelling of the same note address, for names that have one.
///
/// A locked note exists on disk only as `<name>.md.locked`, so `<name>.md` and
/// `<name>.md.locked` are two spellings of one note and neither is free while
/// the other is on disk. Only those two pair up: a folder, or a file with any
/// other extension, has no locked twin and must not be pushed aside by one.
fn paired_note_name(name: &str) -> Option<String> {
    if let Some(stem) = name.strip_suffix(".md.locked") {
        return Some(format!("{stem}.md"));
    }
    if name.ends_with(".md") {
        return Some(format!("{name}.locked"));
    }
    None
}

/// Whether `name` is already spoken for in `dir`, under either spelling.
///
/// Every note-name generator flows through here, so this is the one place that
/// has to know about locked notes. Without it a new note takes a locked note's
/// name, the two sit side by side under one address, the list shows the note
/// twice, and neither copy can be locked or unlocked again. In the synced Forge
/// a name iCloud lists is taken even while its contents are still remote.
pub(crate) fn name_is_taken(dir: &Path, name: &str) -> bool {
    let taken = |name: &str| {
        let path = dir.join(name);
        path.exists() || crate::cloud_forge::is_remote_name(&path)
    };
    taken(name) || paired_note_name(name).is_some_and(|paired| taken(&paired))
}

/// Whether `from` to `to` only changes case or Unicode form. On a
/// case-insensitive volume (the macOS and Windows default) `to` then "exists" as
/// `from` itself. Names must fold equal as well as resolve to one file, so two
/// hard links to one inode still collide.
pub(crate) fn is_case_only_rename(from: &Path, to: &Path) -> bool {
    let (Some(from_name), Some(to_name)) = (from.file_name(), to.file_name()) else {
        return false;
    };
    if from == to
        || from.parent() != to.parent()
        || !crate::wiki::same_note_name(&from_name.to_string_lossy(), &to_name.to_string_lossy())
    {
        return false;
    }
    same_file(from, to)
}

pub(crate) fn same_file(from: &Path, to: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (fs::symlink_metadata(from), fs::symlink_metadata(to)) {
            (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    match (fs::canonicalize(from), fs::canonicalize(to)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Core uniqueness search shared by file and folder name generation.
///
/// If `extension` is `Some(ext)`, the returned name is `"<base>.<ext>"`
/// (or `"<base> (N).<ext>"`). If `None`, the returned name has no
/// extension (folder case).
fn generate_unique_name(dir: &Path, base_name: &str, extension: Option<&str>) -> String {
    let initial = build_name(base_name, None, extension);
    if !name_is_taken(dir, &initial) {
        return initial;
    }

    // Strip any existing " (N)" suffix so we don't produce "foo (2) (2)".
    let (actual_base, start_num) = COUNTER_SUFFIX_RE
        .captures(base_name)
        .and_then(|caps| {
            let base = caps.get(1)?.as_str().to_string();
            let n = caps.get(2)?.as_str().parse::<u32>().ok()?;
            Some((base, n))
        })
        .unwrap_or_else(|| (base_name.to_string(), 1));

    // Start from 2 if this is a fresh duplicate, or from existing number + 1.
    let mut counter = if start_num == 1 {
        2
    } else {
        match start_num.checked_add(1) {
            Some(next) => next,
            None => return timestamped_name(&actual_base, extension),
        }
    };

    loop {
        let candidate = build_name(&actual_base, Some(counter), extension);
        if !name_is_taken(dir, &candidate) {
            return candidate;
        }
        let Some(next) = counter.checked_add(1) else {
            return timestamped_name(&actual_base, extension);
        };
        counter = next;
        if counter > 10_000 {
            return timestamped_name(&actual_base, extension);
        }
    }
}

fn timestamped_name(base: &str, extension: Option<&str>) -> String {
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as u32;
    build_name(base, Some(timestamp), extension)
}

/// Generate a unique filename in the given directory.
/// If "name.md" exists, tries "name (2).md", "name (3).md", etc. A locked note
/// occupies both spellings of its name, so "name.md.locked" blocks "name.md"
/// and vice versa.
pub(crate) fn generate_unique_filename(dir: &Path, base_name: &str, extension: &str) -> String {
    generate_unique_name(dir, base_name, Some(extension))
}

/// Generate a unique folder name in the given directory.
pub(crate) fn generate_unique_folder_name(parent_dir: &Path, base_name: &str) -> String {
    generate_unique_name(parent_dir, base_name, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn finding_15_write_errors_name_the_file_not_its_full_path() {
        let tmp = TempDir::new("error-names");
        let folder = tmp.0.join("Dropbox Provider/Client");
        let error = write_atomic(&folder.join("Plan.md"), b"x", None).unwrap_err();
        assert!(error.contains("Plan.md"), "{error}");
        assert!(!error.contains("Dropbox Provider"), "{error}");
        assert!(!error.contains(&*tmp.0.to_string_lossy()), "{error}");
    }

    #[test]
    fn finding_10_a_damaged_config_is_an_error_and_is_kept() {
        let tmp = TempDir::new("config-damaged");
        let path = tmp.0.join("config.json");
        assert_eq!(
            try_read_config_at(&path).unwrap().forges_root,
            None,
            "only a missing file means defaults"
        );

        let truncated = r#"{"forges_root":"/Volumes/Notes","active_forge":"Wo"#;
        fs::write(&path, truncated).unwrap();
        let error = try_read_config_at(&path).unwrap_err();
        assert!(error.starts_with(CONFIG_UNREADABLE), "{error}");
        assert!(!error.contains("/Volumes"), "{error}");
        assert_eq!(fs::read_to_string(&path).unwrap(), truncated);
        let backups = |dir: &Path| {
            fs::read_dir(dir)
                .unwrap()
                .flatten()
                .filter(|entry| entry.file_name().to_string_lossy().contains("damaged"))
                .map(|entry| fs::read_to_string(entry.path()).unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(backups(&tmp.0), [truncated]);
        assert!(try_read_config_at(&path).is_err());
        assert_eq!(backups(&tmp.0).len(), 1, "one copy, not one per read");

        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        let error = try_read_config_at(&path).unwrap_err();
        assert!(error.starts_with(CONFIG_UNREADABLE), "{error}");
    }

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let base = std::env::temp_dir().join(format!(
                "moldavite-persist-{}-{}",
                tag,
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir_all(&base).unwrap();
            Self(base)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(windows)]
    mod replace_file_w {
        use super::*;

        fn names(dir: &Path) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(dir)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        }

        fn guarded(path: &Path, late: fn(&Path)) -> Result<Displaced, String> {
            write_atomic_guarded(
                path,
                None,
                |file| file.write_all(b"mine").map_err(|e| e.to_string()),
                || {
                    late(path);
                    Ok(())
                },
            )
        }

        // The panicking hook proves the publish went through ReplaceFileW:
        // only the set-aside fallback runs it.
        fn forbid_set_aside() {
            AFTER_SET_ASIDE.set(Some(|_| panic!("took the set-aside fallback")));
        }

        #[test]
        fn a_late_edit_lands_in_the_backup_and_the_note_is_replaced() {
            let tmp = TempDir::new("replacefile-late");
            let note = tmp.path().join("note.md");
            fs::write(&note, "base").unwrap();
            forbid_set_aside();
            let displaced = guarded(&note, |path| fs::write(path, "theirs").unwrap());
            AFTER_SET_ASIDE.set(None);
            let Displaced::Aside(backup) = displaced.unwrap() else {
                panic!("expected the replaced file to be kept");
            };
            assert_eq!(fs::read_to_string(&note).unwrap(), "mine");
            assert_eq!(fs::read_to_string(&backup).unwrap(), "theirs");
            assert_eq!(names(tmp.path()).len(), 2);
        }

        #[test]
        fn a_missing_destination_is_created_without_a_backup() {
            let tmp = TempDir::new("replacefile-missing");
            let note = tmp.path().join("note.md");
            assert_eq!(guarded(&note, |_| {}).unwrap(), Displaced::Nothing);
            assert_eq!(fs::read_to_string(&note).unwrap(), "mine");
            assert_eq!(names(tmp.path()), ["note.md"]);
        }

        fn settled(code: u32) -> (TempDir, PathBuf, PathBuf, Result<Displaced, String>) {
            let tmp = TempDir::new("replacefile-failure");
            let note = tmp.path().join("note.md");
            let staged = tmp.path().join(".note.md.tmp");
            let aside = tmp.path().join(".note.md.1.displaced");
            fs::write(&staged, "mine").unwrap();
            if code == windows_sys::Win32::Foundation::ERROR_UNABLE_TO_MOVE_REPLACEMENT_2 {
                // What that failure leaves: the replaced file at the backup
                // name and the note's own name free.
                fs::write(&aside, "theirs").unwrap();
            } else {
                fs::write(&note, "theirs").unwrap();
            }
            let error = std::io::Error::from_raw_os_error(code as i32);
            let result = settle_replace_failure(&error, &staged, &note, &aside, "note.md");
            (tmp, note, aside, result)
        }

        #[test]
        fn unable_to_move_replacement_2_finishes_the_publish_and_keeps_the_backup() {
            let (_tmp, note, aside, result) =
                settled(windows_sys::Win32::Foundation::ERROR_UNABLE_TO_MOVE_REPLACEMENT_2);
            assert_eq!(result.unwrap(), Displaced::Aside(aside.clone()));
            assert_eq!(fs::read_to_string(note).unwrap(), "mine");
            assert_eq!(fs::read_to_string(aside).unwrap(), "theirs");
        }

        #[test]
        fn failures_that_keep_both_names_change_nothing() {
            use windows_sys::Win32::Foundation::{
                ERROR_UNABLE_TO_MOVE_REPLACEMENT, ERROR_UNABLE_TO_REMOVE_REPLACED,
            };
            for code in [
                ERROR_UNABLE_TO_MOVE_REPLACEMENT,
                ERROR_UNABLE_TO_REMOVE_REPLACED,
            ] {
                let (tmp, note, _aside, result) = settled(code);
                assert!(result.is_err(), "{code}");
                assert_eq!(fs::read_to_string(note).unwrap(), "theirs", "{code}");
                assert_eq!(names(tmp.path()), [".note.md.tmp", "note.md"], "{code}");
            }
        }

        #[test]
        fn an_unsupported_volume_falls_back_to_setting_the_note_aside() {
            let (_tmp, note, aside, result) =
                settled(windows_sys::Win32::Foundation::ERROR_NOT_SUPPORTED);
            assert_eq!(result.unwrap(), Displaced::Aside(aside.clone()));
            assert_eq!(fs::read_to_string(note).unwrap(), "mine");
            assert_eq!(fs::read_to_string(aside).unwrap(), "theirs");
        }
    }

    #[test]
    fn write_atomic_creates_file_with_content_and_mode() {
        let tmp = TempDir::new("atomic-basic");
        let path = tmp.path().join("note.md");
        write_atomic(&path, b"hello world", Some(0o600)).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "hello world");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }

    #[test]
    fn write_atomic_replaces_existing_and_leaves_no_temp_files() {
        let tmp = TempDir::new("atomic-replace");
        let path = tmp.path().join("note.md");
        write_atomic(&path, b"first", None).unwrap();
        write_atomic(&path, b"second", None).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "second");
        let leftovers: Vec<_> = fs::read_dir(tmp.path())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
    }

    #[test]
    fn write_new_publishes_once_and_never_replaces() {
        let tmp = TempDir::new("write-new");
        let path = tmp.path().join("note.md");
        assert_eq!(write_new(&path, b"agent", Some(0o600)), Ok(true));
        assert_eq!(write_new(&path, b"", Some(0o600)), Ok(false));
        assert_eq!(fs::read_to_string(&path).unwrap(), "agent");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    }

    #[test]
    fn pre_rename_check_runs_after_the_temp_write_and_leaves_external_changes_intact() {
        let tmp = TempDir::new("pre-rename");
        let path = tmp.path().join("note.md");
        fs::write(&path, "before").unwrap();
        let result = write_atomic_checked(
            &path,
            None,
            false,
            |file| {
                file.write_all(b"mine").unwrap();
                fs::write(&path, "external").unwrap();
                Ok(())
            },
            || {
                assert_eq!(fs::read_to_string(&path).unwrap(), "external");
                let temp = fs::read_dir(tmp.path())
                    .unwrap()
                    .flatten()
                    .find(|entry| entry.path() != path)
                    .unwrap();
                assert_eq!(fs::read(temp.path()).unwrap(), b"mine");
                Err("conflict:external".into())
            },
        );
        assert_eq!(result.unwrap_err(), "conflict:external");
        assert_eq!(fs::read_to_string(&path).unwrap(), "external");
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn write_atomic_keeps_the_creation_time() {
        let tmp = TempDir::new("atomic-created");
        let path = tmp.path().join("note.md");
        write_atomic(&path, b"first", None).unwrap();
        let created = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
        keep_created(
            &fs::OpenOptions::new().write(true).open(&path).unwrap(),
            Some(created),
        );
        assert_eq!(fs::metadata(&path).unwrap().created().unwrap(), created);

        write_atomic(&path, b"second", None).unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), "second");
        assert_eq!(fs::metadata(&path).unwrap().created().unwrap(), created);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn ordinary_atomic_writes_do_not_copy_xattrs() {
        let tmp = TempDir::new("atomic-xattrs");
        let path = tmp.path().join("note.md");
        fs::write(&path, "first").unwrap();
        xattr::set(&path, "user.moldavite-test", b"original inode").unwrap();
        write_atomic(&path, b"second", None).unwrap();
        assert_eq!(xattr::get(&path, "user.moldavite-test").unwrap(), None);
    }

    #[test]
    fn write_atomic_fails_for_missing_parent() {
        let tmp = TempDir::new("atomic-noparent");
        let path = tmp.path().join("nope").join("note.md");
        assert!(write_atomic(&path, b"x", None).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn security_regression_write_atomic_ignores_predictable_temp_symlink() {
        use std::os::unix::fs::symlink;

        let tmp = TempDir::new("atomic-temp-symlink");
        let path = tmp.path().join("note.md");
        let outside = tmp.path().join("outside-secret");
        fs::write(&outside, "must survive").unwrap();
        let predictable = tmp
            .path()
            .join(format!(".note.md.{}.0.tmp", std::process::id()));
        symlink(&outside, predictable).unwrap();

        write_atomic(&path, b"new note", Some(0o600)).unwrap();

        assert_eq!(fs::read_to_string(&outside).unwrap(), "must survive");
        assert_eq!(fs::read_to_string(&path).unwrap(), "new note");
        assert!(!fs::symlink_metadata(path).unwrap().file_type().is_symlink());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn write_atomic_retries_a_real_windows_sharing_violation() {
        use std::fs::OpenOptions;
        use std::os::windows::fs::OpenOptionsExt;
        use std::sync::mpsc;
        use std::thread;
        use std::time::Duration;

        const FILE_SHARE_READ: u32 = 0x0000_0001;
        const FILE_SHARE_WRITE: u32 = 0x0000_0002;

        let tmp = TempDir::new("atomic-sharing-violation");
        let path = tmp.path().join("note.md");
        fs::write(&path, "before").unwrap();

        // Omitting FILE_SHARE_DELETE makes MoveFileExW unable to replace the
        // destination until this handle closes.
        let blocking_handle = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(&path)
            .unwrap();

        let probe_path = tmp.path().join("probe.md");
        fs::write(&probe_path, "probe").unwrap();
        let probe_error = fs::rename(&probe_path, &path).unwrap_err();
        assert!(
            matches!(probe_error.raw_os_error(), Some(5) | Some(32)),
            "expected a Windows sharing violation, got {probe_error:?}"
        );
        assert!(probe_path.exists());
        fs::remove_file(probe_path).unwrap();

        let (started_tx, started_rx) = mpsc::channel();
        let releaser = thread::spawn(move || {
            started_tx.send(()).unwrap();
            thread::sleep(Duration::from_millis(50));
            drop(blocking_handle);
        });
        started_rx.recv().unwrap();

        let result = write_atomic(&path, b"after", None);
        releaser.join().unwrap();
        result.unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), "after");
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_rename_does_not_retry_a_permanent_error() {
        use std::cell::Cell;

        let tmp = TempDir::new("atomic-missing-parent");
        let source = tmp.path().join("source.md");
        let missing_destination = tmp.path().join("missing").join("note.md");
        fs::write(&source, "content").unwrap();

        let attempts = Cell::new(0);
        let sleeps = Cell::new(0);
        let error = retry_windows_rename(
            || {
                attempts.set(attempts.get() + 1);
                fs::rename(&source, &missing_destination)
            },
            |_| sleeps.set(sleeps.get() + 1),
        )
        .unwrap_err();

        assert!(!is_transient_windows_rename_error(&error));
        assert_eq!(attempts.get(), 1);
        assert_eq!(sleeps.get(), 0);
        assert!(source.exists());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_rename_exhaustion_returns_actionable_error() {
        use std::cell::Cell;

        let attempts = Cell::new(0);
        let sleeps = Cell::new(0);
        let error = retry_windows_rename(
            || {
                attempts.set(attempts.get() + 1);
                Err(std::io::Error::from_raw_os_error(32))
            },
            |_| sleeps.set(sleeps.get() + 1),
        )
        .unwrap_err();

        assert_eq!(attempts.get(), WINDOWS_RENAME_RETRY_DELAYS.len() + 1);
        assert_eq!(sleeps.get(), WINDOWS_RENAME_RETRY_DELAYS.len());
        assert_eq!(error.to_string(), WINDOWS_RENAME_BUSY_MESSAGE);
    }

    #[test]
    fn unreadable_trash_metadata_is_kept_aside_rather_than_overwritten() {
        let tmp = TempDir::new("trash-corrupt");
        let path = tmp.path().join("metadata.json");
        fs::write(&path, "{\"items\": [ truncated").unwrap();

        let metadata = read_trash_metadata_at(&path).unwrap();

        assert!(metadata.items.is_empty());
        let kept: Vec<String> = fs::read_dir(tmp.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("metadata.json.corrupt-"))
            .collect();
        assert_eq!(kept.len(), 1, "the unreadable metadata must be preserved");
        assert_eq!(
            fs::read_to_string(tmp.path().join(&kept[0])).unwrap(),
            "{\"items\": [ truncated"
        );
    }

    #[test]
    fn unique_filename_returns_base_when_free() {
        let tmp = TempDir::new("unique-free");
        let name = generate_unique_filename(tmp.path(), "hello", "md");
        assert_eq!(name, "hello.md");
    }

    #[test]
    fn unique_filename_appends_counter_on_collision() {
        let tmp = TempDir::new("unique-collide");
        fs::write(tmp.path().join("hello.md"), "").unwrap();
        let name = generate_unique_filename(tmp.path(), "hello", "md");
        assert_eq!(name, "hello (2).md");
    }

    #[test]
    fn unique_filename_increments_over_multiple_collisions() {
        let tmp = TempDir::new("unique-multi");
        for n in ["hello.md", "hello (2).md", "hello (3).md"] {
            fs::write(tmp.path().join(n), "").unwrap();
        }
        let name = generate_unique_filename(tmp.path(), "hello", "md");
        assert_eq!(name, "hello (4).md");
    }

    #[test]
    fn generated_names_are_valid_rename_targets() {
        let tmp = TempDir::new("unique-renamable");
        fs::write(tmp.path().join("Untitled.md"), "").unwrap();
        let name = generate_unique_filename(tmp.path(), "Untitled", "md");
        assert_eq!(name, "Untitled (2).md");
        assert!(crate::validation::is_safe_filename(&name));
        assert!(crate::validation::is_safe_filename("Untitled (3).md"));
    }

    #[test]
    fn unique_filename_does_not_double_counter_suffix() {
        let tmp = TempDir::new("unique-nodouble");
        fs::write(tmp.path().join("hello (2).md"), "").unwrap();
        let name = generate_unique_filename(tmp.path(), "hello (2)", "md");
        assert_eq!(name, "hello (3).md");
    }

    #[test]
    fn security_regression_duplicate_counter_does_not_overflow() {
        let tmp = TempDir::new("unique-overflow");
        fs::write(tmp.path().join("hello (4294967295).md"), "").unwrap();

        let name = generate_unique_filename(tmp.path(), "hello (4294967295)", "md");

        assert_ne!(name, "hello (4294967295).md");
    }

    #[test]
    fn regression_unique_filename_treats_a_locked_note_as_taken() {
        // A locked note lives on disk only under its `.locked` spelling, so the
        // plaintext name it still owns looked free and a new note took it,
        // leaving `hello.md` and `hello.md.locked` side by side.
        let tmp = TempDir::new("unique-locked");
        fs::write(tmp.path().join("hello.md.locked"), "").unwrap();

        let name = generate_unique_filename(tmp.path(), "hello", "md");

        assert_eq!(name, "hello (2).md");
    }

    #[test]
    fn regression_unique_locked_filename_avoids_an_existing_plaintext_note() {
        // The same collision from the other side: a name asked for with the
        // `md.locked` extension must not land beside a plaintext note that
        // already owns the name.
        let tmp = TempDir::new("unique-locked-restore");
        fs::write(tmp.path().join("hello.md"), "").unwrap();

        let name = generate_unique_filename(tmp.path(), "hello", "md.locked");

        assert_eq!(name, "hello (2).md.locked");
    }

    #[test]
    fn only_markdown_notes_have_a_locked_twin() {
        // Pins the boundary of the rule above rather than a past bug: nothing
        // but `.md`/`.md.locked` pairs up, so an unrelated `.locked` entry must
        // not push a folder or another file type aside.
        let tmp = TempDir::new("unique-locked-boundary");
        fs::create_dir(tmp.path().join("projects.locked")).unwrap();
        fs::write(tmp.path().join("photo.png.locked"), "").unwrap();

        assert_eq!(
            generate_unique_folder_name(tmp.path(), "projects"),
            "projects"
        );
        assert_eq!(
            generate_unique_filename(tmp.path(), "photo", "png"),
            "photo.png"
        );
    }

    #[test]
    fn unique_folder_name_returns_base_when_free() {
        let tmp = TempDir::new("unique-folder-free");
        let name = generate_unique_folder_name(tmp.path(), "projects");
        assert_eq!(name, "projects");
    }

    #[test]
    fn unique_folder_name_appends_counter_on_collision() {
        let tmp = TempDir::new("unique-folder-collide");
        fs::create_dir(tmp.path().join("projects")).unwrap();
        let name = generate_unique_folder_name(tmp.path(), "projects");
        assert_eq!(name, "projects (2)");
    }
}
