use super::{
    App, DefaultBodyLimit, Error, HeaderMap, Json, Reply, Result, Router, State, Value, payload,
    single, success,
};
use crate::{
    app::{PaperQuestion, ReaderTurn},
    journal::{self, NoteEdit, Scope},
    library::{ImportResult, Library, MAX_FILE_BYTES, Metadata, Workspace},
    online,
    research::{Answer, AskOptions},
};
use axum::{
    body::Bytes,
    extract::{Path, Query},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::json;

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/workspaces", get(workspaces).post(create))
        .route("/workspaces/{ws}", get(workspace).delete(remove))
        .route("/workspaces/{ws}/papers", get(papers))
        .route(
            "/workspaces/{ws}/papers/upload",
            post(upload).layer(DefaultBodyLimit::max(MAX_FILE_BYTES)),
        )
        .route("/workspaces/{ws}/papers/import-online", post(import_online))
        .route(
            "/workspaces/{ws}/papers/{id}",
            get(paper).patch(edit).delete(delete),
        )
        .route("/workspaces/{ws}/papers/{id}/enrich", post(enrich))
        .route("/workspaces/{ws}/papers/{id}/pages/{page}", get(page))
        .route(
            "/workspaces/{ws}/papers/{id}/ask",
            post(ask_paper).layer(DefaultBodyLimit::max(128 * 1024)),
        )
        .route("/workspaces/{ws}/search", get(search))
        .route("/papers/search", get(lookup))
        .route("/workspaces/{ws}/experiences", get(notes).post(create_note))
        .route(
            "/workspaces/{ws}/experiences/{id}",
            get(note).patch(update_note).delete(delete_note),
        )
        .route("/workspaces/{ws}/experiences/export", post(export))
        .route("/workspaces/{ws}/experiences/suggest", post(suggest))
        .route("/workspaces/{ws}/dialog-history", get(history))
        .route("/workspaces/{ws}/runs", get(runs))
        .route("/chat", post(chat))
}

