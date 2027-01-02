//! HTTP exposes decisions and policy state only. Browser-supplied paths never
//! reach a filesystem call. Issuing a grant requires a local CLI ticket.
use super::{App, Json, Reply, Router, State, get, payload, post};
use serde::Deserialize;
#[cfg(test)]
mod tests;

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/permissions", get(status))
        .route("/permissions/roots", get(roots))
        .route("/permissions/mode", post(mode))
        .route("/permissions/check", post(check))
        .route("/permissions/authorize", post(authorize))
        .route("/permissions/revoke", post(revoke))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Mode {
    mode: String,
    #[serde(default)]
    confirm_full: bool,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Grant {
    path: String,
    code: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Root {
    path: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Check {
    path: String,
    operation: Option<String>,
}

async fn status(State(app): State<App>) -> Reply {
    payload(app.permission_summary()?)
}
async fn roots(State(app): State<App>) -> Reply {
    payload(app.permission_status()?["authorized_external_roots"].take())
}
async fn mode(State(app): State<App>, Json(body): Json<Mode>) -> Reply {
    payload(app.permission_mode(&body.mode, body.confirm_full)?)
}
async fn check(State(app): State<App>, Json(body): Json<Check>) -> Reply {
    payload(app.permission_preview(&body.path, body.operation.as_deref().unwrap_or("read"))?)
}
async fn authorize(State(app): State<App>, Json(body): Json<Grant>) -> Reply {
    payload(app.permission_redeem(&body.path, &body.code)?)
}
async fn revoke(State(app): State<App>, Json(body): Json<Root>) -> Reply {
    payload(app.permission_revoke(&body.path)?)
}
