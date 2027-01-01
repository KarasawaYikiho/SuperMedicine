//! Catalog adapters. Only registered, typed native functions may run.
use super::{App, HeaderMap, Json, Reply, Router, State, Value, library::bound, payload};
use crate::tools;
use axum::{
    extract::{Path, Query},
    routing::{get, post},
};
use serde::Deserialize;

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/tools/scan", get(scan))
        .route("/workspaces/{ws}/tools", get(list).post(enable))
        .route("/workspaces/{ws}/tools/initialize", post(initialize))
        .route("/workspaces/{ws}/tools/{language}/{id}", get(show))
        .route(
            "/workspaces/{ws}/tools/{language}/{id}/prepare",
            post(prepare),
        )
        .route("/workspaces/{ws}/tools/{language}/{id}/run", post(run))
        .route("/workspaces/{ws}/monitor", get(monitor))
}
#[derive(Deserialize)]
struct Filter {
    language: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    selections: Vec<String>,
}
type ToolPath = Path<(String, String, String)>;
async fn scan(Query(data): Query<Filter>) -> Reply {
    payload(tools::scan(data.language.as_deref())?)
}
async fn list(
    State(app): State<App>,
    headers: HeaderMap,
    Path(ws): Path<String>,
    Query(data): Query<Filter>,
) -> Reply {
    payload(tools::list(
        &bound(&app, &headers, &ws)?,
        &ws,
        data.language.as_deref(),
    )?)
}
async fn initialize(State(app): State<App>, headers: HeaderMap, Path(ws): Path<String>) -> Reply {
    payload(tools::initialize(&bound(&app, &headers, &ws)?, &ws)?)
}
async fn enable(
    State(app): State<App>,
    headers: HeaderMap,
    Path(ws): Path<String>,
    Json(data): Json<Selection>,
) -> Reply {
    payload(tools::enable(
        &bound(&app, &headers, &ws)?,
        &ws,
        &data.selections,
    )?)
}
async fn show(State(app): State<App>, headers: HeaderMap, Path((ws, lang, id)): ToolPath) -> Reply {
    payload(tools::show(&bound(&app, &headers, &ws)?, &ws, &lang, &id)?)
}
async fn prepare(
    State(app): State<App>,
    headers: HeaderMap,
    Path((ws, lang, id)): ToolPath,
    Json(data): Json<Value>,
) -> Reply {
    let lib = bound(&app, &headers, &ws)?;
    payload(
        app.blocking(move || tools::prepare(&lib, &ws, &lang, &id, data))
            .await?,
    )
}
async fn run(
    State(app): State<App>,
    headers: HeaderMap,
    Path((ws, lang, id)): ToolPath,
    Json(params): Json<Value>,
) -> Reply {
    let lib = bound(&app, &headers, &ws)?;
    payload(
        app.blocking(move || tools::run(&lib, &ws, &lang, &id, params))
            .await?,
    )
}
async fn monitor(State(app): State<App>, headers: HeaderMap, Path(ws): Path<String>) -> Reply {
    let workspace = bound(&app, &headers, &ws)?.workspace(&ws)?;
    payload(app.research.monitor(&workspace.instance_id)?)
}
