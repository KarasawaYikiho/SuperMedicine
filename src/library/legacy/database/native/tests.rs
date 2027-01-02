use super::*;
use crate::app::App;
use std::{collections::BTreeMap, fs, path::PathBuf};

fn report(root: &Path) -> Value {
    Library::inspect_native_data(root)
}

fn fixture(root: &Path) {
    let app = App::isolated(root).unwrap();
    app.library
        .create_workspace("private-test", Some("PRIVATE_WORKSPACE"))
        .unwrap();
    drop(app);
    let db = Connection::open(root.join(RESEARCH.file)).unwrap();
    db.execute_batch(
        "INSERT INTO providers VALUES('PRIVATE_PROVIDER','PRIVATE_MODEL','openai',
            'https://example.invalid/v1','PRIVATE_KEY','PRIVATE_REVISION');
        INSERT INTO research_runs(id,workspace,fingerprint,multi,snapshot,updated)
            VALUES('PRIVATE_ID','PRIVATE_SLUG','PRIVATE_FINGERPRINT',0,'PRIVATE_QUESTION',1);
        INSERT INTO research_events VALUES('PRIVATE_ID',1,0,'running','dispatch',1,0);",
    )
    .unwrap();
}

fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fs::read_dir(root)
        .unwrap()
        .map(|item| item.unwrap().path())
        .filter(|path| path.is_file())
        .map(|path| (path.clone(), fs::read(path).unwrap()))
        .collect()
}

#[test]
fn checks_both_actual_native_schemas_and_returns_counts_only() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fixture(root);
    let before = files(root);
    let result = report(root);
    assert_eq!(result["status"], "ok", "{result}");
    assert_eq!(result["inspection"], "checked");
    assert_eq!(result["library"]["counts"]["workspaces"], 1);
    assert_eq!(result["library"]["counts"]["papers"], 0);
    assert_eq!(result["library"]["no_counted_rows"], false);
    assert_eq!(
        result["research"]["counts"],
        json!({"providers":1,"research_runs":1,"research_events":1})
    );
    let text = result.to_string();
    assert!(!text.contains("PRIVATE_") && !text.contains("example.invalid"));
    assert!(!text.contains(root.file_name().unwrap().to_str().unwrap()));
    assert_eq!(files(root), before);
}

#[test]
fn initialized_but_empty_store_is_distinct_from_an_unverified_store() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fixture(root);
    fs::remove_file(root.join(RESEARCH.file)).unwrap();
    assert_eq!(report(root)["inspection"], "missing_research");
    // Simulate the same user launching a normal application before diagnosis.
    drop(App::isolated(root).unwrap());
    let before = files(root);
    let result = report(root);
    assert_eq!(result["status"], "ok");
    assert_eq!(result["research"]["no_counted_rows"], true);
    assert!(result["research"]["message"].is_string());
    assert_eq!(result["research"]["counts"]["providers"], 0);
    assert_eq!(result["library"]["no_counted_rows"], false);
    assert_eq!(files(root), before);
}

#[test]
fn optional_schema_collisions_and_broken_foreign_keys_block_a_clean_report() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fixture(root);
    Connection::open(root.join(LIBRARY.file))
        .unwrap()
        .execute_batch("DROP TABLE paper_bookmarks; CREATE TABLE paper_bookmarks (other TEXT);")
        .unwrap();
    Connection::open(root.join(RESEARCH.file))
        .unwrap()
        .execute_batch("PRAGMA foreign_keys=OFF; DELETE FROM research_runs;")
        .unwrap();
    let before = files(root);
    let result = report(root);
    assert_eq!(result["status"], "error");
    assert_eq!(result["library"]["inspection"], "unsupported_schema");
    assert_eq!(result["research"]["inspection"], "damaged");
    assert!(result["research"]["counts"].is_null());
    assert_eq!(files(root), before);
}

#[test]
fn no_directory_or_database_is_created_for_empty_and_incomplete_copies() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let missing = root.join("absent");
    assert_eq!(report(&missing)["inspection"], "missing_directory");
    assert!(!missing.exists());
    assert_eq!(report(root)["inspection"], "missing_both");
    assert_eq!(fs::read_dir(root).unwrap().count(), 0);
    fixture(root);
    for (store, label, state) in [
        (&LIBRARY, "library", "missing_library"),
        (&RESEARCH, "research", "missing_research"),
    ] {
        let path = root.join(store.file);
        let original = fs::read(&path).unwrap();
        fs::remove_file(&path).unwrap();
        let before = files(root);
        let result = report(root);
        assert_eq!(result["status"], "error");
        assert_eq!(result["inspection"], state);
        assert_eq!(result[label]["inspection"], "missing");
        assert!(result[label]["counts"].is_null());
        assert!(!path.exists());
        assert_eq!(files(root), before);
        fs::write(&path, original).unwrap();
    }
}

