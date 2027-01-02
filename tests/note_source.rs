//! Only an explicit, revision-bound lookup returns private source coordinates.
#[path = "support/cli.rs"]
mod support;
use serde_json::{Value, json};
use supermedicine::{
    journal::{NoteEdit, Scope},
    library::{Library, ReaderExcerpt},
};
use support::{cli, sandbox};

#[test]
fn saved_excerpt_lookup_is_explicit_scoped_and_pinned_to_one_occurrence() {
    let (_temp, root) = sandbox();
    let db = Library::open(root.join("data")).unwrap();
    let ws = db.create_workspace("one", None).unwrap();
    db.create_workspace("two", None).unwrap();
    let text = "核对🙂甲\n同一句\n核对🙂乙\n同一句";
    let paper = db
        .import_bytes("one", "sample.txt", text.as_bytes())
        .unwrap()
        .paper;
    let source = ReaderExcerpt {
        instance_id: ws.instance_id,
        paper_id: paper.id,
        imported_at: paper.imported_at,
        updated_at: paper.updated_at,
        title: paper.title,
        page: 1,
        start_byte: text.rfind("同一句").unwrap(),
        excerpt: "同一句".into(),
    };
    let expected = json!(&source);
    let linked = |ws: &str| {
        let out = cli(&root, &["-w", ws, "experience", "list", "--linked"])
            .output()
            .unwrap();
        assert!(out.status.success() && out.stderr.is_empty());
        serde_json::from_slice::<Vec<Value>>(&out.stdout).unwrap()
    };
    assert!(linked("one").is_empty());
    let note = db
        .save_note(
            "one",
            None,
            NoteEdit {
                title: Some("工作区笔记".into()),
                summary: Some("private comment".into()),
                source: Some(source),
                confirm: true,
                ..Default::default()
            },
        )
        .unwrap();
    let ordinary = |scope| {
        db.save_note(
            "one",
            None,
            NoteEdit {
                scope,
                title: Some("相同的摘录标题".into()),
                summary: Some(note.summary.clone()),
                confirm: true,
                ..Default::default()
            },
        )
        .unwrap()
    };
    let local = ordinary(Scope::Workspace);
    let shared = ordinary(Scope::General);
    let run = |args: &[&str]| cli(&root, args).output().unwrap();
    assert_eq!(linked("one"), [json!(note)]);
    assert!(linked("two").is_empty());
    assert!(
        !run(&[
            "-w",
            "one",
            "experience",
            "list",
            "--linked",
            "--include-general"
        ])
        .status
        .success()
    );
    let list = run(&["-w", "one", "experience", "list"]);
    assert!(list.status.success() && list.stderr.is_empty());
    let notes: Vec<Value> = serde_json::from_slice(&list.stdout).unwrap();
    assert_eq!(notes.len(), 2);
    assert!(notes.contains(&json!(note)) && notes.contains(&json!(local)));
    assert!(
        notes
            .iter()
            .all(|n| n.get("source").is_none() && n.get("has_source").is_none())
    );
    let lookup = |ws: &str, id: &str, revision: &str| {
        run(&["-w", ws, "experience", "source", id, "--revision", revision])
    };
    let result = lookup("one", &note.id, "1");
    assert!(result.status.success() && result.stderr.is_empty());
    assert_eq!(
        serde_json::from_slice::<Value>(&result.stdout).unwrap(),
        expected
    );
    for denied in [
        run(&["-w", "one", "experience", "source", &note.id]),
        lookup("one", &note.id, "2"),
        lookup("two", &note.id, "1"),
        lookup("one", &local.id, "1"),
        lookup("one", &shared.id, "1"),
    ] {
        assert!(!denied.status.success() && denied.stdout.is_empty());
        let error = String::from_utf8(denied.stderr).unwrap();
        assert!(!error.contains("同一句") && !error.contains("private comment"));
    }
    let paper = expected["paper_id"].as_str().unwrap();
    db.delete_paper("one", paper, paper).unwrap();
    assert!(linked("one").is_empty());
    assert_eq!(db.note("one", &note.id).unwrap().summary, note.summary);
}
