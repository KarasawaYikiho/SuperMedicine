//! Catalog adapters. Only registered, typed native functions may run.
use super::{App, HeaderMap, Json, Reply, Router, State, Value, library::bound, payload};
use crate::{external, tools};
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
) -> Reply {
    let lib = bound(&app, &headers, &ws)?;
    payload(
        app.blocking(move || {
            let params = crate::analysis::parameters(&id, params.get())?;
            tools::run(&lib, &ws, &lang, &id, params)
        })
        .await?,
    )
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

async fn preflight(
    State(app): State<App>,
    headers: HeaderMap,
    Path((ws, lang, id)): ToolPath,
    Json(request): Json<external::Invocation>,
) -> Reply {
    let mut scoped = app.clone();
    scoped.library = bound(&app, &headers, &ws)?;
    let mut plan = app
        .blocking(move || external::prepare(&scoped, &ws, &lang, &id, &request))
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
        assert_eq!(
            call("GET", "external-tools", Value::Null).await.1["tools"][0]["id"],
            "chart"
        );
        assert_eq!(
            call("GET", one, Value::Null).await.1["manifest"]["language"],
            "python"
        );
        let (code, result) = call("POST", check, json!({})).await;
        assert_eq!(code, 200);
        assert_eq!(result["dry_run"], true);
        assert_eq!(result["executed"], false);
        assert!(result.get("approval").is_none());
        for route in [
            "external-tools",
            "external-tools/import",
            "external-tools/inspect",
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
            assert!(call("POST", check, request).await.0 >= 400);
        }
        app.library.delete_workspace("local", "local").unwrap();
        app.library.create_workspace("local", None).unwrap();
        external::import(
            &app.library,
            "local",
            &folder,
            meta["digest"].as_str().unwrap(),
        )
        .unwrap();
        assert_eq!(call("GET", one, Value::Null).await.0, 409);
        assert_eq!(call("POST", check, json!({})).await.0, 409);
    }
}
