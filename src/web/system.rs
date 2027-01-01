use super::{App, Error, Json, Reply, Router, State, Value, payload, success};
use crate::{analysis::Analysis, app::permission_status, citation, research::ProviderEdit};
use axum::{
    extract::Path,
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::json;

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/settings", get(settings))
        .route("/settings/application-log", post(limit))
        .route("/permissions", get(|| async { Json(permission_status()) }))
        .route("/multi-agent", get(mode).post(set_mode))
        .route("/llm/providers", get(providers).post(save_provider))
        .route(
            "/llm/providers/{name}",
            get(provider).delete(remove_provider),
        )
        .route("/llm/switch", post(select_provider))
        .route("/logs", get(logs).post(write_log))
        .route("/logs/{name}", get(read_log))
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
    for p in app.research.providers()? {
        let mut item = serde_json::to_value(&p).map_err(|_| Error::Internal)?;
        item["current"] = json!(p.selected);
        entries.push(item);
    }
    payload(json!({"current_provider":app.research.status().provider,"providers":entries}))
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
async fn save_provider(State(app): State<App>, Json(edit): Json<ProviderEdit>) -> Reply {
    payload(app.research.save_provider(edit)?)
}
async fn remove_provider(State(app): State<App>, Path(name): Path<String>) -> Reply {
    app.research.delete_provider(&name)?;
    success()
}
#[derive(Deserialize)]
struct Selection {
    provider: String,
}
async fn select_provider(State(app): State<App>, Json(data): Json<Selection>) -> Reply {
    app.research.select_provider(&data.provider)?;
    success()
}
const JOURNAL: &str = "research.log";
async fn logs(State(app): State<App>) -> Reply {
    if app.library.logs()?.is_empty() {
        payload(json!([]))
    } else {
        payload(json!([JOURNAL]))
    }
}
async fn read_log(State(app): State<App>, Path(name): Path<String>) -> Reply {
    if name != JOURNAL {
        return Err(Error::Missing);
    }
    payload(json!({"file":JOURNAL,"content":app.library.logs()?}))
}
#[derive(Deserialize)]
struct Log {
    message: String,
}
async fn write_log(State(app): State<App>, Json(data): Json<Log>) -> Reply {
    app.library.write_log(&data.message)?;
    read_log(State(app), Path(JOURNAL.into())).await
}
async fn diagnose(State(app): State<App>) -> Reply {
    payload(app.diagnostics()?)
}
async fn diagnostic(State(app): State<App>, Path(topic): Path<String>) -> Reply {
    let data = app.diagnostics()?;
    match topic.as_str() {
        "all" => payload(data),
        "config" | "llm" | "install" => payload(&data[&topic]),
        _ => Err(Error::Missing),
    }
}
pub(super) async fn analysis(State(app): State<App>, Json(input): Json<Analysis>) -> Reply {
    payload(app.blocking(move || input.run()).await?)
}
#[derive(Deserialize)]
pub(super) struct Standard {
    action: String,
    params: Value,
}
pub(super) async fn figure(State(app): State<App>, Json(request): Json<Standard>) -> Reply {
    payload(
        app.blocking(move || crate::figure::execute(&request.action, request.params))
            .await?,
    )
}
pub(super) async fn standards(State(app): State<App>, Json(request): Json<Standard>) -> Reply {
    payload(
        app.blocking(move || citation::execute(&request.action, request.params))
            .await?,
    )
}
