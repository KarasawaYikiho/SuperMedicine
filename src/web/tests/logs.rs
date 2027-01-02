use super::*;
use crate::journal::logs::Origin;

#[tokio::test]
async fn log_reports_use_the_shared_journal_and_never_accept_host_paths_or_forged_events() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::isolated(dir.path()).unwrap();
    let server = router(app.clone(), 8421);
    let post = |body| send(&server, "POST", "/logs", body, None);
    let (code, result) = post(
        json!({"message":"Authorization: Bearer private","session_id":"demo","level":"Warning"}),
    )
    .await;
    assert_eq!(code, 200);
    assert_eq!(result["entry"]["origin"], "web");
    assert_eq!(result["entry"]["level"], "WARN");
    assert_eq!(result["entry"]["event"], "LOG_MANUAL_ENTRY");
    assert!(!result.to_string().contains("private"));
    for body in [
        json!({"message":"private","event":"SYSTEM_OK"}),
        json!({"message":"private","origin":"native"}),
        json!({"message":"private","source":"cli"}),
        json!({"message":"private","created_at":"2026-01-01T01:02:03Z"}),
        json!({"message":"private","session_id":"../private"}),
    ] {
        let (code, reply) = post(body).await;
        assert!(code >= 400);
        assert!(!reply.to_string().contains("private"));
    }
    for path in [
        "/logs/session-..%2Fprivate.json",
        "/logs/C%3A%5Cprivate.log",
        "/logs/research.log?limit=0",
        "/logs/research.log?unknown=private",
    ] {
        let (code, reply) = send(&server, "GET", path, Value::Null, None).await;
        assert!(code >= 400);
        assert!(!reply.to_string().contains("private"));
    }
    for (text, session) in [("first", "demo"), ("hidden", "other"), ("last", "demo")] {
        app.library
            .append_log(text, Some(session), "INFO", Origin::Cli)
            .unwrap();
    }
    let (_, list) = send(&server, "GET", "/logs", Value::Null, None).await;
    assert_eq!(
        list,
        json!(["research.log", "session-demo.json", "session-other.json"])
    );
    let scope = "/logs/session-demo.json?level=info&source=cli&event=LOG_MANUAL_ENTRY&limit=1";
    let (code, first) = send(
        &server,
        "GET",
        &format!("{scope}&after=0"),
        Value::Null,
        None,
    )
    .await;
    assert_eq!(code, 200);
    assert_eq!(first["entries"][0]["message"], "first");
    assert_eq!(first["more"], true);
    let (_, next) = send(
        &server,
        "GET",
        &format!("{scope}&after={}", first["cursor"]),
        Value::Null,
        None,
    )
    .await;
    assert_eq!(next["entries"][0]["message"], "last");
    assert_eq!(next["more"], false);
    assert!(!next.to_string().contains("hidden"));
}
