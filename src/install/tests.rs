use super::*;

struct Fixture {
    _temp: tempfile::TempDir,
    root: PathBuf,
    source: PathBuf,
}

fn fixture() -> Fixture {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().canonicalize().unwrap();
    let source = path.join("source");
    fs::write(&source, b"first version").unwrap();
    Fixture {
        _temp: temp,
        root: path.join("医学科研工作台"),
        source,
    }
}

#[test]
fn previews_never_create_or_remove_files_and_success_preserves_research() {
    let f = fixture();
    assert_eq!(
        install(&f.root, &f.source, true).unwrap()["action"],
        "install"
    );
    assert!(!f.root.exists());
    install(&f.root, &f.source, false).unwrap();
    assert_eq!(
        install(&f.root, &f.source, false).unwrap()["action"],
        "unchanged"
    );
    fs::create_dir(f.root.join("workspaces")).unwrap();
    let user = f.root.join("workspaces").join(APP);
    fs::write(&user, b"not owned").unwrap();
    fs::write(&f.source, b"new version").unwrap();
    let preview = install(&f.root, &f.source, true).unwrap();
    assert_eq!(preview["action"], "update");
    assert_eq!(fs::read(f.root.join(APP)).unwrap(), b"first version");
    let result = install(&f.root, &f.source, false).unwrap();
    assert_eq!(result["cleanup_pending"], false);
    assert_eq!(fs::read(f.root.join(APP)).unwrap(), b"new version");
    assert!(uninstall(&f.root, false, false).is_err());
    assert_eq!(uninstall(&f.root, false, true).unwrap()["dry_run"], true);
    assert!(f.root.join(APP).exists());
    uninstall(&f.root, true, false).unwrap();
    assert!(!f.root.join(APP).exists() && !f.root.join(RECEIPT).exists());
    assert_eq!(fs::read(user).unwrap(), b"not owned");
    assert_eq!(fs::read(&f.source).unwrap(), b"new version");
}

#[test]
fn foreign_files_modified_binaries_and_copied_receipts_block_mutation() {
    let f = fixture();
    fs::create_dir(&f.root).unwrap();
    fs::write(f.root.join(APP), b"first version").unwrap();
    assert!(install(&f.root, &f.source, false).is_err());
    assert!(uninstall(&f.root, true, false).is_err());
    let other = f.root.join("owned");
    install(&other, &f.source, false).unwrap();
    fs::copy(other.join(RECEIPT), f.root.join(RECEIPT)).unwrap();
    assert!(uninstall(&f.root, true, false).is_err());
    fs::write(other.join(APP), b"edited").unwrap();
    assert!(install(&other, &f.source, false).is_err());
    assert!(uninstall(&other, true, false).is_err());
    assert_eq!(fs::read(other.join(APP)).unwrap(), b"edited");
}

#[test]
fn receipt_publication_failure_restores_both_old_files() {
    let f = fixture();
    install(&f.root, &f.source, false).unwrap();
    let root = f.root.canonicalize().unwrap();
    let old = inventory(&root, &root).unwrap();
    let old_record = fs::read(root.join(RECEIPT)).unwrap();
    fs::write(&f.source, b"second version").unwrap();
    let next = stage(
        &root,
        &f.source,
        None,
        Receipt::new(&root, hash(&f.source).unwrap()),
    )
    .unwrap();
    fs::remove_file(&next.receipt).unwrap();
    assert!(replace(&root, old.as_ref(), Some(next)).is_err());
    assert_eq!(inventory(&root, &root).unwrap(), old);
    assert_eq!(fs::read(root.join(APP)).unwrap(), b"first version");
    assert_eq!(fs::read(root.join(RECEIPT)).unwrap(), old_record);
}

