use super::*;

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
