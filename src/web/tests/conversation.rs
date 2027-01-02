use super::*;
use crate::research::ProviderEdit;
use axum::body::BodyDataStream;
use futures_util::StreamExt;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
use tokio::sync::{Notify, mpsc};

struct Client {
    app: App,
    server: Router,
    instance: String,
    paper: String,
    worker: tokio::task::JoinHandle<()>,
    received: mpsc::UnboundedReceiver<Value>,
    held: Arc<Notify>,
    _root: tempfile::TempDir,
}

impl Drop for Client {
    fn drop(&mut self) {
        self.worker.abort();
    }
}

impl Client {
    async fn new(replies: &[&str]) -> Self {
        let root = tempfile::tempdir().unwrap();
        let app = App::isolated(root.path()).unwrap();
        let instance = app.library.create_workspace("a", None).unwrap().instance_id;
        let paper = import(&app, "a", b"quartzprobe. Verified passage.");
        let server = router(app.clone(), 8421);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let replies = Arc::new(Mutex::new(
            replies
                .iter()
                .map(|s| s.to_string())
                .collect::<VecDeque<_>>(),
        ));
        let (tx, received) = mpsc::unbounded_channel();
        let held = Arc::new(Notify::new());
        let release = held.clone();
        let model = Router::new().route(
            "/v1/chat/completions",
            post(move |Json(data): Json<Value>| {
                let text = replies
                    .lock()
                    .unwrap()
                    .pop_front()
                    .expect("unexpected provider call");
                let release = release.clone();
                tx.send(data).unwrap();
                async move {
                    if text == "503" {
                        return (
                            StatusCode::SERVICE_UNAVAILABLE,
                            Json(json!({"message":"provider diagnostics"})),
                        );
                    }
                    if text == "hold" {
                        release.notified().await;
                    }
                    (
                        StatusCode::OK,
                        Json(json!({
                            "choices":[{"finish_reason":"stop", "message":{"content":text}}],
                            "usage":{"prompt_tokens":100,"completion_tokens":12}
                        })),
                    )
                }
            }),
        );
        let worker = tokio::spawn(async move { axum::serve(listener, model).await.unwrap() });
        app.research
            .save_provider(ProviderEdit {
                provider: "test".into(),
                model: "chat".into(),
                api_format: "openai".into(),
                base_url: url,
                ..Default::default()
            })
            .unwrap();
        Self {
            app,
            server,
            instance,
            paper,
            worker,
            received,
            held,
            _root: root,
        }
    }

    fn body(&self, message: &str, conversation: Value) -> Value {
        json!({"message":message, "workspace_id":"a", "expected_revision":self.app.research.status().revision,
            "agent_mode":"single","conversation":conversation})
    }

    fn action(&self, action: &str, cursor: &Value) -> Value {
        json!({"workspace_id":"a","action":action,"expected_revision":self.app.research.status().revision,
            "agent_mode":"single","conversation":{"cursor":cursor,"budget":1024}})
    }

    async fn post(&self, path: &str, data: Value, status: u16) -> Value {
        let (code, response) = send(&self.server, "POST", path, data, Some(&self.instance)).await;
        assert_eq!(code, status, "{response}");
        response
    }

    fn input(&mut self) -> Value {
        let message = self.received.try_recv().unwrap();
        serde_json::from_str(message["messages"][1]["content"].as_str().unwrap()).unwrap()
    }

    async fn next_call(&mut self) {
        tokio::time::timeout(std::time::Duration::from_secs(5), self.received.recv())
            .await
            .unwrap()
            .unwrap();
    }

    fn background(&self, path: &str, body: Value) -> tokio::task::JoinHandle<(u16, Value)> {
        let server = self.server.clone();
        let instance = self.instance.clone();
        let path = path.to_owned();
        tokio::spawn(async move { send(&server, "POST", &path, body, Some(&instance)).await })
    }

    async fn phase(&self, path: &str, phase: &str) {
        let (code, body) = send(&self.server, "GET", path, Value::Null, Some(&self.instance)).await;
        assert_eq!(code, 200);
        assert_eq!(body, json!({"status":"success","phase":phase}));
    }

    async fn negotiate(&self, path: &str, body: Value) -> Response {
        let request = HttpRequest::builder()
            .uri(format!("/api/v1{path}"))
            .method("POST")
            .header("host", "127.0.0.1:8421")
            .header("x-supermedicine", "1")
            .header("x-workspace-instance", &self.instance)
            .header("content-type", "application/json")
            .header("accept", "application/x-ndjson")
            .body(Body::from(body.to_string()))
            .unwrap();
        let response = self.server.clone().oneshot(request).await.unwrap();
        assert_eq!(response.headers()["cache-control"], "no-store");
        response
    }

