use super::*;

#[test]
fn empty_or_templates_only_cannot_replace() {
    let tmp = TempDir::new("empty");
    scaffold(&tmp.0);
    let path = tmp.0.join("empty.zip");
    fs::write(tmp.0.join("notes/keep.md"), "keep").unwrap();
    for names in [vec![], vec!["templates/only.json".to_string()]] {
        write_zip(&path, names);
        assert!(import_notes_into(&tmp.0, &path, false).is_err());
        assert!(tmp.0.join("notes/keep.md").is_file());
    }
}

#[test]
fn selection_cannot_replace() {
    let tmp = TempDir::new("selection");
    scaffold(&tmp.0);
    fs::write(tmp.0.join("notes/one.md"), "one").unwrap();
    let path = tmp.0.join("selection.zip");
    export_selected_mobile_notes(&tmp.0, &path, &["notes/one.md".into()]).unwrap();
    assert!(import_notes_into(&tmp.0, &path, false).is_err());
    import_notes_into(&tmp.0, &path, true).unwrap();
}

#[test]
fn staging_rejects_case_collisions() {
    let tmp = TempDir::new("case");
    scaffold(&tmp.0);
    if !tmp.0.join("NOTES").is_dir() {
        return;
    }
    let path = tmp.0.join("case.zip");
    write_zip(&path, ["notes/Memo.md", "notes/memo.md"].map(String::from));
    assert!(import_notes_into(&tmp.0, &path, false).is_err());
}

#[test]
fn staging_rejects_locked_twins() {
    let tmp = TempDir::new("twins");
    scaffold(&tmp.0);
    let path = tmp.0.join("twins.zip");
    write_zip(
        &path,
        ["notes/Memo.md", "notes/Memo.md.locked"].map(String::from),
    );
    assert!(import_notes_into(&tmp.0, &path, false).is_err());
}

#[test]
fn oversized_file_does_not_replace_backup() {
    let tmp = TempDir::new("large");
    scaffold(&tmp.0);
    let path = tmp.0.join("existing.zip");
    fs::write(&path, "previous").unwrap();
    fs::File::create(tmp.0.join("images/big"))
        .unwrap()
        .set_len(MAX_ENTRY_UNCOMPRESSED_SIZE + 1)
        .unwrap();
    assert!(export_notes_from(&tmp.0, &path).is_err());
    assert_eq!(fs::read(path).unwrap(), b"previous");
}

#[cfg(unix)]
#[test]
fn linked_category_is_not_exported() {
    let tmp = TempDir::new("link");
    let source = tmp.0.join("source");
    fs::create_dir(&source).unwrap();
    fs::create_dir(tmp.0.join("outside")).unwrap();
    std::os::unix::fs::symlink(tmp.0.join("outside"), source.join("images")).unwrap();
    assert!(export_notes_from(&source, &tmp.0.join("linked.zip")).is_err());
}

#[cfg(unix)]
#[test]
fn unreadable_subtree_fails_export() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = TempDir::new("unreadable");
    let dir = tmp.0.join("notes/blocked");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("missing.md"), "hidden").unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o000)).unwrap();
    let blocked = fs::read_dir(&dir).is_err();
    let result = export_notes_from(&tmp.0, &tmp.0.join("blocked.zip"));
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    if blocked {
        assert!(result.is_err());
    }
}

#[test]
fn failed_replace_keeps_templates() {
    let tmp = TempDir::new("templates");
    scaffold(&tmp.0);
    let path = tmp.0.join("backup.zip");
    let template = tmp.0.join("templates/one.json");
    fs::write(&template, "previous").unwrap();
    fs::remove_dir(tmp.0.join("images")).unwrap();
    fs::write(tmp.0.join("images"), "obstruction").unwrap();
    write_zip(
        &path,
        ["notes/new.md", "templates/one.json"].map(String::from),
    );
    assert!(import_notes_into(&tmp.0, &path, false).is_err());
    assert_eq!(fs::read(template).unwrap(), b"previous");
}

#[test]
fn differing_image_blocks_merge_before_notes() {
    let tmp = TempDir::new("images");
    scaffold(&tmp.0);
    let path = tmp.0.join("images.zip");
    fs::write(tmp.0.join("images/map.png"), "old").unwrap();
    write_zip(&path, ["notes/new.md", "images/map.png"].map(String::from));
    assert!(import_notes_into(&tmp.0, &path, true).is_err());
    assert!(!tmp.0.join("notes/new.md").is_file());
    fs::write(tmp.0.join("images/map.png"), "x").unwrap();
    assert_eq!(import_notes_into(&tmp.0, &path, true).unwrap().images, 0);
}

#[test]
fn empty_folders_survive_transfer() {
    let tmp = TempDir::new("empty-dir");
    scaffold(&tmp.0);
    let path = tmp.0.join("full.zip");
    fs::create_dir(tmp.0.join("notes/Empty")).unwrap();
    fs::write(tmp.0.join("notes/keep.md"), "keep").unwrap();
    export_notes_from(&tmp.0, &path).unwrap();
    import_notes_into(&tmp.0, &path, false).unwrap();
    assert!(tmp.0.join("notes/Empty").is_dir());
}

