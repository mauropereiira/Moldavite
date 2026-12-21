use std::fs;
use std::io::{self, Read};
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

fn publish(source: &Path, destination: &Path) -> io::Result<()> {
    #[cfg(test)]
    let no_links = super::tests::transfer::NO_LINKS.get();
    #[cfg(not(test))]
    let no_links = false;
    if !no_links && fs::hard_link(source, destination).is_ok() {
        return Ok(());
    }
    // Volumes report a missing no-replace rename differently (ENOTSUP,
    // EINVAL, ENOSYS, or errno 45 on macOS FAT32 and exFAT), so anything but
    // a taken name falls back. The reservation itself is still exclusive.
    match exclusive_rename(source, destination) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => {
            rename_over_reservation(source, destination)
        }
        result => result,
    }
}

fn exclusive_rename(source: &Path, destination: &Path) -> io::Result<()> {
    #[cfg(test)]
    if super::tests::transfer::NO_EXCLUSIVE_RENAME.get() {
        // What macOS returns on FAT32 and exFAT (errno 45), which Rust does
        // not class as Unsupported.
        #[cfg(unix)]
        return Err(io::Error::from_raw_os_error(libc::ENOTSUP));
        #[cfg(not(unix))]
        return Err(io::ErrorKind::Unsupported.into());
    }
    #[cfg(any(target_vendor = "apple", target_os = "linux", windows))]
    return rename_new(source, destination);
    #[cfg(not(any(target_vendor = "apple", target_os = "linux", windows)))]
    Err(io::ErrorKind::Unsupported.into())
}

/// For volumes with neither hard links nor a no-replace rename (FAT, some
/// network shares): claim the name with an exclusive create, which every file
/// system supports, then move the finished file over that empty claim. The
/// name only ever holds nothing, an empty file or the complete file.
fn rename_over_reservation(source: &Path, destination: &Path) -> io::Result<()> {
    drop(create_private(destination)?);
    fs::rename(source, destination).inspect_err(|_| {
        // Only our own empty claim: never a file someone wrote meanwhile.
        if fs::symlink_metadata(destination).is_ok_and(|claim| claim.is_file() && claim.len() == 0)
        {
            let _ = fs::remove_file(destination);
        }
    })
}

pub(super) fn install(source: &Path, destination: &Path) -> Result<(), String> {
    #[cfg(test)]
    if super::tests::transfer::FAIL_COPY.get() {
        return copy_new(source, destination);
    }
    match publish(source, destination) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(e.to_string()),
        Err(_) => copy_new(source, destination),
    }
}

pub(super) fn copy_new(source: &Path, destination: &Path) -> Result<(), String> {
    let input = fs::File::open(source).map_err(|e| e.to_string())?;
    write_new(destination, input)
}

pub(super) fn write_new(path: &Path, mut input: impl Read) -> Result<(), String> {
    if super::destination_is_taken(path) {
        return Err("A file with this name already exists".into());
    }
    let temp = path.with_file_name(format!(
        ".moldavite-export-{:032x}.tmp",
        rand::random::<u128>()
    ));
    let mut file = create_private(&temp).map_err(|e| e.to_string())?;
    let result = (|| -> io::Result<()> {
        #[cfg(test)]
        if super::tests::transfer::FAIL_COPY.get() {
            io::copy(&mut input.take(1), &mut file)?;
            return Err(io::ErrorKind::StorageFull.into());
        }
        io::copy(&mut input, &mut file)?;
        file.sync_all()?;
        drop(file);
        publish(&temp, path)
    })();
    let cleanup = fs::remove_file(&temp);
    result.map_err(|e| {
        let mut message = format!(
            "Cannot publish '{}': {e}",
            crate::persist::display_name(path)
        );
        if let Err(cleanup) = cleanup {
            if cleanup.kind() != io::ErrorKind::NotFound {
                message.push_str(&format!(
                    ". Cannot remove '{}': {cleanup}",
                    crate::persist::display_name(&temp)
                ));
            }
        }
        message
    })
}
