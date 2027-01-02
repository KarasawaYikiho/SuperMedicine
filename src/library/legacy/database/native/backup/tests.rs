use super::*;
use crate::{app::App, external};
use rusqlite::Connection;
use std::path::PathBuf;
use tempfile::TempDir;

fn setup() -> (TempDir, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("native");
    let target = temp.path().join("导出 01");
    drop(App::isolated(&root).unwrap());
    (temp, root, target)
}

fn backup(root: &Path, target: &Path) -> Result<Value> {
    Library::backup_native_data(root, target, true)
}

fn check(root: &Path) -> Result<Value> {
    Library::verify_native_backup(root, None)
}

fn pair(root: &Path) -> [Vec<u8>; 2] {
    STORES.map(|s| fs::read(root.join(s.file)).unwrap())
}

fn rewrite_manifest(root: &Path) {
    let [a, b] = STORES.map(|s| {
        let bytes = fs::read(root.join(s.file)).unwrap();
        Entry::new(s, bytes.len() as u64, sha256(&bytes))
    });
    fs::write(root.join(MANIFEST), manifest(&a, &b).unwrap()).unwrap();
}

fn contains(bytes: &[u8], needle: &str) -> bool {
    bytes.windows(needle.len()).any(|s| s == needle.as_bytes())
}

