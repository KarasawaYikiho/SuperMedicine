//! Compatibility URLs use the same workspace instance header as the records editor.
//! "session_file" is an opaque key. A host path is never opened.
use super::{
    App, DefaultBodyLimit, Error, HeaderMap, Json, Reply, Router, State, get, library::bound,
    payload, post,
};
use crate::{
    records,
    studies::{Action, Changes, Config, Start},
};
use axum::extract::{Path, Query};
use serde::Deserialize;

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/experiments", get(list).post(start))
        .route("/experiments/context", get(context))
        .route("/experiments/configs", post(config))
        .route("/experiments/{session_file}/submit", post(submit))
        .layer(DefaultBodyLimit::max(128 * 1024))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scope {
    workspace_id: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Browse {
    workspace_id: String,
    session_file: Option<String>,
    revision: Option<i64>,
    #[serde(default)]
    offset: u32,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Context {
    workspace_id: String,
    protocol: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Add {
    config: Config,
    #[serde(default)]
    overwrite: bool,
    revision: Option<i64>,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Data {
    Fields(Changes),
    Text(String),
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Submit {
    revision: i64,
    step_id: Action,
    input_json: Data,
}

async fn list(State(app): State<App>, h: HeaderMap, Query(q): Query<Browse>) -> Reply {
    let ws = &q.workspace_id;
    let lib = bound(&app, &h, ws)?;
    match q.session_file {
        Some(id) if q.offset == 0 => payload(lib.study_session(ws, &id, q.revision)?),
        None if q.revision.is_none() => payload(lib.study_sessions(ws, q.offset)?),
        _ => Err(Error::Invalid("请单独指定会话或分页。")),
    }
}
async fn context(State(app): State<App>, h: HeaderMap, Query(q): Query<Context>) -> Reply {
    let ws = &q.workspace_id;
    let lib = bound(&app, &h, ws)?;
    if let Some(id) = q.protocol {
        payload(lib.study_context(ws, &id)?)
    } else {
        lib.workspace(ws)?;
        payload(records::catalog())
    }
}
async fn config(
    State(app): State<App>,
    h: HeaderMap,
    Query(q): Query<Scope>,
    Json(data): Json<Add>,
) -> Reply {
    if data.overwrite != data.revision.is_some() {
        return Err(Error::Invalid("覆盖配置须确认并提供原版本。"));
    }
    let ws = &q.workspace_id;
    payload(bound(&app, &h, ws)?.study_config(ws, data.config, data.revision)?)
}
async fn start(
    State(app): State<App>,
    h: HeaderMap,
    Query(q): Query<Scope>,
    Json(data): Json<Start>,
) -> Reply {
    let ws = &q.workspace_id;
    payload(bound(&app, &h, ws)?.study_start(ws, data)?)
}
async fn submit(
    State(app): State<App>,
    h: HeaderMap,
    Query(q): Query<Scope>,
    Path(id): Path<String>,
    Json(data): Json<Submit>,
) -> Reply {
    let ws = &q.workspace_id;
    let input = match data.input_json {
        Data::Fields(c) => c,
        Data::Text(s) => {
            serde_json::from_str(&s).map_err(|_| Error::Invalid("请检查记录 JSON。"))?
        }
    };
    payload(bound(&app, &h, ws)?.study_submit(ws, &id, data.revision, data.step_id, input)?)
}
