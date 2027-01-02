//! Synthetic sources only. Never read a real project or a global temp file.
use super::*;
use crate::journal::{NoteEdit, Scope};
use serde_json::{Value, json};
use std::path::PathBuf;
use tempfile::TempDir;

const STAMP: &str = "2026-01-02T11:12:13+00:00";
const ID: &str = "1ba44e26-fc4f-44dc-aab7-0b70dfefd1b3";
const SECOND: &str = "c4dd8f2d-5b06-479a-855e-c8cbf68b400e";

struct Fixture {
    project: TempDir,
    _native: TempDir,
    db: Library,
    base: PathBuf,
    notes: PathBuf,
    general: PathBuf,
    events: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let project = tempfile::tempdir().unwrap();
        let native = tempfile::tempdir().unwrap();
        let base = project.path().join("workspaces/old");
        let notes = base.join(".supermedicine/rag/local/experience/confirmed.jsonl");
        let general = project
            .path()
            .join("export/general-experience/confirmed.jsonl");
        let events = base.join(".supermedicine/sessions/default-dialog_history.jsonl");
        for dir in [
            notes.parent().unwrap(),
            general.parent().unwrap(),
            events.parent().unwrap(),
            &base.join("papers/metadata"),
            &base.join("papers/originals"),
        ] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(base.join("workspace.yaml"),
            "id: old\nmetadata_version: 1\ncreated_at: '2026-01-01T09:00:00+08:00'\ninstance_id: '0123456789abcdef0123456789abcdef'\n").unwrap();
        let db = Library::open(native.path()).unwrap();
        db.create_workspace("other", None).unwrap();
        Self {
            project,
            _native: native,
            db,
            base,
            notes,
            general,
            events,
        }
    }
    fn import(&self) -> Result<Workspace> {
        self.db.import_legacy(self.project.path(), "old")
    }
    fn shared(&self) -> Result<usize> {
        self.db.import_legacy_general(&self.general, true)
    }
    fn paper(&self) -> String {
        let bytes = b"only verified text";
        let id = digest(bytes);
        fs::write(self.base.join(format!("papers/originals/{id}.txt")), bytes).unwrap();
        fs::write(
            self.base.join(format!("papers/metadata/{id}.json")),
            json!({"id":id,"sha256":id,"format":".txt","stored_path":"../../wrong"}).to_string(),
        )
        .unwrap();
        id
    }
}

fn note(shared: bool) -> Value {
    json!({
        "id":ID, "title":"校对", "summary":"复核文字", "tags":["资料","资料"],
        "scope":if shared {"general"} else {"workspace"},
        "workspace_id":(!shared).then_some("old"),"confirmed":true,
        "raw_conversation_stored":false,"created_at":STAMP,"updated_at":STAMP
    })
}

fn event() -> Value {
    json!({"id":SECOND,"event":"assistant_message","summary":"legacyonly 内容",
        "metadata":{"task_id":"discard-this","status":"success","agent":"alpha"},
        "created_at":STAMP})
}

