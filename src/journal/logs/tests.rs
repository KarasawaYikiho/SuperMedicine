use super::*;
use std::fs;
use tempfile::tempdir;

#[test]
fn filters_and_cursor_keep_sessions_separate_across_pruning() {
    let root = tempdir().unwrap();
    let lib = Library::open(root.path()).unwrap();
    lib.append_log("one", Some("Alpha"), "warning", Origin::Cli)
        .unwrap();
    lib.append_log("two", Some("alpha"), "info", Origin::Web)
        .unwrap();
    let mut filter = Filter::default();
    filter.select_file("session-Alpha.json").unwrap();
    filter.level = Some("warn".into());
    let first = lib.read_logs(&filter, None, 1).unwrap();
    assert_eq!(first.entries[0].line(), "[WARN]LOG_MANUAL_ENTRY: one");
    assert!(
        lib.read_logs(&filter, Some(first.cursor), 2)
            .unwrap()
            .entries
            .is_empty()
    );
    let reports = lib.log_reports(&Filter::default()).unwrap();
    assert_eq!(reports.len(), 2);
    assert_eq!(reports[0].file, "session-alpha.json");
    for name in [
        "../../private",
        "session-../demo.json",
        "session-sk-1234567890.json",
        "session-.json",
    ] {
        assert!(Filter::default().select_file(name).is_err());
    }
    let id = lib
        .append_log(&"a".repeat(1200), Some("Alpha"), "WARN", Origin::Tui)
        .unwrap()
        .id;
    lib.set_log_limit(1024).unwrap();
    assert!(lib.logs().unwrap().is_empty());
    let next = lib
        .append_log("three", Some("Alpha"), "WARN", Origin::Tui)
        .unwrap();
    assert!(next.id > id);
    assert_eq!(
        lib.read_logs(&filter, Some(id), 1).unwrap().entries[0].message,
        "three"
    );
}

#[test]
fn legacy_text_and_reports_are_redacted_before_commit_and_never_replayed() {
    let root = tempdir().unwrap();
    let lib = Library::open(root.path().join("data")).unwrap();
    let file = root.path().join("old.log");
    let source = "[WARN]PAPER_REVIEW: check\t[2026-11-12 01:02:03.456] [WEB] [session.Review]\n[2026-12-12 01:02:03.456] [ERROR] [CLI] [session.Review] C:\\Users\\private\\report\n";
    fs::write(&file, source).unwrap();
    assert!(lib.import_log(&file, false).is_err());
    assert_eq!(lib.import_log(&file, true).unwrap()["imported"], 2);
    assert_eq!(lib.import_log(&file, true).unwrap()["duplicates"], 2);
    assert_eq!(fs::read_to_string(&file).unwrap(), source);
    let report = root.path().join("session-old.json");
    let payload = serde_json::json!({"log_type":"supermedicine.log_report","schema_version":2,
        "report_id":"r","session_id":"demo","created_at":"2025-02-01T09:00:00Z","entry_count":1,
        "records":[{"entry_id":"e","session_id":"demo","created_at":"2025-02-01T09:00:00Z",
            "severity":"Warning","module":"viewer","message":"Authorization: Bearer private"}]});
    fs::write(&report, payload.to_string()).unwrap();
    assert_eq!(lib.import_log(&report, true).unwrap()["imported"], 1);
    let entries = lib
        .read_logs(&Filter::default(), None, 100)
        .unwrap()
        .entries;
    assert_eq!(entries[0].event, "PAPER_REVIEW");
    assert_eq!(entries[0].session_id, "Review");
    assert_eq!(entries[0].origin, Origin::Legacy);
    assert_eq!(entries[0].source, "web");
    assert_eq!(entries[0].module.as_deref(), Some("session.Review"));
    assert_eq!(entries[2].level, "WARN");
    assert_eq!(entries[2].source, "viewer");
    assert_eq!(entries[2].module.as_deref(), Some("viewer"));
    let raw = lib
        .transaction(None, false, |tx| {
            Ok(
                tx.query_row("SELECT group_concat(content) FROM journal", [], |r| {
                    r.get::<_, String>(0)
                })?,
            )
        })
        .unwrap();
    assert!(!raw.contains("private"));
    fs::write(&file, format!("{source}corrupt")).unwrap();
    assert!(lib.import_log(&file, true).is_err());
    fs::hard_link(&file, root.path().join("alias.log")).unwrap();
    assert!(lib.import_log(&file, true).is_err());
    assert_eq!(
        lib.read_logs(&Filter::default(), None, 100)
            .unwrap()
            .entries
            .len(),
        3
    );
}

