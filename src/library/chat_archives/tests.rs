use super::*;
use serde_json::{Value, json};

fn fixture() -> (tempfile::TempDir, Library, Library) {
    let temp = tempfile::tempdir().unwrap();
    let library = Library::open(temp.path()).unwrap();
    let workspace = library.create_workspace("a", None).unwrap();
    let active = library.for_workspace("a", &workspace.instance_id);
    (temp, library, active)
}

fn sample() -> Value {
    json!({"title":"  结果 🧪  ","turns":[{"question":"How many?","answer":"**样本量** 100%_A。\n[论文](https://example.org/report)\n$x^2$","page":2000,"sources":[{"title":"第一篇","page":9}]}]})
}

fn input(data: Value) -> Snapshot {
    serde_json::from_value(data).unwrap()
}

#[test]
fn nothing_is_created_until_an_explicit_valid_save_and_cascade_is_by_instance() {
    let (temp, lib, active) = fixture();
    let exists = || {
        lib.connection
            .lock()
            .unwrap()
            .table_exists(None, "chat_archives")
            .unwrap()
    };
    assert!(!exists());
    assert!(active.chat_archives("a", "", 0).unwrap().items.is_empty());
    assert!(matches!(
        active.chat_archive("a", "a"),
        Err(E::ChatArchiveMissing)
    ));
    assert!(active.delete_chat_archive("a", "a", "a").is_err());
    assert!(
        active
            .save_chat_archive("a", input(json!({"title":"empty","turns":[]})))
            .is_err()
    );
    assert!(matches!(
        lib.save_chat_archive("a", input(sample())),
        Err(E::StaleWorkspace)
    ));
    assert!(!exists());
    let saved = active.save_chat_archive("a", input(sample())).unwrap();
    let second = active.save_chat_archive("a", input(sample())).unwrap();
    assert!(exists());
    assert_ne!(saved.id, second.id);
    assert_eq!(saved.title, "结果 🧪");
    assert!(!saved.verified);
    assert_eq!(active.history("a").unwrap(), Vec::<Value>::new());
    let reopened = Library::open(temp.path()).unwrap();
    let owner = reopened.workspace("a").unwrap();
    let bound = reopened.for_workspace("a", &owner.instance_id);
    let copy = bound.chat_archive("a", &saved.id).unwrap();
    assert_eq!(
        serde_json::to_value(copy).unwrap()["turns"],
        sample()["turns"]
    );
    assert!(matches!(
        bound.delete_chat_archive("a", &saved.id, &second.id),
        Err(E::ConfirmationMismatch)
    ));
    bound
        .delete_chat_archive("a", &saved.id, &saved.id)
        .unwrap();
    assert!(matches!(
        bound.chat_archive("a", &saved.id),
        Err(E::ChatArchiveMissing)
    ));
    assert_eq!(bound.chat_archives("a", "", 0).unwrap().total, 1);
    bound.delete_workspace("a", "a").unwrap();
    let new = lib.create_workspace("a", None).unwrap();
    assert_ne!(new.instance_id, owner.instance_id);
    let next = lib.for_workspace("a", &new.instance_id);
    assert_eq!(next.chat_archives("a", "", 0).unwrap().total, 0);
    assert!(matches!(
        active.chat_archives("a", "", 0),
        Err(E::StaleWorkspace)
    ));
    assert!(matches!(
        active.chat_archive("a", &second.id),
        Err(E::StaleWorkspace)
    ));
    assert!(matches!(
        active.save_chat_archive("a", input(sample())),
        Err(E::StaleWorkspace)
    ));
    assert!(matches!(
        active.delete_chat_archive("a", &second.id, &second.id),
        Err(E::StaleWorkspace)
    ));
    let count: usize = lib
        .connection
        .lock()
        .unwrap()
        .query_row("SELECT count(*) FROM chat_archives", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 0);
}