#[test]
fn restores_embedded_content_but_not_credentials_grants_tickets_or_external_files() {
    let (temp, root, target) = setup();
    let app = App::isolated(&root).unwrap();
    app.permission_mode("full", true).unwrap();
    app.library
        .create_workspace("one", Some("SENSITIVE_WORKSPACE"))
        .unwrap();
    let document = b"Original saved paper content";
    let paper = app
        .library
        .import_bytes("one", "paper.txt", document)
        .unwrap()
        .paper;
    let tools = root.join("workspaces/one/tools/python/chart");
    fs::create_dir_all(&tools).unwrap();
    fs::write(tools.join("tool.yaml"),"id: chart\nlanguage: python\nname: Local chart\ndescription: Summarize a table\nentrypoint: runner.py\nversion: '1.0'\ndependencies: []\ninputs: []\noutputs: []\n").unwrap();
    fs::write(tools.join("runner.py"), "# Stored but never executed\n").unwrap();
    let tool = external::inspect(&tools).unwrap();
    external::import(
        &app.library,
        "one",
        &tools,
        tool["digest"].as_str().unwrap(),
    )
    .unwrap();
    drop(app);
    fs::write(root.join("credentials.json"), "UNRELATED_FILE").unwrap();
    fs::write(tools.join("runner.py"), "CHANGED_EXTERNAL_BYTES").unwrap();
    Connection::open(root.join(LIBRARY.file))
        .unwrap()
        .execute_batch(
            "INSERT INTO path_grants VALUES('SENSITIVE_GRANT','1:2');
         INSERT INTO path_tickets VALUES('SENSITIVE_TICKET','1:3','SENSITIVE_DIGEST',9999999999);",
        )
        .unwrap();
    let db = Connection::open(root.join(RESEARCH.file)).unwrap();
    db.execute_batch("PRAGMA secure_delete=OFF;
        INSERT INTO providers VALUES('local','demo','openai','http://127.0.0.1:11434/v1','SENSITIVE_KEY','945ba5bb-ed32-4cd0-8493-a8ba2240f953');
        INSERT INTO providers VALUES('sealed','demo','openai','https://example.invalid/v1','DPAPI user v1 SENSITIVE_ENVELOPE','945ba5bb-ed32-4cd0-8493-a8ba2240f954');
        INSERT INTO providers VALUES('keyless','demo','openai','http://127.0.0.1:11434/v1','','945ba5bb-ed32-4cd0-8493-a8ba2240f955');
        INSERT INTO selection VALUES (1,'local');").unwrap();
    db.execute(
        "INSERT INTO providers VALUES('deleted','demo','openai','local',?1,'old')",
        ["SENSITIVE_FREED_PAGE".repeat(4096)],
    )
    .unwrap();
    db.execute_batch("DELETE FROM providers WHERE name='deleted';")
        .unwrap();
    drop(db);
    let before = pair(&root);
    assert!(contains(&before[1], "SENSITIVE_FREED_PAGE"));
    let receipt = backup(&root, &target).unwrap();
    assert_eq!(before, pair(&root));
    assert_eq!(receipt["action"], "backup_created");
    inventory(&target).unwrap();
    let bytes = pair(&target);
    let verified = check(&target).unwrap();
    assert_eq!(verified["action"], "backup_verified");
    assert_eq!(receipt["manifest_sha256"], verified["manifest_sha256"]);
    assert_eq!(bytes, pair(&target));
    let file = fs::read(target.join(MANIFEST)).unwrap();
    for item in [&bytes[0], &bytes[1], &file] {
        for value in [
            "SENSITIVE_KEY",
            "SENSITIVE_ENVELOPE",
            "SENSITIVE_FREED_PAGE",
            "SENSITIVE_GRANT",
            "SENSITIVE_TICKET",
            "SENSITIVE_DIGEST",
            "UNRELATED_FILE",
            "CHANGED_EXTERNAL_BYTES",
        ] {
            assert!(!contains(item, value), "{value}");
        }
    }
    for msg in [
        receipt.to_string(),
        verified.to_string(),
        String::from_utf8(file).unwrap(),
    ] {
        assert!(
            !msg.contains("SENSITIVE_")
                && !msg.contains("example.invalid")
                && !msg.contains("导出")
        );
    }
    let restored = temp.path().join("restore");
    let digest = sha256(&fs::read(target.join(MANIFEST)).unwrap());
    let outcome =
        Library::restore_native_backup(&target, &restored, &digest.to_ascii_uppercase(), true)
            .unwrap();
    assert_eq!(outcome["action"], "backup_restored");
    assert_eq!(outcome["activated"], false);
    assert_eq!(outcome["manifest_sha256"], digest);
    contents(&restored, false).unwrap();
    assert_eq!(pair(&restored), bytes);
    assert_eq!(pair(&target), bytes);
    assert_eq!(pair(&root), before);
    let app = App::isolated(&restored).unwrap();
    let policy = app.permission_summary().unwrap();
    assert_eq!(policy["mode"], "sandbox");
    assert_eq!(policy["full_mode_confirmed"], false);
    assert_eq!(policy["root_count"], 0);
    assert_eq!(app.library.original("one", &paper.id).unwrap(), document);
    assert_eq!(
        external::show(&app.library, "one", "python", "chart").unwrap()["digest"],
        tool["digest"]
    );
    let status = app.research.status();
    assert!(status.key_locked && !status.configured);
    assert_eq!(
        (status.provider.as_str(), status.model.as_str()),
        ("local", "demo")
    );
    let profiles = app.research.providers().unwrap();
    assert_eq!(profiles.len(), 3);
    for p in profiles {
        assert_eq!(p.key_locked, p.provider != "keyless");
    }
}

#[test]
fn requires_confirmation_separate_new_directory_and_no_links() {
    let (temp, root, target) = setup();
    assert!(Library::backup_native_data(&root, &target, false).is_err());
    assert!(!target.exists());
    let existing = temp.path().join("existing");
    fs::create_dir(&existing).unwrap();
    fs::write(existing.join("keep"), b"existing").unwrap();
    for path in [
        &root,
        &existing,
        &root.join("nested"),
        &root.join("..").join("escapes"),
        &temp.path().join("missing/parent"),
    ] {
        assert!(backup(&root, path).is_err());
    }
    assert_eq!(fs::read(existing.join("keep")).unwrap(), b"existing");
    let link = temp.path().join("link");
    fs::hard_link(root.join(LIBRARY.file), &link).unwrap();
    assert!(backup(&root, &target).is_err());
    fs::remove_file(&link).unwrap();
    #[cfg(windows)]
    {
        for name in ["native:stream", "NUL", "target.", "target ", "some*", "?"] {
            assert!(backup(&root, &temp.path().join(name)).is_err());
        }
        assert!(backup(&root, &temp.path().join("NATIVE/child")).is_err());
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&root, &link).unwrap();
        assert!(backup(&link, &target).is_err());
        assert!(backup(&root, &link.join("child")).is_err());
        fs::remove_file(&link).unwrap();
    }
    assert!(!target.exists());
    backup(&root, &target).unwrap();
    assert!(backup(&target, &temp.path().join("other")).is_err());
    assert!(backup(&root, &target).is_err());
    for name in [LIBRARY.file, RESEARCH.file, MANIFEST] {
        fs::hard_link(target.join(name), &link).unwrap();
        assert!(check(&target).is_err());
        fs::remove_file(&link).unwrap();
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for path in [
            target.clone(),
            target.join(LIBRARY.file),
            target.join(RESEARCH.file),
            target.join(MANIFEST),
        ] {
            assert_eq!(fs::metadata(path).unwrap().permissions().mode() & 0o077, 0);
        }
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(check(&link).is_err());
    }
    check(&target).unwrap();
}

