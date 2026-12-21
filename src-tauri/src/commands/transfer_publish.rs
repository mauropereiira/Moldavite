use std::fs;
use std::io::{self, Write};
use std::path::Path;

#[cfg(any(target_vendor = "apple", target_os = "linux"))]
fn rename_new(source: &Path, destination: &Path) -> io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    let from = CString::new(source.as_os_str().as_bytes())?;
    let to = CString::new(destination.as_os_str().as_bytes())?;
    #[cfg(target_vendor = "apple")]
    let status = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
    #[cfg(target_os = "linux")]
    let status = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(windows)]
fn rename_new(source: &Path, destination: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileW(from: *const u16, to: *const u16) -> i32;
    }
    let wide = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>()
    };
    let from = wide(source);
    let to = wide(destination);
    if unsafe { MoveFileW(from.as_ptr(), to.as_ptr()) } != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn create_private(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

pub(super) fn install(source: &Path, destination: &Path) -> Result<(), String> {
    #[cfg(test)]
    let no_links = super::tests::transfer::NO_LINKS.get();
    #[cfg(not(test))]
    let no_links = false;
    if !no_links && fs::hard_link(source, destination).is_ok() {
        return Ok(());
    }
    #[cfg(any(target_vendor = "apple", target_os = "linux", windows))]
    match rename_new(source, destination) {
        Ok(()) => return Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(e.to_string()),
        Err(_) => {}
    }
    copy_new(source, destination)
}

pub(super) fn copy_new(source: &Path, destination: &Path) -> Result<(), String> {
    let mut input = fs::File::open(source).map_err(|e| e.to_string())?;
    let mut output = create_private(destination).map_err(|e| e.to_string())?;
    io::copy(&mut input, &mut output)
        .and_then(|_| output.sync_all())
        .map_err(|e| format!("Incomplete copy of {}: {e}", destination.display()))
}

pub(super) fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if super::destination_is_taken(path) {
        return Err("A file with this name already exists".into());
    }
    let temp = path.with_file_name(format!(
        ".moldavite-export-{:032x}.tmp",
        rand::random::<u128>()
    ));
    let mut file = create_private(&temp).map_err(|e| e.to_string())?;
    let result = file.write_all(bytes).and_then(|_| file.sync_all());
    drop(file);
    let result = result
        .map_err(|e| e.to_string())
        .and_then(|_| install(&temp, path));
    let _ = fs::remove_file(temp);
    result
}