#[test]
fn private_notes_and_history_are_scoped_and_not_evidence() {
    let f = Fixture::new();
    let paper = f.paper();
    let src = note(false).to_string();
    fs::write(&f.notes, &src).unwrap();
    fs::write(&f.general, note(true).to_string()).unwrap();
    fs::write(&f.events, event().to_string()).unwrap();
    // Neither file is a typed record. A malformed config cannot trigger
    // model setup or disable migration of a valid project.
    fs::write(
        f.base.join(".supermedicine/sessions/state.sqlite3"),
        b"not a database",
    )
    .unwrap();
    fs::write(f.base.join(".supermedicine/config.yaml"), b"invalid: [").unwrap();
    let ws = f.import().unwrap();
    assert_eq!(ws.paper_count, 1);
    assert_ne!(ws.instance_id, "0123456789abcdef0123456789abcdef");
    assert_eq!(f.db.original("old", &paper).unwrap(), b"only verified text");
    let saved = f.db.note("old", ID).unwrap();
    assert_eq!(saved.scope, Scope::Workspace);
    assert_eq!(saved.tags, ["资料"]);
    assert_eq!(saved.updated_at, "2026-01-02T11:12:13.000000Z");
    assert!(f.db.notes("other", true).unwrap().is_empty());
    assert!(f.db.history("other").unwrap().is_empty());
    assert!(f.db.search("old", "legacyonly", 10).unwrap().is_empty());
    let rows = f.db.history("old").unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["event"], "旧版对话摘要");
    assert_eq!(rows[0]["kind"], "legacy_dialog");
    assert_eq!(rows[0]["legacy_id"], SECOND);
    assert!(rows[0].get("run_id").is_none());
    assert!(rows[0]["summary"].as_str().unwrap().contains("未核验"));
    assert!(!rows[0].to_string().contains("discard-this"));
    f.db.record_answer("old", "native", &[], "native answer")
        .unwrap();
    let rows = f.db.history("old").unwrap();
    assert_eq!(rows[0]["event"], "证据问答");
    assert_eq!(rows[0]["run_id"], "native");
    assert!(f.import().is_err());
    assert!(f.shared().is_err());
    let old = f.db.for_workspace("old", &ws.instance_id);
    f.db.delete_workspace("old", "old").unwrap();
    f.db.create_workspace("old", None).unwrap();
    assert!(old.notes("old", true).is_err());
    assert!(f.db.notes("old", true).unwrap().is_empty());
    assert!(f.db.history("old").unwrap().is_empty());
    assert_eq!(fs::read_to_string(&f.notes).unwrap(), src);
}