#[test]
fn weekly_is_not_daily() {
    let tmp = TempDir::new("weekly");
    scaffold(&tmp.0);
    let path = tmp.0.join("weekly.zip");
    write_zip(&path, ["weekly/2026-W01.md".to_string()]);
    let result = import_notes_into(&tmp.0, &path, true).unwrap();
    assert_eq!(result.daily_notes, 0);
    assert_eq!(serde_json::to_value(result).unwrap()["weeklyNotes"], 1);
}

#[test]
fn picker_json_with_spaces() {
    let tmp = TempDir::new("url");
    let path = tmp.0.join("my settings.json");
    fs::write(&path, "{}").unwrap();
    assert_eq!(
        import_settings_json(tauri::Url::from_file_path(path).unwrap().to_string()).unwrap(),
        "{}"
    );
}

#[test]
fn picker_zip_with_spaces() {
    let tmp = TempDir::new("zip-url");
    scaffold(&tmp.0);
    let path = tmp.0.join("My Forge.zip");
    write_zip(&path, ["notes/one.md".into()]);
    let url = tauri::Url::from_file_path(path).unwrap();
    assert!(import_notes_into(&tmp.0, Path::new(url.as_str()), true).is_ok());
}

#[test]
fn picker_backup_with_spaces() {
    let tmp = TempDir::new("backup-url");
    scaffold(&tmp.0);
    fs::write(tmp.0.join("notes/one.md"), "one").unwrap();
    let path = tmp.0.join("My Forge.moldavite-backup");
    export_encrypted_backup_from(&tmp.0, &path, "good password").unwrap();
    let url = tauri::Url::from_file_path(path).unwrap();
    assert!(
        import_encrypted_backup_into(&tmp.0, Path::new(url.as_str()), "good password", true)
            .is_ok()
    );
}

#[test]
fn remote_lock_blocks_plaintext_export() {
    let tmp = TempDir::new("remote");
    scaffold(&tmp.0);
    fs::write(tmp.0.join("notes/one.md"), "one").unwrap();
    let _snapshot = crate::cloud_forge::test_snapshot::install(&tmp.0, &["notes/one.md.locked"]);
    assert!(export_note_source(&tmp.0, "notes/one.md").is_err());
}

#[test]
fn preview_then_publish_unique_forge_without_mutating_current() {
    let tmp = TempDir::new("new-forge");
    let current = tmp.0.join("Work");
    scaffold(&current);
    fs::write(current.join("notes/keep.md"), "original").unwrap();
    let path = tmp.0.join("Work.zip");
    write_zip(
        &path,
        [
            "notes/keep.md",
            "weekly/one.md.locked",
            "images/map.png",
            "templates/a.json",
        ]
        .map(String::from),
    );
    let Outcome::Preview(expected) = transfer_file(
        &current,
        &tmp.0,
        &path,
        None,
        Some(Transfer::Preview),
        false,
    )
    .unwrap() else {
        panic!()
    };
    assert_eq!(expected.new_name, "Work 2");
    assert_eq!(expected.conflicts, 1);
    assert_eq!(expected.counts.bytes, 4);
    assert!(expected.legacy);
    assert_eq!(fs::read_dir(&tmp.0).unwrap().count(), 2);
    let request =
        serde_json::from_value(serde_json::json!({"mode":"new","expected":expected})).unwrap();
    transfer_file(&current, &tmp.0, &path, None, Some(request), false).unwrap();
    assert_eq!(
        fs::read(current.join("notes/keep.md")).unwrap(),
        b"original"
    );
    assert_eq!(
        fs::read(tmp.0.join("Work 2/weekly/one.md.locked")).unwrap(),
        b"x"
    );
    assert!(tmp.0.join("Work 2/.trash").is_dir());
}

#[test]
fn changing_archive_after_preview_cancels_replace() {
    let tmp = TempDir::new("changed");
    scaffold(&tmp.0);
    let path = tmp.0.join("restore.zip");
    write_zip(&path, ["notes/one.md".into()]);
    let Outcome::Preview(expected) =
        transfer_file(&tmp.0, &tmp.0, &path, None, Some(Transfer::Preview), false).unwrap()
    else {
        panic!()
    };
    write_zip(&path, ["notes/two.md".into()]);
    assert!(transfer_file(
        &tmp.0,
        &tmp.0,
        &path,
        None,
        Some(Transfer::Replace { expected }),
        false
    )
    .is_err());
    assert!(!tmp.0.join("notes/two.md").is_file());
}

#[test]
fn marker_count_mismatch_blocks_partial_restore() {
    let tmp = TempDir::new("partial");
    scaffold(&tmp.0);
    let path = tmp.0.join("restore.zip");
    let mut archive = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    let mut inventory = Inventory::default();
    inventory.record("notes/one.md", 1).unwrap();
    inventory.record("images/missing.png", 1).unwrap();
    inventory.mark(&mut archive, "forge").unwrap();
    archive
        .start_file("notes/one.md", SimpleFileOptions::default())
        .unwrap();
    archive.write_all(b"x").unwrap();
    archive.finish().unwrap();
    assert!(import_notes_into(&tmp.0, &path, false)
        .unwrap_err()
        .contains("Incomplete"));
}

