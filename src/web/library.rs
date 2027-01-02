use super::{
    App, DefaultBodyLimit, Error, HeaderMap, Json, Reply, Result, Router, State, Value, payload,
    single, success,
};
use crate::{
    app::{Context, Conversation, PaperQuestion, ReaderTurn},
    journal::{self, NoteEdit, NoteExport, NoteFormat, Scope},
    library::{BookmarkInput, ImportResult, Library, MAX_FILE_BYTES, Metadata, Workspace},
    online,
    research::{Answer, AskOptions, progress as stages},
};
use axum::{
    body::{Body, Bytes},
    extract::{Path, Query},
    http::header,
    response::{IntoResponse, Response},
    routing::{delete as remove_route, get, post},
};
use serde::Deserialize;
use serde_json::json;
use std::{convert::Infallible, task::Poll};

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
        .route("/workspaces/{ws}/papers/{id}/original", get(original))
        .route("/workspaces/{ws}/papers/{id}/pages/{page}", get(page))
        .route(
            "/workspaces/{ws}/papers/{id}/pages/{page}/preview",
            get(preview),
        )
        .route(
            "/workspaces/{ws}/papers/{id}/bookmarks",
            get(bookmarks)
                .post(add_bookmark)
                .layer(DefaultBodyLimit::max(64 * 1024)),
        )
        .route(
            "/workspaces/{ws}/papers/{id}/bookmarks/{key}",
            remove_route(remove_bookmark),
        )
        .route(
            "/workspaces/{ws}/papers/{id}/find",
            post(find_in_paper).layer(DefaultBodyLimit::max(4096)),
        )
        .route(
            "/workspaces/{ws}/papers/{id}/ask",
            post(ask_paper).layer(DefaultBodyLimit::max(128 * 1024)),
        )
        .route("/workspaces/{ws}/search", get(search))
        .route("/papers/search", get(lookup))
        .route("/workspaces/{ws}/experiences", get(notes).post(create_note))
        .route("/workspaces/{ws}/experiences/{id}/source", get(note_source))
        .route(
            "/workspaces/{ws}/experiences/{id}",
            get(note).patch(update_note).delete(delete_note),
        )
        .route("/workspaces/{ws}/experiences/export", post(export))
        .route("/workspaces/{ws}/experiences/suggest", post(suggest))
        .route("/workspaces/{ws}/dialog-history", get(history))
        .route("/workspaces/{ws}/runs", get(runs))
        .route("/chat", post(chat))
        .route("/chat/context", post(context))
        .route(
            "/chat/context/clear",
            post(clear_branches).layer(DefaultBodyLimit::max(24 * 1024)),
        )
        .route("/chat/progress/{id}", get(progress))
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
async fn original(
    State(app): State<App>,
    h: HeaderMap,
    Path((ws, id)): Path<(String, String)>,
) -> Result<Response> {
    let library = bound(&app, &h, &ws)?;
    let bytes = app
        .blocking(move || Ok(library.original(&ws, &id)?))
        .await?;
    // Never render an uploaded file as an active document on the app origin.
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream"),
            (header::CONTENT_DISPOSITION, "attachment"),
        ],
        bytes,
    )
        .into_response())
}
#[derive(Deserialize)]
struct PageQuery {
    imported_at: Option<String>,
}