#[test]
fn incomplete_sources_corruption_and_late_sidecars_leave_no_backup() {
    let (_temp, root, target) = setup();
    for store in STORES {
        let file = root.join(store.file);
        let bytes = fs::read(&file).unwrap();
        fs::remove_file(&file).unwrap();
        assert!(backup(&root, &target).is_err());
        assert!(!file.exists() && !target.exists());
        let mut bad = bytes.clone();
        bad[100] = 0xff;
        for invalid in [&bytes[..99], &bytes[..bytes.len() - 1], &bad] {
            fs::write(&file, invalid).unwrap();
            assert!(backup(&root, &target).is_err());
            assert!(!target.exists());
            assert_eq!(fs::read(&file).unwrap(), invalid);
        }
        fs::write(&file, &bytes).unwrap();
        for suffix in ["-wal", "-journal", "-shm"] {
            let snapshot = Pair::read(Directory::open(&root).unwrap()).unwrap();
            let sidecar = root.join(format!("{}{suffix}", store.file));
            fs::write(&sidecar, b"pending").unwrap();
            assert!(snapshot.check().is_err());
            assert!(backup(&root, &target).is_err());
            assert!(!target.exists());
            assert_eq!(fs::read(&sidecar).unwrap(), b"pending");
            fs::remove_file(&sidecar).unwrap();
        }
        let mut wal = bytes.clone();
        wal[18..20].copy_from_slice(&[2, 2]);
        fs::write(&file, &wal).unwrap();
        assert!(backup(&root, &target).is_err());
        assert!(!target.exists());
        fs::write(&file, bytes).unwrap();
    }
}

#[test]
fn exact_inventory_and_receipt_reject_swaps_missing_files_and_untrusted_names() {
    let (temp, root, target) = setup();
    backup(&root, &target).unwrap();
    let other = temp.path().join("other");
    Connection::open(root.join(RESEARCH.file))
        .unwrap()
        .execute_batch("INSERT INTO selection VALUES(1,'second');")
        .unwrap();
    backup(&root, &other).unwrap();
    let research = target.join(RESEARCH.file);
    let original = fs::read(&research).unwrap();
    fs::copy(other.join(RESEARCH.file), &research).unwrap();
    assert!(check(&target).is_err());
    fs::write(&research, original).unwrap();
    let path = target.join(MANIFEST);
    let valid = fs::read(&path).unwrap();
    for bad in [
        br#"{"file":"../other/research.sqlite3"}"#.to_vec(),
        vec![1; 4097],
        vec![],
        [valid.as_slice(), b"\n"].concat(),
    ] {
        fs::write(&path, bad).unwrap();
        assert!(check(&target).is_err());
    }
    fs::write(&path, &valid).unwrap();
    for name in [LIBRARY.file, RESEARCH.file, MANIFEST] {
        let path = target.join(name);
        let bytes = fs::read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        assert!(check(&target).is_err());
        assert!(!path.exists());
        fs::write(path, bytes).unwrap();
    }
    for name in ["extra", "library.sqlite3-wal", "research.sqlite3-shm"] {
        let path = target.join(name);
        fs::write(&path, b"pending").unwrap();
        assert!(check(&target).is_err());
        fs::remove_file(path).unwrap();
    }
    check(&target).unwrap();
}