#[test]
fn an_occupied_lock_and_a_late_file_change_never_get_overwritten() {
    let f = fixture();
    install(&f.root, &f.source, false).unwrap();
    let root = f.root.canonicalize().unwrap();
    let old = inventory(&root, &root).unwrap();
    let _lock = Guard::acquire(&root).unwrap();
    assert!(matches!(uninstall(&root, true, false), Err(Error::Busy)));
    fs::write(&f.source, b"new version").unwrap();
    let next = stage(
        &root,
        &f.source,
        None,
        Receipt::new(&root, hash(&f.source).unwrap()),
    )
    .unwrap();
    fs::write(root.join(APP), b"other owner").unwrap();
    assert!(replace(&root, old.as_ref(), Some(next)).is_err());
    assert_eq!(fs::read(root.join(APP)).unwrap(), b"other owner");
}

#[test]
fn invalid_paths_or_a_directory_in_place_of_a_binary_fail_closed() {
    let f = fixture();
    // canonicalize() returns a verbatim path on Windows. PathBuf::join("..")
    // would consume the parent component before the installer receives it.
    let mut parent = f.root.as_os_str().to_owned();
    parent.push(std::path::MAIN_SEPARATOR_STR);
    parent.push("..");
    let parent = PathBuf::from(parent);
    assert!(parent.components().any(|c| c == Component::ParentDir));
    assert!(install(&parent, &f.source, true).is_err());
    assert!(install(f.root.ancestors().last().unwrap(), &f.source, true).is_err());
    fs::create_dir_all(f.root.join(APP)).unwrap();
    fs::write(f.root.join(APP).join("notes"), "preserved").unwrap();
    assert!(install(&f.root, &f.source, false).is_err());
    assert!(uninstall(&f.root, true, false).is_err());
    assert!(f.root.join(APP).join("notes").is_file());
}

#[cfg(windows)]
#[test]
fn windows_rejects_ambiguous_names_before_path_expansion() {
    for name in [
        r"C:relative",
        r"\\server\folder",
        r"\\.\C:\suite",
        r"C:\suite\NUL.txt",
        r"C:\suite\COM¹",
        r"C:\suite\lpt2.bak",
        r"C:\suite\con .bak",
        r"C:\suite\other:stream",
        r"C:\suite.",
        r"C:\suite ",
        r"C:\suite \child",
        r"\\?\C:\suite\..\sibling",
    ] {
        assert!(
            matches!(directory(Path::new(name)), Err(Error::Invalid(BAD_PATH))),
            "{name}"
        );
    }
    for name in [r"C:\suite\comparison", r".\应用程序", r"\\?\C:\suite\COM10"] {
        check_windows_path(Path::new(name)).unwrap();
    }
}

#[test]
fn backup_cleanup_never_recursively_removes_foreign_or_changed_files() {
    let f = fixture();
    install(&f.root, &f.source, false).unwrap();
    let root = f.root.canonicalize().unwrap();
    let old = inventory(&root, &root).unwrap();
    let backup = root.join(".sm-rollback-sample");
    fs::create_dir(&backup).unwrap();
    for name in [APP, RECEIPT] {
        fs::copy(root.join(name), backup.join(name)).unwrap();
    }
    let unrelated = backup.join("not-installed-by-us");
    fs::write(&unrelated, b"user-owned").unwrap();
    assert!(clean_backup(&backup, &root, old.as_ref()).is_err());
    assert_eq!(fs::read(&unrelated).unwrap(), b"user-owned");
    assert_eq!(inventory(&backup, &root).unwrap(), old);
    fs::remove_file(unrelated).unwrap();
    fs::write(backup.join(APP), b"changed").unwrap();
    assert!(clean_backup(&backup, &root, old.as_ref()).is_err());
    assert_eq!(fs::read(backup.join(APP)).unwrap(), b"changed");
    assert!(backup.join(RECEIPT).exists());
}

#[test]
fn restore_collision_keeps_both_user_file_and_recovery_copy() {
    let f = fixture();
    fs::create_dir(&f.root).unwrap();
    let target = f.root.join(APP);
    fs::write(&target, b"changed").unwrap();
    assert!(restore(&f.source, &target).is_err());
    assert_eq!(fs::read(target).unwrap(), b"changed");
    assert_eq!(fs::read(&f.source).unwrap(), b"first version");
}