#[test]
fn named_secrets_urls_and_host_paths_are_excluded() {
    for secret in [
        r"C:\Users\private\paper.txt",
        "/home/private/data.csv",
        r"\\server\private\doc",
        "https://example.invalid/?key=private",
        "request_body: private",
        "Cookie: private",
        "密钥是private",
        "-----BEGIN PRIVATE KEY-----\nprivate\n-----END PRIVATE KEY-----",
        "\u{1b}[2Jprivate",
        "\u{202e}private",
    ] {
        assert!(!redact(secret).contains("private"));
    }
}

#[test]
fn native_upgrade_preserves_rows_and_refuses_a_colliding_extension() {
    let root = tempdir().unwrap();
    let lib = Library::open(root.path()).unwrap();
    lib.transaction(None, true, |tx| {
        tx.execute_batch(
            "DROP TABLE journal_details;
            INSERT INTO journal(id,content) VALUES(47,'old line'),(48,'C:\\private\\file.txt');",
        )?;
        Ok(())
    })
    .unwrap();
    drop(lib);
    let lib = Library::open(root.path()).unwrap();
    let page = lib.read_logs(&Filter::default(), None, 50).unwrap();
    assert_eq!(page.entries[0].session_id, "legacy-native");
    assert_eq!(page.entries[0].message, "old line");
    assert_eq!(page.cursor, 48);
    assert!(!page.text().contains("private"));
    let appended = lib.append_log("new", None, "INFO", Origin::Web).unwrap();
    assert_eq!(appended.id, 49);
    lib.transaction(None, true, |tx| {
        tx.execute_batch(
            "DROP TABLE journal_details;
            CREATE TABLE journal_details(id INTEGER PRIMARY KEY,session TEXT);",
        )?;
        Ok(())
    })
    .unwrap();
    drop(lib);
    assert!(Library::open(root.path()).is_err());
    let db = rusqlite::Connection::open(root.path().join("library.sqlite3")).unwrap();
    let n: i64 = db
        .query_row("SELECT count(*) FROM journal", [], |r| r.get(0))
        .unwrap();
    assert_eq!(n, 3);
    let indices: i64 = db
        .query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name='journal_by_session'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(indices, 0);
}

#[test]
fn single_report_and_oversized_batch_leave_a_consistent_journal() {
    let root = tempdir().unwrap();
    let lib = Library::open(root.path().join("data")).unwrap();
    let old = root.path().join("first.json");
    let payload = serde_json::json!({"report_id":"original","created_at":"2026-01-01T00:00:00+00:00","message":"v1"});
    fs::write(&old, payload.to_string()).unwrap();
    assert_eq!(lib.import_log(&old, true).unwrap()["imported"], 1);
    let batch = root.path().join("oversized.log");
    let row = format!(
        "[INFO]LOG_MANUAL_ENTRY: {}\t[2026-01-01 00:00:00.000] [CLI] [manual]\n",
        "x".repeat(525)
    );
    fs::write(&batch, row.repeat(2)).unwrap();
    lib.set_log_limit(1024).unwrap();
    assert!(lib.import_log(&batch, true).is_err());
    let page = lib.read_logs(&Filter::default(), None, 30).unwrap();
    assert_eq!(page.entries.len(), 1);
    assert_eq!(page.entries[0].message, "v1");
    assert_eq!(page.cursor, 1);
}