#[test]
fn matching_checksums_do_not_bless_unsanitized_databases() {
    let (_temp, root, target) = setup();
    App::isolated(&root)
        .unwrap()
        .permission_mode("sandbox", false)
        .unwrap();
    backup(&root, &target).unwrap();
    let original = pair(&target);
    for (i, sql) in [
        (0, "UPDATE path_policy SET mode='full',confirmed=1"),
        (0, "INSERT INTO path_grants VALUES('private','1:1')"),
        (
            0,
            "INSERT INTO path_tickets VALUES('private','1:2','digest',123)",
        ),
        (0, "DROP TABLE path_grants"),
        (
            1,
            "INSERT INTO providers VALUES('one','m','openai','url','FAKE_PRIVATE','revision')",
        ),
        (
            1,
            "INSERT INTO providers VALUES('one','m','openai','url','DPAPI user v1 FAKE','revision')",
        ),
    ] {
        let path = target.join(STORES[i].file);
        Connection::open(&path).unwrap().execute_batch(sql).unwrap();
        rewrite_manifest(&target);
        assert_eq!(check(&target).unwrap_err(), PRIVATE);
        let restore = root.parent().unwrap().join("untrusted-restore");
        assert_eq!(restore_from(&target, &restore).unwrap_err(), PRIVATE);
        assert!(!restore.exists());
        fs::write(path, &original[i]).unwrap();
    }
    rewrite_manifest(&target);
    check(&target).unwrap();
}

#[test]
fn concurrent_backups_publish_once_without_replacement() {
    let (_temp, root, target) = setup();
    let gate = std::sync::Barrier::new(2);
    std::thread::scope(|s| {
        let task = || {
            gate.wait();
            backup(&root, &target)
        };
        let a = s.spawn(task);
        let b = s.spawn(task);
        assert_ne!(a.join().unwrap().is_ok(), b.join().unwrap().is_ok());
    });
    check(&target).unwrap();
}

#[test]
fn interrupted_output_preserves_modified_and_foreign_entries() {
    let (_temp, root, target) = setup();
    let source = Directory::open(&root).unwrap();
    let mut out = Output::create(&source, &target).unwrap();
    out.write(LIBRARY.file, b"one").unwrap();
    assert!(check(&target).is_err());
    assert!(out.write(LIBRARY.file, b"two").is_err());
    assert!(!target.exists());
    assert_eq!(fs::read(out.root.path.join(LIBRARY.file)).unwrap(), b"one");
    assert!(out.cleanup());
    assert!(!target.exists());
    let mut out = Output::create(&source, &target).unwrap();
    out.write(LIBRARY.file, b"one").unwrap();
    out.write(RESEARCH.file, b"two").unwrap();
    assert!(!target.exists());
    let target = out.root.path.clone();
    fs::write(target.join(LIBRARY.file), b"new").unwrap();
    fs::write(target.join("external"), b"other").unwrap();
    assert!(out.check().is_err());
    assert!(!out.cleanup());
    assert_eq!(fs::read(target.join(LIBRARY.file)).unwrap(), b"new");
    assert_eq!(fs::read(target.join("external")).unwrap(), b"other");
    assert!(!target.join(RESEARCH.file).exists());
}

#[test]
fn privacy_check_failure_after_first_export_cleans_only_this_attempt() {
    let (_temp, root, target) = setup();
    Connection::open(root.join(RESEARCH.file))
        .unwrap()
        .execute_batch("CREATE INDEX custom ON providers(key);")
        .unwrap();
    let before = pair(&root);
    assert_eq!(backup(&root, &target).unwrap_err(), PRIVATE);
    assert!(!target.exists());
    assert_eq!(pair(&root), before);
}

