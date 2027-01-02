//! Catalog adapters. Only registered, typed native functions may run.
use super::{App, HeaderMap, Json, Reply, Router, State, Value, library::bound, payload};
use crate::{analysis::numeric_json::MeasurementJson, external, tools};
use axum::{
    extract::{Path, Query},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::value::RawValue;

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/tools/scan", get(scan))
        .route("/workspaces/{ws}/tools", get(list).post(enable))
        .route("/workspaces/{ws}/tools/initialize", post(initialize))
        .route("/workspaces/{ws}/tools/state", get(states))
        .route("/workspaces/{ws}/tools/history", get(history))
        .route(
            "/workspaces/{ws}/tools/{language}/{id}/state",
            get(state).post(configure),
        )
        .route("/workspaces/{ws}/tools/{language}/{id}", get(show))
        .route(
            "/workspaces/{ws}/tools/{language}/{id}/prepare",
            post(prepare),
        )
        .route("/workspaces/{ws}/tools/{language}/{id}/run", post(run))
        // Only the local CLI may inspect a path, import, or execute user
        // code. Keep external snapshots entirely separate from native run.
        .route("/workspaces/{ws}/external-tools", get(imported))
        .route(
            "/workspaces/{ws}/external-tools/{language}/{id}",
            get(details),
        )
        .route(
            "/workspaces/{ws}/external-tools/{language}/{id}/prepare",
            post(preflight),
        )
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct History {
    id: Option<String>,
    limit: Option<usize>,
}

async fn states(State(app): State<App>, headers: HeaderMap, Path(ws): Path<String>) -> Reply {
    payload(tools::states(&bound(&app, &headers, &ws)?, &ws)?)
}

async fn state(
    State(app): State<App>,
    headers: HeaderMap,
    Path((ws, lang, id)): ToolPath,
) -> Reply {
    payload(tools::state(&bound(&app, &headers, &ws)?, &ws, &lang, &id)?)
}

async fn configure(
    State(app): State<App>,
    headers: HeaderMap,
    Path((ws, lang, id)): ToolPath,
    Json(change): Json<tools::Configuration>,
) -> Reply {
    let lib = bound(&app, &headers, &ws)?;
    payload(
        app.blocking(move || tools::configure(&lib, &ws, &lang, &id, change))
            .await?,
    )
}

async fn history(
    State(app): State<App>,
    headers: HeaderMap,
    Path(ws): Path<String>,
    Query(filter): Query<History>,
) -> Reply {
    payload(tools::history(
        &bound(&app, &headers, &ws)?,
        &ws,
        filter.id.as_deref(),
        filter.limit.unwrap_or(50),
    )?)
}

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
    Json(data): Json<Box<RawValue>>,
) -> Reply {
    let lib = bound(&app, &headers, &ws)?;
    payload(
        app.blocking(move || {
            let data = crate::analysis::parameters(&id, data.get())?;
            tools::prepare(&lib, &ws, &lang, &id, data)
        })
        .await?,
    )
}
async fn run(
    State(app): State<App>,
    headers: HeaderMap,
    Path((ws, lang, id)): ToolPath,
    Json(params): Json<Box<RawValue>>,
) -> super::Result<Json<MeasurementJson<Value>>> {
    let lib = bound(&app, &headers, &ws)?;
    let result = app
        .blocking(move || {
            let params = crate::analysis::parameters(&id, params.get())?;
            if params.get("expected_revision").is_some() {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Reviewed {
                    expected_revision: String,
                    parameters: Value,
                }
                let approved: Reviewed = serde_json::from_value(params)
                    .map_err(|_| crate::app::Error::Invalid("请重新检查工具参数和修订号。"))?;
                tools::run_checked(
                    &lib,
                    &ws,
                    &lang,
                    &id,
                    approved.parameters,
                    Some(&approved.expected_revision),
                )
            } else {
                tools::run(&lib, &ws, &lang, &id, params)
            }
        })
        .await?;
    Ok(Json(MeasurementJson::report(result)))
}
async fn monitor(State(app): State<App>, headers: HeaderMap, Path(ws): Path<String>) -> Reply {
    let workspace = bound(&app, &headers, &ws)?.workspace(&ws)?;
    payload(app.research.monitor(&workspace.instance_id)?)
}

