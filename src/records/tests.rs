use super::*;
use rusqlite::Connection;
use std::collections::HashSet;

fn doc(template: &str) -> Document {
    Document {
        format: catalog().format.clone(),
        template: template.into(),
        title: "记录 A".into(),
        fields: BTreeMap::from([
            ("sample".into(), "masked-97".into()),
            ("results".into(), "归档\n二".into()),
            ("date".into(), "2024-02-29".into()),
            ("detail1".into(), "data.csv".into()),
        ]),
    }
}

#[test]
fn every_template_round_trips_as_an_archive_without_adding_evidence() {
    let dir = tempfile::tempdir().unwrap();
    let db = Library::open(dir.path()).unwrap();
    let w = db.create_workspace("a", None).unwrap();
    db.create_workspace("b", None).unwrap();
    let scoped = db.for_workspace(&w.id, &w.instance_id);
    let mut ids = HashSet::new();
    for t in &catalog().templates {
        assert!(ids.insert(t.id.as_str()));
        assert!(t.fields.iter().all(|item| !item.is_empty()));
        let item = scoped.save_study_record("a", None, doc(&t.id)).unwrap();
        assert!(matches!(
            db.study_record("b", &item.id),
            Err(Error::RecordNotFound)
        ));
        let record = scoped.study_record("a", &item.id).unwrap();
        assert_eq!(record.data.template, t.id);
        assert_eq!(record.data.fields["results"], "归档\n二");
    }
    assert!(ids.contains("flow-cytometry"));
    assert_eq!(
        scoped
            .study_records("a", "流式细胞术", 0)
            .unwrap()
            .items
            .len(),
        1
    );
    assert!(
        scoped
            .study_records("a", "detail1", 0)
            .unwrap()
            .items
            .is_empty()
    );
    assert!(scoped.search("a", "masked-97", 10).unwrap().is_empty());
    assert!(scoped.notes("a", false).unwrap().is_empty());
    let mut offset = 0;
    loop {
        let page = scoped.study_records("a", "MASKED-97", offset).unwrap();
        offset += page.items.len() as u32;
        if !page.more {
            break;
        }
        assert!(!page.items.is_empty());
    }
    assert_eq!(offset as usize, ids.len());
    db.delete_workspace("a", "a").unwrap();
    db.create_workspace("a", None).unwrap();
    assert!(matches!(
        scoped.study_records("a", "", 0),
        Err(Error::StaleWorkspace)
    ));
    assert!(db.study_records("a", "", 0).unwrap().items.is_empty());
}

#[test]
fn record_revision_and_template_are_checked_before_any_change() {
    let dir = tempfile::tempdir().unwrap();
    let db = Library::open(dir.path()).unwrap();
    db.create_workspace("a", None).unwrap();
    let saved = db.save_study_record("a", None, doc("custom")).unwrap();
    let id = &saved.id;
    assert!(matches!(
        db.save_study_record("a", Some((id, 1)), doc("flow-cytometry")),
        Err(Error::InvalidRecord)
    ));
    let mut next = doc("custom");
    next.title = "修改".into();
    let updated = db.save_study_record("a", Some((id, 1)), next).unwrap();
    assert_eq!(updated.revision, 2);
    assert!(matches!(
        db.save_study_record("a", Some((id, 1)), doc("custom")),
        Err(Error::StaleRecord)
    ));
    assert!(matches!(
        db.delete_study_record("a", id, 1, id),
        Err(Error::StaleRecord)
    ));
    assert!(matches!(
        db.delete_study_record("a", id, 2, "other"),
        Err(Error::ConfirmationMismatch)
    ));
    assert_eq!(db.study_record("a", id).unwrap().data.title, "修改");
    db.delete_study_record("a", id, 2, id).unwrap();
    assert!(matches!(
        db.study_record("a", id),
        Err(Error::RecordNotFound)
    ));
}

#[test]
fn invalid_files_fields_and_dates_are_rejected() {
    assert!(validate(&doc("absent")).is_err());
    for (name, value) in [
        ("date", "2025-02-29"),
        ("date", "0000-01-01"),
        ("unknown", "x"),
        ("instrument", "a\nb"),
        ("results", "a\0b"),
        ("sample", &"😀".repeat(129)),
    ] {
        let mut d = doc("custom");
        d.fields.insert(name.into(), value.into());
        assert!(validate(&d).is_err());
    }
    let mut d = doc("custom");
    d.format = "supermedicine.record/2".into();
    assert!(validate(&d).is_err());
}

#[test]
fn v1_migrates_atomically_and_preserves_the_original_workspace() {
    for collision in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("library.sqlite3");
        let old = Connection::open(&path).unwrap();
        old.execute_batch(include_str!("../library/schema.sql"))
            .unwrap();
        old.execute_batch(
            "PRAGMA application_id=0x534d4c42; PRAGMA user_version=1;
            INSERT INTO workspaces(id,instance_id,display_name) VALUES('old','token','旧库');",
        )
        .unwrap();
        if collision {
            old.execute_batch("CREATE TABLE study_records(unrelated INTEGER);")
                .unwrap();
        }
        drop(old);
        let result = Library::open(dir.path());
        if collision {
            assert!(result.is_err());
        } else {
            let db = result.unwrap();
            assert_eq!(db.workspace("old").unwrap().instance_id, "token");
            db.save_study_record("old", None, doc("custom")).unwrap();
        }
        let check = Connection::open(&path).unwrap();
        let version: i64 = check
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, if collision { 1 } else { 2 });
        assert_eq!(
            check
                .query_row("SELECT display_name FROM workspaces", [], |r| r
                    .get::<_, String>(0))
                .unwrap(),
            "旧库"
        );
    }
}
