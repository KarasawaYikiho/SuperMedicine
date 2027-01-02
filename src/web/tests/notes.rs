use super::*;

#[tokio::test]
async fn only_the_private_reviewed_revision_can_resolve_its_exact_source() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::isolated(dir.path()).unwrap();
    let db = &app.library;
    let a = db.create_workspace("a", None).unwrap();
    let b = db.create_workspace("b", None).unwrap();
    let text = "🧭同一句\r\n下行\n同一句\r\n下行";
    let paper = db
        .import_bytes("a", "old.txt", text.as_bytes())
        .unwrap()
        .paper;
    db.import_bytes("b", "old.txt", text.as_bytes()).unwrap();
    let server = router(app.clone(), 8421);
    let source = json!({
        "instance_id":a.instance_id, "paper_id":paper.id, "title":paper.title,
        "imported_at":paper.imported_at, "updated_at":paper.updated_at, "page":1,
        "start_byte":text.rfind("同一句").unwrap(), "excerpt":"同一句\r\n下行"
    });
    let base = "/workspaces/a/experiences";
    let call = async |verb: &str, path: &str, body| {
        send(&server, verb, path, body, Some(&a.instance_id)).await
    };
    let (_, saved) = call(
        "POST",
        base,
        json!({"title":"摘录","source":source,"confirm":true}),
    )
    .await;
    assert_eq!(saved["has_source"], true, "{saved}");
    let id = saved["id"].as_str().unwrap();
    let path = format!("{base}/{id}");
    let jump = format!("{path}/source?revision=1");
    let (status, result) = call("GET", &jump, Value::Null).await;
    assert_eq!(status, 200);
    assert_eq!(result, source);
    let open = format!("{jump}&include_page=true");
    let (status, snapshot) = call("GET", &open, Value::Null).await;
    assert_eq!(status, 200);
    assert_eq!(snapshot["source"], source);
    assert_eq!(snapshot["text"], text);
    assert_eq!(snapshot["paper"]["id"], paper.id);
    for private in ["notes", "tags", "page_digest", "summary"] {
        assert!(snapshot.get(private).is_none() && snapshot["paper"].get(private).is_none());
    }
    let (status, denied_snapshot) =
        send(&server, "GET", &open, Value::Null, Some(&b.instance_id)).await;
    assert_eq!(status, 409);
    assert!(!denied_snapshot.to_string().contains("同一句"));
    for target in [base, &path] {
        let (_, rows) = call("GET", target, Value::Null).await;
        let note = if target == base { &rows[0] } else { &rows };
        assert_eq!(note, &saved);
        assert!(!note.to_string().contains(&paper.id));
    }
    assert_eq!(send(&server, "GET", &jump, Value::Null, None).await.0, 403);
    assert_eq!(
        send(&server, "GET", &jump, Value::Null, Some(&b.instance_id))
            .await
            .0,
        409
    );
    let denied = send(
        &server,
        "GET",
        &jump.replace("/a/", "/b/"),
        Value::Null,
        Some(&b.instance_id),
    )
    .await;
    assert_eq!(denied.0, 404);
    assert!(!denied.1.to_string().contains("同一句"));
    for scope in ["workspace", "general"] {
        let (_, ordinary) = call(
            "POST",
            base,
            json!({"scope":scope,"title":"普通","summary":saved["summary"],"confirm":true}),
        )
        .await;
        assert_eq!(ordinary["has_source"], false);
        let target = format!(
            "{base}/{}/source?revision=1",
            ordinary["id"].as_str().unwrap()
        );
        assert_eq!(call("GET", &target, Value::Null).await.0, 404);
    }
    for format in ["json", "md"] {
        let (status, result) = call(
            "POST",
            "/workspaces/a/experiences/export",
            json!({"format":format,"include_general":true}),
        )
        .await;
        assert_eq!(status, 200);
        let export = result.to_string();
        assert!(export.contains("同一句") && export.contains("普通"));
        for hidden in [
            "has_source",
            "start_byte",
            "paper_id",
            "imported_at",
            &paper.id,
            &a.instance_id,
        ] {
            assert!(!export.contains(hidden));
        }
    }
    let revised = db
        .update_paper(
            "a",
            &paper.id,
            &paper.updated_at,
            crate::library::Metadata {
                title: Some("新题名".into()),
                tags: Some(vec!["已核对".into()]),
                ..Default::default()
            },
        )
        .unwrap();
    let prefix = saved["summary"].as_str().unwrap().replace("\r\n", "\n");
    let updated = call(
        "PATCH",
        &path,
        json!({"revision":1,"title":"新标题","tags":["修订"],
        "summary":format!("{prefix}\n\n批注\n感想")}),
    )
    .await;
    assert_eq!(updated.1["has_source"], true);
    assert_eq!(call("GET", &jump, Value::Null).await.0, 409);
    assert_eq!(call("GET", &open, Value::Null).await.0, 409);
    let mut current = source;
    current["title"] = json!(revised.title);
    current["updated_at"] = json!(revised.updated_at);
    let target = format!("{path}/source?revision=2");
    assert_eq!(call("GET", &target, Value::Null).await.1, current);
    let changed = call(
        "PATCH",
        &path,
        json!({"revision":2,"summary":prefix.replace("同一句","不同")}),
    )
    .await;
    assert_eq!(changed.1["has_source"], false);
    let target = format!("{path}/source?revision=3");
    assert_eq!(call("GET", &target, Value::Null).await.0, 404);
    assert!(db.history("a").unwrap().is_empty());
}

