//! Synthetic databases only. Legacy layouts from 454ceda and 88a0c8e.
use super::*;
use rusqlite::Connection;

const SQL: &str = include_str!("../../../../tests/fixtures/legacy_database.sql");
const FOUR_TABLES: &str = include_str!("four_tables.sql");

fn fixture(path: &Path) {
    let db = Connection::open(path).unwrap();
    db.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
    db.execute_batch(SQL).unwrap();
    db.execute_batch(
        "INSERT INTO users (id,username,email) VALUES ('a','PRIVATE_NAME','PRIVATE_EMAIL');
        INSERT INTO users (id,username) VALUES ('b','PRIVATE_OTHER');
        INSERT INTO agents(id,name,state) VALUES('agent','name','PRIVATE_STATE');
        INSERT INTO sessions(id,data) VALUES('session','PRIVATE_QUESTION');
        INSERT INTO plugins(id,name,config) VALUES('p','name','PRIVATE_CONFIG');
        INSERT INTO migrations(version,name) VALUES(1,'PRIVATE_MIGRATION');",
    )
    .unwrap();
    assert!(
        db.execute(
            "INSERT INTO users(id,username) VALUES('c','PRIVATE_NAME')",
            []
        )
        .is_err()
    );
}

fn inspect(path: &Path) -> Value {
    Library::inspect_legacy_database(path, None, false).unwrap()
}

fn backup(input: &Path, output: &Path) -> Result<Value> {
    Library::inspect_legacy_database(input, Some(output), true)
}

#[test]
fn closed_wal_file_is_examined_in_memory_and_backed_up_exactly() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join(".supermedicine");
    fs::create_dir(&folder).unwrap();
    let path = folder.join("data.db");
    fixture(&path);
    let original = fs::read(&path).unwrap();
    assert_eq!(&original[18..20], &[2, 2]);
    let result = inspect(temp.path());
    assert_eq!(result["inspection"], "checked", "{result}");
    assert_eq!(result["users_table_present"], true);
    assert_eq!(
        result["counts"],
        json!({"users":2,"agents":1,"sessions":1,"plugins":1,"migrations":1})
    );
    assert_eq!(result["sha256"], sha256(&original));
    assert_eq!(result["bytes"], original.len());
    assert_eq!(result["backup"], "none");
    assert_eq!(result["imported"], false);
    assert!(!result.to_string().contains("PRIVATE_"));
    assert!(
        !result
            .to_string()
            .contains(&temp.path().to_string_lossy().to_string())
    );
    assert_eq!(inspect(&folder), result);
    assert_eq!(inspect(&path), result);
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
    let copy = temp.path().join("backup copy #1.db");
    let receipt = backup(temp.path(), &copy).unwrap();
    assert_eq!(receipt["backup"], "verified_copy");
    assert_eq!(receipt["checked"], true);
    assert_eq!(fs::read(&copy).unwrap(), original);
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(inspect(&copy), result);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(copy).unwrap().permissions().mode() & 0o077, 0);
    }
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
}

#[test]
fn four_tables_describe_structure_without_claiming_provenance_or_zero_users() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("data.db");
    let copy = temp.path().join("copy.db");
    {
        let db = Connection::open(&path).unwrap();
        db.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
        // The original Python triple-quoted DDL had an extra indent.
        db.execute_batch(&FOUR_TABLES.replace('\n', "\n    "))
            .unwrap();
        db.execute_batch(
            "INSERT INTO sessions(id,data) VALUES('a','PRIVATE_QUESTION'),('b','{}');
             INSERT INTO agents(id,name) VALUES('agent','PRIVATE_NAME');
             INSERT INTO plugins(id,name) VALUES('p','PRIVATE_PLUGIN');
             INSERT INTO migrations(version,name) VALUES(1,'PRIVATE_MIGRATION');",
        )
        .unwrap();
    }
    let original = fs::read(&path).unwrap();
    let report = inspect(temp.path());
    assert_eq!(report["inspection"], "checked", "{report}");
    assert_eq!(report["checked"], true);
    assert_eq!(report["users_table_present"], false);
    assert!(report["message"].as_str().unwrap().contains("无法判断"));
    assert_eq!(
        report["counts"],
        json!({"agents":1,"sessions":2,"plugins":1,"migrations":1})
    );
    assert!(!report.to_string().contains("PRIVATE_"));
    assert_eq!(report["sha256"], sha256(&original));
    assert_eq!(report["backup"], "none");
    assert_eq!(report["imported"], false);
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
    assert!(Library::inspect_legacy_database(&path, Some(&copy), false).is_err());
    assert!(!copy.exists());
    let receipt = backup(&path, &copy).unwrap();
    assert_eq!(receipt["backup"], "verified_copy");
    assert_eq!(receipt["users_table_present"], false);
    assert_eq!(fs::read(&path).unwrap(), original);
    assert_eq!(fs::read(&copy).unwrap(), original);
    assert_eq!(inspect(&copy), report);
    assert!(backup(&path, &copy).is_err());
}

