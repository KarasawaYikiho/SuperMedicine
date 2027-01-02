use super::*;
use serde_json::json;

#[test]
fn tag_names_must_be_public_local_identifiers() {
    let data = json!({"models":[
        {"name":"qwen3:8b","model":"qwen3:8b","size":123,"digest":"private-digest"},
        {"name":"my-cloud-model:latest","size":-7},
        {"name":"qwen3:8b","size":999},
        {"name":"registry:443/team/model:Q4_K_M"},
        {"name":"cloud:cloud"},{"name":"server:70b-cloud"},
        {"name":"local","model":"other:cloud"},
        {"name":"remote","remote_model":"remote-name"},
        {"name":"hidden","details":{"remote_host":"private.invalid"}},
        {"name":"hidden-parent","details":{"parent_model":"local:7b-cloud"}},
        {"name":"hidden-model","details":{"model":"other:cloud"}},
        {"name":"alias"},{"name":"alias","remote_host":"private.invalid"},
        {"name":"../../not-a-model"},{"name":"http://private.invalid"},
        {"name":"user@name"},{"name":"one two"},{"name":"<secret>"},
        {"name":format!("sk-{}", "x".repeat(24))},{"name":"\u{202e}bad"},
        {"name":""},{"name":"--foo"},{"name":"a".repeat(257)},null,42
    ]});
    let models = parse(&serde_json::to_vec(&data).unwrap()).unwrap();
    assert_eq!(
        serde_json::to_value(models).unwrap(),
        json!([
            {"name":"my-cloud-model:latest"},{"name":"qwen3:8b","size":123},
            {"name":"registry:443/team/model:Q4_K_M"}
        ])
    );
}

use axum::{
    Json, Router, body::Body, extract::Request, http::header, response::IntoResponse, routing::get,
};
use std::{
    convert::Infallible,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};
use tokio::{net::TcpListener, task::JoinHandle};

#[test]
fn the_first_setup_preset_has_one_fixed_destination_and_cannot_bypass_policy() {
    // Inspect the request only. Never contact a real local installation.
    let root = tempfile::tempdir().unwrap();
    let app = Research::isolated(root.path()).unwrap();
    let request = app.inventory_request(None).unwrap().build().unwrap();
    assert_eq!(request.method(), "GET");
    assert_eq!(request.url().as_str(), "http://127.0.0.1:11434/api/tags");
    assert!(request.body().is_none());
    assert!(request.headers().is_empty());
    assert!(app.providers().unwrap().is_empty());
    let path = root.path().join("policies");
    std::fs::create_dir(&path).unwrap();
    std::fs::write(
        path.join("deny.yaml"),
        "agent_id: delta\npermissions:\n  allowed: []",
    )
    .unwrap();
    assert!(matches!(app.inventory_request(None), Err(E::Policy)));
}

fn edit(url: &str) -> ProviderEdit {
    ProviderEdit {
        provider: "local".into(),
        model: "old:7b".into(),
        api_format: "ollama".into(),
        base_url: url.into(),
        ..Default::default()
    }
}

async fn serve(router: Router) -> (String, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let worker = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (base, worker)
}