    async fn stream(&self, path: &str, body: Value) -> BodyDataStream {
        let response = self.negotiate(path, body).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()["content-type"], "application/x-ndjson");
        response.into_body().into_data_stream()
    }

    async fn held_call(&mut self, stream: &mut BodyDataStream) {
        tokio::select! {
            event = stream.next() => panic!("unexpected pending output: {event:?}"),
            () = self.next_call() => (),
        }
    }
}

async fn frame(stream: &mut BodyDataStream) -> Value {
    let line = tokio::time::timeout(std::time::Duration::from_secs(5), stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(line.ends_with(b"\n"));
    serde_json::from_slice(&line).unwrap()
}

#[tokio::test]
async fn reader_stream_sends_only_phases_until_compaction_commits_then_lossless_frames() {
    let answer = format!("{}\n第二行 [1]", "摘录🙂".repeat(310));
    let mut client = Client::new(&[&answer, "hold"]).await;
    let id = uuid::Uuid::new_v4().to_string();
    let path = format!("/workspaces/a/papers/{}/ask", client.paper);
    let body = json!({"page":1,"message":"Explain","request_id":id,
        "expected_revision":client.app.research.status().revision,"conversation":{"budget":1024}});
    let mut stream = client.stream(&path, body).await;
    for phase in [
        "retrieving",
        "generating",
        "receiving",
        "reviewing",
        "compacting",
    ] {
        assert_eq!(
            frame(&mut stream).await,
            json!({"type":"phase","phase":phase})
        );
    }
    client.next_call().await;
    client.held_call(&mut stream).await;
    assert!(client.app.library.history("a").unwrap().is_empty());
    client.held.notify_one();
    let mut output = String::new();
    let mut parts = 0;
    let result = loop {
        let event = frame(&mut stream).await;
        if event["type"] == "done" {
            break event["result"].clone();
        }
        assert_eq!(event["type"], "delta");
        assert_eq!(event.as_object().unwrap().len(), 2);
        output.push_str(event["text"].as_str().unwrap());
        parts += 1;
    };
    assert!(parts > 1);
    assert_eq!(output, answer);
    assert!(stream.next().await.is_none());
    assert!(result.get("output").is_none() && result.get("text").is_none());
    assert_eq!(result["status"], "success");
    assert_eq!(result["context"]["method"], "model");
    assert_eq!(result["sources"][0]["paper_id"], client.paper);
    assert_eq!(result["citations"], json!([1]));
    assert_eq!(result["usage"]["input_tokens"], 100);
    assert_eq!(client.app.library.history("a").unwrap().len(), 1);
}

#[tokio::test]
async fn dropping_a_review_stream_cancels_the_call_and_clears_progress() {
    let mut client = Client::new(&["hold"]).await;
    let id = uuid::Uuid::new_v4().to_string();
    let url = format!("/chat/progress/{id}?workspace_id=a");
    let mut body = client.body("quartzprobe", json!({}));
    body["request_id"] = json!(id);
    body["agent_mode"] = json!("multi");
    let mut stream = client.stream("/chat", body).await;
    client.phase(&url, "idle").await;
    assert!(client.received.try_recv().is_err());
    for phase in ["retrieving", "reviewing"] {
        assert_eq!(
            frame(&mut stream).await,
            json!({"type":"phase","phase":phase})
        );
    }
    client.held_call(&mut stream).await;
    client.phase(&url, "reviewing").await;
    drop(stream);
    client.phase(&url, "idle").await;
    assert!(client.app.library.history("a").unwrap().is_empty());
    assert_eq!(
        client.app.research.runs(&client.instance, 1).unwrap()[0].status,
        "cancelled"
    );
}

#[tokio::test]
async fn http_disconnect_cancels_an_inflight_summary_before_publication() {
    use std::time::Duration;
    let answer = format!("{} [1]", "片".repeat(900));
    let mut client = Client::new(&[&answer, "hold"]).await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = router(client.app.clone(), address.port());
    let worker = tokio::spawn(async move { axum::serve(listener, server).await.unwrap() });
    let http = reqwest::Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let mut body = client.body("quartzprobe", json!({"budget":1024}));
    let id = uuid::Uuid::new_v4().to_string();
    body["request_id"] = json!(id);
    let mut response = http
        .post(format!("http://{address}/api/v1/chat"))
        .header("accept", "application/x-ndjson")
        .header("x-supermedicine", "1")
        .header("x-workspace-instance", &client.instance)
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    client.next_call().await;
    client.next_call().await;
    let mut wire = Vec::new();
    let expected = [
        "retrieving",
        "generating",
        "receiving",
        "reviewing",
        "compacting",
    ];
    while wire.iter().filter(|&&b| b == b'\n').count() < expected.len() {
        wire.extend_from_slice(&response.chunk().await.unwrap().unwrap());
    }
    let events = std::str::from_utf8(&wire)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        events,
        expected.map(|phase| json!({"type":"phase","phase":phase}))
    );
    drop(response);
    drop(http);
    tokio::time::timeout(Duration::from_secs(5), async {
        while !client
            .app
            .research
            .runs(&client.instance, 10)
            .unwrap()
            .iter()
            .any(|r| r.status == "cancelled")
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    client
        .phase(&format!("/chat/progress/{id}?workspace_id=a"), "idle")
        .await;
    assert!(client.app.library.history("a").unwrap().is_empty());
    worker.abort();
}

#[tokio::test]
async fn streamed_failures_are_terminal_and_never_expose_a_draft_or_provider_body() {
    let client = Client::new(&[
        "discarded draft [1] [98]",
        "<think>discarded private text</think> [1]",
        "503",
    ])
    .await;
    let mut body = client.body("quartzprobe", json!({}));
    for expected in ["invalid_citation", "incomplete_response", "request_error"] {
        body["request_id"] = json!(uuid::Uuid::new_v4().to_string());
        let mut stream = client.stream("/chat", body.clone()).await;
        for phase in ["retrieving", "generating"] {
            assert_eq!(
                frame(&mut stream).await,
                json!({"type":"phase","phase":phase})
            );
        }
        if expected != "request_error" {
            assert_eq!(
                frame(&mut stream).await,
                json!({"type":"phase","phase":"receiving"})
            );
        }
        if expected == "invalid_citation" {
            assert_eq!(
                frame(&mut stream).await,
                json!({"type":"phase","phase":"reviewing"})
            );
        }
        let failure = frame(&mut stream).await;
        assert_eq!(failure["type"], "error");
        assert_eq!(failure["error"]["code"], expected);
        for forbidden in [
            "discarded",
            "provider diagnostics",
            "quartzprobe",
            "context",
            "sources",
        ] {
            assert!(!failure.to_string().contains(forbidden));
        }
        assert!(stream.next().await.is_none());
    }
    assert!(client.app.library.history("a").unwrap().is_empty());
}

#[tokio::test]
async fn stream_negotiation_preserves_json_for_legacy_calls_and_extractor_errors() {
    let client = Client::new(&["Accepted [1]"]).await;
    let body = client.body("quartzprobe", json!({}));
    let response = client.negotiate("/chat", body).await;
    assert_eq!(response.headers()["content-type"], "application/json");
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    let payload: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(payload["text"], "Accepted [1]");
    assert_eq!(payload["output"], payload["text"]);
    let response = client.negotiate("/chat", json!({"request_id":1})).await;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(response.headers()["content-type"], "application/json");
}

#[tokio::test]
async fn progress_is_scoped_to_a_live_request_and_clears_after_failure_or_cancellation() {
    let mut client = Client::new(&["hold", "hold"]).await;
    let request = uuid::Uuid::new_v4().to_string();
    let url = format!("/chat/progress/{request}?workspace_id=a");
    let mut body = client.body("quartzprobe", json!({}));
    body["request_id"] = json!("invalid");
    client.post("/chat", body.clone(), 422).await;
    body["request_id"] = json!(request);
    let pending = client.background("/chat", body.clone());
    client.next_call().await;
    client.phase(&url, "generating").await;
    client
        .phase(&format!("{url}&paper_id={}", client.paper), "idle")
        .await;
    assert_eq!(
        send(&client.server, "GET", &url, Value::Null, None).await.0,
        403
    );
    assert_eq!(
        send(&client.server, "GET", &url, Value::Null, Some("other"))
            .await
            .0,
        409
    );
    let duplicate = client.post("/chat", body.clone(), 409).await;
    assert_eq!(duplicate["error"]["code"], "task_running");
    client.held.notify_one();
    let (status, response) = pending.await.unwrap();
    assert_eq!(status, 422);
    assert_eq!(response["error"]["code"], "invalid_citation");
    client.phase(&url, "idle").await;
    body["agent_mode"] = json!("multi");
    let pending = client.background("/chat", body);
    client.next_call().await;
    client.phase(&url, "reviewing").await;
    pending.abort();
    assert!(pending.await.unwrap_err().is_cancelled());
    client.phase(&url, "idle").await;
}

#[tokio::test]
async fn reader_reports_automatic_compaction_without_returning_pending_text() {
    let large = format!("{} [1]", "文".repeat(900));
    let mut client = Client::new(&[&large, "hold"]).await;
    let request = uuid::Uuid::new_v4().to_string();
    let body = json!({"page":1, "message":"Explain", "request_id":request,
        "expected_revision":client.app.research.status().revision, "conversation":{"budget":1024}});
    let path = format!("/workspaces/a/papers/{}/ask", client.paper);
    let pending = client.background(&path, body);
    client.next_call().await;
    client.next_call().await;
    let url = format!("/chat/progress/{request}?workspace_id=a");
    let scoped = format!("{url}&paper_id={}", client.paper);
    client.phase(&url, "idle").await;
    client.phase(&scoped, "compacting").await;
    assert!(client.app.library.history("a").unwrap().is_empty());
    client.held.notify_one();
    let (status, response) = pending.await.unwrap();
    assert_eq!(status, 200);
    assert_eq!(response["context"]["method"], "model");
    assert_eq!(client.app.library.history("a").unwrap().len(), 1);
    client.phase(&scoped, "idle").await;
}

#[tokio::test]
async fn cancelled_or_superseded_automatic_summaries_leave_no_answer_in_history() {
    let large = format!("{} [1]", "文".repeat(900));
    for cancel in [true, false] {
        let mut client = Client::new(&[&large, "hold"]).await;
        let body = client.body("quartzprobe", json!({"budget":1024}));
        let pending = client.background("/chat", body);
        client.next_call().await;
        client.next_call().await;
        assert!(client.app.library.history("a").unwrap().is_empty());
        if cancel {
            pending.abort();
            assert!(pending.await.unwrap_err().is_cancelled());
        } else {
            let status = client.app.research.status();
            client
                .app
                .research
                .save_provider(ProviderEdit {
                    provider: status.provider,
                    model: "new-model".into(),
                    api_format: status.api_format,
                    base_url: status.base_url,
                    ..Default::default()
                })
                .unwrap();
            client.held.notify_one();
            let (status, response) = pending.await.unwrap();
            assert_eq!(status, 409);
            assert_eq!(response["error"]["code"], "model_changed");
            assert!(response.get("context").is_none());
        }
        assert!(client.app.library.history("a").unwrap().is_empty());
    }
}

fn import(app: &App, workspace: &str, content: &[u8]) -> String {
    app.library
        .import_bytes_with_metadata(workspace, "test.txt", content, Default::default())
        .unwrap()
        .paper
        .id
}

#[tokio::test]
async fn follow_up_retrieves_current_evidence_and_rejects_stale_sources() {
    let mut client = Client::new(&["First answer [1]", "Follow-up [1]", "Other answer [1]"]).await;
    let first = client
        .post("/chat", client.body("quartzprobe", json!({})), 200)
        .await;
    let context = &first["context"];
    assert_eq!(context["budget"], 4096);
    assert_eq!(context["turns"], 1);
    assert_eq!(context["used"], 15);
    assert_eq!(context["method"], "none");
    assert!(client.input().get("prior_context").is_none());
    let branch = json!({"cursor":context["cursor"]});
    let unknown = client
        .post("/chat", client.body("unrelated", branch.clone()), 422)
        .await;
    assert_eq!(unknown["error"]["code"], "insufficient_evidence");
    let other = import(
        &client.app,
        "a",
        b"quartzprobe. quartzprobe. secondsubject.",
    );
    // Literal matches for this follow-up and enough high-ranked papers to
    // crowd the first one out of a global top six must not change its topic.
    for index in 0..7 {
        let noise = format!("为什么 quartzprobe quartzprobe quartzprobe {index}");
        import(&client.app, "a", noise.as_bytes());
    }
    let second = client
        .post("/chat", client.body("为什么？", branch.clone()), 200)
        .await;
    assert_eq!(second["context"]["turns"], 2);
    assert_ne!(context["cursor"], second["context"]["cursor"]);
    assert_eq!(second["sources"].as_array().unwrap().len(), 1);
    assert_eq!(second["sources"][0]["paper_id"], client.paper);
    let payload = client.input();
    assert_eq!(payload["question"], "为什么？");
    assert_eq!(
        payload["prior_context"]["turns"][0],
        json!({"user":"quartzprobe","assistant":"First answer [1]"})
    );
    assert_eq!(
        payload["passages"],
        json!([{"source":1,"text":"quartzprobe. Verified passage."}])
    );
    let alternate = client
        .post("/chat", client.body("secondsubject", branch.clone()), 200)
        .await;
    assert_eq!(alternate["sources"][0]["paper_id"], other);
    let alternate_input = client.input();
    assert_eq!(
        alternate_input["prior_context"]["turns"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(
        !alternate_input["passages"]
            .to_string()
            .contains("Verified passage")
    );
    let b = client.app.library.create_workspace("b", None).unwrap();
    let mut wrong = client.body("quartzprobe", branch.clone());
    wrong["workspace_id"] = json!("b");
    let (status, denied) = send(&client.server, "POST", "/chat", wrong, Some(&b.instance_id)).await;
    assert_eq!(status, 409);
    assert_eq!(denied["error"]["code"], "context_expired");
    client
        .app
        .library
        .delete_paper("a", &client.paper, &client.paper)
        .unwrap();
    let stale = client
        .post("/chat", client.body("secondsubject", branch.clone()), 409)
        .await;
    assert_eq!(stale["error"]["code"], "context_expired");
    assert_eq!(
        import(&client.app, "a", b"quartzprobe. Verified passage."),
        client.paper
    );
    client
        .post("/chat", client.body("为什么", branch), 409)
        .await;
    client
        .post(
            "/chat/context",
            client.action("compact", &alternate["context"]["cursor"]),
            409,
        )
        .await;
    assert!(client.received.try_recv().is_err());
}

#[tokio::test]
async fn rolling_compression_retains_whole_turns_and_never_promotes_summaries_to_sources() {
    let large = format!("{} [1]", "文".repeat(784));
    let mut client = Client::new(&[
        &large,
        "Second [1]",
        "Third [1]",
        "first memory",
        "rolling memory",
        "Fourth [1]",
    ])
    .await;
    let mut conversation = json!({"budget":1024});
    for (i, suffix) in ["one", "two", "three"].iter().enumerate() {
        let message = format!("quartzprobe {suffix}");
        let reply = client
            .post("/chat", client.body(&message, conversation.clone()), 200)
            .await;
        assert_eq!(client.input()["question"], message);
        let state = &reply["context"];
        assert_eq!(state["turns"], i + 1);
        if i < 2 {
            assert_eq!(state["method"], "none");
        } else {
            assert_eq!(state["compacted"], 1);
            assert_eq!(state["retained"], 2);
            assert_eq!(state["summary"], "first memory");
            assert_eq!(state["method"], "model");
            assert!(state["used"].as_u64().unwrap() < 512);
        }
        conversation["cursor"] = state["cursor"].clone();
    }
    let compact = client.received.try_recv().unwrap();
    assert_eq!(compact["max_tokens"], 256);
    let input: Value =
        serde_json::from_str(compact["messages"][1]["content"].as_str().unwrap()).unwrap();
    assert_eq!(
        input,
        json!({"summary":"","turns":[{"user":"quartzprobe one","assistant":large}]})
    );
    let manual = client
        .post(
            "/chat/context",
            client.action("compact", &conversation["cursor"]),
            200,
        )
        .await;
    assert_eq!(manual["context"]["summary"], "rolling memory");
    assert_eq!(manual["context"]["compacted"], 2);
    assert_eq!(manual["context"]["retained"], 1);
    let input = client.input();
    assert_eq!(input["summary"], "first memory");
    assert_eq!(
        input["turns"],
        json!([{"user":"quartzprobe two","assistant":"Second [1]"}])
    );
    conversation["cursor"] = manual["context"]["cursor"].clone();
    let last = client
        .post("/chat", client.body("quartzprobe four", conversation), 200)
        .await;
    assert_eq!(last["context"]["turns"], 4);
    assert_eq!(last["context"]["summary"], "rolling memory");
    let input = client.input();
    assert_eq!(input["prior_context"]["summary"], "rolling memory");
    assert_eq!(
        input["prior_context"]["turns"][0]["user"],
        "quartzprobe three"
    );
    assert_eq!(
        input["passages"],
        json!([{"source":1,"text":"quartzprobe. Verified passage."}])
    );
    let runs = client.app.research.runs(&client.instance, 100).unwrap();
    assert_eq!(runs.len(), 6);
    assert!(
        runs.iter()
            .all(|r| r.state == "completed" && r.usage.input_tokens == 100)
    );
    let report = client.app.research.monitor(&client.instance).unwrap();
    assert_eq!(report["checkpoints"]["runs"], 6);
    let history = client.app.library.history("a").unwrap();
    assert_eq!(history.len(), 4);
    let log = json!([runs, report, history]).to_string();
    for text in [
        "quartzprobe",
        "rolling memory",
        "Second [1]",
        "first memory",
    ] {
        assert!(!log.contains(text));
    }
}

#[tokio::test]
async fn reducing_the_budget_cannot_bill_for_a_second_summary_or_lose_the_original_turns() {
    let large = format!("{} [1]", "长".repeat(1500));
    let mut client = Client::new(&[&large, &large, "one memory"]).await;
    let original = client
        .post("/chat", client.body("quartzprobe", json!({})), 200)
        .await;
    let reduced = json!({"cursor":original["context"]["cursor"],"budget":1024});
    let result = client
        .post("/chat", client.body("why?", reduced), 200)
        .await;
    assert_eq!(result["context"]["compacted"], 2);
    assert_eq!(result["context"]["summary"], "one memory");
    client.input();
    let follow_up = client.input();
    assert_eq!(follow_up["question"], "why?");
    assert!(
        follow_up["prior_context"]["summary"]
            .as_str()
            .unwrap()
            .chars()
            .count()
            < 300
    );
    let summary = client.input();
    assert_eq!(summary["turns"].as_array().unwrap().len(), 2);
    assert_eq!(summary["turns"][0]["assistant"], large);
    assert_eq!(summary["turns"][1]["assistant"], large);
    assert!(client.received.try_recv().is_err());
    assert_eq!(
        client
            .app
            .research
            .runs(&client.instance, 100)
            .unwrap()
            .len(),
        3
    );
}

#[tokio::test]
async fn each_review_role_sees_history_separated_from_new_passages() {
    let mut client = Client::new(&[
        "Prior answer [1]",
        r#"[{"source":1,"quote":"Verified passage."}]"#,
        r#"{"approved":true,"selected":[1]}"#,
        "Reviewed answer [1]",
    ])
    .await;
    let prior = client
        .post("/chat", client.body("quartzprobe", json!({})), 200)
        .await;
    let mut reviewed = client.body("Why?", json!({"cursor":prior["context"]["cursor"]}));
    reviewed["agent_mode"] = json!("multi");
    let result = client.post("/chat", reviewed, 200).await;
    assert_eq!(result["roles"], json!(["delta", "alpha", "beta", "gamma"]));
    client.input();
    for kind in ["passages", "excerpts", "passages"] {
        let input = client.input();
        assert_eq!(input["question"], "Why?");
        assert_eq!(
            input["prior_context"]["turns"][0]["assistant"],
            "Prior answer [1]"
        );
        assert!(!input[kind].to_string().contains("Prior answer"));
        assert!(
            input[kind][0]["text"]
                .as_str()
                .unwrap()
                .contains("Verified passage.")
        );
    }
    assert!(client.received.try_recv().is_err());
}

#[tokio::test]
async fn full_manual_context_can_compact_locally_and_rejects_unsafe_provider_text() {
    let large = format!("{} [1]", "答案".repeat(800));
    let mut client = Client::new(&[&large, "503", "api_key=unsafe-provider-text"]).await;
    let original = client
        .post(
            "/chat",
            client.body("quartzprobe", json!({"budget":1024,"auto":false})),
            200,
        )
        .await;
    let ctx = &original["context"];
    assert!(ctx["used"].as_u64().unwrap() > 1024);
    assert_eq!(ctx["method"], "none");
    let full = json!({"cursor":ctx["cursor"],"budget":1024,"auto":false});
    let blocked = client
        .post("/chat", client.body("quartzprobe", full), 409)
        .await;
    assert_eq!(blocked["error"]["code"], "context_full");
    let action = client.action("compact", &ctx["cursor"]);
    for _ in 0..2 {
        let result = client.post("/chat/context", action.clone(), 200).await;
        let state = &result["context"];
        assert_eq!(state["method"], "local");
        assert_eq!(state["retained"], 0);
        assert_eq!(state["compacted"], 1);
        assert!(state["used"].as_u64().unwrap() <= 260);
        assert!(state["summary"].as_str().unwrap().contains("quartzprobe"));
        assert!(!state.to_string().contains("provider"));
        let err = client
            .post(
                "/chat/context",
                client.action("compact", &state["cursor"]),
                422,
            )
            .await;
        assert_eq!(err["error"]["code"], "context_empty");
    }
    assert_eq!(client.received.len(), 3);
    assert_eq!(
        client.app.research.monitor(&client.instance).unwrap()["checkpoints"]["runs"],
        3
    );
    client.received.close();
}

#[tokio::test]
async fn reduced_budget_can_shorten_a_full_summary_once_then_continue_without_auto() {
    let large = format!("{} [1]", "答案".repeat(1750));
    let summary = "要点".repeat(512);
    let mut client = Client::new(&[&large, &summary, "Follow up [1]"]).await;
    let first = client
        .post("/chat", client.body("quartzprobe", json!({})), 200)
        .await;
    let old = &first["context"];
    assert_eq!(old["retained"], 0);
    assert_eq!(old["used"], 1028);
    let mut reduced = json!({"cursor":old["cursor"],"budget":1024,"auto":false});
    let blocked = client
        .post("/chat", client.body("why?", reduced.clone()), 409)
        .await;
    assert_eq!(blocked["error"]["code"], "context_full");
    let action = client.action("compact", &old["cursor"]);
    let result = client.post("/chat/context", action, 200).await;
    let state = &result["context"];
    assert_eq!(state["method"], "local");
    assert_eq!(state["used"], 260);
    assert_eq!(state["turns"], old["turns"]);
    assert_eq!(state["compacted"], old["compacted"]);
    assert_eq!(state["retained"], 0);
    assert_ne!(state["cursor"], old["cursor"]);
    assert!(state["summary"].as_str().unwrap().ends_with('…'));
    let again = client
        .post(
            "/chat/context",
            client.action("compact", &state["cursor"]),
            422,
        )
        .await;
    assert_eq!(again["error"]["code"], "context_empty");
    assert_eq!(client.received.len(), 2);
    reduced["cursor"] = state["cursor"].clone();
    let continued = client
        .post("/chat", client.body("why?", reduced), 200)
        .await;
    assert_eq!(continued["context"]["turns"], 2);
    client.input();
    client.input();
    assert_eq!(client.input()["prior_context"]["summary"], state["summary"]);
    assert!(client.received.try_recv().is_err());
}

#[tokio::test]
async fn legacy_reader_receipts_expire_on_model_edit_paper_edit_or_reimport() {
    for change in ["model", "metadata", "reimport"] {
        let mut client = Client::new(&["Initial [1]"]).await;
        let path = format!("/workspaces/a/papers/{}/ask", client.paper);
        let revision = client.app.research.status().revision;
        let answer = client
            .post(
                &path,
                json!({"page":1,"message":"Explain","expected_revision":revision}),
                200,
            )
            .await;
        client.input();
        let library = &client.app.library;
        let paper = library.paper("a", &client.paper).unwrap();
        match change {
            "model" => {
                client
                    .app
                    .research
                    .save_provider(ProviderEdit {
                        provider: "test".into(),
                        model: "replacement".into(),
                        api_format: "openai".into(),
                        base_url: client.app.research.status().base_url,
                        ..Default::default()
                    })
                    .unwrap();
                assert_ne!(revision, client.app.research.status().revision);
            }
            "metadata" => {
                let updated = library
                    .update_paper(
                        "a",
                        &paper.id,
                        &paper.updated_at,
                        crate::library::Metadata {
                            notes: Some("New notes".into()),
                            ..Default::default()
                        },
                    )
                    .unwrap();
                assert_eq!(updated.imported_at, paper.imported_at);
                assert_ne!(updated.updated_at, paper.updated_at);
            }
            _ => {
                library.delete_paper("a", &paper.id, &paper.id).unwrap();
                let id = import(&client.app, "a", b"quartzprobe. Verified passage.");
                assert_eq!(id, paper.id);
                assert_ne!(
                    library.paper("a", &id).unwrap().imported_at,
                    paper.imported_at
                );
            }
        }
        let request = json!({"page":1,"message":"Why?","expected_revision":client.app.research.status().revision,"history":[
            {"role":"user","content":"Explain"},{"role":"assistant","content":answer["output"]}]});
        if change == "model" {
            let mut stale = request.clone();
            stale["expected_revision"] = json!(revision);
            let conflict = client.post(&path, stale, 409).await;
            assert_eq!(conflict["error"]["code"], "model_changed");
        }
        let error = client.post(&path, request, 422).await;
        assert_eq!(error["error"]["code"], "reader_history_expired", "{change}");
        assert!(client.received.try_recv().is_err());
    }
}

#[tokio::test]
async fn legacy_reader_rechecks_the_import_while_a_follow_up_is_in_flight() {
    let mut client = Client::new(&["Initial [1]", "hold"]).await;
    let path = format!("/workspaces/a/papers/{}/ask", client.paper);
    let revision = client.app.research.status().revision;
    let first = client
        .post(
            &path,
            json!({"page":1,"message":"Explain","expected_revision":revision}),
            200,
        )
        .await;
    client.input();
    let request = json!({"page":1,"message":"Why?","expected_revision":revision,"history":[
        {"role":"user","content":"Explain"},{"role":"assistant","content":first["output"]}]});
    let pending = client.background(&path, request);
    client.next_call().await;
    client
        .app
        .library
        .delete_paper("a", &client.paper, &client.paper)
        .unwrap();
    assert_eq!(
        import(&client.app, "a", b"quartzprobe. Verified passage."),
        client.paper
    );
    let before = client.app.library.history("a").unwrap().len();
    client.held.notify_one();
    let (status, error) = pending.await.unwrap();
    assert_eq!(status, 409);
    assert_eq!(error["error"]["code"], "evidence_changed");
    assert_eq!(client.app.library.history("a").unwrap().len(), before);
}

#[tokio::test]
async fn reader_retries_without_a_parent_stay_bound_to_the_open_import() {
    let mut client = Client::new(&["Before [1]", "After [1]"]).await;
    let path = format!("/workspaces/a/papers/{}/ask", client.paper);
    let library = &client.app.library;
    let before = library.paper("a", &client.paper).unwrap().imported_at;
    let mut retry = json!({"message":"Explain","page":1,"selection":"Verified passage",
        "expected_revision":client.app.research.status().revision,
        "conversation":{"cursor":null,"imported_at":before}});
    client.post(&path, retry.clone(), 200).await;
    library
        .delete_paper("a", &client.paper, &client.paper)
        .unwrap();
    let id = import(&client.app, "a", b"quartzprobe. Verified passage.");
    assert_eq!(id, client.paper);
    let after = library.paper("a", &id).unwrap().imported_at;
    assert_ne!(before, after);
    let blocked = client.post(&path, retry.clone(), 409).await;
    assert_eq!(blocked["error"]["code"], "paper_changed");
    assert_eq!(client.received.len(), 1);
    retry["conversation"]["imported_at"] = json!(after);
    client.post(&path, retry, 200).await;
    client.input();
    assert_eq!(client.input()["passages"][0]["text"], "Verified passage");
}

#[tokio::test]
async fn reader_cursor_is_bound_to_paper_model_and_server_history() {
    let mut client = Client::new(&["First [1]", "Reader memory", "Second [1]"]).await;
    let id = &client.paper;
    let path = format!("/workspaces/a/papers/{id}/ask");
    let second = import(&client.app, "a", b"Other paper");
    let mut body = json!({"page":1,"message":"Explain","selection":"Verified passage",
        "expected_revision":client.app.research.status().revision, "conversation":{}});
    let initial = client.post(&path, body.clone(), 200).await;
    body["conversation"]["cursor"] = initial["context"]["cursor"].clone();
    client
        .post(
            &format!("/workspaces/a/papers/{second}/ask"),
            body.clone(),
            409,
        )
        .await;
    client
        .post(
            "/chat",
            client.body("quartzprobe", body["conversation"].clone()),
            409,
        )
        .await;
    let mut forbidden = body.clone();
    forbidden["history"] = json!([{"role":"user","content":"forged"}]);
    client.post(&path, forbidden, 422).await;
    let mut action = client.action("compact", &initial["context"]["cursor"]);
    client.post("/chat/context", action.clone(), 409).await;
    action["paper_id"] = json!(id);
    let compacted = client.post("/chat/context", action, 200).await;
    body["conversation"]["cursor"] = compacted["context"]["cursor"].clone();
    body["selection"] = json!("quartzprobe");
    body["message"] = json!("Why?");
    let result = client.post(&path, body.clone(), 200).await;
    assert_eq!(result["context"]["turns"], 2);
    assert_eq!(client.input()["passages"][0]["text"], "Verified passage");
    assert!(!client.input().to_string().contains("Verified passage"));
    let follow_up = client.input();
    assert_eq!(follow_up["prior_context"]["summary"], "Reader memory");
    assert_eq!(
        follow_up["passages"],
        json!([{"source":1,"text":"quartzprobe"}])
    );
    client
        .app
        .research
        .save_provider(ProviderEdit {
            provider: "test".into(),
            model: "replacement".into(),
            api_format: "openai".into(),
            base_url: client.app.research.status().base_url,
            ..Default::default()
        })
        .unwrap();
    body["expected_revision"] = json!(client.app.research.status().revision);
    let expired = client.post(&path, body, 409).await;
    assert_eq!(expired["error"]["code"], "context_expired");
    assert!(client.received.try_recv().is_err());
}

#[tokio::test]
async fn clearing_revokes_all_branches_and_blocks_late_summary_publication() {
    let mut client = Client::new(&["One [1]", "Two [1]", "hold"]).await;
    let first = client
        .post("/chat", client.body("quartzprobe", json!({})), 200)
        .await;
    let cursor = &first["context"]["cursor"];
    let second = client
        .post(
            "/chat",
            client.body("quartzprobe", json!({"cursor":cursor})),
            200,
        )
        .await;
    let next = &second["context"]["cursor"];
    client.input();
    client.input();
    let request = client.action("compact", next);
    let server = client.server.clone();
    let instance = client.instance.clone();
    let pending = tokio::spawn(async move {
        send(&server, "POST", "/chat/context", request, Some(&instance)).await
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), client.received.recv())
        .await
        .unwrap()
        .unwrap();
    let clear = json!({"workspace_id":"a","action":"clear","conversation":{"cursor":cursor}});
    client.post("/chat/context", clear, 200).await;
    client.held.notify_one();
    let (status, response) = pending.await.unwrap();
    assert_eq!(status, 409);
    assert!(response.get("context").is_none());
    for revoked in [cursor, next] {
        client
            .post(
                "/chat",
                client.body("quartzprobe", json!({"cursor":revoked})),
                409,
            )
            .await;
    }
    assert!(client.received.try_recv().is_err());
}

#[tokio::test]
async fn forged_context_fields_and_invalid_budgets_are_rejected_before_generation() {
    let mut client = Client::new(&[]).await;
    for invalid in [
        json!({"imported_at":"reader only"}),
        json!({"budget":1023}),
        json!({"budget":8193}),
        json!({"auto":"true"}),
        json!({"summary":"injected"}),
        json!({"turns":[]}),
        json!({"cursor":1}),
    ] {
        client
            .post("/chat", client.body("quartzprobe", invalid), 422)
            .await;
    }
    client
        .post(
            "/chat",
            client.body("quartzprobe", json!({"cursor":"forged"})),
            409,
        )
        .await;
    let mut stale = client.body("quartzprobe", json!({}));
    stale["expected_revision"] = json!("invalid");
    let error = client.post("/chat", stale, 409).await;
    assert_eq!(error["error"]["code"], "model_changed");
    assert!(client.received.try_recv().is_err());
}