#[test]
fn empty_and_removed_users_tables_have_different_reports() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("data.db");
    Connection::open(&path).unwrap().execute_batch(SQL).unwrap();
    let empty = inspect(&path);
    assert_eq!(empty["users_table_present"], true);
    assert_eq!(empty["counts"]["users"], 0);
    Connection::open(&path)
        .unwrap()
        .execute_batch("DROP TABLE users")
        .unwrap();
    let absent = inspect(&path);
    assert_eq!(absent["users_table_present"], false);
    assert!(absent["counts"].get("users").is_none());
    assert!(absent["message"].as_str().unwrap().contains("无法判断"));
}

#[test]
fn no_raw_output_without_confirmation_or_through_existing_names_and_aliases() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("data.db");
    let new = temp.path().join("new.db");
    fixture(&path);
    assert!(Library::inspect_legacy_database(&path, Some(&new), false).is_err());
    assert!(Library::inspect_legacy_database(&path, None, true).is_err());
    assert!(!new.exists());
    assert!(backup(&path, &path).is_err());
    assert!(backup(&path, &temp.path().join("data.db-wal")).is_err());
    assert!(backup(&path, &temp.path().join("absent/../new.db")).is_err());
    fs::write(&new, b"must keep").unwrap();
    assert!(backup(&path, &new).is_err());
    assert_eq!(fs::read(&new).unwrap(), b"must keep");
    let linked = temp.path().join("linked.db");
    fs::hard_link(&path, &linked).unwrap();
    assert!(Library::inspect_legacy_database(&path, None, false).is_err());
    assert!(backup(&linked, &temp.path().join("copy.db")).is_err());
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 3);
}

#[test]
fn partial_or_wrong_schemas_do_not_claim_zero_users() {
    for sql in [
        SQL.replace("username TEXT UNIQUE NOT NULL", "username TEXT NOT NULL"),
        SQL.replace("username TEXT UNIQUE NOT NULL", "username TEXT NOT NULL")
            .replace("email TEXT,", "email TEXT UNIQUE,"),
        SQL.replace("username TEXT UNIQUE NOT NULL", "username TEXT UNIQUE"),
        SQL.replace(
            "username TEXT UNIQUE NOT NULL",
            "username TEXT COLLATE NOCASE UNIQUE NOT NULL",
        ),
        SQL.replace("username TEXT UNIQUE NOT NULL", "username TEXT NOT NULL")
            .replacen("\n);", ", UNIQUE(username,email)\n);", 1),
        FOUR_TABLES.replace("enabled BOOLEAN DEFAULT 1", "enabled BOOLEAN DEFAULT 0"),
        FOUR_TABLES.replace("name TEXT NOT NULL", "name TEXT UNIQUE NOT NULL"),
        FOUR_TABLES.replace(
            "name TEXT NOT NULL",
            "name TEXT NOT NULL CHECK(length(name)>0)",
        ),
        FOUR_TABLES.replace("state TEXT NOT NULL", "state TEXT"),
        FOUR_TABLES.replace("sessions (", "unrelated ("),
        format!("{FOUR_TABLES} DROP TABLE plugins;"),
        format!("{FOUR_TABLES} CREATE VIEW extra AS SELECT id FROM sessions;"),
        format!("{FOUR_TABLES} CREATE INDEX extra ON sessions(id);"),
        format!("{FOUR_TABLES} CREATE TABLE other(id INTEGER);"),
        format!("{FOUR_TABLES} PRAGMA application_id=1;"),
        format!("{SQL} CREATE VIEW private_view AS SELECT username FROM users"),
        format!("{SQL} CREATE TRIGGER t AFTER DELETE ON users BEGIN SELECT 1; END"),
        "CREATE TABLE workspaces(id TEXT PRIMARY KEY)".to_string(),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let db = temp.path().join("data.db");
        Connection::open(&db).unwrap().execute_batch(&sql).unwrap();
        let copy = temp.path().join("copy.db");
        let report = backup(&db, &copy).unwrap();
        assert_eq!(report["inspection"], "unsupported_schema", "{report}");
        assert!(report["counts"].is_null());
        assert!(report["users_table_present"].is_null());
        assert_eq!(report["status"], "error");
        assert!(!copy.exists());
    }
}

#[test]
fn ambiguous_projects_and_either_databases_sidecars_block_publication() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join(".supermedicine");
    fs::create_dir(&folder).unwrap();
    let db = folder.join("data.db");
    fixture(&db);
    fixture(&temp.path().join("data.db"));
    let copy = temp.path().join("copy.db");
    assert!(backup(temp.path(), &copy).is_err());
    for name in ["data.db", "copy.db"] {
        for suffix in SUFFIXES {
            let sidecar = if name == "data.db" {
                &folder
            } else {
                temp.path()
            }
            .join(format!("{name}{suffix}"));
            fs::write(&sidecar, b"").unwrap();
            assert_eq!(backup(&db, &copy).unwrap_err(), SIDECARS);
            assert!(!copy.exists());
            assert_eq!(fs::metadata(&sidecar).unwrap().len(), 0);
            fs::remove_file(&sidecar).unwrap();
        }
    }
    let connection = Connection::open(&db).unwrap();
    connection
        .execute("INSERT INTO sessions(id) VALUES('active')", [])
        .unwrap();
    assert_eq!(backup(&db, &copy).unwrap_err(), SIDECARS);
    assert!(!copy.exists());
    drop(connection);
    assert_eq!(inspect(&db)["counts"]["sessions"], 2);
}

