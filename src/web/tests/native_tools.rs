use super::*;

#[tokio::test]
async fn native_settings_require_an_instance_a_known_tool_and_the_latest_revision() {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let ws = app.library.create_workspace("local", None).unwrap();
    let api = router(app.clone(), 8421);
    let call = async |method: &str, path: &str, data: Value| {
        send(
            &api,
            method,
            &format!("/workspaces/local/tools{path}"),
            data,
            Some(&ws.instance_id),
        )
        .await
    };
    let state = "/rust/stats.descriptive/state";
    assert_eq!(
        send(
            &api,
            "GET",
            "/workspaces/local/tools/state",
            Value::Null,
            None
        )
        .await
        .0,
        403
    );
    assert_eq!(
        call("GET", "/state", Value::Null).await.1["tools"],
        json!([])
    );
    assert!(call("GET", state, Value::Null).await.0 >= 400);
    assert_eq!(
        call("POST", "", json!({"selections":["stats.descriptive"]}))
            .await
            .0,
        200
    );
    let (code, first) = call("GET", state, Value::Null).await;
    assert_eq!(code, 200, "{first}");
    let change = json!({"enabled":true,"preview_only":true,"expected_revision":first["revision"]});
    let mut injected = change.clone();
    injected["config"] = json!({"script":"never-store-this-text"});
    for (path, data) in [
        (state, injected),
        (state, json!({"enabled":true,"preview_only":true})),
        (
            state,
            json!({"expected_revision":first["revision"],"enabled":true}),
        ),
        ("/python/stats.descriptive/state", change.clone()),
        ("/rust/not-installed/state", change.clone()),
    ] {
        let (code, out) = call("POST", path, data).await;
        assert!((400..500).contains(&code), "{path}");
        assert!(!out.to_string().contains("never-store-this-text"));
    }
    let (code, updated) = call("POST", state, change.clone()).await;
    assert_eq!(code, 200, "{updated}");
    assert_eq!(updated["status"], "updated");
    assert_ne!(updated["revision"], first["revision"]);
    assert!(call("POST", state, change).await.0 >= 400);
    let (code, prepared) = call(
        "POST",
        "/rust/stats.descriptive/prepare",
        json!({"dry_run":true,"parameters":{"data":[24]}}),
    )
    .await;
    assert_eq!(code, 200, "{prepared}");
    assert_eq!(prepared["preview_only"], true);
    assert_eq!(prepared["executed"], false);
    assert_eq!(prepared["revision"], updated["revision"]);
    assert!(
        call("POST", "/rust/stats.descriptive/run", json!({"data":[24]}))
            .await
            .0
            >= 400
    );
    assert_eq!(
        send(
            &api,
            "POST",
            "/analysis",
            json!({"action":"stats.descriptive","data":[24]}),
            None
        )
        .await
        .0,
        200
    );
    let log = call("GET", "/history?id=stats.descriptive&limit=1", Value::Null)
        .await
        .1;
    assert_eq!(log["events"].as_array().unwrap().len(), 1);
    assert_eq!(log["events"][0]["event"], "configured");
    assert!(!log.to_string().contains("never-store-this-text"));
    // Restore the original mode. Neither the original revision nor the
    // intervening preview is authority to submit a reviewed calculation.
    let (code, active) = call(
        "POST",
        state,
        json!({"enabled":true,"preview_only":false,"expected_revision":updated["revision"]}),
    )
    .await;
    assert_eq!(code, 200, "{active}");
    for stale in [&first, &updated] {
        for (action, body) in [
            (
                "prepare",
                json!({"expected_revision":stale["revision"],"dry_run":true,"parameters":{"data":[7,11]}}),
            ),
            (
                "run",
                json!({"expected_revision":stale["revision"],"parameters":{"data":[7,11]}}),
            ),
        ] {
            let (code, reply) =
                call("POST", &format!("/rust/stats.descriptive/{action}"), body).await;
            assert_eq!(code, 422, "{reply}");
            assert!(reply.get("output").is_none());
        }
    }
    let checked = json!({"expected_revision":active["revision"], "parameters":{"data":[7,11]}});
    let (code, answer) = call("POST", "/rust/stats.descriptive/run", checked).await;
    assert_eq!(code, 200, "{answer}");
    assert_eq!(answer["revision"], active["revision"]);
    assert_eq!(answer["output"]["mean"].as_f64(), Some(9.0));
    assert!(call("GET", state, Value::Null).await.1["example"]["data"].is_array());
    app.library.delete_workspace("local", "local").unwrap();
    app.library.create_workspace("local", None).unwrap();
    assert_eq!(call("GET", "/history", Value::Null).await.0, 409);
    assert_eq!(call("GET", "/state", Value::Null).await.0, 409);
}
