use super::*;

#[tokio::test]
async fn numeric_reports_reload_large_exact_measurements_from_json_and_csv() {
    use base64::{Engine, engine::general_purpose::STANDARD};

    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let ws = app.library.create_workspace("digits", None).unwrap();
    crate::tools::enable(&app.library, "digits", &["figure.workflow".into()]).unwrap();
    let api = router(app, 8421);
    let post = async |path: &str, raw: &str| {
        let req = HttpRequest::builder()
            .method("POST")
            .uri(format!("/api/v1{path}"))
            .header("host", "127.0.0.1:8421")
            .header("content-type", "application/json")
            .header("x-supermedicine", "1")
            .header("x-workspace-instance", &ws.instance_id)
            .body(Body::from(raw.to_owned()))
            .unwrap();
        let res = api.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status().as_u16(), 200, "{path}");
        to_bytes(res.into_body(), 128 * 1024).await.unwrap()
    };
    let spec = r#"{"kind":"bar","series":[{"name":"A","values":[1000000000000000128.0,null,-18446744073709551616.0]}]}"#;
    let csv = STANDARD.encode(b"x,A\n1,1000000000000000128\n2,NA\n3,-18446744073709551616");
    let uploaded = json!({"file":{"format":"csv","base64":csv},"kind":"bar"}).to_string();
    for input in [spec, &uploaded] {
        let body = format!(r#"{{"action":"figure.workflow","params":{input}}}"#);
        for bytes in [
            post("/figure", &body).await,
            post("/workspaces/digits/tools/rust/figure.workflow/run", input).await,
        ] {
            let report: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(report["status"], "success");
            let stored = json!({"action":"figure-layout.labels","params":{
                "file":{"format":"json","base64":STANDARD.encode(&bytes)},"labels":["B"]}});
            let replay = post("/figure", &stored.to_string()).await;
            let marked: Value = serde_json::from_slice(&replay).unwrap();
            assert_eq!(
                marked["output"]["fig"]["series"],
                report["output"]["spec"]["series"]
            );
            let values = &marked["output"]["fig"]["series"][0]["values"];
            assert_eq!(
                values,
                &json!([1_000_000_000_000_000_128_f64, null, -2_f64.powi(64)])
            );
        }
    }
}

#[tokio::test]
async fn raw_json_observations_are_checked_before_rounding() {
    let root = tempfile::tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let ws = app.library.create_workspace("numbers", None).unwrap();
    crate::tools::enable(
        &app.library,
        "numbers",
        &["stats.descriptive".into(), "data.correlation".into()],
    )
    .unwrap();
    let api = router(app, 8421);
    let post = async |path: &str, raw: &str| {
        let req = HttpRequest::builder()
            .method("POST")
            .uri(format!("/api/v1{path}"))
            .header("host", "127.0.0.1:8421")
            .header("content-type", "application/json")
            .header("x-supermedicine", "1")
            .header("x-workspace-instance", &ws.instance_id)
            .body(Body::from(raw.to_owned()))
            .unwrap();
        let res = api.clone().oneshot(req).await.unwrap();
        let code = res.status().as_u16();
        let bytes = to_bytes(res.into_body(), 65536).await.unwrap();
        (code, serde_json::from_slice::<Value>(&bytes).unwrap())
    };
    let base = "/workspaces/numbers/tools/rust/stats.descriptive";
    let mut accepted = Vec::new();
    for raw in [
        "9007199254740993",
        "-9007199254740993.0",
        "9.007199254740993e15",
        "-1e-999",
        "1e51",
    ] {
        for (path, body) in [
            (
                "/analysis".to_string(),
                format!(r#"{{"action":"stats.descriptive","data":[{raw}]}}"#),
            ),
            (
                "/figure".to_string(),
                format!(
                    r#"{{"action":"figure-profile.profile","params":{{"series":[{{"name":"A","values":[{raw}]}}]}}}}"#
                ),
            ),
            (
                format!("{base}/prepare"),
                format!(r#"{{"dry_run":true,"parameters":{{"data":[{raw}]}}}}"#),
            ),
            (format!("{base}/run"), format!(r#"{{"data":[{raw}]}}"#)),
        ] {
            let (code, reply) = post(&path, &body).await;
            if !(400..500).contains(&code) {
                accepted.push((path, raw));
            } else {
                assert!(!reply.to_string().contains(raw));
            }
        }
    }
    assert!(accepted.is_empty(), "{accepted:?}");
    let (code, ok) = post(
        "/analysis",
        r#"{"action":"stats.descriptive","data":[0.1,0.2,0.3]}"#,
    )
    .await;
    assert_eq!(code, 200, "{ok}");
    assert_eq!(ok["output"]["count"], 3);
    let (code, matrix) = post(
        "/workspaces/numbers/tools/rust/data.correlation/run",
        r#"{"columns":["x","y"],"missing":"drop","rows":[[1,2],[null,1],[3,6],[2,null],[4,8]]}"#,
    )
    .await;
    assert_eq!(code, 200, "{matrix}");
    assert_eq!(matrix["output"]["source_rows"], json!([1, 3, 5]));
    assert!((matrix["output"]["pairs"][0]["pearson"].as_f64().unwrap() - 1.).abs() < 1e-12);
    let (code, figure)=post("/figure", r#"{"action":"figure-profile.profile","extension":"1e-999","params":{"series":[{"name":"9.007199254740993e15","values":[1,null,3]},{"name":"B","values":[2,3,6]}]}}"#).await;
    assert_eq!(code, 200, "{figure}");
    assert_eq!(
        figure["output"]["profile"]["pearson_pairwise_complete"][0]["n"],
        2
    );
}