#[tokio::test]
async fn inventory_only_contacts_the_pinned_provider_then_selection_updates_just_its_model() {
    let root = tempfile::tempdir().unwrap();
    let app = Research::isolated(root.path()).unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let router=Router::new().fallback(move |request:Request| {
        let tx=tx.clone();
        async move {
            let (parts,body)=request.into_parts();
            assert!(axum::body::to_bytes(body,64).await.unwrap().is_empty());
            tx.send((parts.method,parts.uri,parts.headers)).unwrap();
            Json(json!({"models":[{"name":"new:7b","size":1024,"digest":"do-not-return"},{"name":"other:cloud"}]}))
        }
    });
    let (base, worker) = serve(router).await;
    let saved = app
        .save_provider(edit(&format!("{base}/prefix/a%20b/api/chat/")))
        .unwrap();
    let other = app
        .save_provider(ProviderEdit {
            provider: "other".into(),
            api_format: "openai".into(),
            api_key: Some("synthetic-other-secret".into()),
            ..edit(&base)
        })
        .unwrap();
    assert!(!app.ollama_provider("local").unwrap().selected);
    assert_eq!(
        app.ollama_models("other", &other.revision).await,
        Err(E::Config)
    );
    assert_eq!(
        app.ollama_models("local", "stale").await,
        Err(E::ModelChanged)
    );
    assert_eq!(app.ollama_models("local", " ").await, Err(E::Input));
    assert_eq!(
        app.ollama_models("missing", "absent").await,
        Err(E::ModelChanged)
    );
    assert_eq!(
        app.ollama_models(&base, &saved.revision).await,
        Err(E::Config)
    );
    assert!(rx.try_recv().is_err());
    let list = app.ollama_models("local", &saved.revision).await.unwrap();
    assert_eq!(
        serde_json::to_value(&list).unwrap(),
        json!({"revision":saved.revision,"models":[{"name":"new:7b","size":1024}]})
    );
    assert_eq!(app.status().provider, "other");
    let (method, uri, headers) = rx.try_recv().unwrap();
    assert_eq!(method, "GET");
    assert_eq!(uri, "/prefix/a%20b/api/tags");
    for forbidden in [
        header::AUTHORIZATION,
        header::COOKIE,
        header::PROXY_AUTHORIZATION,
        header::HeaderName::from_static("x-api-key"),
    ] {
        assert!(!headers.contains_key(forbidden));
    }
    for invalid in ["other:cloud", "bad/api?token=test", "not allowed", ""] {
        assert!(matches!(
            app.select_ollama_model("local", invalid, &list.revision),
            Err(E::Config)
        ));
    }
    let selected = app
        .select_ollama_model("local", &list.models[0].name, &list.revision)
        .unwrap();
    assert_eq!(selected.base_url, saved.base_url);
    assert_eq!(selected.model, "new:7b");
    assert!(selected.selected && !selected.has_api_key);
    assert_eq!(selected.revision, app.status().revision);
    assert_ne!(selected.revision, saved.revision);
    assert!(matches!(
        app.select_ollama_model("local", "old:7b", &list.revision),
        Err(E::ModelChanged)
    ));
    assert!(rx.try_recv().is_err());
    worker.abort();
}

#[tokio::test]
async fn endpoint_changes_and_revoked_permissions_suppress_inflight_results() {
    for revoke in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let app = Research::isolated(root.path()).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let path = root.path().join("policies");
        let change = app.clone();
        let router = Router::new().route(
            "/api/tags",
            get(move || {
                count.fetch_add(1, Ordering::SeqCst);
                if revoke {
                    std::fs::create_dir(&path).unwrap();
                    std::fs::write(
                        path.join("deny.yaml"),
                        "agent_id: delta\npermissions:\n  allowed: []",
                    )
                    .unwrap();
                } else {
                    let old = change.ollama_provider("local").unwrap();
                    change.delete_provider("local").unwrap();
                    change.save_provider(edit(&old.base_url)).unwrap();
                }
                async { Json(json!({"models":[{"name":"obsolete"}]})) }
            }),
        );
        let (base, worker) = serve(router).await;
        let saved = app.save_provider(edit(&format!("{base}/api"))).unwrap();
        let expected = if revoke { E::Policy } else { E::ModelChanged };
        for _ in 0..2 {
            assert_eq!(
                app.ollama_models("local", &saved.revision).await,
                Err(expected)
            );
        }
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        worker.abort();
    }
}