#[test]
fn invalid_picker_paths_and_oversized_backup_are_refused() {
    let tmp = TempDir::new("invalid");
    let path = tmp.0.join("file.moldavite-backup");
    fs::File::create(&path)
        .unwrap()
        .set_len(MAX_BACKUP_BYTES + 1)
        .unwrap();
    assert!(read_backup(&path, "pw").unwrap_err().contains("too large"));
    assert!(picker_path(&path, "zip").is_err());
    for name in [
        "file://other/f.zip",
        "file:///tmp/x.zip?query",
        "file:///tmp/x.zip#frag",
        "https://example.com/f.zip",
        "a.zip",
    ] {
        assert!(picker_path(Path::new(name), "zip").is_err());
    }
}

#[test]
fn inventory_bounds_entries_and_total_across_categories() {
    let mut inventory = Inventory {
        entries: MAX_ARCHIVE_ENTRIES - 1,
        ..Default::default()
    };
    inventory.record("notes/Empty/", 0).unwrap();
    assert!(inventory.record("images/file", 0).is_err());
    let mut inventory = Inventory::default();
    inventory.counts.bytes = MAX_TOTAL_UNCOMPRESSED_SIZE - 1;
    inventory.record("daily/a.md", 1).unwrap();
    assert!(inventory.record("weekly/b.md", 1).is_err());
}

#[test]
fn folder_preview_lists_forges_without_scaffolding() {
    let tmp = TempDir::new("sync");
    let work = tmp.0.join("Work");
    scaffold(&work);
    scaffold(&tmp.0.join("Home"));
    fs::create_dir(tmp.0.join("Other")).unwrap();
    let result = folder_preview(&work, &tmp.0, "Home").unwrap();
    assert_eq!(result.names, ["Home", "Work"]);
    assert_eq!(result.selected_forge.as_deref(), Some("Work"));
    assert_eq!(result.active, "Home");
    assert_eq!(
        folder_preview(&tmp.0, &tmp.0, "Missing").unwrap().active,
        "Default"
    );
    assert!(!tmp.0.join("Default").is_dir());
    assert!(preview_forges_folder("relative".into()).is_err());
}

#[test]
fn bulk_export_never_uses_an_existing_destination() {
    let tmp = ExportTempDir::new("bulk");
    let target = tmp.0.join("existing.txt");
    fs::write(&target, "keep").unwrap();
    let error =
        check_bulk_export("notes/a.md".into(), target.to_string_lossy().into_owned()).unwrap_err();
    assert!(error.contains("already exists"));
    assert_eq!(fs::read(target).unwrap(), b"keep");
}

#[test]
fn nested_calendar_notes_cannot_replace() {
    for tree in ["weekly", "daily"] {
        let tmp = TempDir::new("calendar");
        scaffold(&tmp.0);
        let path = tmp.0.join("calendar.zip");
        fs::write(tmp.0.join("notes/keep.md"), "old").unwrap();
        write_zip(&path, [format!("{tree}/sub/plan.md")]);
        let result = import_notes_into(&tmp.0, &path, false);
        assert!(
            result.is_err(),
            "listed {:?}",
            crate::commands::notes::list_notes_in(&tmp.0)
        );
        assert!(tmp.0.join("notes/keep.md").is_file());
    }
}

#[test]
fn staging_rejects_directory_aliases() {
    for (first, next) in [("work", "Work"), ("Café", "Cafe\u{301}")] {
        let tmp = TempDir::new("alias");
        scaffold(&tmp.0);
        let path = tmp.0.join("alias.zip");
        write_zip(
            &path,
            [
                format!("notes/{first}/a.md"),
                format!("notes/{next}/secret.md.locked"),
            ],
        );
        assert!(import_notes_into(&tmp.0, &path, false).is_err());
    }
}

#[test]
fn merge_rejects_directory_aliases() {
    for (first, next) in [("Café", "Cafe\u{301}"), ("work", "Work")] {
        let tmp = TempDir::new("alias");
        scaffold(&tmp.0);
        fs::create_dir(tmp.0.join("notes").join(first)).unwrap();
        let path = tmp.0.join("alias.zip");
        write_zip(&path, [format!("notes/{next}/secret.md.locked")]);
        assert!(import_notes_into(&tmp.0, &path, true).is_err());
    }
}

#[test]
fn restored_locked_note_unlocks_under_listed_name() {
    use crate::commands::locking::{lock_note_in, unlock_note_in};
    let tmp = TempDir::new("identity");
    let source = tmp.0.join("source");
    let destination = tmp.0.join("destination");
    scaffold(&source);
    scaffold(&destination);
    fs::create_dir(source.join("notes/Work")).unwrap();
    fs::write(source.join("notes/Work/private.md"), "private").unwrap();
    let index = BacklinksIndex::new();
    lock_note_in(
        &source,
        "Work/private.md".into(),
        "test password".into(),
        false,
        false,
        &index,
    )
    .unwrap();
    let zip = tmp.0.join("identity.zip");
    export_notes_from(&source, &zip).unwrap();
    import_notes_into(&destination, &zip, false).unwrap();
    let listed = crate::commands::notes::list_notes_in(&destination);
    assert_eq!(listed.len(), 1);
    let name = listed[0].path.strip_prefix("notes/").unwrap();
    let note = unlock_note_in(
        &destination,
        name.into(),
        "test password".into(),
        false,
        false,
        &index,
    )
    .unwrap();
    assert_eq!(note.content, "private");
}

