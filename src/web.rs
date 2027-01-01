//! Embedded local application. No runtime directory is ever exposed as a
//! static-file root. Only the assets compiled into this binary can be served.
mod appearance;
mod artifacts;
mod library;
mod records;
mod system;
#[cfg(test)]
mod tests;
mod tools;

use crate::app::{App, Error, Result};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::net::TcpListener;

type Reply = Result<Json<Value>>;
fn payload(value: impl Serialize) -> Reply {
    Ok(Json(
        serde_json::to_value(value).map_err(|_| Error::Internal)?,
    ))
}
fn success() -> Reply {
    payload(json!({"ok":true}))
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let status = match self.code() {
            "forbidden"
            | "remote_confirmation_required"
            | "permission_denied"
            | "read_only_provider" => StatusCode::FORBIDDEN,
            "not_found"
            | "workspace_not_found"
            | "paper_not_found"
            | "note_not_found"
            | "record_not_found"
            | "page_not_found" => StatusCode::NOT_FOUND,
            "model_changed"
            | "context_expired"
            | "context_full"
            | "evidence_changed"
            | "workspace_changed"
            | "workspace_exists"
            | "note_changed"
            | "record_changed"
            | "paper_changed"
            | "paper_identity_conflict"
            | "task_running" => StatusCode::CONFLICT,
            "busy" | "rate_limited" => StatusCode::TOO_MANY_REQUESTS,
            "harness_unavailable"
            | "library_unavailable"
            | "literature_unavailable"
            | "request_error" => StatusCode::SERVICE_UNAVAILABLE,
            "timeout" => StatusCode::GATEWAY_TIMEOUT,
            "internal_error" | "library_integrity" => StatusCode::INTERNAL_SERVER_ERROR,
            _ => StatusCode::UNPROCESSABLE_ENTITY,
        };
        error_response(status, self.code(), &self.to_string())
    }
}
fn error_response(status: StatusCode, code: &str, message: &str) -> Response {
    (
        status,
        Json(json!({"error":{"code":code,"message":message},"detail":message})),
    )
        .into_response()
}

fn single<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}
fn permitted(request: &Request, authority: &str) -> bool {
    let h = request.headers();
    if single(h, "host") != Some(authority) {
        return false;
    }
    if h.contains_key("origin")
        && single(h, "origin") != Some(format!("http://{authority}").as_str())
    {
        return false;
    }
    if h.contains_key("sec-fetch-site")
        && !matches!(single(h, "sec-fetch-site"), Some("none" | "same-origin"))
    {
        return false;
    }
    let read = matches!(*request.method(), Method::GET | Method::HEAD);
    // Reject cross-origin simple requests, including opaque origins and forms.
    // API reads can initiate network requests, so guard them as well.
    let api = request.uri().path().starts_with("/api/");
    if !read || api {
        return single(h, "x-supermedicine") == Some("1");
    }
    true
}
async fn boundary(State(authority): State<String>, req: Request, next: Next) -> Response {
    let mut res = if permitted(&req, &authority) {
        next.run(req).await
    } else {
        Error::Forbidden.into_response()
    };
    if (res.status().is_client_error() || res.status().is_server_error())
        && res
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            != Some("application/json")
    {
        // Extractor errors can include request contents (e.g. a provider key).
        res = error_response(
            res.status(),
            "invalid_request",
            match res.status().as_u16() {
                413 => "提交内容太大，请减小文件或数据量。",
                404 => "该接口不存在。",
                _ => "请求格式有误，请检查输入。",
            },
        );
    }
    for (key, value) in [
        ("cache-control", "no-store"),
        ("x-content-type-options", "nosniff"),
        ("referrer-policy", "no-referrer"),
        ("x-frame-options", "DENY"),
        (
            "content-security-policy",
            "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self'; font-src 'self'; form-action 'none'; base-uri 'none'; frame-ancestors 'none'; object-src 'none'",
        ),
    ] {
        res.headers_mut()
            .insert(key, axum::http::HeaderValue::from_static(value));
    }
    res
}

const FRONT: &str = include_str!("../core/web/frontend/index.html");
const STYLE: &str = include_str!("../core/web/frontend/style.css");
const JS: &str = include_str!("../core/web/frontend/app.js");
const STATS: &str = include_str!("web/statistics.html");
const STATS_JS: &str = include_str!("web/statistics.js");
const STATS_CSS: &str = include_str!("web/statistics.css");
fn asset(kind: &'static str, body: &'static str) -> Response {
    ([(header::CONTENT_TYPE, kind)], body).into_response()
}
#[derive(Clone)]
struct Control(Option<std::sync::Arc<tokio::sync::Notify>>);

async fn shutdown(axum::Extension(control): axum::Extension<Control>) -> Response {
    match control.0 {
        Some(stop) => {
            stop.notify_one();
            Json(json!({"status":"closing"})).into_response()
        }
        None => error_response(
            StatusCode::SERVICE_UNAVAILABLE,
            "shutdown_unavailable",
            "此服务由启动它的进程管理，请关闭桌面窗口或在终端按 Ctrl+C。",
        ),
    }
}