async fn imported(State(app): State<App>, headers: HeaderMap, Path(ws): Path<String>) -> Reply {
    let lib = bound(&app, &headers, &ws)?;
    payload(app.blocking(move || external::list(&lib, &ws)).await?)
}

async fn details(
    State(app): State<App>,
    headers: HeaderMap,
    Path((ws, lang, id)): ToolPath,
) -> Reply {
    let lib = bound(&app, &headers, &ws)?;
    payload(
        app.blocking(move || external::show(&lib, &ws, &lang, &id))
            .await?,
    )
}

// The browser cannot omit either pin or supply execution fields. Keep the
// selection outside Invocation, which is also the local CLI approval input.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SelectedPreflight {
    digest: String,
    revision: String,
    request: external::Invocation,
}

async fn preflight(
    State(app): State<App>,
    headers: HeaderMap,
    Path((ws, lang, id)): ToolPath,
    Json(selected): Json<SelectedPreflight>,
) -> Reply {
    let mut scoped = app.clone();
    scoped.library = bound(&app, &headers, &ws)?;
    let mut plan = app
        .blocking(move || {
            external::prepare_selected(
                &scoped,
                &ws,
                &lang,
                &id,
                &selected.request,
                external::Expected {
                    digest: &selected.digest,
                    revision: &selected.revision,
                },
            )
        })
        .await?;
    // A browser preflight never grants a local execution receipt.
    let object = plan.as_object_mut().ok_or(super::Error::Internal)?;
    object.remove("approval");
    object.insert("executed".into(), Value::Bool(false));
    payload(plan)
}

#[cfg(test)]
mod external_routes {
    use super::*;
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use serde_json::json;
    use std::fs;
    use tower::ServiceExt;

