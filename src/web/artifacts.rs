use super::{App, Error, HeaderMap, Json, Reply, Router, State, Value, library::bound, payload};
use crate::artifacts;
use axum::{
    extract::{Path, Query},
    routing::{get, post},
};
use serde::Deserialize;

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/self-evolution", get(list))
        .route("/self-evolution/generate", post(generate))
        .route("/self-evolution/{id}", get(show).delete(remove))
        .route("/self-evolution/{id}/confirm", post(confirm))
}
#[derive(Deserialize)]
struct Scope {
    workspace_id: String,
}
#[derive(Deserialize)]
struct Remove {
    confirm: String,
}
async fn list(State(app): State<App>, h: HeaderMap, Query(q): Query<Scope>) -> Reply {
    let lib = bound(&app, &h, &q.workspace_id)?;
    payload(artifacts::list_for(&lib, &q.workspace_id)?)
}
async fn generate(State(app): State<App>, h: HeaderMap, Json(body): Json<Value>) -> Reply {
    let ws = body["workspace_id"].as_str().ok_or(Error::Forbidden)?;
    let library = bound(&app, &h, ws)?;
    payload(artifacts::generate(&library, body)?)
}
async fn show(
    State(app): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<Scope>,
) -> Reply {
    payload(artifacts::show(&bound(&app, &h, &q.workspace_id)?, &id)?)
}
async fn remove(
    State(app): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<Scope>,
    Json(data): Json<Remove>,
) -> Reply {
    payload(artifacts::delete(
        &bound(&app, &h, &q.workspace_id)?,
        &id,
        &data.confirm,
    )?)
}
async fn confirm(
    State(app): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Query(q): Query<Scope>,
) -> Reply {
    payload(artifacts::confirm(&bound(&app, &h, &q.workspace_id)?, &id)?)
}
