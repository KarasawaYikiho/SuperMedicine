//! The selector identifies a report, never a local file. Manual writes cannot
//! claim to be an application event or choose their timestamp and origin.
use super::{App, Error, Json, Path, Reply, Router, State, get, payload};
use crate::journal::logs::{Filter, JOURNAL, Origin, Page};
use axum::extract::Query;
use serde::Deserialize;
use serde_json::json;

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/logs", get(list).post(write))
        .route("/logs/{name}", get(read))
}
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Search {
    session_id: Option<String>,
    level: Option<String>,
    event: Option<String>,
    source: Option<String>,
    after: Option<i64>,
    limit: Option<usize>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Write {
    message: String,
    session_id: Option<String>,
    level: Option<String>,
}

async fn list(State(app): State<App>) -> Reply {
    let lib = app.library.clone();
    let reports = app
        .blocking(move || Ok(lib.log_reports(&Filter::default())?))
        .await?;
    let mut names = Vec::new();
    if !reports.is_empty() {
        names.push(JOURNAL.to_owned())
    }
    names.extend(reports.into_iter().map(|r| r.file));
    payload(names)
}
async fn read(
    State(app): State<App>,
    Path(file): Path<String>,
    Query(search): Query<Search>,
) -> Reply {
    let mut filter = Filter {
        session_id: search.session_id,
        level: search.level,
        event: search.event,
        source: search.source,
    };
    filter.select_file(&file).map_err(|_| Error::Missing)?;
    let lib = app.library.clone();
    let page = app
        .blocking(move || Ok(lib.read_logs(&filter, search.after, search.limit.unwrap_or(100))?))
        .await?;
    payload(
        json!({"file":file,"content":page.text(),"entries":page.entries,"cursor":page.cursor,"more":page.more}),
    )
}
async fn write(State(app): State<App>, Json(body): Json<Write>) -> Reply {
    let lib = app.library.clone();
    let (entry, page) = app
        .blocking(move || {
            let entry = lib.append_log(
                &body.message,
                body.session_id.as_deref(),
                body.level.as_deref().unwrap_or("INFO"),
                Origin::Web,
            )?;
            // A completed write must still be acknowledged if the optional tail
            // refresh fails. Never return the submitted, unfiltered payload.
            let page = lib
                .read_logs(&Filter::default(), None, 100)
                .unwrap_or_else(|_| Page {
                    entries: vec![entry.clone()],
                    cursor: entry.id,
                    more: false,
                });
            Ok((entry, page))
        })
        .await?;
    payload(
        json!({"file":JOURNAL,"content":page.text(),"entries":page.entries,"cursor":page.cursor,"more":page.more,"entry":entry}),
    )
}
