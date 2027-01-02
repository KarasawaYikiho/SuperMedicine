use super::*;
use axum::{body::Body, http::header::CONTENT_TYPE};
use futures_util::stream;
use std::convert::Infallible;

async fn provider(
    app: &Research,
    format: &str,
    mime: &'static str,
    body: &'static str,
) -> tokio::task::JoinHandle<()> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut provider = edit(&format!("http://{}/v1", listener.local_addr().unwrap()));
    provider.api_format = format.into();
    app.save_provider(provider).unwrap();
    let router = Router::new().fallback(post(move || async move {
        // Exercise arbitrary byte boundaries, including within Chinese characters.
        let chunks = body.bytes().map(|b| Ok::<_, Infallible>(vec![b]));
        (
            [(CONTENT_TYPE, mime)],
            Body::from_stream(stream::iter(chunks)),
        )
    }));
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() })
}

async fn check(format: &str, mime: &'static str, body: &'static str) {
    let root = tempfile::tempdir().unwrap();
    let app = service(root.path());
    let worker = provider(&app, format, mime, body).await;
    let answer = app.ask("w", "q", &sample(), AskOptions::default()).await;
    worker.abort();
    let answer = answer.unwrap();
    assert_eq!(answer.text, "原始片段 [1]");
    assert_eq!(answer.citations, [1]);
    assert!(answer.sources == sample());
    assert_eq!(
        (answer.usage.input_tokens, answer.usage.output_tokens),
        (7, 3)
    );
}

#[tokio::test]
async fn split_json() {
    check("openai", "application/json", r#"{"choices":[{"finish_reason":"stop","message":{"content":"原始片段 [1]"}}],"usage":{"prompt_tokens":7,"completion_tokens":3}}"#).await;
}

#[tokio::test]
async fn openrouter_sse() {
    check("openrouter", "text/event-stream; charset=utf-8", concat!(
        ": OPENROUTER PROCESSING\r\n\r\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"原始\"}}]}\r\n\r\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"片段 [1]\"},\"finish_reason\":\"stop\"}]}\r\n\r\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":7,\"completion_tokens\":3}}\r\n\r\n",
        "data: [DONE]\r\n\r\n"
    )).await;
}

#[tokio::test]
async fn openai_ndjson() {
    check("openai", "application/x-ndjson", r#"{"choices":[{"delta":{"content":"原始"}}]}
{"choices":[{"delta":{"content":"片段 [1]"},"finish_reason":"stop"}],"usage":{"prompt_tokens":7,"completion_tokens":3}}
"#).await;
}

#[tokio::test]
async fn responses_sse() {
    check("responses", "text/event-stream", r#"event: response.output_text.delta
data: {"type":"response.output_text.delta","delta":"原始片段 [1]"}

event: response.completed
data: {"type":"response.completed","response":{"status":"completed","output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"原始片段 [1]"}]}],"usage":{"input_tokens":7,"output_tokens":3}}}

"#).await;
}

#[tokio::test]
async fn anthropic_sse() {
    check("anthropic", "text/event-stream", r#"event: message_start
data: {"type":"message_start","message":{"role":"assistant","content":[],"usage":{"input_tokens":7,"output_tokens":1}}}

data: {"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}

data: {"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"private"}}

data: {"type":"content_block_stop","index":0}

data: {"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}

data: {"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"原始片段 [1]"}}

data: {"type":"content_block_stop","index":1}

data: {"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":3}}

data: {"type":"message_stop"}

"#).await;
}

#[tokio::test]
async fn split_events_still_require_review_and_current_evidence() {
    let root = tempfile::tempdir().unwrap();
    let app = service(root.path());
    for (body, expected) in [
        (
            r#"data: {"choices":[{"delta":{"content":"Answer [2]"},"finish_reason":"stop"}]}

data: [DONE]

"#,
            E::Citation,
        ),
        (
            r#"data: {"choices":[{"delta":{"content":"api_"}}]}

data: {"choices":[{"delta":{"content":"key=unsafe [1]"},"finish_reason":"stop"}]}

data: [DONE]

"#,
            E::Incomplete,
        ),
        (
            r#"data: {"choices":[{"delta":{"content":"Answer [1]"},"finish_reason":"stop"}]}

data: [DONE]

"#,
            E::SourceChanged,
        ),
    ] {
        let worker = provider(&app, "openai", "text/event-stream", body).await;
        let calls = AtomicUsize::new(0);
        let result = app
            .ask_checked("w", "q", &sample(), AskOptions::default(), &|| {
                expected != E::SourceChanged || calls.fetch_add(1, Ordering::SeqCst) == 0
            })
            .await;
        worker.abort();
        assert_eq!(result.err(), Some(expected));
        assert_eq!(app.runs("w", 1).unwrap()[0].status, expected.code());
    }
}

#[tokio::test]
async fn empty_stream_falls_back_for_summary_only_while_sources_are_current() {
    let root = tempfile::tempdir().unwrap();
    let app = service(root.path());
    let worker = provider(
        &app,
        "openai",
        "text/event-stream",
        r#"data: {"choices":[{"delta":{"content":"  "},"finish_reason":"stop"}]}

data: [DONE]

"#,
    )
    .await;
    let result = app.ask("w", "q", &sample(), AskOptions::default()).await;
    assert_eq!(result.err(), Some(E::Incomplete));
    let input = json!({"turns":[{"user":"hello","assistant":"hi"}]});
    let options = AskOptions::default();
    assert_eq!(
        app.summarize_conversation("w", &input, 256, &options, &|| true)
            .await,
        Ok(None)
    );
    let checks = AtomicUsize::new(0);
    assert_eq!(
        app.summarize_conversation("w", &input, 256, &options, &|| checks
            .fetch_add(1, Ordering::SeqCst)
            == 0)
            .await,
        Err(E::SourceChanged)
    );
    worker.abort();
}

#[tokio::test]
async fn cancelling_an_unfinished_event_drops_the_request_and_releases_the_run() {
    use futures_util::StreamExt;
    let root = tempfile::tempdir().unwrap();
    let app = service(root.path());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    app.save_provider(edit(&format!("http://{}", listener.local_addr().unwrap())))
        .unwrap();
    let pending = Arc::new(tokio::sync::Notify::new());
    let sent = pending.clone();
    let router = Router::new().fallback(post(move || {
        let sent = sent.clone();
        async move {
            let first = stream::iter([Ok::<_, Infallible>(
                r#"data: {"choices":[{"delta":{"content":"draft [1]"#,
            )]);
            let rest = stream::once(async move {
                sent.notify_one();
                std::future::pending().await
            });
            (
                [(CONTENT_TYPE, "text/event-stream")],
                Body::from_stream(first.chain(rest)),
            )
        }
    }));
    let worker = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let evidence = sample();
    let mut request = Box::pin(app.ask("w", "q", &evidence, AskOptions::default()));
    tokio::select! {
        _ = &mut request => panic!("a partial event cannot complete a request"),
        sent = tokio::time::timeout(std::time::Duration::from_secs(5),pending.notified()) => {
            sent.expect("the mock provider must start the response");
            assert_eq!(app.runs("w",1).unwrap()[0].state,"running");
        }
    }
    drop(request);
    worker.abort();
    assert_eq!(app.runs("w", 1).unwrap()[0].state, "cancelled");
    app.health().unwrap();
}
