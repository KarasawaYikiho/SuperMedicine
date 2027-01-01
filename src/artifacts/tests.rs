use super::*;

fn setup() -> (tempfile::TempDir, Library, Library) {
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::open(dir.path()).unwrap();
    let ws = lib.create_workspace("global", None).unwrap();
    let scoped = lib.for_workspace("global", &ws.instance_id);
    (dir, lib, scoped)
}

fn request() -> Value {
    json!({"instruction":"核对引文","workspace_id":"global"})
}

#[test]
fn queue_is_idempotent_persistent_and_requires_current_id_for_deletion() {
    let (dir, lib, scoped) = setup();
    let pending = generate(&scoped, request()).unwrap();
    let before = pending["id"].as_str().unwrap();
    assert_eq!(pending["status"], "pending");
    assert_eq!(pending["result"]["download_ready"], false);
    assert_eq!(owner(before).unwrap(), Some("global"));
    assert_eq!(generate(&scoped, request()).unwrap(), pending);
    let reopened = Library::open(dir.path()).unwrap();
    assert_eq!(show(&reopened, before).unwrap(), pending);
    assert!(delete(&lib, before, "").is_err());
    let approved = confirm(&scoped, before).unwrap();
    let current = approved["id"].as_str().unwrap();
    assert_ne!(before, current);
    assert_eq!(approved["status"], "success");
    assert_eq!(approved["revision"], 2);
    assert_eq!(approved["result"]["download_ready"], true);
    assert_eq!(
        approved["result"]["artifacts"],
        pending["result"]["artifacts"]
    );
    assert_eq!(approved["sha256"], pending["sha256"]);
    assert_eq!(confirm(&reopened, before).unwrap(), approved);
    assert_eq!(confirm(&lib, current).unwrap(), approved);
    assert_eq!(generate(&lib, request()).unwrap(), approved);
    assert!(delete(&lib, before, before).is_err());
    assert!(delete(&lib, current, before).is_err());
    assert_eq!(delete(&scoped, current, current).unwrap()["success"], true);
    assert!(show(&lib, before).is_err());
    assert_ne!(generate(&lib, request()).unwrap()["id"], before);
}

#[test]
fn shared_and_scoped_records_are_distinct_and_workspace_reuse_is_safe() {
    let (_dir, lib, scoped) = setup();
    let general = generate(&lib, json!({"instruction":"核对引文"})).unwrap();
    let local = generate(&scoped, request()).unwrap();
    let shared_id = general["id"].as_str().unwrap();
    let id = local["id"].as_str().unwrap();
    assert_eq!(owner(shared_id).unwrap(), None);
    assert!(show(&scoped, shared_id).is_err());
    assert!(list(&scoped).is_err());
    assert_eq!(list(&lib).unwrap().as_array().unwrap().len(), 2);
    let rows = list_for(&scoped, "global").unwrap();
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert!(rows[0].get("result").is_none());
    let b = lib.create_workspace("another", None).unwrap();
    let wrong = lib.for_workspace("another", &b.instance_id);
    assert!(show(&wrong, id).is_err());
    assert!(confirm(&wrong, id).is_err());
    assert!(delete(&wrong, id, id).is_err());
    assert!(show(&wrong, &id.replace("_global", "_another")).is_err());
    lib.delete_workspace("global", "global").unwrap();
    lib.create_workspace("global", None).unwrap();
    assert!(generate(&scoped, request()).is_err());
    assert!(show(&lib, id).is_err());
    assert_eq!(list(&lib).unwrap().as_array().unwrap().len(), 1);
    assert_eq!(show(&lib, shared_id).unwrap(), general);
}

#[test]
fn preview_does_not_interpolate_instructions_into_templates_or_write_them() {
    let (dir, _lib, scoped) = setup();
    for kind in ["python_tool", "r_tool"] {
        let record=generate(&scoped,json!({"workspace_id":"global","type":kind,
            "instruction":"one\r\n<script>test</script>\r\n~~~\n![example](https://example.org/image)"})).unwrap();
        let confirmed = confirm(&scoped, record["id"].as_str().unwrap()).unwrap();
        let files = &confirmed["result"]["artifacts"];
        let body = files[0]["content"].as_str().unwrap();
        assert!(body.lines().all(|line| line.starts_with('#')));
        assert!(!body.contains("<script>"));
        assert!(
            files[1]["content"]
                .as_str()
                .unwrap()
                .contains("\n    <script>")
        );
        assert!(
            files[1]["content"]
                .as_str()
                .unwrap()
                .contains("\n    ![example]")
        );
        assert_eq!(files[0]["sha256"], digest(body));
        for file in files.as_array().unwrap() {
            let name = file["download_name"].as_str().unwrap();
            assert!(name.ends_with(".txt") || name == "review.md");
            assert!(!dir.path().join(name).exists());
        }
    }
}

#[test]
fn credentials_unknown_keys_paths_and_premature_approval_are_rejected() {
    let (_dir, lib, scoped) = setup();
    for (name, value) in [
        ("type", json!("shell")),
        ("type", Value::Null),
        ("output_path", json!("review.md")),
        ("instruction", json!("  ")),
        ("instruction", json!("Authorization: Bearer hidden12345")),
        ("instruction", json!("a".repeat(4001))),
        ("instruction", json!("a\u{202e}b")),
        ("confirmed", json!(true)),
        ("instance_id", json!("stale")),
    ] {
        let mut body = request();
        body[name] = value;
        assert!(generate(&scoped, body).is_err(), "{name}");
    }
    assert_eq!(list(&lib).unwrap(), json!([]));
    assert!(show(&lib, "../x").is_err());
}

#[test]
fn damaged_bundle_cannot_be_confirmed_or_downloaded() {
    let (_dir, lib, scoped) = setup();
    let pending = generate(&scoped, request()).unwrap();
    let id = pending["id"].as_str().unwrap();
    lib.transaction(None, true, |tx| {
        tx.execute(
            "UPDATE recommendations SET bundle=?1,digest=?2",
            params!["{}", digest("{}")],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(matches!(
        confirm(&scoped, id),
        Err(Error::Library(LibraryError::Integrity))
    ));
    assert!(show(&scoped, id).is_err());
    assert!(matches!(
        list(&lib),
        Err(Error::Library(LibraryError::Integrity))
    ));
    assert!(list_for(&scoped, "global").is_err());
}

#[test]
fn even_an_internally_consistent_replacement_requires_a_new_preview() {
    let (_dir, lib, scoped) = setup();
    let initial = generate(&scoped, request()).unwrap();
    let old = initial["id"].as_str().unwrap();
    let new_text = "重新核对来源";
    let bundle = preview_v1("markdown", new_text, Some("global"));
    lib.transaction(None, true, |tx| {
        tx.execute(
            "UPDATE recommendations SET instruction=?1,bundle=?2,digest=?3",
            params![new_text, bundle, digest(&bundle)],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(show(&scoped, old).is_err());
    assert!(confirm(&scoped, old).is_err());
    assert!(delete(&scoped, old, old).is_err());
    let current = list_for(&scoped, "global").unwrap();
    assert_eq!(current[0]["status"], "pending");
    let new = current[0]["id"].as_str().unwrap();
    assert_ne!(old, new);
    assert_eq!(show(&scoped, new).unwrap()["instruction"], new_text);
    assert_eq!(confirm(&scoped, new).unwrap()["status"], "success");
    assert!(confirm(&scoped, old).is_err());
}
