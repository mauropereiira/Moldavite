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