#[test]
fn duplicate_headers_block_preview_and_import() {
    let tmp = TempDir::new("duplicate");
    scaffold(&tmp.0);
    let path = tmp.0.join("duplicate.zip");
    let mut bytes = vec![];
    let mut central = vec![];
    let name = b"notes/same.md";
    for (body, crc) in [(b'a', 0xe8b7be43u32), (b'b', 0x71beeff9)] {
        let offset = bytes.len() as u32;
        bytes.extend(b"PK\x03\x04");
        central.extend(b"PK\x01\x02\x14\0");
        for out in [&mut bytes, &mut central] {
            out.extend(b"\x14\0\0\0\0\0\0\0\x21\0");
            out.extend(crc.to_le_bytes());
            out.extend(b"\x01\0\0\0\x01\0\0\0\x0d\0\0\0");
        }
        bytes.extend(name);
        bytes.push(body);
        central.extend([0; 10]);
        central.extend(offset.to_le_bytes());
        central.extend(name);
    }
    let start = bytes.len() as u32;
    bytes.extend(&central);
    bytes.extend(b"PK\x05\x06\0\0\0\0\x02\0\x02\0");
    bytes.extend((central.len() as u32).to_le_bytes());
    bytes.extend(start.to_le_bytes());
    bytes.extend([0; 2]);
    fs::write(&path, bytes).unwrap();
    let mut raw = ZipArchive::new(fs::File::open(&path).unwrap()).unwrap();
    assert_eq!(raw.len(), 1);
    assert!(raw
        .validate_header_consistency()
        .unwrap_err()
        .to_string()
        .contains("duplicate"));
    for mode in [Some(Transfer::Preview), None] {
        assert!(transfer_file(&tmp.0, &tmp.0, &path, None, mode, true)
            .unwrap_err()
            .contains("duplicate"));
    }
}

#[test]
fn directory_limits_precede_zip_parsing() {
    let tmp = TempDir::new("directory-limit");
    scaffold(&tmp.0);
    let path = tmp.0.join("limit.zip");
    for (count, size, error) in [
        (1u16, 64u32 * 1024 * 1024, "central directory"),
        (50001, 50, "too many entries"),
    ] {
        let mut bytes = b"PK\x05\x06\0\0\0\0".to_vec();
        bytes.extend(count.to_le_bytes());
        bytes.extend(count.to_le_bytes());
        bytes.extend(size.to_le_bytes());
        bytes.extend([0; 6]);
        fs::write(&path, bytes).unwrap();
        let message =
            transfer_file(&tmp.0, &tmp.0, &path, None, Some(Transfer::Preview), false).unwrap_err();
        assert!(message.contains(error), "{message}");
    }
}

#[test]
fn merge_preflights_obstructed_directories() {
    let tmp = TempDir::new("obstruction");
    scaffold(&tmp.0);
    fs::write(tmp.0.join("notes/blocked"), "file").unwrap();
    let path = tmp.0.join("merge.zip");
    write_zip(
        &path,
        ["images/new.png", "notes/blocked/a.md"].map(String::from),
    );
    assert!(import_notes_into(&tmp.0, &path, true).is_err());
    assert!(!tmp.0.join("images/new.png").is_file());
}

#[test]
fn windows_allows_existing_names_during_transfer() {
    let tmp = TempDir::new("existing");
    scaffold(&tmp.0);
    let names = ["Reports..md".to_owned(), format!("{}.md", "a".repeat(240))];
    for name in &names {
        assert!(archive_path_allowed(name, true), "{name}");
        fs::write(tmp.0.join("notes").join(name), "original").unwrap();
    }
    let path = tmp.0.join("names.zip");
    export_notes_from(&tmp.0, &path).unwrap();
    import_notes_into(&tmp.0, &path, false).unwrap();
    for name in names {
        assert_eq!(
            fs::read(tmp.0.join("notes").join(name)).unwrap(),
            b"original"
        );
    }
}

#[test]
fn windows_rejects_unsafe_existing_paths() {
    for name in [
        "../bad.md",
        "folder/NUL.tar.md",
        "stream:bad.md",
        "x\n.md",
        "folder./bad.md",
        "CON.md",
        "a\\b.md",
        "a\u{202e}.md",
    ] {
        assert!(!archive_path_allowed(name, true), "{name}");
    }
}