#[test]
fn literal_search_pagination_and_count_limits_are_stable_on_timestamp_ties() {
    let (temp, lib, active) = fixture();
    let seed = active.save_chat_archive("a", input(sample())).unwrap();
    let mut expected = vec![seed.id];
    active
        .transaction(Some("a"), true, |db| {
            let mut insert = db.prepare(
                "INSERT INTO chat_archives(id,workspace_instance,title,turn_count,turns,created_at)
             SELECT ?1,workspace_instance,?2,1,?3,created_at FROM chat_archives WHERE id=?4",
            )?;
            for i in 1..MAX_ARCHIVES {
                let id = format!("{i:032x}");
                let turns = r#"[{"question":"How many?","answer":"count"}]"#;
                insert.execute(params![id, format!("英文题名 {i}"), turns, expected[0]])?;
                expected.push(id);
            }
            Ok(())
        })
        .unwrap();
    expected.sort();
    let mut ids = Vec::new();
    for offset in (0..MAX_ARCHIVES).step_by(PAGE_SIZE) {
        let page = active
            .chat_archives("a", "hOw MANY", offset as u32)
            .unwrap();
        assert_eq!(page.total, MAX_ARCHIVES);
        assert_eq!(page.items.len(), PAGE_SIZE.min(MAX_ARCHIVES - offset));
        ids.extend(page.items.into_iter().map(|item| item.id));
    }
    assert_eq!(ids, expected);
    for query in ["结果 🧪", "样本", "100%_a", "%", "_"] {
        assert_eq!(
            active.chat_archives("a", query, 0).unwrap().total,
            1,
            "{query}"
        );
    }
    for query in ["answer", "sources", r"\n", "' OR 1=1 --", "100__a"] {
        assert_eq!(active.chat_archives("a", query, 0).unwrap().total, 0);
    }
    assert_eq!(
        active.chat_archives("a", " 英文题名 ", 0).unwrap().total,
        127
    );
    assert!(
        active
            .chat_archives("a", "", u32::MAX)
            .unwrap()
            .items
            .is_empty()
    );
    assert!(active.chat_archives("a", &"甲".repeat(161), 0).is_err());
    assert!(matches!(
        active.save_chat_archive("a", input(sample())),
        Err(E::ChatArchiveLimit)
    ));
    // Two independent connections race for the only free slot. The count
    // check and insertion must be under the same immediate transaction.
    let reopened = Library::open(temp.path()).unwrap();
    let peer = reopened.for_workspace("a", &lib.workspace("a").unwrap().instance_id);
    let last = expected.last().unwrap();
    active.delete_chat_archive("a", last, last).unwrap();
    let barrier = std::sync::Barrier::new(2);
    let store = |connection: &Library| {
        barrier.wait();
        connection.save_chat_archive("a", input(sample()))
    };
    let (one, two) = std::thread::scope(|scope| {
        let other = scope.spawn(|| store(&peer));
        (store(&active), other.join().unwrap())
    });
    assert!(matches!(
        (one, two),
        (Ok(_), Err(E::ChatArchiveLimit)) | (Err(E::ChatArchiveLimit), Ok(_))
    ));
    let b = lib.create_workspace("b", None).unwrap();
    let other = lib.for_workspace("b", &b.instance_id);
    assert_eq!(other.chat_archives("b", "", 0).unwrap().total, 0);
    other.save_chat_archive("b", input(sample())).unwrap();
    assert!(matches!(
        other.chat_archive("b", &expected[0]),
        Err(E::ChatArchiveMissing)
    ));
    assert!(matches!(
        other.delete_chat_archive("b", &expected[0], &expected[0]),
        Err(E::ChatArchiveMissing)
    ));
    assert!(matches!(
        active.chat_archives("b", "", 0),
        Err(E::StaleWorkspace)
    ));
}

#[test]
fn health_checks_an_existing_archive_without_creating_it() {
    let (_temp, lib, active) = fixture();
    lib.health().unwrap();
    assert!(
        !lib.connection
            .lock()
            .unwrap()
            .table_exists(None, "chat_archives")
            .unwrap()
    );
    active.save_chat_archive("a", input(sample())).unwrap();
    lib.health().unwrap();
    lib.connection
        .lock()
        .unwrap()
        .execute_batch("DROP INDEX chat_archives_by_workspace")
        .unwrap();
    assert!(matches!(lib.health(), Err(E::Integrity)));
    lib.connection.lock().unwrap().execute_batch(
        "CREATE TABLE copies AS SELECT * FROM chat_archives;
         DROP TABLE chat_archives;
         ALTER TABLE copies RENAME TO chat_archives;
         CREATE INDEX chat_archives_by_workspace ON chat_archives(workspace_instance,created_at DESC,id);",
    ).unwrap();
    assert!(matches!(lib.health(), Err(E::Integrity)));
}