fn restore_from(source: &Path, target: &Path) -> Result<Value> {
    let hash = sha256(&fs::read(source.join(MANIFEST)).unwrap());
    Library::restore_native_backup(source, target, &hash, true)
}

#[test]
fn restore_requires_the_original_digest_confirmation_and_an_exclusive_target() {
    let (temp, root, source) = setup();
    let info = backup(&root, &source).unwrap();
    let digest = info["manifest_sha256"].as_str().unwrap();
    let target = temp.path().join("restored");
    let attempt =
        |to: &Path, hash: &str, yes| Library::restore_native_backup(&source, to, hash, yes);
    assert!(attempt(&target, digest, false).is_err());
    for hash in [
        "",
        "bad",
        &"a".repeat(63),
        &"g".repeat(64),
        &"0".repeat(64),
        &format!("{digest} "),
    ] {
        assert_eq!(attempt(&target, hash, true).unwrap_err(), DIGEST);
    }
    assert!(!target.exists());
    let existing = temp.path().join("existing");
    fs::create_dir(&existing).unwrap();
    for path in [
        &source,
        &root,
        &existing,
        &source.join("nested"),
        &temp.path().join("missing/absent"),
        &source.join("../escape"),
    ] {
        assert!(attempt(path, digest, true).is_err());
    }
    assert_eq!(fs::read_dir(&existing).unwrap().count(), 0);
    let before = pair(&source);
    attempt(&target, digest, true).unwrap();
    assert_eq!(pair(&target), before);
    assert!(attempt(&target, digest, true).is_err());
    assert_eq!(pair(&target), before);
    check(&source).unwrap();
}

#[test]
fn restore_rejects_linked_files_sidecars_extra_entries_and_late_source_changes() {
    let (temp, root, source) = setup();
    backup(&root, &source).unwrap();
    let target = temp.path().join("restored");
    let alias = temp.path().join("alias");
    for name in [MANIFEST, LIBRARY.file, RESEARCH.file] {
        fs::hard_link(source.join(name), &alias).unwrap();
        assert!(restore_from(&source, &target).is_err());
        fs::remove_file(&alias).unwrap();
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&source, &alias).unwrap();
        assert!(restore_from(&alias, &target).is_err());
        assert!(restore_from(&source, &alias.join("child")).is_err());
        fs::remove_file(&alias).unwrap();
    }
    for name in [
        "library.sqlite3-journal",
        "research.sqlite3-wal",
        "unexpected",
    ] {
        let verified = Verified::read(&source, None).unwrap();
        let extra = source.join(name);
        fs::write(&extra, b"foreign").unwrap();
        assert!(restore_from(&source, &target).is_err());
        assert!(verified.restore(&target).is_err());
        assert_eq!(fs::read(&extra).unwrap(), b"foreign");
        fs::remove_file(extra).unwrap();
        assert!(!target.exists());
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 2);
    }
    #[cfg(windows)]
    {
        let verified = Verified::read(&source, None).unwrap();
        for name in [MANIFEST, LIBRARY.file, RESEARCH.file] {
            assert!(
                fs::OpenOptions::new()
                    .write(true)
                    .open(source.join(name))
                    .is_err()
            );
            assert!(fs::rename(source.join(name), &alias).is_err());
        }
        assert!(fs::rename(&source, &alias).is_err());
        drop(verified);
    }
    #[cfg(unix)]
    {
        for name in [MANIFEST, LIBRARY.file, RESEARCH.file] {
            let verified = Verified::read(&source, None).unwrap();
            let path = source.join(name);
            fs::rename(&path, &alias).unwrap();
            fs::copy(&alias, &path).unwrap();
            assert!(verified.restore(&target).is_err());
            assert!(!target.exists());
            fs::remove_file(&path).unwrap();
            fs::rename(&alias, path).unwrap();
        }
    }
    check(&source).unwrap();
}

