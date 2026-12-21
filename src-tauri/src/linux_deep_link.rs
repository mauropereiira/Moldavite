use std::path::Path;
use std::process::Command;

const HANDLER: &str = "moldavite-handler.desktop";
const MIME: &str = "x-scheme-handler/moldavite";

#[cfg(target_os = "linux")]
pub(super) fn register() -> Result<(), String> {
    let dir = dirs::data_dir().ok_or("Cannot locate the desktop data directory")?;
    let binary = crate::paths::app_binary_path()?;
    let exe = binary
        .to_str()
        .ok_or("Invalid UTF-8 in the executable path")?;
    register_in(&dir.join("applications"), exe, |name| Command::new(name))
}

fn desktop_exec(exe: &str) -> String {
    // Desktop entries unescape string values before parsing Exec arguments.
    let mut quoted = String::from("\"");
    for c in exe.chars() {
        match c {
            '\\' => quoted.push_str(r"\\\\"),
            '"' | '$' | '`' => {
                quoted.push_str(r"\\");
                quoted.push(c);
            }
            '%' => quoted.push_str("%%"),
            '\n' => quoted.push_str(r"\n"),
            '\r' => quoted.push_str(r"\r"),
            '\t' => quoted.push_str(r"\t"),
            _ => quoted.push(c),
        }
    }
    quoted.push_str("\" %u");
    quoted
}

fn register_in(dir: &Path, exe: &str, command: impl Fn(&str) -> Command) -> Result<(), String> {
    let path = dir.join(HANDLER);
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=Moldavite\nExec={}\nTerminal=false\nMimeType={MIME};\nNoDisplay=true\n",
        desktop_exec(exe)
    );
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    if std::fs::read_to_string(&path).ok().as_deref() != Some(&entry) {
        crate::persist::write_atomic(&path, entry.as_bytes(), Some(0o600))?;
    }
    for helper in [
        command("update-desktop-database").arg(dir),
        command("xdg-mime").args(["default", HANDLER, MIME]),
    ] {
        match helper.status() {
            Ok(status) if status.success() => {}
            Ok(status) => log::warn!("[deep-link] {helper:?} exited with {status}"),
            Err(error) => log::warn!("[deep-link] could not run {helper:?}: {error}"),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_helpers_do_not_abort_registration_or_refresh() {
        let dir = std::env::temp_dir().join(format!("moldavite-handler-{}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        for exe in ["/My Apps/Moldavite", "/Moved Apps/Moldavite"] {
            register_in(&dir, exe, |name| Command::new(dir.join(name))).unwrap();
            let entry = std::fs::read_to_string(dir.join(HANDLER)).unwrap();
            assert!(entry
                .lines()
                .any(|line| line == format!("Exec=\"{exe}\" %u")));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn desktop_exec_keeps_the_appimage_and_url_separate() {
        assert_eq!(
            desktop_exec("/home/me/My Apps/M.AppImage"),
            r#""/home/me/My Apps/M.AppImage" %u"#
        );
    }

    #[test]
    fn desktop_exec_escapes_reserved_characters_and_field_codes() {
        assert_eq!(desktop_exec(r#"/a\b"$`%u"#), r#""/a\\\\b\\"\\$\\`%%u" %u"#);
    }
}