#[cfg(unix)]
#[test]
fn never_follow_aliased_destinations() {
    use std::os::unix::fs::symlink;
    let f = fixture();
    let destination = f.root.with_file_name("unrelated");
    fs::create_dir(&destination).unwrap();
    symlink(&destination, &f.root).unwrap();
    assert!(install(&f.root.join("nested"), &f.source, false).is_err());
    assert!(!destination.join("nested").exists());
    symlink(&f.source, destination.join(APP)).unwrap();
    assert!(install(&destination, &f.source, false).is_err());
    assert_eq!(fs::read(&f.source).unwrap(), b"first version");
}

fn release(f: &Fixture) -> PathBuf {
    let release = f.root.with_file_name("完整安装包");
    fs::create_dir(&release).unwrap();
    fs::write(release.join(APP), b"cli 2").unwrap();
    fs::write(release.join(GUI), b"gui 2").unwrap();
    release
}

#[test]
fn single_file_install_can_be_upgraded_without_claiming_unrelated_files() {
    let f = fixture();
    let release = release(&f);
    fs::create_dir(&f.root).unwrap();
    let original = f.root.join("unrelated.txt");
    fs::write(&original, b"user file").unwrap();
    assert!(install_package(&f.root, &release, true).is_err());
    assert!(install_package(&f.root, &release, false).is_err());
    install(&f.root, &f.source, false).unwrap();
    assert_eq!(
        install_package(&f.root, &release, true).unwrap()["action"],
        "update"
    );
    assert!(!f.root.join(GUI).exists());
    let upgraded = install_package(&f.root, &release, false).unwrap();
    assert_eq!(upgraded["files"], json!([APP, GUI, RECEIPT]));
    assert_eq!(upgraded["cleanup_pending"], false);
    assert!(install(&f.root, &f.source, false).is_err());
    let work = f.root.join("workspace");
    fs::create_dir(&work).unwrap();
    fs::write(work.join(GUI), b"user data").unwrap();
    fs::write(release.join(GUI), b"gui 3").unwrap();
    assert_eq!(
        install_package(&f.root, &release, false).unwrap()["action"],
        "update"
    );
    assert_eq!(fs::read(f.root.join(GUI)).unwrap(), b"gui 3");
    assert_eq!(fs::read(f.root.join(APP)).unwrap(), b"cli 2");
    assert!(uninstall(&f.root, false, false).is_err());
    assert_eq!(
        uninstall(&f.root, false, true).unwrap()["files"],
        upgraded["files"]
    );
    assert_eq!(
        uninstall(&f.root, true, false).unwrap()["cleanup_pending"],
        false
    );
    for name in [APP, GUI, RECEIPT] {
        assert!(!f.root.join(name).exists());
    }
    assert_eq!(fs::read(&original).unwrap(), b"user file");
    assert_eq!(fs::read(work.join(GUI)).unwrap(), b"user data");
}

#[test]
fn missing_source_foreign_gui_and_legacy_installs_are_never_claimed() {
    let f = fixture();
    let release = release(&f);
    assert!(install_package(&release, &release, false).is_err());
    fs::remove_file(release.join(GUI)).unwrap();
    assert!(install_package(&f.root, &release, false).is_err());
    assert!(!f.root.exists());
    fs::write(release.join(GUI), b"gui").unwrap();
    fs::create_dir(&f.root).unwrap();
    fs::write(f.root.join(GUI), b"foreign").unwrap();
    assert!(install_package(&f.root, &release, false).is_err());
    assert!(install(&f.root, &f.source, false).is_err());
    assert_eq!(fs::read(f.root.join(GUI)).unwrap(), b"foreign");
    let legacy = f.root.join("old");
    let receipt = legacy.join(".supermedicine").join("install-record.json");
    fs::create_dir_all(receipt.parent().unwrap()).unwrap();
    fs::write(&receipt, b"legacy").unwrap();
    assert!(install(&legacy, &f.source, false).is_err());
    assert!(install_package(&legacy, &release, false).is_err());
    assert!(uninstall(&legacy, true, false).is_err());
    assert_eq!(fs::read(receipt).unwrap(), b"legacy");
    assert!(!legacy.join(APP).exists());
}

