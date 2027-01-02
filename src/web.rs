//! Embedded local application. No runtime directory is ever exposed as a
//! static-file root. Only the assets compiled into this binary can be served.
mod access;
mod appearance;
mod artifacts;
mod chat_archives;
mod collections;
mod frontend;
pub(crate) use frontend::embedded_inventory;
mod library;
mod records;
mod server;
mod studies;
mod system;
#[cfg(test)]
mod tests;
mod tools;
mod transport;

use server::Boundary;
pub use server::Server;

use crate::app::{App, Error, Result};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request, State},
    http::{HeaderMap, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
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
            | "bookmark_not_found"
            | "collection_not_found"
            | "chat_archive_not_found"
            | "note_not_found"
            | "record_not_found"
            | "page_not_found" => StatusCode::NOT_FOUND,
            "model_changed"
            | "context_expired"
            | "context_full"
            | "evidence_changed"
            | "workspace_changed"
            | "workspace_exists"
            | "collection_exists"
            | "collection_changed"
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
fn permitted(request: &Request, scope: &Boundary) -> bool {
    let h = request.headers();
    if !single(h, "host").is_some_and(|host| scope.allows_host(host)) {
        return false;
    }
    if h.contains_key("origin")
        && !single(h, "origin").is_some_and(|origin| scope.allows_origin(origin))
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
async fn boundary(State(scope): State<Boundary>, req: Request, next: Next) -> Response {
    let mut res = if !permitted(&req, &scope) {
        Error::Forbidden.into_response()
    } else if let Some(token) = &scope.token
        && !frontend::public_asset(req.method(), req.uri().path())
        && !token.accepts(req.headers())
    {
        let mut denied = error_response(
            StatusCode::UNAUTHORIZED,
            "access_required",
            "请使用有效的访问密钥登录。",
        );
        denied.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            axum::http::HeaderValue::from_static("Bearer realm=\"SuperMedicine\""),
        );
        denied
    } else {
        next.run(req).await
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
            "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self'; font-src 'self'; form-action 'none'; base-uri 'none'; frame-ancestors 'none'; object-src 'none'",
        ),
    ] {
        res.headers_mut()
            .insert(key, axum::http::HeaderValue::from_static(value));
    }
    res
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

#[cfg(test)]
fn routes(app: App, port: u16, control: Control, desktop: bool) -> Router {
    let local = Boundary::new((std::net::Ipv4Addr::LOCALHOST, port).into(), None).unwrap();
    application(app, local, control, desktop)
}

fn application(app: App, scope: Boundary, control: Control, desktop: bool) -> Router {
    let protected = scope.token.is_some();
    let api = Router::new()
        .merge(library::routes())
        .merge(collections::routes())
        .merge(chat_archives::routes())
        .merge(records::routes())
        .merge(studies::routes())
        .merge(artifacts::routes())
        .merge(tools::routes())
        .route("/health", get(health))
        .route(
            "/access",
            get(|| async { Json(json!({"authenticated": true})) }),
        )
        .route(
            "/status",
            get(move |State(app): State<App>| async move {
                let mut status = app.status()?;
                if protected {
                    if let Some(caps) = status["capabilities"].as_array_mut() {
                        caps.retain(|c| {
                            !matches!(
                                c.as_str(),
                                Some(
                                    "models" | "permissions" | "logs" | "diagnostics" | "adapters"
                                )
                            )
                        });
                    }
                    if let Some(obj) = status.as_object_mut() {
                        obj.remove("credential_storage");
                    }
                }
                payload(status)
            }),
        )
        .route("/analysis", post(system::analysis))
        .route("/figure", post(system::figure))
        .route("/standards", post(system::standards));
    // Local administration never becomes a remote endpoint, even with the
    // right token. Include the research routes above and no management API.
    let api = if protected {
        api
    } else {
        api.merge(system::routes())
            .route("/shutdown", post(shutdown))
    };
    let api = if desktop && !protected {
        api.merge(appearance::routes())
    } else {
        api
    };
    frontend::routes(desktop, control.0.is_some(), protected)
        .nest("/api/v1", api)
        .fallback(|| async { Error::Missing })
        .with_state(app)
        .layer(axum::Extension(control))
        .layer(middleware::from_fn_with_state(scope, boundary))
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
    let local = Boundary::new(listener.local_addr().map_err(|_| Error::Internal)?, None)?;
    axum::serve(listener, application(app, local, Control(None), true))
        .with_graceful_shutdown(stop)
        .await
        .map_err(|_| Error::Internal)
}

/// Start a local workbench for an existing loopback listener.
pub async fn serve_with_control(
    app: App,
    listener: TcpListener,
    allow_shutdown: bool,
    stop: impl std::future::Future<Output = ()> + Send + 'static,
) -> Result<()> {
    Server::local(listener, allow_shutdown)?
        .serve(app, stop)
        .await
}