#[tokio::test]
async fn reader_notes_require_confirmation_private_scope_and_the_reviewed_occurrence() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::isolated(dir.path()).unwrap();
    let db = &app.library;
    let a = db.create_workspace("a", None).unwrap();
    let b = db.create_workspace("b", None).unwrap();
    let text = "🧭同一句\n同一句\n下行";
    let paper = db
        .import_bytes("a", "sample.txt", text.as_bytes())
        .unwrap()
        .paper;
    let server = router(app.clone(), 8421);
    let source = json!({
        "instance_id":a.instance_id, "paper_id":paper.id, "title":paper.title,
        "imported_at":paper.imported_at, "updated_at":paper.updated_at, "page":1,
        "start_byte":text.rfind("同一句").unwrap(), "excerpt":"同一句\n下行"
    });
    let request = json!({"title":"读后感","summary":"我的批注","source":source,"confirm":true});
    let create = |body| {
        send(
            &server,
            "POST",
            "/workspaces/a/experiences",
            body,
            Some(&a.instance_id),
        )
    };
    for (key, value) in [
        ("scope", json!("general")),
        ("confirm", json!(false)),
        ("revision", json!(1)),
        ("summary", json!("甲".repeat(16000))),
    ] {
        let mut body = request.clone();
        body[key] = value;
        assert!(create(body).await.0 >= 400);
    }
    for (key, value) in [
        ("instance_id", json!(b.instance_id)),
        ("paper_id", json!("invalid")),
        ("imported_at", json!("old")),
        ("updated_at", json!("old")),
        ("title", json!("另一篇")),
        ("page", json!(2)),
        ("start_byte", json!(1)),
        ("start_byte", json!(4)),
        ("start_byte", json!(usize::MAX)),
        ("excerpt", json!("伪造")),
    ] {
        let mut body = request.clone();
        body["source"][key] = value;
        assert!(create(body).await.0 >= 400);
    }
    let mut whole = request.clone();
    whole["source"]["start_byte"] = json!(0);
    whole["source"]["excerpt"] = json!("");
    assert!(create(whole).await.0 >= 400);
    assert!(db.notes("a", true).unwrap().is_empty());
    let (status, saved) = create(request.clone()).await;
    assert_eq!(status, 200);
    assert_eq!(saved["scope"], "workspace");
    assert_eq!(
        saved["summary"],
        format!(
            "《{}》 · 第 1 页\n\n同一句\n下行\n\n批注\n我的批注",
            paper.title
        )
    );
    assert!(db.notes("b", true).unwrap().is_empty());
    assert!(db.bookmarks("a", &paper.id).unwrap().items.is_empty());
    let mut overwrite = request.clone();
    overwrite["revision"] = saved["revision"].clone();
    let path = format!(
        "/workspaces/a/experiences/{}",
        saved["id"].as_str().unwrap()
    );
    assert_eq!(
        send(&server, "PATCH", &path, overwrite, Some(&a.instance_id))
            .await
            .0,
        422
    );
    db.update_paper(
        "a",
        &paper.id,
        &paper.updated_at,
        crate::library::Metadata {
            tags: Some(vec!["已复核".into()]),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(create(request.clone()).await.0, 409);
    db.delete_paper("a", &paper.id, &paper.id).unwrap();
    assert_eq!(create(request.clone()).await.0, 404);
    db.import_bytes("a", "sample.txt", text.as_bytes()).unwrap();
    assert_eq!(create(request.clone()).await.0, 409);
    assert_eq!(db.notes("a", true).unwrap().len(), 1);
    let id = saved["id"].as_str().unwrap();
    assert_eq!(db.note("a", id).unwrap().summary, saved["summary"]);
    assert!(!db.note("a", id).unwrap().has_source);
    assert!(db.note_source("a", id, 1).is_err());
    db.delete_workspace("a", "a").unwrap();
    db.create_workspace("a", None).unwrap();
    assert_eq!(create(request).await.0, 409);
    assert!(db.notes("a", true).unwrap().is_empty());
}

#[tokio::test]
async fn note_exports_bind_scope_revision_and_destination_to_the_request() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::isolated(dir.path()).unwrap();
    let a = app.library.create_workspace("a", None).unwrap();
    app.library.create_workspace("b", None).unwrap();
    let server = router(app.clone(), 8421);
    let create = |owner, scope, summary| {
        app.library
            .save_note(
                owner,
                None,
                crate::journal::NoteEdit {
                    scope,
                    title: Some("笔记".into()),
                    summary: Some(String::from(summary)),
                    confirm: true,
                    ..Default::default()
                },
            )
            .unwrap()
            .id
    };
    use crate::journal::Scope;
    let private = create("a", Scope::Workspace, "A 内容");
    let shared = create("a", Scope::General, "通用内容");
    let foreign = create("b", Scope::Workspace, "B 内容");
    let export = |body| {
        send(
            &server,
            "POST",
            "/workspaces/a/experiences/export",
            body,
            Some(&a.instance_id),
        )
    };
    let (code, rows) = export(json!({})).await;
    assert_eq!(code, 200);
    assert_eq!(rows.as_array().unwrap().len(), 1);
    assert_eq!(rows[0]["id"], private);
    let (code, doc) =
        export(json!({"format":"md","id":shared,"revision":1,"include_general":true})).await;
    assert_eq!(code, 200);
    assert_eq!(doc["count"], 1);
    let md = doc["content"].as_str().unwrap();
    assert!(md.contains("通用内容") && !md.contains("A 内容"));
    for (id, include) in [(foreign, true), (shared, false)] {
        let (code, body) = export(json!({"format":"md","id":id,"include_general":include})).await;
        assert_eq!(code, 404);
        assert!(!body.to_string().contains("内容"));
    }
    assert_eq!(export(json!({"id":private,"revision":2})).await.0, 409);
    for invalid in [
        json!({"format":"html"}),
        json!({"revision":1}),
        json!({"output":"private.md"}),
    ] {
        assert!(export(invalid).await.0 >= 400);
    }
    app.library.delete_workspace("a", "a").unwrap();
    app.library.create_workspace("a", None).unwrap();
    assert_eq!(export(json!({"include_general":true})).await.0, 409);
}