async fn page(
    State(app): State<App>,
    h: HeaderMap,
    Path((ws, id, page)): Path<(String, String, u32)>,
    Query(query): Query<PageQuery>,
) -> Reply {
    let library = bound(&app, &h, &ws)?;
    app.blocking(move || {
        let text = library.page_at_import(&ws, &id, page, query.imported_at.as_deref())?;
        Ok(Json(json!({"text":text,"page":page,"paper_id":id})))
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewQuery {
    imported_at: String,
}

async fn preview(
    State(app): State<App>,
    h: HeaderMap,
    Path((ws, id, page)): Path<(String, String, u32)>,
    Query(query): Query<PreviewQuery>,
) -> Result<Response> {
    let library = bound(&app, &h, &ws)?;
    let result = app
        .pdf_preview(library, ws, id, query.imported_at, page, 2048)
        .await?;
    let quality = match (result.incomplete, result.bundled_font) {
        (true, _) => "incomplete",
        (false, true) => "bundled-font",
        (false, false) => "ok",
    };
    Ok((
        [("content-type", "image/png"), ("x-pdf-preview", quality)],
        result.png,
    )
        .into_response())
}

async fn bookmarks(
    State(app): State<App>,
    h: HeaderMap,
    Path((ws, id)): Path<(String, String)>,
) -> Reply {
    let library = bound(&app, &h, &ws)?;
    app.blocking(move || payload(library.bookmarks(&ws, &id)?))
        .await
}
async fn add_bookmark(
    State(app): State<App>,
    h: HeaderMap,
    Path((ws, id)): Path<(String, String)>,
    Json(input): Json<BookmarkInput>,
) -> Reply {
    let library = bound(&app, &h, &ws)?;
    app.blocking(move || payload(library.add_bookmark(&ws, &id, input)?))
        .await
}
async fn remove_bookmark(
    State(app): State<App>,
    h: HeaderMap,
    Path((ws, id, key)): Path<(String, String, String)>,
) -> Reply {
    let library = bound(&app, &h, &ws)?;
    app.blocking(move || {
        library.remove_bookmark(&ws, &id, &key)?;
        success()
    })
    .await
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Find {
    query: String,
}
async fn find_in_paper(
    State(app): State<App>,
    h: HeaderMap,
    Path((ws, id)): Path<(String, String)>,
    Json(find): Json<Find>,
) -> Reply {
    let library = bound(&app, &h, &ws)?;
    app.blocking(move || payload(library.find_in_paper(&ws, &id, &find.query)?))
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
    // Retain the only strong owner in the request future. Dropping a
    // spawn_blocking handle alone would leave the queued import running.
    let owner = std::sync::Arc::new(());
    let request = std::sync::Arc::downgrade(&owner);
    let result = app
        .blocking(move || {
            let metadata = Metadata {
                title: data.title.filter(|s| !s.trim().is_empty()),
                ..Default::default()
            };
            Ok(library.import_bytes_for_request(
                &ws,
                &data.filename,
                &bytes,
                metadata,
                Some(&request),
            )?)
        })
        .await?;
    drop(owner);
    imported(result)
}
#[derive(Deserialize)]
struct Search {
    q: String,
    limit: Option<usize>,
    source: Option<String>,
    #[serde(default)]
    diagnostics: bool,
}
async fn search(
    State(app): State<App>,
    h: HeaderMap,
    Path(ws): Path<String>,
    Query(query): Query<Search>,
) -> Reply {
    let library = bound(&app, &h, &ws)?;
    let report = app
        .blocking(move || Ok(library.search_report(&ws, &query.q, query.limit.unwrap_or(10))?))
        .await?;
    if query.diagnostics {
        payload(report)
    } else {
        payload(report.hits)
    }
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
struct NoteList {
    include_general: bool,
}

#[derive(serde::Serialize)]
struct NoteView {
    #[serde(flatten)]
    note: journal::Note,
    has_source: bool,
}

fn note_view(note: journal::Note) -> NoteView {
    NoteView {
        has_source: note.has_source,
        note,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoteSourceQuery {
    revision: u64,
    #[serde(default)]
    include_page: bool,
}

async fn note_source(
    State(app): State<App>,
    h: HeaderMap,
    Path((ws, id)): Path<(String, String)>,
    Query(query): Query<NoteSourceQuery>,
) -> Reply {
    let library = bound(&app, &h, &ws)?;
    app.blocking(move || {
        let snapshot = library.note_snapshot(&ws, &id, query.revision)?;
        if !query.include_page {
            return payload(snapshot.source);
        }
        // Return only reader metadata. Notes, tags and storage details are
        // not part of the page. Move the page buffer into the JSON response.
        let paper = snapshot.paper;
        let mut reply = json!({
            "source": snapshot.source,
            "paper": {
                "id": paper.id,
                "title": paper.title,
                "format": paper.format,
                "imported_at": paper.imported_at,
                "updated_at": paper.updated_at,
                "pages": paper.pages,
                "status": paper.status,
                "authors": paper.authors,
                "doi": paper.doi,
                "pmid": paper.pmid,
            },
        });
        reply["text"] = Value::String(snapshot.text);
        Ok(Json(reply))
    })
    .await
}

async fn notes(
    State(app): State<App>,
    h: HeaderMap,
    Path(ws): Path<String>,
    Query(query): Query<NoteList>,
) -> Reply {
    let items = bound(&app, &h, &ws)?.notes(&ws, query.include_general)?;
    payload(items.into_iter().map(note_view).collect::<Vec<_>>())
}
async fn export(
    State(app): State<App>,
    h: HeaderMap,
    Path(ws): Path<String>,
    Json(data): Json<NoteExport>,
) -> Reply {
    let notes = data.select(&bound(&app, &h, &ws)?, &ws)?;
    match data.format {
        NoteFormat::Json => payload(notes),
        NoteFormat::Markdown => payload(json!({
            "format":"md", "count":notes.len(), "content":NoteExport::markdown(&notes)
        })),
    }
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
    let library = bound(&app, &h, &ws)?;
    // A reader excerpt also verifies the archived paper, potentially 64 MiB.
    if body.source.is_none() {
        return payload(note_view(library.save_note(&ws, None, body)?));
    }
    payload(note_view(
        app.blocking(move || Ok(library.save_note(&ws, None, body)?))
            .await?,
    ))
}
async fn note(
    State(app): State<App>,
    h: HeaderMap,
    Path((ws, id)): Path<(String, String)>,
) -> Reply {
    payload(note_view(bound(&app, &h, &ws)?.note(&ws, &id)?))
}
async fn update_note(
    State(app): State<App>,
    h: HeaderMap,
    Path((ws, id)): Path<(String, String)>,
    Json(body): Json<NoteEdit>,
) -> Reply {
    payload(note_view(bound(&app, &h, &ws)?.save_note(
        &ws,
        Some(&id),
        body,
    )?))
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
    request_id: Option<String>,
    conversation: Option<Conversation>,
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
async fn chat(State(app): State<App>, h: HeaderMap, Json(data): Json<Chat>) -> Result<Response> {
    let instance = instance(&h)?.to_owned();
    let stream = wants_stream(&h, &data.request_id);
    let options = ask_options(
        &app,
        data.agent_mode.as_deref(),
        data.allow_remote,
        data.expected_revision,
        data.resume,
    )?;
    respond(stream, async move {
        let ws = &data.workspace_id;
        app.research
            .progress
            .track(data.request_id.as_deref(), ws, &instance, None, async {
                if let Some(conversation) = data.conversation {
                    let (answer, context) = app
                        .ask_conversation(ws, &instance, &data.message, options, conversation)
                        .await?;
                    return answer_payload(answer, Some(context));
                }
                let answer = app.ask(ws, &instance, &data.message, options).await?;
                answer_payload(answer, None)
            })
            .await
    })
    .await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProgressQuery {
    workspace_id: String,
    paper_id: Option<String>,
}

async fn progress(
    State(app): State<App>,
    h: HeaderMap,
    Path(id): Path<String>,
    Query(query): Query<ProgressQuery>,
) -> Reply {
    let ws = &query.workspace_id;
    let instance = instance(&h)?;
    app.library.for_workspace(ws, instance).workspace(ws)?;
    let phase = app
        .research
        .progress
        .read(&id, ws, instance, query.paper_id.as_deref())?;
    payload(json!({"status":"success","phase":phase}))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClearBranches {
    workspace_id: String,
    paper_id: Option<String>,
    cursors: Vec<String>,
}
async fn clear_branches(
    State(app): State<App>,
    h: HeaderMap,
    Json(data): Json<ClearBranches>,
) -> Reply {
    app.clear_branches(
        &data.workspace_id,
        instance(&h)?,
        data.paper_id.as_deref(),
        &data.cursors,
    )?;
    success()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ContextAction {
    workspace_id: String,
    request_id: Option<String>,
    paper_id: Option<String>,
    action: String,
    conversation: Conversation,
    agent_mode: Option<String>,
    expected_revision: Option<String>,
    #[serde(default)]
    allow_remote: bool,
}

async fn context(State(app): State<App>, h: HeaderMap, Json(data): Json<ContextAction>) -> Reply {
    let ws = &data.workspace_id;
    let instance = instance(&h)?;
    let paper = data.paper_id.as_deref();
    match data.action.as_str() {
        "clear" => {
            let cursor = data
                .conversation
                .cursor
                .as_deref()
                .ok_or(Error::ContextEmpty)?;
            app.clear_conversation(ws, instance, paper, cursor)?;
            payload(json!({"status":"success"}))
        }
        "compact" => {
            let options = ask_options(
                &app,
                data.agent_mode.as_deref(),
                data.allow_remote,
                data.expected_revision
                    .ok_or(Error::Invalid("请确认当前模型。"))?,
                false,
            )?;
            let context = app
                .research
                .progress
                .track(
                    data.request_id.as_deref(),
                    ws,
                    instance,
                    paper,
                    app.compact_conversation(ws, instance, paper, options, data.conversation),
                )
                .await?;
            payload(json!({"status":"success","context":context}))
        }
        _ => Err(Error::Invalid("请选择压缩或清空上下文。")),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReaderChat {
    message: String,
    request_id: Option<String>,
    conversation: Option<Conversation>,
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
) -> Result<Response> {
    let instance = instance(&h)?.to_owned();
    let stream = wants_stream(&h, &data.request_id);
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
    respond(stream, async move {
        let (answer, context) = app
            .research
            .progress
            .track(
                data.request_id.as_deref(),
                &ws,
                &instance,
                Some(&id),
                app.ask_paper(&ws, &instance, &id, question, options, data.conversation),
            )
            .await?;
        answer_payload(answer, context)
    })
    .await
}

const NDJSON: &str = "application/x-ndjson";

fn wants_stream(headers: &HeaderMap, request: &Option<String>) -> bool {
    request.is_some() && single(headers, "accept") == Some(NDJSON)
}

async fn respond(
    stream: bool,
    operation: impl Future<Output = Reply> + Send + 'static,
) -> Result<Response> {
    if !stream {
        return Ok(operation.await?.into_response());
    }

    let (work, mut phases) = stages::observe(operation);
    let mut work = Box::pin(work);
    let mut reviewed = None;
    // Poll only as the client consumes the response. With no producer task,
    // disconnects drop the provider future and slow readers cannot queue text.
    let events = futures_util::stream::poll_fn(move |cx| {
        if reviewed.is_none()
            && let Poll::Ready(result) = work.as_mut().poll(cx)
        {
            reviewed = Some(answer_frames(result));
        }
        let frame = if let Poll::Ready(Some(phase)) = phases.poll_recv(cx) {
            json!({"type":"phase","phase":phase})
        } else if let Some(frames) = &mut reviewed {
            let Some(frame) = frames.next() else {
                return Poll::Ready(None);
            };
            frame
        } else {
            return Poll::Pending;
        };
        Poll::Ready(Some(Ok::<_, Infallible>(Bytes::from(format!("{frame}\n")))))
    });
    Ok(([(header::CONTENT_TYPE, NDJSON)], Body::from_stream(events)).into_response())
}

// Only the finalized JSON response can produce text frames. Move its text
// out of both legacy aliases, then send sources and the cursor exactly once.
fn answer_frames(reply: Reply) -> impl Iterator<Item = Value> {
    let response = reply.and_then(|Json(mut result)| {
        let fields = result.as_object_mut().ok_or(Error::Internal)?;
        fields.remove("output");
        let Some(Value::String(text)) = fields.remove("text") else {
            return Err(Error::Internal);
        };
        Ok((text, json!({"type":"done","result":result})))
    });
    let (text, last) = response.unwrap_or_else(|error| {
        (
            String::new(),
            json!({"type":"error","error":{"code":error.code(),"message":error.to_string()}}),
        )
    });
    let mut offset = 0;
    std::iter::from_fn(move || {
        if offset == text.len() {
            return None;
        }
        let start = offset;
        offset = text.floor_char_boundary((offset + 256).min(text.len()));
        Some(json!({"type":"delta","text":&text[start..offset]}))
    })
    .chain([last])
}

fn answer_payload(answer: Answer, context: Option<Context>) -> Reply {
    let mut response = serde_json::to_value(&answer).map_err(|_| Error::Internal)?;
    response["status"] = json!("success");
    response["output"] = Value::String(answer.text);
    if let Some(context) = context {
        response["context"] = json!(context);
    }
    Ok(Json(response))
}