#[test]
fn a_copied_receipt_or_modified_gui_blocks_both_update_and_removal() {
    let f = fixture();
    let release = release(&f);
    install_package(&f.root, &release, false).unwrap();
    let copy = f.root.with_file_name("copy");
    fs::create_dir(&copy).unwrap();
    for name in [APP, GUI, RECEIPT] {
        fs::copy(f.root.join(name), copy.join(name)).unwrap();
    }
    fs::write(f.root.join(GUI), b"altered").unwrap();
    for target in [&f.root, &copy] {
        assert!(install_package(target, &release, false).is_err());
        assert!(uninstall(target, true, false).is_err());
        assert_eq!(fs::read(target.join(APP)).unwrap(), b"cli 2");
        assert!(target.join(RECEIPT).is_file());
    }
    assert_eq!(fs::read(f.root.join(GUI)).unwrap(), b"altered");
    assert_eq!(fs::read(copy.join(GUI)).unwrap(), b"gui 2");
}

#[cfg(any(windows, unix))]
#[test]
fn hard_links_to_programs_and_receipts_block_mutation() {
    let f = fixture();
    let release = release(&f);
    install_package(&f.root, &release, false).unwrap();
    let alias = f.root.with_file_name("alias");
    for name in [APP, GUI, RECEIPT] {
        let file = f.root.join(name);
        fs::hard_link(&file, &alias).unwrap();
        assert!(install_package(&f.root, &release, false).is_err());
        assert!(uninstall(&f.root, true, false).is_err());
        assert_eq!(fs::read(&file).unwrap(), fs::read(&alias).unwrap());
        fs::remove_file(&alias).unwrap();
    }
    fs::hard_link(release.join(GUI), &alias).unwrap();
    assert!(install_package(&f.root, &release, false).is_err());
}

#[test]
fn two_programs_and_original_receipt_are_restored_if_publication_fails() {
    let f = fixture();
    let release = release(&f);
    install_package(&f.root, &release, false).unwrap();
    let root = f.root.canonicalize().unwrap();
    let old = inventory(&root, &root).unwrap().unwrap();
    let original = fs::read(root.join(RECEIPT)).unwrap();
    let gui = release.join(GUI);
    fs::write(&gui, b"gui 3").unwrap();
    let mut updated = old.clone();
    updated.sha256 = hash(&f.source).unwrap();
    updated.gui_sha256 = Some(hash(&gui).unwrap());
    let staged = stage(&root, &f.source, Some(&gui), updated).unwrap();
    fs::remove_file(&staged.receipt).unwrap();
    assert!(replace(&root, Some(&old), Some(staged)).is_err());
    assert_eq!(inventory(&root, &root).unwrap(), Some(old));
    assert_eq!(fs::read(root.join(APP)).unwrap(), b"cli 2");
    assert_eq!(fs::read(root.join(GUI)).unwrap(), b"gui 2");
    assert_eq!(fs::read(root.join(RECEIPT)).unwrap(), original);
    assert_eq!(fs::read_dir(&root).unwrap().count(), 3);
}

#[test]
fn installer_self_test_only_uses_disposable_files() {
    assert_eq!(self_test().unwrap()["isolated"], true);
}

#[test]
fn confirmation_cannot_authorize_a_different_release_or_a_changed_installation() {
    let f = fixture();
    let release = release(&f);
    let preview = package_plan(&f.root, &release).unwrap();
    fs::write(release.join(GUI), b"changed after preview").unwrap();
    assert!(preview.execute(true, false).is_err());
    assert!(!f.root.join(APP).exists());
    install_package(&f.root, &release, false).unwrap();
    let remove = uninstall_plan(&f.root).unwrap();
    fs::write(release.join(APP), b"new install").unwrap();
    install_package(&f.root, &release, false).unwrap();
    assert!(remove.execute(true, false).is_err());
    assert_eq!(fs::read(f.root.join(APP)).unwrap(), b"new install");
}
