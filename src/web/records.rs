use super::{
    App, DefaultBodyLimit, HeaderMap, Json, Reply, Router, State, library::bound, payload, success,
};
use crate::records::Document;
use axum::{
    extract::{Path, Query},
    routing::get,
};
use serde::Deserialize;

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/workspaces/{ws}/records", get(list).post(create))
        .route(
            "/workspaces/{ws}/records/{id}",
            get(show).put(update).delete(remove),
        )
        .layer(DefaultBodyLimit::max(128 * 1024))
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Search {
    q: String,
    offset: u32,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    data: Document,
    revision: i64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Removal {
    confirm: String,
    revision: i64,
}

async fn list(
    State(app): State<App>,
    h: HeaderMap,
    Path(ws): Path<String>,
    Query(search): Query<Search>,
) -> Reply {
    let library = bound(&app, &h, &ws)?;
    payload(
        app.blocking(move || Ok(library.study_records(&ws, &search.q, search.offset)?))
            .await?,
    )
}
async fn show(
    State(app): State<App>,
    h: HeaderMap,
    Path((ws, id)): Path<(String, String)>,
) -> Reply {
    payload(bound(&app, &h, &ws)?.study_record(&ws, &id)?)
}
async fn create(
    State(app): State<App>,
    h: HeaderMap,
    Path(ws): Path<String>,
    Json(data): Json<Document>,
) -> Reply {
    payload(bound(&app, &h, &ws)?.save_study_record(&ws, None, data)?)
}
async fn update(
    State(app): State<App>,
    h: HeaderMap,
    Path((ws, id)): Path<(String, String)>,
    Json(edit): Json<Edit>,
) -> Reply {
    payload(bound(&app, &h, &ws)?.save_study_record(&ws, Some((&id, edit.revision)), edit.data)?)
}
async fn remove(
    State(app): State<App>,
    h: HeaderMap,
    Path((ws, id)): Path<(String, String)>,
    Json(body): Json<Removal>,
) -> Reply {
    bound(&app, &h, &ws)?.delete_study_record(&ws, &id, body.revision, &body.confirm)?;
    success()
}
