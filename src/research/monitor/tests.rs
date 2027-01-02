use super::*;
use crate::research::{AskOptions, External, Run};
use std::fs;

fn task(app: &Research, workspace: &str, question: &str) -> Run {
    Run::begin(app, workspace, question, &[], None, &AskOptions::default()).unwrap()
}

#[test]
fn selected_checkpoint_is_scoped_and_separates_integrity_from_success() {
    let dir = tempfile::tempdir().unwrap();
    let app = Research::open(dir.path(), External::default()).unwrap();
    let mut good = task(&app, "first", "suppressed text");
    good.authorized(false).unwrap();
    good.finalize("success").unwrap();
    let mut broken = task(&app, "first", "other");
    broken.authorized(false).unwrap();
    broken.finalize("timeout").unwrap();
    let first = app.checkpoint("first", &broken.id).unwrap();
    assert_eq!(first["complete"], true);
    assert_eq!(first["final_state_success"], false);
    let mut retried = Run::begin(
        &app,
        "first",
        "other",
        &[],
        None,
        &AskOptions {
            resume: true,
            ..Default::default()
        },
    )
    .unwrap();
    retried.finalize("cancelled").unwrap();
    connect(&app.db)
        .unwrap()
        .execute(
            "DELETE FROM research_events WHERE run_id=?1 AND attempt=1 AND seq=1",
            [&broken.id],
        )
        .unwrap();
    assert_eq!(app.monitor("first"), Err(E::Storage));
    let isolated = app.checkpoint("first", &good.id).unwrap();
    assert_eq!(isolated["final_state_success"], true);
    assert_eq!(isolated["total_steps"], 3);
    assert!(!isolated.to_string().contains("suppressed"));
    assert_eq!(app.checkpoint("second", &good.id), Err(E::NoCheckpoint));
    assert_eq!(app.checkpoint("first", "../id"), Err(E::Input));
    let report = app.checkpoint("first", &retried.id).unwrap();
    assert_eq!(report["attempts"], 2);
    assert_eq!(report["complete"], false);
    assert_eq!(report["missing_steps"], json!([{"attempt":1,"seq":1}]));
    assert_eq!(report["missing_step_count"], 1);
}

#[test]
fn sparse_or_forged_tasks_have_bounded_diagnostics_without_database_text() {
    let dir = tempfile::tempdir().unwrap();
    let app = Research::open(dir.path(), External::default()).unwrap();
    let mut run = task(&app, "w", "q");
    run.finalize("timeout").unwrap();
    let db = connect(&app.db).unwrap();
    db.execute(
        "UPDATE research_runs SET snapshot='private' WHERE id=?1",
        [&run.id],
    )
    .unwrap();
    let report = app.checkpoint("w", &run.id).unwrap();
    assert_eq!(report["structurally_complete"], false);
    assert_eq!(report["warnings"], json!(["snapshot_mismatch"]));
    db.execute(
        "UPDATE research_events SET seq=1000000000,status='private' WHERE seq=1",
        [],
    )
    .unwrap();
    let report = app.checkpoint("w", &run.id).unwrap();
    assert_eq!(report["missing_step_count"], 999_999_999);
    assert_eq!(report["missing_steps_truncated"], true);
    assert_eq!(
        report["missing_steps"].as_array().unwrap().len(),
        SAMPLE as usize
    );
    assert!(!report.to_string().contains("private"));
}

#[test]
fn offline_audit_separates_denials_and_uses_whole_input_agent_frequency() {
    let text = concat!(
        "{\"agent_id\":\"alpha\",\"action\":\"file.read\",\"result\":\"ALLOWED\",\"timestamp\":\"2026-01-01T00:00:00Z\"}\n",
        "{\"agent_id\":\"beta\",\"action\":\"delete\",\"result\":\"DENIED\"}\n",
        "{\"agent_id\":\"alpha\",\"action\":\"fs.write\",\"result\":\"denied\",\"resource\":\"private\",\"reason\":\"private\"}\n",
        "{\"agent_id\":\"private-id\",\"action\":\"private\",\"result\":\"unknown\",\"context\":{\"private\":1}}\n",
        "{private\n[]\n{}\n"
    );
    let out = Research::offline_audit(None, Some(text), None, 1).unwrap();
    assert_eq!(out["origin"], "external_jsonl");
    assert_eq!(out["verified"], false);
    assert_eq!(out["persisted"], false);
    assert_eq!(out["warning_count"], 3);
    assert_eq!(out["warnings"][0]["line"], 5);
    assert_eq!(out["permission_audit"]["total"], 4);
    assert_eq!(out["permission_audit"]["by_action"]["write"], 1);
    assert_eq!(out["denied_actions"]["total"], 2);
    assert_eq!(out["denied_actions"]["entries"][1]["line"], 3);
    assert_eq!(
        out["anomalies"],
        json!([{"agent_id":"alpha","count":2,"type":"high_frequency"}])
    );
    assert!(!out.to_string().contains("private"));
    let filtered = Research::offline_audit(None, Some(text), Some("beta"), 0).unwrap();
    assert_eq!(filtered["permission_audit"]["total"], 1);
    assert_eq!(filtered["anomaly_count"], 1);
    assert_eq!(filtered["denied_actions"]["entries"][0]["action"], "delete");
}