    fn pin(v: &Value) -> external::Expected<'_> {
        external::Expected {
            digest: v["digest"].as_str().unwrap(),
            revision: v["revision"].as_str().unwrap(),
        }
    }

    #[tokio::test]
    async fn browser_can_only_inspect_imported_metadata_and_check_arguments() {
        let root = tempfile::tempdir().unwrap();
        let app = App::isolated(root.path()).unwrap();
        let ws = app.library.create_workspace("local", None).unwrap();
        let folder = root.path().join("fixture");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("tool.yaml"),"id: chart\nname: chart\nlanguage: python\ndescription: Draw a chart\nentrypoint: chart.py\nversion: '1.0'\ndependencies: []\ninputs: []\noutputs: []\n").unwrap();
        fs::write(
            folder.join("chart.py"),
            "raise RuntimeError('never publish this source')",
        )
        .unwrap();
        let meta = external::inspect(&folder).unwrap();
        external::import(
            &app.library,
            "local",
            &folder,
            meta["digest"].as_str().unwrap(),
        )
        .unwrap();
        let api = routes().with_state(app.clone());
        let call = async |method: &str, route: &str, data: Value| {
            let req = Request::builder()
                .method(method)
                .uri(format!("/workspaces/local/{route}"))
                .header("content-type", "application/json")
                .header("x-workspace-instance", &ws.instance_id)
                .body(Body::from(data.to_string()))
                .unwrap();
            let res = api.clone().oneshot(req).await.unwrap();
            let code = res.status().as_u16();
            let bytes = to_bytes(res.into_body(), 65536).await.unwrap();
            let value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            assert!(!value.to_string().contains("never publish this source"));
            (code, value)
        };
        let one = "external-tools/python/chart";
        let check = "external-tools/python/chart/prepare";
        let entry = &call("GET", "external-tools", Value::Null).await.1["tools"][0];
        assert_eq!(entry["id"], "chart");
        assert_eq!(entry["enabled"], true);
        let detail = call("GET", one, Value::Null).await.1;
        assert_eq!(detail["manifest"]["language"], "python");
        assert_eq!(detail["enabled"], true);
        assert_eq!(detail["revision"], entry["revision"]);
        let selected =
            |v: &Value| json!({"digest":v["digest"],"revision":v["revision"],"request":{}});
        let (code, result) = call("POST", check, selected(entry)).await;
        assert_eq!(code, 200);
        assert_eq!(result["dry_run"], true);
        assert_eq!(result["executed"], false);
        assert!(result.get("approval").is_none());
        assert_eq!(result["revision"], entry["revision"]);
        for bad in [
            json!({}),
            json!({"digest":entry["digest"],"request":{}}),
            json!({"revision":entry["revision"],"request":{}}),
            json!({"digest":entry["digest"],"revision":entry["revision"],"allow_user_code":true,"request":{}}),
        ] {
            assert!(call("POST", check, bad).await.0 >= 400);
        }
        for key in ["digest", "revision"] {
            let mut bad = selected(entry);
            bad[key] = json!("x".repeat(64));
            assert_eq!(call("POST", check, bad).await.0, 422);
        }
        for route in [
            "external-tools",
            "external-tools/import",
            "external-tools/inspect",
            "external-tools/python/chart/disable",
            "external-tools/python/chart/enable",
            "external-tools/python/chart/replace",
            "external-tools/python/chart/remove",
            "external-tools/python/chart/run",
            "tools/python/chart/run",
        ] {
            assert!(call("POST", route, json!({})).await.0 >= 400);
        }
        for request in [
            json!({"path":"file"}),
            json!({"allow_user_code":true}),
            json!({"program":"foo"}),
            json!({"approval":"foo"}),
            json!({"dry_run":false}),
        ] {
            let mut body = selected(entry);
            body["request"] = request;
            assert!(call("POST", check, body).await.0 >= 400);
        }
        let off = external::set_enabled(
            &app.library,
            "local",
            "python",
            "chart",
            external::Expected {
                digest: entry["digest"].as_str().unwrap(),
                revision: entry["revision"].as_str().unwrap(),
            },
            false,
        )
        .unwrap();
        let disabled = call("GET", one, Value::Null).await.1;
        assert_eq!(disabled["enabled"], false);
        assert_eq!(disabled["revision"], off["revision"]);
        assert_ne!(disabled["revision"], entry["revision"]);
        assert_eq!(
            call("GET", "external-tools", Value::Null).await.1["tools"][0]["enabled"],
            false
        );
        let (code, rejected) = call("POST", check, selected(entry)).await;
        assert_eq!(code, 422);
        assert_eq!(rejected["error"]["code"], "invalid_input");
        assert!(rejected["detail"].as_str().unwrap().contains("已停用"));
        assert!(rejected.get("approval").is_none());
        // A second client completed a full cycle after GET. Neither an old
        // revision with the same bytes nor an old digest with the new revision
        // can produce a prepared event for the replacement.
        let active =
            external::set_enabled(&app.library, "local", "python", "chart", pin(&off), true)
                .unwrap();
        assert_eq!(active["digest"], entry["digest"]);
        assert_eq!(call("POST", check, selected(entry)).await.0, 422);
        fs::write(folder.join("chart.py"), "# inert replacement\n").unwrap();
        let next = external::inspect(&folder).unwrap();
        let replacement = external::replace(
            &app.library,
            "local",
            "python",
            "chart",
            pin(&active),
            &folder,
            next["digest"].as_str().unwrap(),
        )
        .unwrap();
        assert_eq!(call("POST", check, selected(&active)).await.0, 422);
        let mut mixed = selected(&replacement);
        mixed["digest"] = active["digest"].clone();
        assert_eq!(call("POST", check, mixed).await.0, 422);
        let (code, current) = call("POST", check, selected(&replacement)).await;
        assert_eq!(code, 200);
        assert_eq!(current["revision"], replacement["revision"]);
        let audits = app.library.transaction(Some("local"), false, |tx| {
            Ok(tx.query_row("SELECT group_concat(revision) FROM (SELECT revision FROM external_tool_events WHERE event='prepared' ORDER BY seq)", [], |r| r.get::<_, String>(0))?)
        }).unwrap();
        assert_eq!(
            audits,
            format!(
                "{},{}",
                entry["revision"].as_str().unwrap(),
                replacement["revision"].as_str().unwrap()
            )
        );
        app.library.delete_workspace("local", "local").unwrap();
        app.library.create_workspace("local", None).unwrap();
        external::import(
            &app.library,
            "local",
            &folder,
            next["digest"].as_str().unwrap(),
        )
        .unwrap();
        assert_eq!(call("GET", one, Value::Null).await.0, 409);
        assert_eq!(call("POST", check, selected(&replacement)).await.0, 409);
    }
}
