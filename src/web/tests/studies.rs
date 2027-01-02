use super::*;
#[tokio::test]
async fn experiment_routes_bind_the_session_to_the_original_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::isolated(dir.path()).unwrap();
    let a = app.library.create_workspace("a", None).unwrap();
    let b = app.library.create_workspace("b", None).unwrap();
    let router = router(app, 8421);
    let owner = Some(a.instance_id.as_str());
    let base = "/experiments?workspace_id=a";
    let request = json!({"config":{"id":"entry","title":"A","template":"flow-cytometry"}});
    assert_eq!(
        send(
            &router,
            "POST",
            "/experiments/configs?workspace_id=a",
            request.clone(),
            None
        )
        .await
        .0,
        403
    );
    assert_eq!(
        send(
            &router,
            "POST",
            "/experiments/configs?workspace_id=a",
            request,
            owner
        )
        .await
        .0,
        200
    );
    let (code, ctx) = send(
        &router,
        "GET",
        "/experiments/context?protocol=entry&workspace_id=a",
        Value::Null,
        owner,
    )
    .await;
    assert_eq!(code, 200);
    assert_eq!(ctx["version"], 1);
    let (code, started) = send(
        &router,
        "POST",
        base,
        json!({"protocol":"entry","session_id":"r","config_version":1}),
        owner,
    )
    .await;
    assert_eq!(code, 200);
    assert_eq!(started["revision"], 1);
    let item = "/experiments?workspace_id=a&session_file=r";
    assert_eq!(
        send(&router, "GET", item, Value::Null, Some(&b.instance_id))
            .await
            .0,
        409
    );
    assert_eq!(
        send(
            &router,
            "GET",
            "/experiments?workspace_id=b&session_file=r",
            Value::Null,
            Some(&b.instance_id)
        )
        .await
        .0,
        404
    );
    let submit = "/experiments/r/submit?workspace_id=a";
    let change = json!({"revision":1,"step_id":"review","input_json":json!({"fields":{"results":"placeholder"}}).to_string()});
    assert_eq!(
        send(&router, "POST", submit, change.clone(), owner).await.0,
        200
    );
    assert_eq!(send(&router, "POST", submit, change, owner).await.0, 409);
    let archived = send(
        &router,
        "POST",
        submit,
        json!({"revision":2,"step_id":"archive","input_json":{"reviewer":"R","review":"OK"}}),
        owner,
    )
    .await;
    assert_eq!(archived.0, 200);
    assert!(archived.1["archive_id"].is_string());
    assert_eq!(
        send(&router, "GET", item, Value::Null, owner).await.1["phase"],
        "archived"
    );
    assert_eq!(
        send(&router, "GET", base, Value::Null, owner).await.1["sessions"][0]["revision"],
        3
    );
    let old = format!("{item}&revision=1");
    assert_eq!(
        send(&router, "GET", &old, Value::Null, owner).await.1["phase"],
        "draft"
    );
}