#[test]
fn a_raw_copy_is_never_described_as_a_successful_check() {
    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("data.db");
    let copy = temp.path().join("copy.db");
    fixture(&db);
    let original = fs::read(&db).unwrap();
    let mut damaged = original.clone();
    damaged[100] = 0xff;
    for (suffix, data) in [
        ("truncated", &original[..16]),
        ("truncated", &original[..original.len() - 1]),
        ("truncated", &original[..original.len() - 4096]),
        ("damaged", damaged.as_slice()),
    ] {
        fs::write(&db, data).unwrap();
        let result = inspect(&db);
        assert_eq!(result["status"], "error");
        assert_eq!(result["inspection"], suffix, "{result}");
        assert_eq!(result["backup"], "none");
        let raw = backup(&db, &copy).unwrap();
        assert_eq!(raw["backup"], "raw_unverified");
        assert_eq!(raw["checked"], false);
        assert!(raw["counts"].is_null());
        assert_eq!(raw["sha256"], sha256(data));
        assert_eq!(fs::read(&copy).unwrap(), data);
        fs::remove_file(&copy).unwrap();
    }
    for bytes in [
        &b""[..],
        &b"SQLite"[..],
        &b"PRIVATE arbitrary file contents"[..],
    ] {
        fs::write(&db, bytes).unwrap();
        assert!(backup(&db, &copy).is_err());
        assert!(!copy.exists());
    }
}

#[test]
fn oversized_database_is_never_partially_inspected_or_copied() {
    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("data.db");
    let copy = temp.path().join("copy.db");
    fixture(&db);
    let mut main = fs::read(&db).unwrap();
    let length = LIMIT + 65536;
    let page = u16::from_be_bytes([main[16], main[17]]) as u64;
    main[28..32].copy_from_slice(&((length / page) as u32).to_be_bytes());
    fs::write(&db, &main).unwrap();
    let mut large = fs::OpenOptions::new().write(true).open(&db).unwrap();
    large.set_len(length).unwrap();
    large.seek(std::io::SeekFrom::End(-4)).unwrap();
    large.write_all(b"TAIL").unwrap();
    drop(large);
    let report = inspect(&db);
    assert_eq!(report["inspection"], "too_large");
    assert!(report["counts"].is_null());
    assert!(report["sha256"].is_null());
    let receipt = backup(&db, &copy).unwrap();
    assert_eq!(receipt["backup"], "raw_unverified");
    assert_eq!(receipt["bytes"], length);
    let mut out = File::open(copy).unwrap();
    assert_eq!(out.metadata().unwrap().len(), length);
    out.seek(std::io::SeekFrom::End(-4)).unwrap();
    let mut tail = [0; 4];
    out.read_exact(&mut tail).unwrap();
    assert_eq!(&tail, b"TAIL");
}

#[test]
fn changed_length_digest_and_late_sidecars_leave_no_partial_output() {
    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("data.db");
    let output = temp.path().join("copy.db");
    fixture(&db);
    let mut input = open(&db).unwrap();
    let len = input.metadata().unwrap().len();
    let hash = sha256(&fs::read(&db).unwrap());
    for (size, expected) in [
        (len + 1, hash.as_str()),
        (len - 1, hash.as_str()),
        (len, "mismatch"),
    ] {
        assert!(publish(&db, &mut input, size, Some(expected), Some(&output)).is_err());
        assert!(!output.exists());
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
    }
    fs::write(temp.path().join("data.db-wal"), b"pending").unwrap();
    assert!(publish(&db, &mut input, len, Some(&hash), Some(&output)).is_err());
    assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 2);
    assert!(!output.exists());
}

#[cfg(unix)]
#[test]
fn symlinked_inputs_ancestors_and_destinations_are_never_followed() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let db = temp.path().join("data.db");
    fixture(&db);
    let folder = temp.path().join("alias");
    let link = temp.path().join("link.db");
    let dangling = temp.path().join("dangling.db");
    symlink(temp.path(), &folder).unwrap();
    symlink(&db, &link).unwrap();
    symlink(temp.path().join("missing"), &dangling).unwrap();
    assert!(Library::inspect_legacy_database(&link, None, false).is_err());
    assert!(Library::inspect_legacy_database(&folder, None, false).is_err());
    assert!(backup(&db, &folder.join("new.db")).is_err());
    assert!(backup(&db, &dangling).is_err());
    assert!(backup(&db, &link).is_err());
}

#[cfg(windows)]
#[test]
fn windows_aliases_and_alternate_streams_are_rejected() {
    for name in [
        r"C:\tmp\AUX.db",
        r"\\host\share\data.db",
        r"NUL",
        r"C:input.db",
        r"C:\tmp\data.db:stream",
        r"file.db.",
        r"file.db ",
        r".\..\file.db",
    ] {
        assert!(absolute(Path::new(name)).is_err(), "{name}");
    }
}
