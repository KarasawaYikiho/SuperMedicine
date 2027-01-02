use super::*;
use crate::tools::{enable, initialize, list, prepare, run, show};
use std::sync::{Arc, Barrier};

const ID: &str = "stats.descriptive";

fn setup() -> (tempfile::TempDir, Library) {
    let root = tempfile::tempdir().unwrap();
    let lib = Library::open(root.path()).unwrap();
    for ws in ["one", "two"] {
        lib.create_workspace(ws, None).unwrap();
    }
    (root, lib)
}

fn snapshot(lib: &Library) -> Value {
    state(lib, "one", "rust", ID).unwrap()
}
fn edit(lib: &Library, old: &Value, enabled: bool, preview_only: bool) -> Result<Value> {
    configure(
        lib,
        "one",
        "rust",
        ID,
        Configuration {
            expected_revision: old["revision"].as_str().unwrap().to_owned(),
            enabled,
            preview_only,
        },
    )
}
fn audit(lib: &Library) -> Vec<Value> {
    history(lib, "one", Some(ID), 512).unwrap()["events"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn restrictions_are_scoped_persistent_and_never_a_script_or_execution_grant() {
    let (root, lib) = setup();
    let check = |lib: &Library| {
        prepare(
            lib,
            "one",
            "rust",
            ID,
            json!({"dry_run":true,"parameters":{"data":[87654123]}}),
        )
    };
    let calculate = |lib: &Library, ws: &str| run(lib, ws, "rust", ID, json!({"data":[87654123]}));
    assert!(state(&lib, "one", "rust", ID).is_err());
    for ws in ["one", "two"] {
        enable(&lib, ws, &[ID.into(), format!("rust/{ID}")]).unwrap();
    }
    let first = snapshot(&lib);
    assert_eq!(first["version"], VERSION);
    assert_eq!(first["recorded_version"], VERSION);
    assert_eq!(first["name"], first["recorded_name"]);
    assert!(first["created_at"].is_string());
    assert_eq!(audit(&lib).len(), 1);
    assert_eq!(
        edit(&lib, &first, true, false).unwrap()["status"],
        "unchanged"
    );
    assert_eq!(snapshot(&lib), first);
    let only = edit(&lib, &first, true, true).unwrap();
    assert_eq!(only["status"], "updated");
    assert_eq!(check(&lib).unwrap()["preview_only"], true);
    assert_eq!(
        show(&lib, "one", "rust", ID).unwrap()["revision"],
        only["revision"]
    );
    assert_eq!(enable(&lib, "one", &[ID.into()]).unwrap()["added_count"], 0);
    assert!(calculate(&lib, "one").is_err());
    assert!(calculate(&lib, "two").is_ok());
    assert!(edit(&lib, &first, true, false).is_err());
    let off = edit(&lib, &only, false, true).unwrap();
    assert!(check(&lib).is_err() && calculate(&lib, "one").is_err());
    assert!(enable(&lib, "one", &["stats.anova".into(), ID.into()]).is_err());
    assert_eq!(list(&lib, "one", None).unwrap()["rust"], json!([]));
    assert_eq!(initialize(&lib, "one").unwrap()["enabled"], 0);
    assert_eq!(
        states(&lib, "one").unwrap()["tools"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let fresh = Library::open(root.path()).unwrap();
    assert_eq!(snapshot(&fresh)["revision"], off["revision"]);
    assert!(calculate(&fresh, "one").is_err());
    let back = edit(&fresh, &off, true, false).unwrap();
    assert_ne!(back["revision"], first["revision"]);
    let reviewed = |pin: &Value| {
        super::super::run_checked(
            &fresh,
            "one",
            "rust",
            ID,
            json!({"data":[1,2,3]}),
            pin["revision"].as_str(),
        )
    };
    assert!(reviewed(&first).is_err());
    assert_eq!(reviewed(&back).unwrap()["output"]["count"], 3);
    assert!(
        prepare(
            &fresh,
            "one",
            "rust",
            ID,
            json!({
                "expected_revision":first["revision"], "dry_run":true, "parameters":{"data":[1,2,3]}
            })
        )
        .is_err()
    );
    assert_eq!(calculate(&lib, "one").unwrap()["output"]["count"], 1);
    let records = audit(&fresh);
    assert_eq!(
        records
            .iter()
            .map(|e| e["event"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["enabled", "disabled", "configured", "added"]
    );
    assert_eq!(records[0]["revision"], back["revision"]);
    assert!(!json!(records).to_string().contains("87654123"));
    assert!(history(&lib, "one", None, 0).is_err());
    assert!(history(&lib, "one", None, 513).is_err());
    assert!(history(&lib, "one", Some("../bad"), 1).is_err());
    assert!(state(&lib, "one", "python", ID).is_err());
    assert!(
        configure(
            &lib,
            "one",
            "r",
            ID,
            Configuration {
                expected_revision: back["revision"].as_str().unwrap().into(),
                enabled: true,
                preview_only: false
            }
        )
        .is_err()
    );
    fresh.health().unwrap();
}

#[test]
fn legacy_reads_and_idempotent_operations_preserve_missing_metadata() {
    let (_root, lib) = setup();
    lib.transaction(None, true, |tx| {
        for ws in ["one", "two"] {
            tx.execute(
                "INSERT INTO workspace_tools(workspace,tool) VALUES(?1,?2)",
                [ws, ID],
            )?;
        }
        Ok(())
    })
    .unwrap();
    let before = snapshot(&lib);
    let two = state(&lib, "two", "rust", ID).unwrap();
    assert_ne!(before["revision"], two["revision"]);
    for key in [
        "created_at",
        "updated_at",
        "recorded_name",
        "recorded_version",
    ] {
        assert!(before[key].is_null());
    }
    assert!(audit(&lib).is_empty());
    assert!(edit(&lib, &two, false, false).is_err());
    assert_eq!(
        edit(&lib, &before, true, false).unwrap()["status"],
        "unchanged"
    );
    assert_eq!(enable(&lib, "one", &[ID.into()]).unwrap()["added_count"], 0);
    assert!(!lib.transaction(None, false, has_schema).unwrap());
    let old = lib.for_workspace("one", &lib.workspace("one").unwrap().instance_id);
    let configured = edit(&old, &before, true, true).unwrap();
    assert_eq!(configured["recorded_version"], VERSION);
    assert_eq!(state(&lib, "two", "rust", ID).unwrap(), two);
    lib.delete_workspace("one", "one").unwrap();
    lib.create_workspace("one", None).unwrap();
    assert!(history(&old, "one", None, 50).is_err());
    assert!(edit(&old, &configured, true, false).is_err());
    assert!(audit(&lib).is_empty());
    assert_eq!(states(&lib, "one").unwrap()["tools"], json!([]));
    enable(&lib, "one", &[ID.into()]).unwrap();
    assert!(edit(&lib, &configured, false, false).is_err());
}

#[test]
fn stored_metadata_survives_an_application_update_until_a_real_change() {
    let (_root, lib) = setup();
    enable(&lib, "one", &[ID.into()]).unwrap();
    lib.transaction(None, true, |tx| {
        tx.execute("UPDATE workspace_tool_settings SET name='Old label',version='0.5.0' WHERE workspace='one'", [])?;
        Ok(())
    }).unwrap();
    let old = snapshot(&lib);
    assert_eq!(old["version"], VERSION);
    assert_eq!(old["recorded_version"], "0.5.0");
    assert_eq!(old["recorded_name"], "Old label");
    assert_eq!(
        edit(&lib, &old, true, false).unwrap()["recorded_version"],
        "0.5.0"
    );
    let new = edit(&lib, &old, true, true).unwrap();
    assert_eq!(new["recorded_version"], VERSION);
    assert_eq!(new["recorded_name"], new["name"]);
    assert_eq!(new["created_at"], old["created_at"]);
}

#[test]
fn concurrent_edits_have_one_winner_and_old_admissions_are_invalidated() {
    let (root, lib) = setup();
    enable(&lib, "one", &[ID.into()]).unwrap();
    let initial = snapshot(&lib);
    let admitted = current(&lib, "one").unwrap().remove(ID).unwrap();
    let sync = Arc::new(Barrier::new(2));
    let edits = [(false, false), (true, true)].map(|(enabled, preview)| {
        let second = Library::open(root.path()).unwrap();
        let initial = initial.clone();
        let sync = Arc::clone(&sync);
        std::thread::spawn(move || {
            sync.wait();
            edit(&second, &initial, enabled, preview).is_ok()
        })
    });
    assert_eq!(
        edits
            .into_iter()
            .map(|h| usize::from(h.join().unwrap()))
            .sum::<usize>(),
        1
    );
    assert!(admitted.recheck(&lib, "one", ID).is_err());
    assert_eq!(audit(&lib).len(), 2);
    assert!(run(&lib, "one", "rust", ID, json!({"data":[1]})).is_err());
}

#[test]
fn failed_audit_and_incomplete_schema_do_not_bypass_restrictions() {
    let (_root, lib) = setup();
    enable(&lib, "one", &[ID.into()]).unwrap();
    let first = snapshot(&lib);
    lib.transaction(None,true,|tx|{
        tx.execute_batch("ALTER TABLE workspace_tool_events ADD COLUMN guard INTEGER NOT NULL DEFAULT 1 CHECK(event!='disabled');")?;
        Ok(())
    }).unwrap();
    assert!(edit(&lib, &first, false, false).is_err());
    assert_eq!(snapshot(&lib), first);
    assert_eq!(audit(&lib).len(), 1);
    edit(&lib, &first, true, true).unwrap();
    lib.transaction(None, true, |tx| {
        tx.execute(
            "DELETE FROM workspace_tool_settings WHERE workspace='one'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(run(&lib, "one", "rust", ID, json!({"data":[1]})).is_err());
    assert!(enable(&lib, "one", &[ID.into()]).is_err());
    lib.transaction(None, true, |tx| {
        tx.execute_batch("DROP TABLE workspace_tool_settings;")?;
        Ok(())
    })
    .unwrap();
    assert!(run(&lib, "one", "rust", ID, json!({"data":[1]})).is_err());
    assert!(enable(&lib, "one", &[ID.into()]).is_err());
}

#[test]
fn history_is_bounded_per_workspace_and_filters_before_limiting() {
    let (_root, lib) = setup();
    for ws in ["one", "two"] {
        enable(&lib, ws, &[ID.into()]).unwrap();
    }
    enable(&lib, "one", &["stats.anova".into()]).unwrap();
    lib.transaction(None,true,|tx| {
        tx.execute_batch("WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<510)
            INSERT INTO workspace_tool_events(workspace,tool,version,event,enabled,preview_only,revision)
            SELECT 'one','stats.anova','0.6.0','configured',1,1,hex(zeroblob(32)) FROM n;")?;
        Ok(())
    }).unwrap();
    let updated = edit(&lib, &snapshot(&lib), true, true).unwrap();
    assert_eq!(
        history(&lib, "one", None, 512).unwrap()["events"]
            .as_array()
            .unwrap()
            .len(),
        512
    );
    assert_eq!(audit(&lib).len(), 1);
    assert_eq!(audit(&lib)[0]["revision"], updated["revision"]);
    assert_eq!(
        history(&lib, "one", Some("stats.anova"), 1).unwrap()["events"][0]["event"],
        "configured"
    );
    assert_eq!(
        history(&lib, "two", None, 512).unwrap()["events"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}