fn instance(headers: &HeaderMap) -> Result<&str> {
    single(headers, "x-workspace-instance")
        .filter(|s| !s.is_empty())
        .ok_or(Error::Forbidden)
}
pub(super) fn bound(app: &App, h: &HeaderMap, ws: &str) -> Result<Library> {
    Ok(app.library.for_workspace(ws, instance(h)?))
}
fn display(w: Workspace) -> Value {
    json!({"id":w.id,"name":w.display_name,"display_name":w.display_name,
        "instance_id":w.instance_id,"created_at":w.created_at,"paper_count":w.paper_count,"status":"ready"})
}
async fn workspaces(State(app): State<App>) -> Reply {
    payload(
        app.library
            .workspaces()?
            .into_iter()
            .map(display)
            .collect::<Vec<_>>(),
    )
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewWorkspace {
    id: String,
    name: Option<String>,
}
async fn create(State(app): State<App>, Json(data): Json<NewWorkspace>) -> Reply {
    payload(display(
        app.library
            .create_workspace(&data.id, data.name.as_deref())?,
    ))
}
async fn workspace(State(app): State<App>, h: HeaderMap, Path(ws): Path<String>) -> Reply {
    payload(display(bound(&app, &h, &ws)?.workspace(&ws)?))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Confirmation {
    confirm: String,
}
async fn remove(
    State(app): State<App>,
    h: HeaderMap,
    Path(ws): Path<String>,
    Json(body): Json<Confirmation>,
) -> Reply {
    bound(&app, &h, &ws)?.delete_workspace(&ws, &body.confirm)?;
    success()
}
async fn papers(State(app): State<App>, h: HeaderMap, Path(ws): Path<String>) -> Reply {
    payload(bound(&app, &h, &ws)?.papers(&ws)?)
}
async fn paper(
    State(app): State<App>,
    h: HeaderMap,
    Path((ws, id)): Path<(String, String)>,
) -> Reply {
    payload(bound(&app, &h, &ws)?.paper(&ws, &id)?)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Update {
    metadata: Metadata,
    updated_at: String,
}
async fn edit(
    State(app): State<App>,
    h: HeaderMap,
    Path((ws, id)): Path<(String, String)>,
    Json(body): Json<Update>,
) -> Reply {
    payload(bound(&app, &h, &ws)?.update_paper(&ws, &id, &body.updated_at, body.metadata)?)
}
async fn delete(
    State(app): State<App>,
    h: HeaderMap,
    Path((ws, id)): Path<(String, String)>,
    Json(body): Json<Confirmation>,
) -> Reply {
    bound(&app, &h, &ws)?.delete_paper(&ws, &id, &body.confirm)?;
    success()
}
async fn page(
    State(app): State<App>,
    h: HeaderMap,
    Path((ws, id, page)): Path<(String, String, u32)>,
) -> Reply {
    let library = bound(&app, &h, &ws)?;
    app.blocking(move || {
        let text = library.page(&ws, &id, page)?;
        Ok(Json(json!({"text":text,"page":page,"paper_id":id})))
    })
    .await
}
#[derive(Deserialize)]
struct Upload {
    filename: String,
    title: Option<String>,
}
fn imported(item: ImportResult) -> Reply {
    payload(
        json!({"paper":item.paper,"id":item.paper.id,"index_status":item.paper.status,"duplicate":item.duplicate,"warnings":item.warnings}),
    )
}
async fn upload(
    State(app): State<App>,
    h: HeaderMap,
    Path(ws): Path<String>,
    Query(data): Query<Upload>,
    bytes: Bytes,
) -> Reply {
    let library = bound(&app, &h, &ws)?;
    library.workspace(&ws)?;
    let result = app
        .blocking(move || {
            let metadata = Metadata {
                title: data.title.filter(|s| !s.trim().is_empty()),
                ..Default::default()
            };
            Ok(library.import_bytes_with_metadata(&ws, &data.filename, &bytes, metadata)?)
        })
        .await?;
    imported(result)
}
#[derive(Deserialize)]
struct Search {
    q: String,
    limit: Option<usize>,
    source: Option<String>,
}
async fn search(
    State(app): State<App>,
    h: HeaderMap,
    Path(ws): Path<String>,
    Query(query): Query<Search>,
) -> Reply {
    let library = bound(&app, &h, &ws)?;
    let records = app
        .blocking(move || Ok(library.search(&ws, &query.q, query.limit.unwrap_or(10))?))
        .await?;
    payload(records)
}
async fn lookup(State(app): State<App>, Query(query): Query<Search>) -> Reply {
    app.research.authorize_online()?;
    payload(
        online::search(
            query.source.as_deref().unwrap_or("pubmed"),
            &query.q,
            query.limit.unwrap_or(10),
        )
        .await?,
    )
}
#[derive(Deserialize)]
struct Record {
    source: String,
    external_id: String,
}
#[derive(Deserialize)]
struct Enrich {
    confirm_enrich: bool,
    updated_at: String,
}
async fn enrich(
    State(app): State<App>,
    h: HeaderMap,
    Path((ws, id)): Path<(String, String)>,
    Json(data): Json<Enrich>,
) -> Reply {
    if !data.confirm_enrich {
        return Err(Error::Forbidden);
    }
    let library = bound(&app, &h, &ws)?;
    app.research.authorize_online()?;
    payload(online::enrich(&library, &ws, &id, &data.updated_at).await?)
}
async fn import_online(
    State(app): State<App>,
    h: HeaderMap,
    Path(ws): Path<String>,
    Json(record): Json<Record>,
) -> Reply {
    let library = bound(&app, &h, &ws)?;
    library.workspace(&ws)?;
    app.research.authorize_online()?;
    imported(online::import(&library, &ws, &record.source, &record.external_id).await?)
}
#[derive(Deserialize, Default)]
#[serde(default)]
struct Export {
    include_general: bool,
    format: Option<String>,
}
async fn notes(
    State(app): State<App>,
    h: HeaderMap,
    Path(ws): Path<String>,
    Query(query): Query<Export>,
) -> Reply {
    payload(bound(&app, &h, &ws)?.notes(&ws, query.include_general)?)
}
async fn export(
    State(app): State<App>,
    h: HeaderMap,
    Path(ws): Path<String>,
    Json(data): Json<Export>,
) -> Reply {
    if data.format.as_deref() != Some("json") {
        return Err(Error::Invalid("请选择 JSON 格式。"));
    }
    payload(bound(&app, &h, &ws)?.notes(&ws, data.include_general)?)
}
async fn suggest(
    State(app): State<App>,
    h: HeaderMap,
    Path(ws): Path<String>,
    Json(body): Json<NoteEdit>,
) -> Reply {
    bound(&app, &h, &ws)?.workspace(&ws)?;
    payload(journal::suggest(
        body.summary.as_deref().unwrap_or_default(),
    )?)
}
async fn create_note(
    State(app): State<App>,
    h: HeaderMap,
    Path(ws): Path<String>,
    Json(body): Json<NoteEdit>,
) -> Reply {
    payload(bound(&app, &h, &ws)?.save_note(&ws, None, body)?)
}
async fn note(
    State(app): State<App>,
    h: HeaderMap,
    Path((ws, id)): Path<(String, String)>,
) -> Reply {
    payload(bound(&app, &h, &ws)?.note(&ws, &id)?)
}
async fn update_note(
    State(app): State<App>,
    h: HeaderMap,
    Path((ws, id)): Path<(String, String)>,
    Json(body): Json<NoteEdit>,
) -> Reply {
    payload(bound(&app, &h, &ws)?.save_note(&ws, Some(&id), body)?)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoteRemoval {
    scope: Scope,
    confirm: String,
    revision: u64,
}
async fn delete_note(
    State(app): State<App>,
    h: HeaderMap,
    Path((ws, id)): Path<(String, String)>,
    Json(data): Json<NoteRemoval>,
) -> Reply {
    bound(&app, &h, &ws)?.delete_note(&ws, &id, data.scope, &data.confirm, data.revision)?;
    success()
}
async fn history(State(app): State<App>, h: HeaderMap, Path(ws): Path<String>) -> Reply {
    payload(bound(&app, &h, &ws)?.history(&ws)?)
}
async fn runs(State(app): State<App>, h: HeaderMap, Path(ws): Path<String>) -> Reply {
    let current = bound(&app, &h, &ws)?.workspace(&ws)?;
    payload(app.research.runs(&current.instance_id, 100)?)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Chat {
    message: String,
    workspace_id: String,
    agent_mode: Option<String>,
    expected_revision: String,
    #[serde(default)]
    allow_remote: bool,
    #[serde(default)]
    resume: bool,
}
fn ask_options(
    app: &App,
    mode: Option<&str>,
    allow_remote: bool,
    revision: String,
    resume: bool,
) -> Result<AskOptions> {
    let multi_agent = match mode {
        Some("multi") => true,
        Some("single") => false,
        None => app.library.multi_agent()?,
        _ => return Err(Error::Invalid("请选择单角色或多角色模式。")),
    };
    Ok(AskOptions {
        allow_remote,
        multi_agent,
        resume,
        expected_revision: Some(revision),
    })
}
async fn chat(State(app): State<App>, h: HeaderMap, Json(data): Json<Chat>) -> Reply {
    let options = ask_options(
        &app,
        data.agent_mode.as_deref(),
        data.allow_remote,
        data.expected_revision,
        data.resume,
    )?;
    let answer = app
        .ask(&data.workspace_id, instance(&h)?, &data.message, options)
        .await?;
    answer_payload(answer)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReaderChat {
    message: String,
    page: u32,
    selection: Option<String>,
    #[serde(default)]
    history: Vec<ReaderTurn>,
    agent_mode: Option<String>,
    expected_revision: String,
    #[serde(default)]
    allow_remote: bool,
    #[serde(default)]
    resume: bool,
}
async fn ask_paper(
    State(app): State<App>,
    h: HeaderMap,
    Path((ws, id)): Path<(String, String)>,
    Json(data): Json<ReaderChat>,
) -> Reply {
    let instance = instance(&h)?;
    let options = ask_options(
        &app,
        data.agent_mode.as_deref(),
        data.allow_remote,
        data.expected_revision,
        data.resume,
    )?;
    let question = PaperQuestion {
        message: data.message,
        page: data.page,
        selection: data.selection.unwrap_or_default(),
        history: data.history,
    };
    answer_payload(app.ask_paper(&ws, instance, &id, question, options).await?)
}

fn answer_payload(answer: Answer) -> Reply {
    let mut response = serde_json::to_value(&answer).map_err(|_| Error::Internal)?;
    response["status"] = json!("success");
    response["output"] = Value::String(answer.text);
    Ok(Json(response))
}