#[test]
fn general_notes_require_a_separate_confirmation_and_do_not_overwrite_edits() {
    let f = Fixture::new();
    let raw = note(true);
    fs::write(&f.general, raw.to_string()).unwrap();
    assert!(matches!(
        f.db.import_legacy_general(&f.general, false),
        Err(LibraryError::ConfirmationMismatch)
    ));
    assert_eq!(f.shared().unwrap(), 1);
    assert_eq!(f.shared().unwrap(), 0);
    assert!(f.db.notes("other", false).unwrap().is_empty());
    assert_eq!(f.db.notes("other", true).unwrap().len(), 1);
    f.db.save_note(
        "other",
        Some(ID),
        NoteEdit {
            scope: Scope::General,
            revision: Some(1),
            summary: Some("本地更新".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let mut extra = raw.clone();
    extra["id"] = json!(SECOND);
    fs::write(&f.general, format!("{extra}\n{raw}\n")).unwrap();
    assert!(f.shared().is_err());
    assert_eq!(f.db.note("other", ID).unwrap().summary, "本地更新");
    assert!(f.db.note("other", SECOND).is_err());
}

#[test]
fn wrong_scope_unconfirmed_raw_and_stale_rows_abort_everything() {
    let f = Fixture::new();
    f.paper();
    for (key, value) in [
        ("scope", json!("general")),
        ("workspace_id", json!("other")),
        ("confirmed", json!(false)),
        ("raw_conversation_stored", json!(true)),
        ("messages", json!([])),
        ("summary", json!("api_key=never-store")),
        ("title", json!(" ")),
        ("tags", json!([""])),
        ("created_at", json!("2025-01-01T00:00:00Z")),
        ("updated_at", json!("2026-01-02T00:00:00Z")),
        ("id", json!("../path")),
    ] {
        let mut bad = note(false);
        bad[key] = value;
        fs::write(&f.notes, bad.to_string()).unwrap();
        assert!(
            matches!(f.import(), Err(LibraryError::InvalidLegacy)),
            "{key}"
        );
        assert!(f.db.workspace("old").is_err());
    }
    let valid = note(false);
    fs::write(&f.notes, format!("{valid}\n{valid}")).unwrap();
    assert!(f.import().is_err());
    fs::write(&f.notes, valid.to_string()).unwrap();
    for metadata in [
        json!({"workspace_id":"other"}),
        json!({"workspace_instance":"stale"}),
        json!({"nested":[{"workspace_id":"other"}]}),
        json!({"nested":[{"prompt":"raw"}]}),
    ] {
        let mut bad = event();
        bad["metadata"] = metadata;
        fs::write(&f.events, bad.to_string()).unwrap();
        assert!(f.import().is_err());
        assert!(f.db.workspace("old").is_err());
    }
    fs::write(&f.events, "{}\n").unwrap();
    assert!(f.import().is_err());
    fs::write(&f.events, event().to_string()).unwrap();
    assert_eq!(f.import().unwrap().paper_count, 1);
}

#[test]
fn general_records_cannot_contain_workspace_or_raw_details() {
    let f = Fixture::new();
    for (key, value) in [
        ("workspace_id", json!("old")),
        ("project_details", json!({})),
        ("summary", json!("path in paper_paths")),
        ("title", json!("conversation text")),
        ("tags", json!(["workspace_id"])),
    ] {
        let mut raw = note(true);
        raw[key] = value;
        fs::write(&f.general, raw.to_string()).unwrap();
        assert!(f.shared().is_err());
        assert!(f.db.notes("other", true).unwrap().is_empty());
    }
    let valid = note(true);
    fs::write(&f.general, format!("{valid}\n{valid}")).unwrap();
    assert!(f.shared().is_err());
    assert!(f.db.notes("other", true).unwrap().is_empty());
}

#[test]
fn valid_empty_stores_are_allowed_but_invalid_or_oversized_lines_are_not() {
    let f = Fixture::new();
    for bytes in [
        vec![0xff],
        b"{\n".to_vec(),
        vec![b'\n'; 10_001],
        vec![b' '; 256 * 1024 + 1],
    ] {
        fs::write(&f.notes, bytes).unwrap();
        assert!(f.import().is_err());
    }
    fs::write(&f.notes, []).unwrap();
    fs::write(&f.events, "\n \r\n").unwrap();
    fs::write(&f.general, []).unwrap();
    assert_eq!(f.shared().unwrap(), 0);
    f.import().unwrap();
    assert!(f.db.notes("old", true).unwrap().is_empty());
    assert!(f.db.history("old").unwrap().is_empty());
}

#[test]
fn replacing_a_file_or_adding_a_session_invalidates_the_snapshot() {
    let f = Fixture::new();
    fs::write(&f.notes, note(false).to_string()).unwrap();
    let mut sources = entries::Sources::workspace(&f.base).unwrap();
    let result = f.db.transaction(None, true, |tx| {
        insert_workspace(tx, "old", None)?;
        sources.import(tx, "old", Some("2026-01-01T00:00:00.000000Z"), None)?;
        fs::write(&f.notes, note(false).to_string().replace("校对", "更改")).unwrap();
        sources.verify(&f.base)
    });
    assert!(matches!(result, Err(LibraryError::InvalidLegacy)));
    assert!(f.db.workspace("old").is_err());
    let mut sources = entries::Sources::workspace(&f.base).unwrap();
    let result = f.db.transaction(None, true, |tx| {
        insert_workspace(tx, "old", None)?;
        sources.import(tx, "old", Some("2026-01-01T00:00:00.000000Z"), None)?;
        fs::write(&f.events, event().to_string()).unwrap();
        sources.verify(&f.base)
    });
    assert!(matches!(result, Err(LibraryError::InvalidLegacy)));
    assert!(f.db.workspace("old").is_err());
}

#[cfg(any(windows, unix))]
#[test]
fn hard_links_in_any_imported_store_are_rejected() {
    let f = Fixture::new();
    fs::write(&f.notes, note(false).to_string()).unwrap();
    fs::hard_link(&f.notes, &f.general).unwrap();
    assert!(f.import().is_err());
    fs::remove_file(&f.notes).unwrap();
    fs::write(&f.general, note(true).to_string()).unwrap();
    let link = f.general.with_extension("copy");
    fs::hard_link(&f.general, &link).unwrap();
    assert!(f.shared().is_err());
    let id = f.paper();
    fs::hard_link(
        f.base.join(format!("papers/originals/{id}.txt")),
        f.base.join("copy"),
    )
    .unwrap();
    assert!(f.import().is_err());
    assert!(f.db.workspace("old").is_err());
}

#[cfg(unix)]
#[test]
fn linked_parent_directories_are_not_followed() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new();
    fs::write(&f.general, note(true).to_string()).unwrap();
    let linked = f.base.join("linked");
    symlink(f.general.parent().unwrap(), &linked).unwrap();
    assert!(
        f.db.import_legacy_general(&linked.join("confirmed.jsonl"), true)
            .is_err()
    );
}
