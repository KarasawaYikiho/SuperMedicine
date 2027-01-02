//! Explicit snapshots of public text only. No connection to chat cursors,
//! retrieval, agent runs or activity records. Keep search text out of URLs.
use super::{
    App, DefaultBodyLimit, HeaderMap, Json, Reply, Router, State, library::bound, payload, success,
};
use crate::library::chat_archives::{MAX_BYTES, Snapshot};
use axum::{
    extract::Path,
    routing::{get, post},
};
use serde::Deserialize;

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route(
            "/workspaces/{ws}/chat-archives",
            get(list).post(save).layer(DefaultBodyLimit::max(MAX_BYTES)),
        )
        .route(
            "/workspaces/{ws}/chat-archives/search",
            post(search).layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/workspaces/{ws}/chat-archives/{id}",
            get(show).delete(remove).layer(DefaultBodyLimit::max(1024)),
        )
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Search {
    q: String,
    offset: u32,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Removal {
    confirm: String,
}

async fn list(app: State<App>, h: HeaderMap, ws: Path<String>) -> Reply {
    search(app, h, ws, Json(Search::default())).await
}

async fn search(
    State(app): State<App>,
    h: HeaderMap,
    Path(ws): Path<String>,
    Json(query): Json<Search>,
) -> Reply {
    let library = bound(&app, &h, &ws)?;
    payload(
        app.blocking(move || Ok(library.chat_archives(&ws, &query.q, query.offset)?))
            .await?,
    )
}

async fn save(
    State(app): State<App>,
    h: HeaderMap,
    Path(ws): Path<String>,
    Json(input): Json<Snapshot>,
) -> Reply {
    let library = bound(&app, &h, &ws)?;
    let research = app.research.clone();
    payload(
        app.blocking(move || {
            // Reject an obsolete handle before consulting local credentials.
            // The write transaction checks the instance again after validation.
            library.workspace(&ws)?;
            research.check_archive_credential(input.fields())?;
            Ok(library.save_chat_archive(&ws, input)?)
        })
        .await?,
    )
}

async fn show(
    State(app): State<App>,
    h: HeaderMap,
    Path((ws, id)): Path<(String, String)>,
) -> Reply {
    let library = bound(&app, &h, &ws)?;
    payload(
        app.blocking(move || Ok(library.chat_archive(&ws, &id)?))
            .await?,
    )
}

async fn remove(
    State(app): State<App>,
    h: HeaderMap,
    Path((ws, id)): Path<(String, String)>,
    Json(body): Json<Removal>,
) -> Reply {
    let library = bound(&app, &h, &ws)?;
    app.blocking(move || Ok(library.delete_chat_archive(&ws, &id, &body.confirm)?))
        .await?;
    success()
}