type Hook = fn(&str, &Path, &Path);
thread_local! {
    pub(crate) static HOOK: std::cell::Cell<Hook> = const { std::cell::Cell::new(|_,_,_| {}) };
    pub(crate) static NO_LINKS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn replacement() -> (TempDir, PathBuf, PathBuf) {
    let tmp = TempDir::new("publication");
    let live = tmp.0.join("live");
    scaffold(&live);
    let path = tmp.0.join("backup.zip");
    fs::write(live.join("notes/old.md"), "old").unwrap();
    write_zip(&path, ["notes/new.md".into()]);
    (tmp, live, path)
}

#[test]
fn edit_during_extraction_cancels_replace() {
    let (_tmp, live, path) = replacement();
    HOOK.set(|step, live, _| {
        if step == "extracted" {
            fs::write(live.join("notes/saved.md"), "late").unwrap();
        }
    });
    let outcome = import_notes_into(&live, &path, false);
    assert!(outcome.is_err());
    assert_eq!(fs::read(live.join("notes/saved.md")).unwrap(), b"late");
    assert_eq!(fs::read(live.join("notes/old.md")).unwrap(), b"old");
}

#[test]
fn displaced_edit_is_retained_and_reported() {
    let (tmp, live, path) = replacement();
    HOOK.set(|step, _, stage| {
        if step == "notes" {
            fs::write(stage.join(".rollback/notes/old.md"), "late").unwrap();
        }
    });
    let result = transfer_file(&live, &tmp.0, &path, None, None, false).unwrap();
    let result = serde_json::to_value(result).unwrap();
    let recovery = recovery_path(&tmp.0);
    assert_eq!(
        fs::read(recovery.join(".rollback/notes/old.md")).unwrap(),
        b"late"
    );
    assert!(result["warning"]
        .as_str()
        .unwrap()
        .contains(recovery.file_name().unwrap().to_str().unwrap()));
    assert!(live.join("notes/new.md").is_file());
}

fn recovery_path(root: &Path) -> PathBuf {
    fs::read_dir(root)
        .unwrap()
        .flatten()
        .find(|e| e.file_name().to_string_lossy().contains("moldavite-import"))
        .expect("recovery folder")
        .path()
}

#[test]
fn rollback_reports_each_obstructed_restore() {
    let (tmp, live, path) = replacement();
    HOOK.set(|step, _, stage| {
        if step == "notes" {
            // A non-empty folder blocks a folder rename on every platform;
            // Windows replaces a plain file there instead.
            for name in ["notes", "daily"] {
                fs::create_dir(stage.join(name)).unwrap();
                fs::write(stage.join(name).join("block"), "block").unwrap();
            }
            fs::remove_dir(stage.join("images")).unwrap();
        }
    });
    let err = import_notes_into(&live, &path, false).unwrap_err();
    let recovery = recovery_path(&tmp.0);
    assert!(
        err.contains("notes") && err.contains("daily") && err.contains("images"),
        "{err}"
    );
    assert!(err.contains(recovery.file_name().unwrap().to_str().unwrap()));
    assert_eq!(
        fs::read(recovery.join(".rollback/notes/old.md")).unwrap(),
        b"old"
    );
}

#[test]
fn failures_after_each_swap_restore_earlier_trees() {
    for step in &TREES[..4] {
        let (tmp, live, path) = replacement();
        fs::write(live.join("stop"), step).unwrap();
        HOOK.set(|step, live, stage| {
            if fs::read_to_string(live.join("stop")).unwrap() == step {
                let next = TREES.iter().position(|&s| s == step).unwrap() + 1;
                fs::remove_dir_all(stage.join(TREES[next])).unwrap();
            }
        });
        let err = import_notes_into(&live, &path, false).unwrap_err();
        assert_eq!(fs::read(live.join("notes/old.md")).unwrap(), b"old");
        assert!(!live.join("notes/new.md").is_file());
        assert!(
            err.contains(recovery_path(&tmp.0).file_name().unwrap().to_str().unwrap()),
            "{err}"
        );
    }
}

#[cfg(unix)]
#[test]
fn cleanup_failure_after_commit_is_a_warning() {
    use std::os::unix::fs::PermissionsExt;
    let (tmp, live, path) = replacement();
    HOOK.set(|step, _, stage| {
        if step == "templates" {
            fs::set_permissions(stage.join(".rollback"), fs::Permissions::from_mode(0o500))
                .unwrap();
        }
    });
    let result = transfer_file(&live, &tmp.0, &path, None, None, false);
    let recovery = recovery_path(&tmp.0);
    fs::set_permissions(
        recovery.join(".rollback"),
        fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    assert!(live.join("notes/new.md").is_file());
    let json = serde_json::to_value(result.unwrap()).unwrap();
    assert!(json["warning"]
        .as_str()
        .unwrap()
        .contains(recovery.file_name().unwrap().to_str().unwrap()));
    assert_eq!(json["standaloneNotes"], 1);
}

#[test]
fn merge_without_hard_links() {
    let (_tmp, live, path) = replacement();
    NO_LINKS.set(true);
    import_notes_into(&live, &path, true).unwrap();
    assert_eq!(fs::read(live.join("notes/new.md")).unwrap(), b"x");
}

#[test]
fn partial_merge_names_installed_files() {
    let (_tmp, live, path) = replacement();
    write_zip(
        &path,
        ["images/first.png", "notes/second.md"].map(String::from),
    );
    HOOK.set(|step, live, _| {
        if step == "merged" {
            fs::write(live.join("notes/second.md"), "concurrent").unwrap();
        }
    });
    let err = import_notes_into(&live, &path, true).unwrap_err();
    assert_eq!(
        fs::read(live.join("notes/second.md")).unwrap(),
        b"concurrent"
    );
    assert!(err.contains("images/first.png"), "{err}");
}

#[test]
fn markdown_writer_rechecks_lock_after_preflight() {
    let tmp = ExportTempDir::new("source-check");
    scaffold(&tmp.0);
    let source = tmp.0.join("notes/a.md");
    fs::write(&source, "secret").unwrap();
    export_note_source(&tmp.0, "notes/a.md").unwrap();
    fs::write(source.with_extension("md.locked"), "locked").unwrap();
    let dest = tmp.0.join("out.md");
    let result = crate::commands::notes::export_note_file(
        &tmp.0.join("notes"),
        "a.md",
        format!("bulk:{}", dest.display()),
    );
    assert!(result.is_err());
    assert!(!dest.is_file());
}

fn export_to(tmp: &Path, ext: &str, bulk: bool) -> Result<(), String> {
    let destination = format!(
        "{}{}",
        if bulk { "bulk:" } else { "" },
        tmp.join(format!("out.{ext}")).display()
    );
    if ext == "md" {
        crate::commands::notes::export_note_file(&tmp.join("notes"), "a.md", destination)
            .map(|_| ())
    } else {
        crate::commands::misc::write_binary_file(
            destination,
            b"new".to_vec(),
            Some(ext.to_string()),
        )
    }
}

#[test]
fn bulk_markdown_does_not_replace_a_racing_file() {
    assert_bulk_exclusive("md");
}

#[test]
fn bulk_binary_does_not_replace_a_racing_file() {
    for ext in ["pdf", "txt"] {
        assert_bulk_exclusive(ext);
    }
}

fn assert_bulk_exclusive(ext: &str) {
    let tmp = ExportTempDir::new("race");
    scaffold(&tmp.0);
    fs::write(tmp.0.join("notes/a.md"), "new").unwrap();
    let destination = tmp.0.join(format!("out.{ext}"));
    assert!(!destination_is_taken(&destination));
    fs::write(&destination, "racer").unwrap();
    assert!(export_to(&tmp.0, ext, true).is_err());
    assert_eq!(fs::read(&destination).unwrap(), b"racer");
    fs::remove_file(&destination).unwrap();
    export_to(&tmp.0, ext, true).unwrap();
    assert_eq!(fs::read(&destination).unwrap(), b"new");
}

#[test]
fn single_file_exports_can_still_replace() {
    let tmp = ExportTempDir::new("single");
    scaffold(&tmp.0);
    fs::write(tmp.0.join("notes/a.md"), "new").unwrap();
    for ext in ["md", "txt", "pdf"] {
        let destination = tmp.0.join(format!("out.{ext}"));
        fs::write(&destination, "old").unwrap();
        export_to(&tmp.0, ext, false).unwrap();
        assert_eq!(fs::read(destination).unwrap(), b"new");
    }
}

#[cfg(target_os = "macos")]
fn peak_rss() -> u64 {
    let mut usage = std::mem::MaybeUninit::uninit();
    assert_eq!(
        unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) },
        0
    );
    unsafe { usage.assume_init() }.ru_maxrss as u64
}

