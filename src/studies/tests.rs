use super::*;
use tempfile::TempDir;
const TEMPLATE: &str = "flow-cytometry";

fn fixture() -> (TempDir, Library) {
    let dir = tempfile::tempdir().unwrap();
    let db = Library::open(dir.path()).unwrap();
    db.create_workspace("a", None).unwrap();
    db.create_workspace("b", None).unwrap();
    (dir, db)
}
fn create() -> Start {
    Start {
        protocol: TEMPLATE.into(),
        session_id: Some("s".into()),
        ..Start::default()
    }
}
fn results() -> Changes {
    Changes {
        fields: BTreeMap::from([("results".into(), "archive-only-927".into())]),
        ..Changes::default()
    }
}
fn review() -> Changes {
    Changes {
        reviewer: Some("R".into()),
        review: Some("Reviewed".into()),
        ..Changes::default()
    }
}
fn ready(db: &Library) {
    db.study_start("a", create()).unwrap();
    db.study_submit("a", "s", 1, Action::Review, results())
        .unwrap();
}
#[test]
fn archive_and_record_creation_are_one_atomic_write() {
    let (_dir, db) = fixture();
    ready(&db);
    db.transaction(Some("a"),true,|tx|{
        tx.execute_batch("CREATE TEMP TRIGGER fail_event BEFORE INSERT ON study_revisions WHEN NEW.action='archive' BEGIN SELECT RAISE(ABORT,'failure'); END;")?;
        Ok(())
    }).unwrap();
    assert!(matches!(
        db.study_submit("a", "s", 2, Action::Archive, review()),
        Err(Error::Storage)
    ));
    assert!(db.study_records("a", "", 0).unwrap().items.is_empty());
    assert_eq!(db.study_session("a", "s", None).unwrap().revision, 2);
    db.transaction(Some("a"), true, |tx| {
        tx.execute_batch("DROP TRIGGER fail_event")?;
        Ok(())
    })
    .unwrap();
    let archived = db
        .study_submit("a", "s", 2, Action::Archive, review())
        .unwrap();
    assert_eq!(archived.snapshot.phase, Phase::Archived);
    assert_eq!(db.study_records("a", "", 0).unwrap().items.len(), 1);
    assert!(
        db.study_submit("a", "s", 3, Action::Draft, results())
            .is_err()
    );
    assert!(db.search("a", "archive-only-927", 10).unwrap().is_empty());
    let id = archived.snapshot.archive_id.unwrap();
    assert_eq!(
        db.study_record("a", &id).unwrap().data.fields["reviewer"],
        "R"
    );
    db.delete_study_record("a", &id, 1, &id).unwrap();
    assert_eq!(
        db.study_session("a", "s", None)
            .unwrap()
            .snapshot
            .data
            .fields["results"],
        "archive-only-927"
    );
}
#[test]
fn existing_records_and_config_versions_survive_reopen_and_stale_edits() {
    let (dir, db) = fixture();
    let record = db
        .save_study_record("a", None, catalog().blank(TEMPLATE, "old"))
        .unwrap();
    let config = Config {
        id: "saved".into(),
        title: "one".into(),
        template: TEMPLATE.into(),
    };
    db.study_config("a", config.clone(), None).unwrap();
    let start = Start {
        protocol: "saved".into(),
        config_version: Some(1),
        record_id: Some(record.id.clone()),
        record_revision: Some(1),
        ..create()
    };
    db.study_start("a", start).unwrap();
    let other = Library::open(dir.path()).unwrap();
    assert_eq!(
        other.study_record("a", &record.id).unwrap().data.title,
        "old"
    );
    other
        .study_config(
            "a",
            Config {
                title: "two".into(),
                ..config.clone()
            },
            Some(1),
        )
        .unwrap();
    assert!(matches!(
        db.study_config("a", config, Some(1)),
        Err(Error::StaleRecord)
    ));
    assert_eq!(db.study_context("a", "saved").unwrap().config.title, "two");
    assert_eq!(
        db.study_session("a", "s", None)
            .unwrap()
            .snapshot
            .config
            .config
            .title,
        "one"
    );
    assert_eq!(
        db.study_session("a", "s", None)
            .unwrap()
            .snapshot
            .origin
            .unwrap()
            .id,
        record.id
    );
    db.study_submit("a", "s", 1, Action::Draft, results())
        .unwrap();
    assert!(matches!(
        other.study_submit("a", "s", 1, Action::Review, results()),
        Err(Error::StaleRecord)
    ));
    assert!(
        other
            .study_session("a", "s", Some(1))
            .unwrap()
            .snapshot
            .data
            .fields
            .is_empty()
    );
    assert_eq!(other.study_session("a", "s", None).unwrap().revision, 2);
}
#[test]
fn submissions_require_current_papers_and_isolated_workspace_instances() {
    let (_dir, db) = fixture();
    let a = db.workspace("a").unwrap();
    let scoped = db.for_workspace("a", &a.instance_id);
    let paper = db
        .import_bytes("a", "source.txt", b"Independent source")
        .unwrap()
        .paper
        .id;
    let start = || Start {
        paper_ids: vec![paper.clone()],
        ..create()
    };
    assert!(matches!(
        db.study_start("b", start()),
        Err(Error::PaperNotFound)
    ));
    scoped.study_start("a", start()).unwrap();
    assert!(matches!(
        db.study_session("b", "s", None),
        Err(Error::RecordNotFound)
    ));
    assert!(matches!(
        db.study_submit("b", "s", 1, Action::Review, results()),
        Err(Error::RecordNotFound)
    ));
    assert!(db.study_start("a", create()).is_err());
    db.study_submit("a", "s", 1, Action::Review, results())
        .unwrap();
    db.delete_paper("a", &paper, &paper).unwrap();
    assert!(matches!(
        db.study_submit("a", "s", 2, Action::Archive, review()),
        Err(Error::PaperNotFound)
    ));
    db.study_submit("a", "s", 2, Action::Return, review())
        .unwrap();
    db.study_submit(
        "a",
        "s",
        3,
        Action::Review,
        Changes {
            paper_ids: Some(vec![]),
            ..Changes::default()
        },
    )
    .unwrap();
    db.delete_workspace("a", "a").unwrap();
    db.create_workspace("a", None).unwrap();
    assert!(matches!(
        scoped.study_sessions("a", 0),
        Err(Error::StaleWorkspace)
    ));
    assert!(db.study_sessions("a", 0).unwrap().sessions.is_empty());
}
#[test]
fn invalid_actions_do_not_mutate_source_or_revision() {
    let (_dir, db) = fixture();
    assert!(
        db.study_start(
            "a",
            Start {
                session_id: Some("../x.json".into()),
                ..create()
            }
        )
        .is_err()
    );
    db.study_start("a", create()).unwrap();
    assert!(
        db.study_submit("a", "s", 1, Action::Review, Changes::default())
            .is_err()
    );
    assert!(
        db.study_submit("a", "s", 1, Action::Archive, review())
            .is_err()
    );
    assert!(
        db.study_submit(
            "a",
            "s",
            1,
            Action::Draft,
            Changes {
                fields: BTreeMap::from([("unknown".into(), "".into())]),
                ..Changes::default()
            }
        )
        .is_err()
    );
    db.study_submit("a", "s", 1, Action::Review, results())
        .unwrap();
    assert!(
        db.study_submit(
            "a",
            "s",
            2,
            Action::Archive,
            Changes {
                title: Some("modified".into()),
                ..review()
            }
        )
        .is_err()
    );
    assert!(
        db.study_submit("a", "s", 2, Action::Archive, Changes::default())
            .is_err()
    );
    assert_eq!(db.study_session("a", "s", None).unwrap().revision, 2);
}
