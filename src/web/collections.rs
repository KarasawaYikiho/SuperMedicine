//! All collection requests require the selected workspace instance. Names
//! stay in request bodies, including when a client fetches a fresh export.
use super::{
    App, DefaultBodyLimit, HeaderMap, Json, Reply, Router, State, library::bound, payload, success,
};
use crate::library::CollectionInput;
use axum::{
    extract::Path,
    routing::{get, post},
};
use serde::Deserialize;

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route(
            "/workspaces/{ws}/collections",
            get(list).post(store).delete(remove),
        )
        .route("/workspaces/{ws}/collections/retrieve", post(retrieve))
        .route("/workspaces/{ws}/collections/export", post(retrieve))
        .layer(DefaultBodyLimit::max(512 * 1024))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lookup {
    key: String,
    id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Delete {
    key: String,
    confirm: String,
}

async fn list(State(app): State<App>, h: HeaderMap, Path(ws): Path<String>) -> Reply {
    let library = bound(&app, &h, &ws)?;
    payload(app.blocking(move || Ok(library.collections(&ws)?)).await?)
}

async fn store(
    State(app): State<App>,
    h: HeaderMap,
    Path(ws): Path<String>,
    Json(input): Json<CollectionInput>,
) -> Reply {
    let library = bound(&app, &h, &ws)?;
    payload(
        app.blocking(move || Ok(library.store_collection(&ws, &input)?))
            .await?,
    )
}

async fn retrieve(
    State(app): State<App>,
    h: HeaderMap,
    Path(ws): Path<String>,
    Json(input): Json<Lookup>,
) -> Reply {
    let library = bound(&app, &h, &ws)?;
    payload(
        app.blocking(move || Ok(library.retrieve_collection(&ws, &input.key, Some(&input.id))?))
            .await?,
    )
}

async fn remove(
    State(app): State<App>,
    h: HeaderMap,
    Path(ws): Path<String>,
    Json(input): Json<Delete>,
) -> Reply {
    let library = bound(&app, &h, &ws)?;
    app.blocking(move || Ok(library.delete_collection(&ws, &input.key, &input.confirm)?))
        .await?;
    success()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        body::{Body, to_bytes},
        http::Request,
    };
    use serde_json::{Value, json};
    use tower::ServiceExt;

    async fn request(
        router: &axum::Router,
        instance: &str,
        method: &str,
        route: &str,
        body: Value,
    ) -> (u16, Value) {
        let req = Request::builder()
            .method(method)
            .uri(format!("/api/v1/workspaces/demo/{route}"))
            .header("host", "127.0.0.1:8421")
            .header("x-supermedicine", "1")
            .header("x-workspace-instance", instance)
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = router.clone().oneshot(req).await.unwrap();
        let status = response.status().as_u16();
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap())
    }

    #[tokio::test]
    async fn browser_requires_workspace_and_revalidates_each_export() {
        let root = tempfile::tempdir().unwrap();
        let app = App::isolated(root.path()).unwrap();
        let lib = &app.library;
        let instance = lib.create_workspace("demo", None).unwrap().instance_id;
        let paper = lib
            .import_bytes("demo", "fixture.txt", b"syntheticmarker evidence")
            .unwrap()
            .paper;
        let router = crate::web::router(app.clone(), 8421);
        let (status, hits) = request(
            &router,
            &instance,
            "GET",
            "search?q=syntheticmarker",
            Value::Null,
        )
        .await;
        assert_eq!(status, 200);
        let input = json!({"key":"合成证据","data":hits});
        assert_eq!(
            request(&router, "", "POST", "collections", input.clone())
                .await
                .0,
            403
        );
        assert_eq!(
            request(&router, "old", "POST", "collections", input.clone())
                .await
                .0,
            409
        );
        let (status, saved) =
            request(&router, &instance, "POST", "collections", input.clone()).await;
        assert_eq!(status, 200);
        assert_eq!(
            request(&router, &instance, "POST", "collections", input)
                .await
                .0,
            409
        );
        let meta = request(&router, &instance, "GET", "collections", Value::Null)
            .await
            .1;
        assert_eq!(meta["items"][0]["papers"], 1);
        assert!(!meta.to_string().contains("syntheticmarker"));
        let key = json!({"key":saved["key"],"id":saved["id"]});
        let before = request(
            &router,
            &instance,
            "POST",
            "collections/export",
            key.clone(),
        )
        .await;
        assert_eq!(before.0, 200);
        let duplicate = lib
            .import_bytes("demo", "renamed.txt", b"syntheticmarker evidence")
            .unwrap();
        assert!(duplicate.duplicate);
        for route in ["collections/retrieve", "collections/export"] {
            let (status, found) = request(&router, &instance, "POST", route, key.clone()).await;
            assert_eq!(status, 200);
            assert_eq!(found, before.1);
            assert_eq!(found["data"][0]["text"], "syntheticmarker evidence");
        }
        lib.delete_paper("demo", &paper.id, &paper.id).unwrap();
        assert_eq!(
            request(
                &router,
                &instance,
                "POST",
                "collections/export",
                key.clone()
            )
            .await
            .0,
            409
        );
        lib.import_bytes("demo", "fixture.txt", b"different evidence")
            .unwrap();
        let replacement = lib
            .import_bytes("demo", "fixture.txt", b"syntheticmarker evidence")
            .unwrap();
        assert_eq!(replacement.paper.id, paper.id);
        assert!(!replacement.duplicate);
        let (status, changed) =
            request(&router, &instance, "POST", "collections/export", key).await;
        assert_eq!(status, 409);
        assert!(!changed.to_string().contains("syntheticmarker"));
        let removal = json!({"key":saved["key"],"confirm":saved["id"]});
        assert_eq!(
            request(&router, &instance, "DELETE", "collections", removal)
                .await
                .0,
            200
        );
        assert_eq!(lib.collections("demo").unwrap()["items"], json!([]));
    }
}