#[test]
fn restore_publishes_once_and_leaves_no_partials_on_name_collision() {
    let (temp, root, source) = setup();
    backup(&root, &source).unwrap();
    let target = temp.path().join("restore");
    let gate = std::sync::Barrier::new(2);
    std::thread::scope(|s| {
        let task = || {
            gate.wait();
            restore_from(&source, &target)
        };
        let a = s.spawn(task);
        let b = s.spawn(task);
        assert_ne!(a.join().unwrap().is_ok(), b.join().unwrap().is_ok());
    });
    assert_eq!(pair(&target), pair(&source));
    contents(&target, false).unwrap();
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 3);
    let collision = temp.path().join("collision");
    let mut out = Output::create(&Directory::open(&source).unwrap(), &collision).unwrap();
    out.write(LIBRARY.file, b"one").unwrap();
    out.write(RESEARCH.file, b"two").unwrap();
    let stage = out.root.path.clone();
    assert!(!collision.exists());
    assert!(
        out.publish(false, || {
            fs::create_dir(&collision).unwrap();
            Ok(())
        })
        .is_err()
    );
    assert!(!stage.exists());
    assert_eq!(fs::read_dir(collision).unwrap().count(), 0);
}

#[test]
fn recomputed_receipt_cannot_conceal_stale_key_bytes_on_live_pages() {
    let (temp, root, source) = setup();
    backup(&root, &source).unwrap();
    let file = source.join(RESEARCH.file);
    let db = Connection::open(&file).unwrap();
    db.execute_batch("PRAGMA secure_delete=OFF;").unwrap();
    db.execute(
        "INSERT INTO providers VALUES('one','demo','openai','url',?1,'rev')",
        ["STALE_KEY_TOKEN_".repeat(90)],
    )
    .unwrap();
    db.execute_batch("UPDATE providers SET key='SuperMedicine backup key omitted';")
        .unwrap();
    assert_eq!(
        db.query_row("PRAGMA freelist_count", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    drop(db);
    assert!(contains(&fs::read(&file).unwrap(), "STALE_KEY_TOKEN_"));
    rewrite_manifest(&source);
    assert_eq!(check(&source).unwrap_err(), PRIVATE);
    let target = temp.path().join("restore");
    assert_eq!(restore_from(&source, &target).unwrap_err(), PRIVATE);
    assert!(!target.exists());
}

#[test]
fn repeated_checks_and_restores_preserve_small_pages_overflow_rows_and_record_ids() {
    let (temp, root, source) = setup();
    App::isolated(&root)
        .unwrap()
        .permission_mode("full", true)
        .unwrap();
    for store in STORES {
        Connection::open(root.join(store.file))
            .unwrap()
            .execute_batch("PRAGMA page_size=512; PRAGMA auto_vacuum=FULL; VACUUM;")
            .unwrap();
    }
    Connection::open(root.join(LIBRARY.file))
        .unwrap()
        .execute_batch(
            "INSERT INTO journal(id,content) VALUES (97,'stable'),(25,'retired'),(230,'kept');
         DELETE FROM journal WHERE id=25;",
        )
        .unwrap();
    Connection::open(root.join(RESEARCH.file))
        .unwrap()
        .execute_batch(
            "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<80)
         INSERT INTO providers SELECT printf('sample%03d',81-i),'demo','openai',
             'https://example.invalid/'||hex(zeroblob(301+i)), 'FAKE_KEY', printf('v%d',i) FROM n;
         DELETE FROM providers WHERE rowid%5=0;",
        )
        .unwrap();
    let created = backup(&root, &source).unwrap();
    let original = pair(&source);
    for i in 0..2 {
        let checked = check(&source).unwrap();
        assert_eq!(checked["manifest_sha256"], created["manifest_sha256"]);
        let destination = temp.path().join(format!("restore-{i}"));
        restore_from(&source, &destination).unwrap();
        assert_eq!(pair(&destination), original);
        let db = Connection::open(destination.join(LIBRARY.file)).unwrap();
        let ids: String = db
            .query_row(
                "SELECT group_concat(id,',' ORDER BY id) FROM journal",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(ids, "97,230");
        assert_eq!(
            db.pragma_query_value(None, "page_size", |r| r.get::<_, i64>(0))
                .unwrap(),
            512
        );
    }
    assert_eq!(pair(&source), original);
}
