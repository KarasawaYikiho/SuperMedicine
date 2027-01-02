use super::*;
use futures_util::StreamExt;
use std::time::Duration;
use tokio::net::TcpListener;

async fn native(root: &Path, timeout: u64) -> (Research, TcpListener) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let mut external = External::default();
    external
        .read_legacy(json!({"llm":{"provider":"local","providers":{"local":{
            "model":"local:7b","api_format":"ollama","base_url":url,"timeout":timeout
        }}}}))
        .unwrap();
    (Research::open(root, external).unwrap(), listener)
}

fn drain(events: &mut tokio::sync::mpsc::Receiver<progress::Phase>) -> Vec<Value> {
    std::iter::from_fn(|| events.try_recv().ok())
        .map(|phase| json!(phase))
        .collect()
}

#[tokio::test]
async fn only_observed_native_generation_streams_and_only_the_final_answer_signals_receipt() {
    let root = tempfile::tempdir().unwrap();
    let (app, listener) = native(root.path(), 15).await;
    let (tx, mut requests) = tokio::sync::mpsc::unbounded_channel();
    let replies = Arc::new(std::sync::Mutex::new(
        [
            "摘要",
            r#"[{"source":1,"quote":"原始片段"}]"#,
            r#"{"approved":true,"selected":[1]}"#,
            "原始片段 [1]",
            "原始片段 [1]",
        ]
        .into_iter(),
    ));
    let router = Router::new().route("/api/chat", post(move |Json(body):Json<Value>| {
        tx.send(body["stream"].clone()).unwrap();
        let answer = replies.lock().unwrap().next().expect("no replay");
        async move {
            let record = json!({"model":"local:7b","message":{"role":"assistant","content":answer},"done":false});
            let body = format!(
                "{{\"model\":\"local:7b\",\"message\":{{\"role\":\"assistant\",\"thinking\":\"private\"}},\"done\":false}}\r\n{record}\n\
                {{\"model\":\"local:7b\",\"message\":{{\"role\":\"assistant\",\"content\":\"\"}},\"done\":true,\"done_reason\":\"stop\",\"prompt_eval_count\":7,\"eval_count\":3}}\r\n"
            );
            let pieces = body.into_bytes().into_iter().map(|b|Ok::<_, Infallible>(vec![b]));
            ([(CONTENT_TYPE, "application/x-ndjson")],Body::from_stream(stream::iter(pieces)))
        }
    }));
    let worker = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let id = uuid::Uuid::new_v4().to_string();
    let options = AskOptions {
        multi_agent: true,
        ..Default::default()
    };
    let sources = sample();
    let (work, mut events) =
        progress::observe(app.progress.track(Some(&id), "w", "i", None, async {
            let summary = app
                .summarize_conversation("w", &json!({"turns":[]}), 64, &options, &|| true)
                .await?;
            assert_eq!(summary.as_deref(), Some("摘要"));
            app.ask("w", "q", &sources, options).await
        }));
    // Drain only after all four HTTP calls. No event can block or evict the
    // final review while the receiver is stalled.
    let answer = work.await.unwrap();
    assert_eq!(answer.text, "原始片段 [1]");
    assert_eq!(
        (answer.usage.input_tokens, answer.usage.output_tokens),
        (21, 9)
    );
    assert_eq!(
        json!(drain(&mut events)),
        json!([
            "retrieving",
            "compacting",
            "reviewing",
            "generating",
            "receiving",
            "reviewing"
        ])
    );
    let unobserved = app.ask("w", "again", &sources, AskOptions::default());
    app.progress
        .track(Some(&id), "w", "i", None, unobserved)
        .await
        .unwrap();
    for expected in [false, true, true, true, false] {
        assert_eq!(requests.try_recv().unwrap(), expected);
    }
    assert!(requests.try_recv().is_err());
    assert!(
        !serde_json::to_string(&app.runs("w", 10).unwrap())
            .unwrap()
            .contains("private")
    );
    worker.abort();
}

// A provider may send a valid terminal record yet leave the HTTP body open.
// It must not turn a subsequent disconnect, timeout or late failure into success.
const TERMINAL: &str = "{\"message\":{\"role\":\"assistant\",\"content\":\"private [1]\"},\"done\":true,\"done_reason\":\"stop\"}\n";