#[test]
fn only_bounded_public_fields_survive_the_storage_boundary() {
    let (_temp, _lib, active) = fixture();
    let mut limit = sample();
    limit["title"] = json!("名".repeat(80));
    limit["turns"][0]["question"] = json!("问".repeat(4000));
    limit["turns"][0]["answer"] = json!("a".repeat(256 * 1024));
    limit["turns"][0]["sources"] = json!(vec![json!({"title":"x".repeat(4096),"page":2000}); 32]);
    active.save_chat_archive("a", input(limit)).unwrap();
    for (path, bad) in [
        ("/title", json!("名".repeat(81))),
        ("/turns/0/question", json!("问".repeat(4001))),
        ("/turns/0/answer", json!("a".repeat(256 * 1024 + 1))),
        ("/turns/0/page", json!(0)),
        ("/turns/0/sources/0/page", json!(2001)),
        ("/turns/0/sources/0/title", json!("a".repeat(4097))),
        (
            "/turns/0/sources",
            json!(vec![json!({"title":"valid","page":1}); 33]),
        ),
        ("/turns", json!(vec![sample()["turns"][0].clone(); 129])),
        (
            "/turns",
            json!(vec![
                json!({"question":"a","answer":"x".repeat(256*1024)});
                8
            ]),
        ),
    ] {
        let mut value = sample();
        *value.pointer_mut(path).unwrap() = bad;
        assert!(
            matches!(
                active.save_chat_archive("a", input(value)),
                Err(E::InvalidChatArchive)
            ),
            "{path}"
        );
    }
    for secret in [
        "Authorization: Bearer private-synthetic-token",
        "sk-abcdefghijk",
        r"C:\Private\library.sqlite3",
        "file:///home/private/file",
        "/library.sqlite3",
        "请勿写入 ../data/path.md",
        r#"{"choices":[{"text":"private"}]}"#,
        "详情 /Users/private/library.sqlite3",
        "<think>hidden</think>",
        r#"{"reasoning_content":"private"}"#,
        r#"{"cursor":"never-keep-this"}"#,
        "密钥：secret-value",
        r"\\server\private\document",
        "abc\u{202e}txt",
    ] {
        for path in [
            "/title",
            "/turns/0/question",
            "/turns/0/answer",
            "/turns/0/sources/0/title",
        ] {
            let mut value = sample();
            *value.pointer_mut(path).unwrap() = json!(secret);
            assert!(
                matches!(
                    active.save_chat_archive("a", input(value)),
                    Err(E::PrivateChatArchive)
                ),
                "{path} {secret}"
            );
        }
    }
    for control in ["A\u{1b}[2J", "B\u{009b}0m"] {
        for field in ["question", "answer"] {
            let mut value = sample();
            value["turns"][0][field] = json!(control);
            assert!(matches!(
                active.save_chat_archive("a", input(value)),
                Err(E::PrivateChatArchive)
            ));
        }
    }
    assert_eq!(active.chat_archives("a", "", 0).unwrap().total, 1);
}

#[test]
fn saved_branch_numbers_are_local_and_must_point_backwards() {
    let (_temp, _lib, active) = fixture();
    let mut doc = sample();
    let turns = doc["turns"].as_array_mut().unwrap();
    turns.push(json!({"question":"next?", "answer":"second", "parent":1}));
    turns.push(json!({"question":"alternative?", "answer":"third", "parent":1, "starred":true, "regenerated":true}));
    let saved = active.save_chat_archive("a", input(doc.clone())).unwrap();
    let reopened = active.chat_archive("a", &saved.id).unwrap();
    assert_eq!(reopened.turns[2].parent, Some(1));
    assert!(
        reopened
            .markdown()
            .contains("问答 3 · 接续问答 1 · 重新生成 ★")
    );
    for parent in [0, 3, 4] {
        doc["turns"][2]["parent"] = json!(parent);
        assert!(matches!(
            active.save_chat_archive("a", input(doc.clone())),
            Err(E::InvalidChatArchive)
        ));
    }
}

#[test]
fn storage_quota_accepts_the_exact_last_byte_and_never_wraps() {
    assert!(check_space(127, QUOTA - MAX_BYTES, MAX_BYTES).is_ok());
    assert!(matches!(
        check_space(127, QUOTA - MAX_BYTES + 1, MAX_BYTES),
        Err(E::ChatArchiveLimit)
    ));
    assert!(matches!(
        check_space(0, usize::MAX, 1),
        Err(E::ChatArchiveLimit)
    ));
    assert!(matches!(
        check_space(0, 0, usize::MAX),
        Err(E::InvalidChatArchive)
    ));
}

#[test]
fn damaged_payload_is_not_returned_and_can_still_be_deleted() {
    let (_temp, _lib, active) = fixture();
    let saved = active.save_chat_archive("a", input(sample())).unwrap();
    active
        .transaction(Some("a"), true, |db| {
            db.execute(
                "UPDATE chat_archives SET turns=?1 WHERE id=?2",
                params![
                    r#"[{"question":"a","answer":"ok","cursor":"private"}]"#,
                    saved.id
                ],
            )?;
            Ok(())
        })
        .unwrap();
    assert!(matches!(
        active.chat_archive("a", &saved.id),
        Err(E::Integrity)
    ));
    active
        .delete_chat_archive("a", &saved.id, &saved.id)
        .unwrap();
    assert_eq!(active.chat_archives("a", "", 0).unwrap().total, 0);
}