/// Exports and imports an encrypted backup of each size in
/// `MOLDAVITE_MEMORY_TEST_SIZES` (MiB of backup file, default 32), each step
/// in its own process so `ru_maxrss` covers only that step.
#[cfg(target_os = "macos")]
#[test]
#[ignore = "Runs isolated processes to measure encrypted backup peak memory"]
fn mobile_backup_peak_memory() {
    if let Some(step) = std::env::var_os("MOLDAVITE_MEMORY_TEST_STEP") {
        let forge = PathBuf::from(std::env::var_os("MOLDAVITE_MEMORY_TEST_FORGE").unwrap());
        let backup = PathBuf::from(std::env::var_os("MOLDAVITE_MEMORY_TEST_BACKUP").unwrap());
        if step == "export" {
            export_encrypted_backup_from(&forge, &backup, "memory test").unwrap();
        } else {
            import_encrypted_backup_into(&forge, &backup, "memory test", false).unwrap();
        }
        eprintln!("peak RSS {}", peak_rss());
        return;
    }
    let sizes = std::env::var("MOLDAVITE_MEMORY_TEST_SIZES").unwrap_or_else(|_| "32".into());
    for mib in sizes.split(',').map(|s| s.trim().parse::<u64>().unwrap()) {
        let tmp = TempDir::new("memory");
        let source = tmp.0.join("source");
        scaffold(&source);
        fs::write(source.join("notes/note.md"), "note").unwrap();
        let mut remaining = (mib * 1024 * 1024 * 9 / 16) as usize - 64 * 1024;
        let mut chunk = vec![0u8; 4 * 1024 * 1024];
        for index in 0.. {
            if remaining == 0 {
                break;
            }
            let len = remaining.min(chunk.len());
            rand::Rng::fill(&mut rand::thread_rng(), &mut chunk[..len]);
            fs::write(source.join(format!("images/{index}.png")), &chunk[..len]).unwrap();
            remaining -= len;
        }
        drop(chunk);
        let backup = tmp.0.join("large.moldavite-backup");
        let destination = tmp.0.join("destination");
        scaffold(&destination);
        let mut peaks = Vec::new();
        for (step, forge) in [("export", &source), ("import", &destination)] {
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["mobile_backup_peak_memory", "--ignored", "--nocapture"])
                .env("MOLDAVITE_MEMORY_TEST_STEP", step)
                .env("MOLDAVITE_MEMORY_TEST_FORGE", forge)
                .env("MOLDAVITE_MEMORY_TEST_BACKUP", &backup)
                .output()
                .unwrap();
            let output = String::from_utf8_lossy(&child.stderr);
            assert!(child.status.success(), "{step} failed: {output}");
            let peak: u64 = output
                .split("peak RSS ")
                .nth(1)
                .and_then(|rest| rest.split_whitespace().next()?.parse().ok())
                .unwrap_or_else(|| panic!("{step} printed no peak: {output}"));
            peaks.push(peak);
        }
        let size = fs::metadata(&backup).unwrap().len();
        eprintln!(
            "backup {size} bytes: export peak {} MiB ({:.2}x), import peak {} MiB ({:.2}x)",
            peaks[0] >> 20,
            peaks[0] as f64 / size as f64,
            peaks[1] >> 20,
            peaks[1] as f64 / size as f64,
        );
        for peak in peaks {
            assert!(peak < size + size / 8 + 48 * 1024 * 1024);
        }
    }
}