#[tokio::test]
async fn the_first_chunk_is_progress_only_and_cancellation_or_timeout_never_completes() {
    for cancel in [true, false] {
        let root = tempfile::tempdir().unwrap();
        let (app, listener) = native(root.path(), if cancel { 15 } else { 1 }).await;
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let router = Router::new().route(
            "/api/chat",
            post(move |Json(body): Json<Value>| {
                assert_eq!(body["stream"], true);
                count.fetch_add(1, Ordering::SeqCst);
                async {
                    let first = stream::iter([Ok::<_, Infallible>(TERMINAL)]);
                    (
                        [(CONTENT_TYPE, "application/x-ndjson")],
                        Body::from_stream(first.chain(stream::pending())),
                    )
                }
            }),
        );
        let worker = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let id = uuid::Uuid::new_v4().to_string();
        let sources = sample();
        let ask = app.ask("w", "q", &sources, AskOptions::default());
        let (work, mut events) =
            progress::observe(app.progress.track(Some(&id), "w", "i", None, ask));
        let mut work = Box::pin(work);
        let received = async {
            for name in ["retrieving", "generating", "receiving"] {
                assert_eq!(json!(events.recv().await.unwrap()), name);
            }
        };
        tokio::select! {
            _ = &mut work => panic!("must wait for the end of the HTTP body"),
            r = tokio::time::timeout(Duration::from_secs(5),received) => r.unwrap(),
        }
        assert_eq!(
            json!(app.progress.read(&id, "w", "i", None).unwrap()),
            "receiving"
        );
        assert_eq!(app.runs("w", 1).unwrap()[0].state, "running");
        if !cancel {
            assert_eq!(
                tokio::time::timeout(Duration::from_secs(5), &mut work)
                    .await
                    .unwrap()
                    .err(),
                Some(E::Timeout)
            );
        }
        drop(work);
        assert!(drain(&mut events).is_empty());
        assert_eq!(
            json!(app.progress.read(&id, "w", "i", None).unwrap()),
            "idle"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let runs = app.runs("w", 5).unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].status, if cancel { "cancelled" } else { "timeout" });
        assert_eq!(runs[0].state, if cancel { "cancelled" } else { "failed" });
        assert!(!serde_json::to_string(&runs).unwrap().contains("private"));
        worker.abort();
    }
}

#[tokio::test]
async fn a_late_transport_error_or_native_error_cannot_publish_or_replay_the_prefix() {
    for disconnect in [false, true] {
        let root = tempfile::tempdir().unwrap();
        let (app, listener) = native(root.path(), 15).await;
        let count = Arc::new(AtomicUsize::new(0));
        let calls = count.clone();
        let router = Router::new().route(
            "/api/chat",
            post(move || {
                calls.fetch_add(1, Ordering::SeqCst);
                async move {
                    let first = stream::iter([Ok::<_, std::io::Error>(TERMINAL)]);
                    let late = stream::once(async move {
                        if disconnect {
                            Err(std::io::Error::other("private diagnostic"))
                        } else {
                            Ok("{\"error\":\"private diagnostic\"}\n")
                        }
                    });
                    (
                        [(CONTENT_TYPE, "application/x-ndjson")],
                        Body::from_stream(first.chain(late)),
                    )
                }
            }),
        );
        let worker = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let sources = sample();
        let (work, mut events) =
            progress::observe(app.ask("w", "q", &sources, AskOptions::default()));
        let error = work.await.err().unwrap();
        worker.abort();
        assert_eq!(
            error,
            if disconnect {
                E::Transport
            } else {
                E::Incomplete
            }
        );
        assert!(!error.to_string().contains("private"));
        let states = drain(&mut events);
        assert!(
            states == vec![json!("generating")]
                || states == vec![json!("generating"), json!("receiving")]
        );
        assert_eq!(count.load(Ordering::SeqCst), 1);
        let runs = app.runs("w", 5).unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].state, "failed");
        assert_eq!(runs[0].status, error.code());
        assert!(!serde_json::to_string(&runs).unwrap().contains("private"));
    }
}