#[test]
fn performance_streaks_are_per_agent_and_include_unfinished_tails() {
    let mut data = String::new();
    for (id, ok) in [
        ("alpha", false),
        ("beta", false),
        ("alpha", false),
        ("beta", true),
        ("alpha", false),
        ("alpha", true),
        ("beta", false),
        ("beta", false),
        ("beta", false),
    ] {
        data.push_str(
            &json!({"agent_id":id,"success":ok,"retries":2,"duration_ms":1.5,
            "task_id":"private"})
            .to_string(),
        );
        data.push('\n');
    }
    for bad in [
        json!({"agent_id":"alpha"}),
        json!({"agent_id":"alpha","duration_ms":2,"success":"false","retries":1}),
        json!({"agent_id":"alpha","duration_ms":-1,"success":true,"retries":1}),
        json!({"agent_id":"alpha","duration_ms":true,"success":true,"retries":1}),
        json!({"agent_id":"alpha","duration_ms":2,"success":true,"retries":1.2}),
    ] {
        data.push_str(&bad.to_string());
        data.push('\n');
    }
    let out = Research::offline_performance(None, Some(&data), None).unwrap();
    assert_eq!(out["stats"]["alpha"]["success_rate"], 25.);
    assert_eq!(out["stats"]["alpha"]["avg_duration_ms"], 1.5);
    assert_eq!(out["stats"]["alpha"]["total_retries"], 8);
    assert_eq!(out["warning_count"], 5);
    assert_eq!(out["failure_count"], 2);
    assert_eq!(out["failures"][0]["agent_id"], "alpha");
    assert_eq!(out["failures"][1]["agent_id"], "beta");
    assert_eq!(out["failures"][1]["consecutive_failures"], 3);
    assert!(!out.to_string().contains("private"));
    let only = Research::offline_performance(None, Some(&data), Some("beta")).unwrap();
    assert_eq!(only["failure_count"], 1);
    assert!(only["stats"].get("alpha").is_none());
}

#[test]
fn input_is_explicit_read_only_bounded_and_cannot_update_internal_decisions() {
    let dir = tempfile::tempdir().unwrap();
    let app = Research::open(dir.path(), External::default()).unwrap();
    let before = app.monitor("w").unwrap();
    let file = dir.path().join("activity.jsonl");
    let line = "{\"agent_id\":\"alpha\",\"action\":\"read\",\"result\":\"denied\"}\n";
    let raw = format!("{}\n{}", line.repeat(250), "malformed\n".repeat(251));
    fs::write(&file, &raw).unwrap();
    let out = Research::offline_audit(Some(&file), None, None, 100).unwrap();
    assert_eq!(out["denied_actions"]["total"], 250);
    assert_eq!(
        out["denied_actions"]["entries"].as_array().unwrap().len(),
        100
    );
    assert_eq!(out["denied_actions"]["truncated"], true);
    assert_eq!(out["warning_count"], 251);
    assert_eq!(out["warnings_truncated"], true);
    assert_eq!(out["warnings"].as_array().unwrap().len(), 100);
    assert_eq!(fs::read_to_string(&file).unwrap(), raw);
    assert_eq!(app.monitor("w").unwrap(), before);
    for bad in [
        dir.path().join("missing.jsonl"),
        dir.path().join("research.sqlite3"),
        dir.path().join("nested/../activity.jsonl"),
    ] {
        assert!(Research::offline_audit(Some(&bad), None, None, 1).is_err());
    }
    assert!(Research::offline_audit(None, None, None, 1).is_err());
    assert!(Research::offline_audit(Some(&file), Some(""), None, 1).is_err());
    fs::hard_link(&file, dir.path().join("alias.jsonl")).unwrap();
    assert!(Research::offline_audit(Some(&file), None, None, 1).is_err());
}