#[tokio::test]
async fn invalid_key_bytes_cloud_models_and_external_overrides_do_not_dispatch() {
    use crate::research::{External, harness};
    let root = tempfile::tempdir().unwrap();
    let app = Research::isolated(root.path()).unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let (base, worker) = serve(Router::new().fallback(move || {
        count.fetch_add(1, Ordering::SeqCst);
        async { Json(json!({"models":[]})) }
    }))
    .await;
    let saved = app.save_provider(edit(&base)).unwrap();
    let mut external = External::default();
    external.read_legacy(json!({"llm":{"providers":{"local":{"base_url":base,"model":"shadow","api_format":"ollama"}}}})).unwrap();
    let shadow = Research::open(root.path(), external).unwrap();
    assert_eq!(
        shadow.ollama_models("local", &saved.revision).await,
        Err(E::ReadOnly)
    );
    let db = harness::connect(&app.db).unwrap();
    for sql in [
        "UPDATE providers SET key=CAST(X'FF' AS TEXT)",
        "UPDATE providers SET key='',model='new:cloud'",
        "UPDATE providers SET model='old:7b',url='https://example.invalid'",
        "UPDATE providers SET url=CAST(X'FF' AS TEXT)",
    ] {
        db.execute(sql, []).unwrap();
        assert_eq!(
            app.ollama_models("local", &saved.revision).await,
            Err(E::Config)
        );
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    worker.abort();
}

#[tokio::test]
async fn inventory_rejects_redirects_oversize_responses_timeouts_and_private_diagnostics() {
    let root = tempfile::tempdir().unwrap();
    let app = Research::isolated(root.path()).unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let followed = hits.clone();
    let router = Router::new().fallback(move |request: Request| {
        let followed = followed.clone();
        async move {
            match request.uri().path() {
                "/redirect/api/tags" => {
                    axum::response::Redirect::temporary("/never").into_response()
                }
                "/oversize/api/tags" => vec![b'x'; MAX_BYTES + 1].into_response(),
                "/chunked/api/tags" => {
                    let chunks = [vec![b'x'; MAX_BYTES], vec![b'x']]
                        .into_iter()
                        .map(Ok::<_, Infallible>);
                    Body::from_stream(futures_util::stream::iter(chunks)).into_response()
                }
                "/error/api/tags" => {
                    (StatusCode::INTERNAL_SERVER_ERROR, "private diagnostic").into_response()
                }
                "/invalid/api/tags" => {
                    Json(json!({"error":"private diagnostic","models":[]})).into_response()
                }
                "/timeout/api/tags" => std::future::pending().await,
                "/empty/api/tags" => Json(json!({"models":[]})).into_response(),
                _ => {
                    followed.fetch_add(1, Ordering::SeqCst);
                    Json(json!({"models":[]})).into_response()
                }
            }
        }
    });
    let (base, worker) = serve(router).await;
    for (prefix, expected) in [
        ("redirect", E::Transport),
        ("error", E::Transport),
        ("invalid", E::InvalidModelList),
        ("oversize", E::InvalidModelList),
        ("chunked", E::InvalidModelList),
        ("timeout", E::Timeout),
    ] {
        let saved = app
            .save_provider(edit(&format!("{base}/{prefix}")))
            .unwrap();
        let error = tokio::time::timeout(
            TIMEOUT + Duration::from_secs(4),
            app.ollama_models("local", &saved.revision),
        )
        .await
        .unwrap()
        .unwrap_err();
        assert_eq!(error, expected, "{prefix}");
        assert!(!error.to_string().contains("private"));
    }
    let saved = app.save_provider(edit(&format!("{base}/empty"))).unwrap();
    assert!(
        app.ollama_models("local", &saved.revision)
            .await
            .unwrap()
            .models
            .is_empty()
    );
    assert_eq!(hits.load(Ordering::SeqCst), 0);
    worker.abort();
}

#[test]
fn invalid_envelopes_and_excessive_tag_counts_are_not_an_empty_inventory() {
    for bad in [
        "",
        "null",
        "{}",
        "[]",
        r#"{"models":{}}"#,
        r#"{"models":[],"error":"private"}"#,
    ] {
        assert_eq!(parse(bad.as_bytes()), Err(E::InvalidModelList));
    }
    let excessive = json!({"models":vec![json!({"name":"same"});MAX_MODELS+1]});
    assert_eq!(
        parse(&serde_json::to_vec(&excessive).unwrap()),
        Err(E::InvalidModelList)
    );
}