#[test]
fn unchanged_replace_holds_save_lock_and_cleans_up() {
    let (tmp, live, path) = replacement();
    HOOK.set(|step, _, _| {
        if step == "notes" {
            assert!(crate::commands::notes::conflict_copy_lock()
                .try_lock()
                .is_err());
        }
    });
    let outcome = transfer_file(&live, &tmp.0, &path, None, None, false).unwrap();
    assert!(serde_json::to_value(outcome)
        .unwrap()
        .get("warning")
        .is_none());
    assert_eq!(fs::read_dir(&tmp.0).unwrap().count(), 2);
}

#[test]
fn exclusive_copy_does_not_replace_an_existing_file() {
    let (_tmp, live, _) = replacement();
    let source = live.join("notes/old.md");
    let dest = live.join("notes/copy.md");
    transfer_publish::copy_new(&source, &dest).unwrap();
    fs::write(&source, "change").unwrap();
    assert!(transfer_publish::copy_new(&source, &dest).is_err());
    assert_eq!(fs::read(dest).unwrap(), b"old");
}

#[test]
fn publication_does_not_overwrite_after_destination_check() {
    let (_tmp, live, _) = replacement();
    let source = live.join("notes/old.md");
    let dest = live.join("notes/other.md");
    fs::write(&dest, "late").unwrap();
    for no_links in [false, true] {
        NO_LINKS.set(no_links);
        assert!(transfer_publish::install(&source, &dest).is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"late");
    }
}

#[test]
fn short_staging_name_does_not_replace_a_preserved_template() {
    let (_tmp, live, path) = replacement();
    fs::write(live.join("templates/.entry"), "keep").unwrap();
    fs::write(live.join("templates/second.json"), "other").unwrap();
    import_notes_into(&live, &path, false).unwrap();
    assert_eq!(fs::read(live.join("templates/.entry")).unwrap(), b"keep");
}

#[test]
fn backup_written_by_the_original_export_still_imports() {
    let tmp = TempDir::new("legacy-fixture");
    scaffold(&tmp.0);
    let path = tmp.0.join("legacy.moldavite-backup");
    fs::write(&path, include_bytes!("testdata/legacy-v1.moldavite-backup")).unwrap();
    assert!(read_backup(&path, "wrong password").is_err());
    import_encrypted_backup_into(&tmp.0, &path, "fixture password", true).unwrap();
    assert_eq!(
        fs::read_to_string(tmp.0.join("notes/hello.md")).unwrap(),
        "Hello from a V1 backup"
    );
    assert_eq!(
        fs::read_to_string(tmp.0.join("daily/2026-01-01.md")).unwrap(),
        "New year"
    );
    assert_eq!(
        fs::read(tmp.0.join("images/dot.png")).unwrap(),
        [0x89, b'P', b'N', b'G', 0, 1, 2, 3]
    );
}