#[test]
fn wrong_identity_spoofed_tables_views_triggers_and_old_versions_never_pass() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fixture(root);
    let path = root.join(RESEARCH.file);
    let original = fs::read(&path).unwrap();
    for sql in [
        "PRAGMA application_id=0",
        "PRAGMA user_version=77",
        "DROP TABLE providers; CREATE TABLE providers(name TEXT PRIMARY KEY)",
        "CREATE VIEW PRIVATE_VIEW AS SELECT key FROM providers",
        "CREATE TRIGGER PRIVATE_TRIGGER AFTER DELETE ON providers BEGIN SELECT 1; END",
        "DROP INDEX run_lookup",
    ] {
        fs::write(&path, &original).unwrap();
        Connection::open(&path).unwrap().execute_batch(sql).unwrap();
        let before = files(root);
        let result = report(root);
        assert_eq!(
            result["research"]["inspection"], "unsupported_schema",
            "{result}"
        );
        assert!(result["research"]["counts"].is_null());
        assert!(!result.to_string().contains("PRIVATE_"));
        assert_eq!(files(root), before);
    }
    fs::write(&path, original).unwrap();
    let library = root.join(LIBRARY.file);
    fs::remove_file(&library).unwrap();
    let db = Connection::open(&library).unwrap();
    db.execute_batch(include_str!("../../../schema.sql"))
        .unwrap();
    db.execute_batch("PRAGMA application_id=0x534d4c42; PRAGMA user_version=1;")
        .unwrap();
    drop(db);
    let before = files(root);
    assert_eq!(report(root)["library"]["inspection"], "older_schema");
    assert_eq!(files(root), before);
}

#[test]
fn sidecars_live_wal_and_late_changes_block_counts_without_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fixture(root);
    for suffix in super::super::SUFFIXES {
        let sidecar = root.join(format!("{}{suffix}", LIBRARY.file));
        fs::write(&sidecar, b"PRIVATE_PENDING_BYTES").unwrap();
        let before = files(root);
        let result = report(root);
        assert_eq!(result["library"]["inspection"], "sidecars");
        assert!(result["library"]["counts"].is_null());
        assert_eq!(files(root), before);
        fs::remove_file(sidecar).unwrap();
    }
    let snapshot = inspect(root, &LIBRARY);
    let sidecar = root.join("library.sqlite3-journal");
    fs::write(&sidecar, []).unwrap();
    assert_eq!(finish(root, &LIBRARY, snapshot)["inspection"], "sidecars");
    fs::remove_file(sidecar).unwrap();
    let db = Connection::open(root.join(RESEARCH.file)).unwrap();
    db.execute_batch(
        "PRAGMA journal_mode=WAL; INSERT INTO selection VALUES(1,'PRIVATE_PROVIDER');",
    )
    .unwrap();
    let before = files(root);
    assert_eq!(report(root)["research"]["inspection"], "sidecars");
    assert_eq!(files(root), before);
    drop(db);
    let before = files(root);
    assert_eq!(report(root)["research"]["inspection"], "wal_mode");
    assert_eq!(files(root), before);
}

#[test]
fn truncation_bad_pages_and_oversize_are_distinct_and_read_only() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fixture(root);
    let path = root.join(RESEARCH.file);
    let original = fs::read(&path).unwrap();
    let mut bad = original.clone();
    bad[100] = 0xff;
    for (data, reason) in [
        (&[][..], "truncated"),
        (&original[..99], "truncated"),
        (&original[..original.len() - 1], "truncated"),
        (bad.as_slice(), "damaged"),
    ] {
        fs::write(&path, data).unwrap();
        let result = report(root);
        assert_eq!(result["research"]["inspection"], reason, "{result}");
        assert!(result["research"]["counts"].is_null());
        assert_eq!(fs::read(&path).unwrap(), data);
    }
    fs::write(&path, &original).unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .unwrap()
        .set_len(MAX_IMAGE + 1)
        .unwrap();
    assert_eq!(report(root)["research"]["inspection"], "too_large");
    assert_eq!(fs::metadata(path).unwrap().len(), MAX_IMAGE + 1);
}

#[test]
fn linked_files_and_unsafe_directories_never_yield_counts() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("data");
    fs::create_dir(&root).unwrap();
    fixture(&root);
    let file = root.join(LIBRARY.file);
    let alias = dir.path().join("link");
    fs::hard_link(&file, &alias).unwrap();
    assert_eq!(report(&root)["library"]["inspection"], "unavailable");
    assert!(report(&root)["library"]["counts"].is_null());
    assert_eq!(report(&file)["inspection"], "unsafe_directory");
    assert_eq!(
        report(&root.join("absent/.."))["inspection"],
        "unsafe_directory"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        fs::remove_file(&alias).unwrap();
        symlink(&root, &alias).unwrap();
        assert_eq!(report(&alias)["inspection"], "unsafe_directory");
        fs::remove_file(&file).unwrap();
        symlink(root.join(RESEARCH.file), &file).unwrap();
        assert_eq!(report(&root)["library"]["inspection"], "unavailable");
    }
}
