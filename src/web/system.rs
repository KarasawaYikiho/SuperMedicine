mod logs;
mod permissions;
use super::{App, Error, Json, Reply, Router, State, Value, payload, success};
use crate::{
    analysis::{Analysis, numeric_json::MeasurementJson},
    citation,
    research::ProviderEdit,
};
use axum::{
    extract::{Path, Query},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{json, value::RawValue};

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/settings", get(settings))
        .route("/settings/application-log", post(limit))
        .merge(permissions::routes())
        .route("/multi-agent", get(mode).post(set_mode))
        .route(
            "/llm/current",
            get(|State(app): State<App>| async move { payload(app.research.status()) }),
        )
        .route("/llm/providers", get(providers).post(save_provider))
        .route("/llm/ollama/models", get(default_ollama_models))
        .route("/llm/providers/{name}/models", get(ollama_models))
        .route(
            "/llm/providers/{name}",
            get(provider).delete(remove_provider),
        )
        .route("/llm/switch", post(select_provider))
        .merge(logs::routes())
        .route("/diagnose", get(diagnose))
        .route("/diagnose/{topic}", get(diagnostic))
}
async fn settings(State(app): State<App>) -> Reply {
    payload(app.settings()?)
}
#[derive(Deserialize)]
struct Limit {
    max_total_bytes: i64,
}
async fn limit(State(app): State<App>, Json(body): Json<Limit>) -> Reply {
    app.library.set_log_limit(body.max_total_bytes)?;
    payload(json!({"max_total_bytes":app.library.log_limit()?}))
}
async fn mode(State(app): State<App>) -> Reply {
    payload(json!({"enabled":app.library.multi_agent()?}))
}
#[derive(Deserialize)]
struct Mode {
    enabled: bool,
}
async fn set_mode(State(app): State<App>, Json(body): Json<Mode>) -> Reply {
    app.library.set_multi_agent(body.enabled)?;
    mode(State(app)).await
}
async fn providers(State(app): State<App>) -> Reply {
    let mut entries = Vec::new();
    let mut current = String::new();
    for p in app.research.providers()? {
        if p.selected {
            current.clone_from(&p.provider);
        }
        let mut item = serde_json::to_value(&p).map_err(|_| Error::Internal)?;
        item["current"] = json!(p.selected);
        entries.push(item);
    }
    payload(json!({"current_provider":current,"providers":entries}))
}
async fn provider(State(app): State<App>, Path(name): Path<String>) -> Reply {
    let item = app
        .research
        .providers()?
        .into_iter()
        .find(|p| p.provider == name)
        .ok_or(Error::Missing)?;
    payload(item)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveQuery {
    expected_revision: Option<String>,
    #[serde(default)]
    create_only: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RevisionQuery {
    expected_revision: Option<String>,
}

fn checked_revision(value: Option<&str>) -> Result<Option<&str>, Error> {
    if value.is_some_and(|v| v.trim().is_empty()) {
        return Err(Error::Invalid("模型配置版本不能为空，请刷新后重试。"));
    }
    Ok(value)
}

// A first-time setup may read only the built-in loopback preset. A proxy
// prefix is taken exclusively from an existing, revision-bound profile.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DefaultModelsQuery {}

async fn default_ollama_models(
    State(app): State<App>,
    Query(_): Query<DefaultModelsQuery>,
) -> Reply {
    payload(json!({"models": app.research.default_ollama_models().await?}))
}

async fn ollama_models(
    State(app): State<App>,
    Path(name): Path<String>,
    Query(query): Query<RevisionQuery>,
) -> Reply {
    let revision = checked_revision(query.expected_revision.as_deref())?
        .ok_or(Error::Invalid("请刷新提供商列表后再读取模型。"))?;
    payload(app.research.ollama_models(&name, revision).await?)
}

async fn save_provider(
    State(app): State<App>,
    Query(query): Query<SaveQuery>,
    Json(edit): Json<ProviderEdit>,
) -> Reply {
    let expected = checked_revision(query.expected_revision.as_deref())?;
    if query.create_only && expected.is_some() {
        return Err(Error::Invalid("新建模型配置时不能同时指定已有版本。"));
    }
    // No precondition preserves the original upsert API for older clients.
    if query.create_only || expected.is_some() {
        payload(app.research.save_provider_checked(edit, expected)?)
    } else {
        payload(app.research.save_provider(edit)?)
    }
}
async fn remove_provider(
    State(app): State<App>,
    Path(name): Path<String>,
    Query(query): Query<RevisionQuery>,
) -> Reply {
    app.research
        .delete_provider_checked(&name, checked_revision(query.expected_revision.as_deref())?)?;
    success()
}
#[derive(Deserialize)]
struct Selection {
    provider: String,
}
async fn select_provider(
    State(app): State<App>,
    Query(query): Query<RevisionQuery>,
    Json(data): Json<Selection>,
) -> Reply {
    app.research.select_provider_checked(
        &data.provider,
        checked_revision(query.expected_revision.as_deref())?,
    )?;
    success()
}
async fn diagnose(State(app): State<App>) -> Reply {
    diagnostic(State(app), Path("all".into())).await
}
async fn diagnostic(State(app): State<App>, Path(topic): Path<String>) -> Reply {
    let worker = app.clone();
    Ok(Json(
        app.blocking(move || worker.diagnostics_for(&topic)).await?,
    ))
}

#[tokio::test]
async fn installation_diagnostics_are_consistent_private_and_ignore_caller_paths() {
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use tower::ServiceExt;
    let scratch = tempfile::tempdir().unwrap();
    let app = App::isolated(&scratch.path().join("private-library")).unwrap();
    app.library
        .create_workspace("private-workspace", None)
        .unwrap();
    let router = super::router(app, 8421);
    let request = async |topic: &str| {
        let req = Request::get(format!("/api/v1/diagnose{topic}"))
            .header("host", "127.0.0.1:8421")
            .header("x-supermedicine", "1")
            .body(Body::empty())
            .unwrap();
        let response = router.clone().oneshot(req).await.unwrap();
        assert_eq!(response.status(), 200);
        let bytes = to_bytes(response.into_body(), 65536).await.unwrap();
        serde_json::from_slice::<Value>(&bytes).unwrap()
    };
    let single = request("/install?target=do-not-expose&path=private-library").await;
    let config = request("/config").await;
    let llm = request("/llm").await;
    assert!(config.get("install").is_none() && config.get("providers").is_some());
    assert_eq!(config["config_file_loaded"], false);
    assert_eq!(config["sources"]["provider"], "none");
    assert_eq!(config["sources"]["data_dir"], "explicit_path");
    assert_eq!(config["sources"]["rag.top_k"], "default");
    assert_eq!(config["env_override_keys"], json!([]));
    assert_eq!(config["ignored_env"], json!([]));
    assert!(!config.to_string().contains("private-library"));
    assert!(llm.get("install").is_none() && llm["network_tested"] == false);
    assert_eq!(single["mode"], "portable");
    assert_eq!(single["ok"], true);
    assert_eq!(single["database"]["ephemeral_fallback"], false);
    assert_eq!(single["checks"]["resources"]["ok"], true);
    assert_eq!(single["resources"]["supermedicine_ui_bg.wasm"], true);
    assert!(single["checked_at"].is_string());
    for substring in [
        "private-workspace",
        "private-library",
        "do-not-expose",
        "sha256",
        "target",
    ] {
        assert!(!single.to_string().contains(substring));
    }
    for topic in ["", "/all"] {
        let all = request(topic).await;
        assert_eq!(all["config"]["sources"], config["sources"]);
        assert_eq!(all["install"]["checks"], single["checks"]);
        assert_eq!(all["install"]["mode"], single["mode"]);
    }
}
pub(super) async fn analysis(
    State(app): State<App>,
    Json(input): Json<Box<RawValue>>,
) -> super::Result<Json<MeasurementJson<Value>>> {
    let result = app
        .blocking(move || Analysis::from_json(input.get())?.run())
        .await?;
    Ok(Json(MeasurementJson::new(result)))
}
#[derive(Deserialize)]
pub(super) struct Standard {
    action: String,
    params: Value,
}
#[derive(Deserialize)]
pub(super) struct FigureRequest {
    action: String,
    params: Box<RawValue>,
}
pub(super) async fn figure(
    State(app): State<App>,
    Json(request): Json<FigureRequest>,
) -> super::Result<Json<MeasurementJson<Value>>> {
    let result = app
        .blocking(move || {
            let params = crate::analysis::parameters(&request.action, request.params.get())?;
            crate::figure::execute(&request.action, params)
        })
        .await?;
    Ok(Json(MeasurementJson::new(result)))
}
pub(super) async fn standards(State(app): State<App>, Json(request): Json<Standard>) -> Reply {
    payload(
        app.blocking(move || citation::execute(&request.action, request.params))
            .await?,
    )
}