#[test]
fn backup_format_matches_the_original_code_path_both_ways() {
    use base64::Engine;
    let tmp = TempDir::new("format");
    let source = tmp.0.join("source");
    scaffold(&source);
    fs::write(source.join("notes/one.md"), "one").unwrap();
    let mut image = vec![0u8; 70_001];
    rand::Rng::fill(&mut rand::thread_rng(), &mut image[..]);
    fs::write(source.join("images/noise.png"), &image).unwrap();
    let mut expected_zip = Vec::new();
    write_archive(std::io::Cursor::new(&mut expected_zip), &source).unwrap();

    let new = tmp.0.join("new.moldavite-backup");
    export_encrypted_backup_from(&source, &new, "pw").unwrap();
    let text = fs::read_to_string(&new).unwrap();
    let sealed = text
        .strip_prefix("MOLDAVITE_ENCRYPTED_BACKUP_V1\n")
        .unwrap();
    let encoded = encryption::decrypt_content(sealed, "pw").unwrap();
    let zip = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .unwrap();
    assert_eq!(zip.len(), expected_zip.len());
    let mut archive = ZipArchive::new(std::io::Cursor::new(&zip)).unwrap();
    let mut stored = Vec::new();
    archive
        .by_name("images/noise.png")
        .unwrap()
        .read_to_end(&mut stored)
        .unwrap();
    assert_eq!(stored, image);
    assert_eq!(text.len(), backup_len(zip.len()));

    let old = tmp.0.join("old.moldavite-backup");
    let old_sealed = encryption::encrypt_content(
        &base64::engine::general_purpose::STANDARD.encode(&expected_zip),
        "pw",
    )
    .unwrap();
    fs::write(&old, format!("MOLDAVITE_ENCRYPTED_BACKUP_V1\n{old_sealed}")).unwrap();
    assert_eq!(read_backup(&old, "pw").unwrap().as_slice(), expected_zip);
    assert_eq!(read_backup(&new, "pw").unwrap().as_slice(), zip);

    let destination = tmp.0.join("destination");
    scaffold(&destination);
    import_encrypted_backup_into(&destination, &new, "pw", true).unwrap();
    assert_eq!(
        fs::read(destination.join("images/noise.png")).unwrap(),
        image
    );
}

#[test]
fn backup_cap_boundary_holds_on_export_and_import() {
    let tmp = TempDir::new("cap");
    let source = tmp.0.join("source");
    scaffold(&source);
    fs::write(source.join("notes/one.md"), "x".repeat(10_000)).unwrap();
    let path = tmp.0.join("cap.moldavite-backup");
    export_encrypted_backup_from(&source, &path, "pw").unwrap();
    let size = fs::metadata(&path).unwrap().len();

    export_encrypted_backup_capped(&source, &path, "pw", size).unwrap();
    assert_eq!(fs::metadata(&path).unwrap().len(), size);
    assert!(read_backup_capped(&path, "pw", size).is_ok());
    assert_eq!(
        read_backup_capped(&path, "pw", size - 1).unwrap_err(),
        BACKUP_TOO_LARGE_TO_OPEN
    );

    let refused = tmp.0.join("refused.moldavite-backup");
    assert_eq!(
        export_encrypted_backup_capped(&source, &refused, "pw", size - 1).unwrap_err(),
        BACKUP_TOO_LARGE_TO_EXPORT
    );
    assert!(!refused.exists());
}

#[test]
fn tampered_backups_are_refused() {
    let tmp = TempDir::new("tampered");
    let source = tmp.0.join("source");
    scaffold(&source);
    fs::write(source.join("notes/one.md"), "one").unwrap();
    let path = tmp.0.join("t.moldavite-backup");
    export_encrypted_backup_from(&source, &path, "pw").unwrap();
    let original = fs::read(&path).unwrap();
    let last = original.len() - 10;
    for edit in [
        |b: &mut Vec<u8>, last: usize| b[last] = if b[last] == b'A' { b'B' } else { b'A' },
        |b: &mut Vec<u8>, _| b.push(b'$'),
        |b: &mut Vec<u8>, _| b.push(b'\n'),
        |b: &mut Vec<u8>, _| b[0] = b'X',
        |b: &mut Vec<u8>, _| b.truncate(b.len() - 1),
    ] {
        let mut bytes = original.clone();
        edit(&mut bytes, last);
        fs::write(&path, bytes).unwrap();
        assert!(read_backup(&path, "pw").is_err());
    }
}

#[test]
fn stored_bytes_that_look_like_an_end_record_do_not_block_preview() {
    let tmp = TempDir::new("end-record-bytes");
    scaffold(&tmp.0);
    let path = tmp.0.join("lookalike.zip");
    let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file("notes/one.md", options).unwrap();
    zip.write_all(b"# One\n\nPK\x05\x06 appears in this note.\n")
        .unwrap();
    zip.finish().unwrap();
    let Outcome::Preview(counts) =
        transfer_file(&tmp.0, &tmp.0, &path, None, Some(Transfer::Preview), false).unwrap()
    else {
        panic!("expected a preview")
    };
    assert_eq!(counts.counts.standalone_notes, 1);
}

#[test]
fn an_end_record_hidden_in_the_comment_is_still_ambiguous() {
    let tmp = TempDir::new("end-record-comment");
    scaffold(&tmp.0);
    let path = tmp.0.join("ambiguous.zip");
    let mut zip = zip::ZipWriter::new(fs::File::create(&path).unwrap());
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file("notes/one.md", options).unwrap();
    zip.write_all(b"# One\n").unwrap();
    let mut fake = String::from("PK\x05\x06");
    fake.push_str(&"\0".repeat(18));
    zip.set_comment(fake).unwrap();
    zip.finish().unwrap();
    let message =
        transfer_file(&tmp.0, &tmp.0, &path, None, Some(Transfer::Preview), false).unwrap_err();
    assert!(message.contains("Ambiguous"), "{message}");
}