async fn health(State(app): State<App>) -> Reply {
    let services = app.clone();
    app.blocking(move || {
        services.library.health()?;
        services.research.health()?;
        Ok(())
    })
    .await?;
    payload(json!({"status":"ok"}))
}

#[cfg(test)]
fn router(app: App, port: u16) -> Router {
    routes(app, port, Control(None), false)
}

fn routes(app: App, port: u16, control: Control, desktop: bool) -> Router {
    let api = Router::new()
        .merge(library::routes())
        .merge(records::routes())
        .merge(artifacts::routes())
        .merge(system::routes())
        .merge(tools::routes())
        .route("/health", get(health))
        .route("/shutdown", post(shutdown))
        .route(
            "/status",
            get(|State(app): State<App>| async move { payload(app.status()?) }),
        )
        .route("/analysis", post(system::analysis))
        .route("/figure", post(system::figure))
        .route("/standards", post(system::standards));
    let api = if desktop {
        api.merge(appearance::routes())
    } else {
        api
    };
    let html = move |body: &str| {
        if desktop {
            body.replacen("<html ", "<html data-desktop=\"true\" ", 1)
        } else {
            body.to_owned()
        }
    };
    Router::new()
        .route(
            "/",
            get(move || async move {
                Html(html(FRONT).replacen("<html ", "<html data-runtime=\"rust\" ", 1))
            }),
        )
        .route(
            "/static/style.css",
            get(|| async { asset("text/css; charset=utf-8", STYLE) }),
        )
        .route(
            "/static/app.js",
            get(|| async { asset("text/javascript; charset=utf-8", JS) }),
        )
        .route(
            "/static/appearance.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_str!("../core/web/frontend/appearance.js"),
                )
            }),
        )
        .route(
            "/static/context.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_str!("../core/web/frontend/context.js"),
                )
            }),
        )
        .route(
            "/static/context.css",
            get(|| async {
                asset(
                    "text/css; charset=utf-8",
                    include_str!("../core/web/frontend/context.css"),
                )
            }),
        )
        .route("/statistics", get(move || async move { Html(html(STATS)) }))
        .route(
            "/static/reader.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_str!("../core/web/frontend/reader.js"),
                )
            }),
        )
        .route(
            "/static/reader.css",
            get(|| async {
                asset(
                    "text/css; charset=utf-8",
                    include_str!("../core/web/frontend/reader.css"),
                )
            }),
        )
        .route(
            "/static/record-templates.json",
            get(|| async { asset("application/json; charset=utf-8", crate::records::CATALOG) }),
        )
        .route(
            "/static/records.js",
            get(|| async {
                asset(
                    "text/javascript; charset=utf-8",
                    include_str!("../core/web/frontend/records.js"),
                )
            }),
        )
        .route(
            "/static/records.css",
            get(|| async {
                asset(
                    "text/css; charset=utf-8",
                    include_str!("../core/web/frontend/records.css"),
                )
            }),
        )
        .route(
            "/static/statistics.js",
            get(|| async { asset("text/javascript; charset=utf-8", STATS_JS) }),
        )
        .route(
            "/static/statistics.css",
            get(|| async { asset("text/css; charset=utf-8", STATS_CSS) }),
        )
        .nest("/api/v1", api)
        .fallback(|| async { Error::Missing })
        .with_state(app)
        .layer(axum::Extension(control))
        .layer(middleware::from_fn_with_state(
            format!("127.0.0.1:{port}"),
            boundary,
        ))
}

/// Bind first. The desktop window is created only after a real readiness probe.
pub async fn listen(port: u16) -> Result<TcpListener> {
    TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port))
        .await
        .map_err(|_| Error::Invalid("本机端口不可用，请使用其他端口。"))
}
pub async fn serve(
    app: App,
    listener: TcpListener,
    stop: impl std::future::Future<Output = ()> + Send + 'static,
) -> Result<()> {
    let port = listener.local_addr().map_err(|_| Error::Internal)?.port();
    axum::serve(listener, routes(app, port, Control(None), true))
        .with_graceful_shutdown(stop)
        .await
        .map_err(|_| Error::Internal)
}

/// Only the owning process can opt into API shutdown. A desktop window
/// always owns its server, even when another local process calls this route.
pub async fn serve_with_control(
    app: App,
    listener: TcpListener,
    allow_shutdown: bool,
    stop: impl std::future::Future<Output = ()> + Send + 'static,
) -> Result<()> {
    let port = listener.local_addr().map_err(|_| Error::Internal)?.port();
    let signal = std::sync::Arc::new(tokio::sync::Notify::new());
    let control = Control(allow_shutdown.then(|| signal.clone()));
    axum::serve(listener, routes(app, port, control, false))
        .with_graceful_shutdown(async move {
            tokio::select! {
                _ = stop => {}
                _ = signal.notified() => {}
            }
        })
        .await
        .map_err(|_| Error::Internal)
}
