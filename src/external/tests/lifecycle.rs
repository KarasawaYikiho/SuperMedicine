use super::*;
use crate::external::lifecycle::TABLES;
use rusqlite::params;

fn expected(receipt: &Value) -> Expected<'_> {
    Expected {
        digest: receipt["digest"].as_str().unwrap(),
        revision: receipt["revision"].as_str().unwrap(),
    }
}

fn toggle(lib: &Library, receipt: &Value, enabled: bool) -> Result<Value> {
    set_enabled(lib, "one", "python", "chart", expected(receipt), enabled)
}

fn plan(app: &App) -> Plan {
    Plan::build(app, "one", "python", "chart", &Invocation::default(), None).unwrap()
}

#[test]
fn interactive_preflight_binds_the_reviewed_manifest_before_arguments_and_audit() {
    let (_dir, app, source, digest) = setup("# only a comment");
    let lib = &app.library;
    let old = import(lib, "one", &source, &digest).unwrap();
    let request = Invocation::default();
    let selected =
        |v: &Value| prepare_selected(&app, "one", "python", "chart", &request, expected(v));
    let loaded = Plan::build(
        &app,
        "one",
        "python",
        "chart",
        &request,
        Some(expected(&old)),
    )
    .unwrap();
    // Only the manifest changed. An already loaded plan loses admission,
    // as does a request that left the UI before the edit but arrives later.
    fs::write(source.join("tool.yaml"), YAML.replace("1.0", "2.0")).unwrap();
    let new = inspect(&source).unwrap();
    let fresh = replace(
        lib,
        "one",
        "python",
        "chart",
        expected(&old),
        &source,
        new["digest"].as_str().unwrap(),
    )
    .unwrap();
    assert!(loaded.event("one", "prepared").is_err());
    assert!(selected(&old).is_err());
    let mut wrong = fresh.clone();
    wrong["digest"] = old["digest"].clone();
    assert!(selected(&wrong).is_err());
    let reviewed = selected(&fresh).unwrap();
    let ordinary = prepare(&app, "one", "python", "chart", &request).unwrap();
    assert_eq!(reviewed, ordinary);
    assert_eq!(reviewed["revision"], fresh["revision"]);
    assert_eq!(
        plan(&app).approval,
        Plan::build(
            &app,
            "one",
            "python",
            "chart",
            &request,
            Some(expected(&fresh))
        )
        .unwrap()
        .approval
    );
}

#[tokio::test]
async fn disable_reenable_and_reinstall_revoke_approvals_without_touching_sources() {
    let (_dir, app, source, digest) = setup("# original fixture");
    let lib = &app.library;
    let first = import(lib, "one", &source, &digest).unwrap();
    let other = import(lib, "two", &source, &digest).unwrap();
    assert_ne!(first["revision"], other["revision"]);
    let before = plan(&app);
    let off = toggle(lib, &first, false).unwrap();
    assert_eq!(off["enabled"], false);
    assert!(toggle(lib, &first, true).is_err());
    assert!(toggle(lib, &other, true).is_err());
    assert!(before.event("one", "prepared").is_err());
    assert!(before.event("one", "started").is_err());
    let request = Invocation::default();
    let denied = run(&app, "one", "python", "chart", &request, "invalid")
        .await
        .unwrap_err();
    assert!(denied.to_string().contains("已停用"));
    assert!(
        prepare(&app, "one", "python", "chart", &Invocation::default())
            .unwrap_err()
            .to_string()
            .contains("已停用")
    );
    assert_eq!(
        show(lib, "two", "python", "chart").unwrap()["enabled"],
        true
    );
    let duplicate = import(lib, "one", &source, &digest).unwrap();
    assert_eq!(duplicate["status"], "exists");
    assert_eq!(duplicate["enabled"], false);
    assert_eq!(duplicate["revision"], off["revision"]);
    assert_eq!(
        toggle(lib, &off, false).unwrap()["revision"],
        off["revision"]
    );
    let on = toggle(lib, &off, true).unwrap();
    assert_eq!(on["enabled"], true);
    assert_ne!(on["revision"], first["revision"]);
    let next = plan(&app);
    assert_ne!(next.approval, before.approval);
    assert!(
        run(&app, "one", "python", "chart", &request, &before.approval)
            .await
            .is_err()
    );
    assert!(before.event("one", "started").is_err());
    assert!(remove(lib, "one", "python", "chart", expected(&first)).is_err());
    remove(lib, "one", "python", "chart", expected(&on)).unwrap();
    let reinstalled = import(lib, "one", &source, &digest).unwrap();
    assert_ne!(reinstalled["revision"], on["revision"]);
    assert!(remove(lib, "one", "python", "chart", expected(&on)).is_err());
    assert_ne!(next.approval, plan(&app).approval);
    assert!(
        run(&app, "one", "python", "chart", &request, &next.approval)
            .await
            .is_err()
    );
    assert!(next.event("one", "started").is_err());
    assert!(toggle(lib, &on, false).is_err());
    assert_eq!(
        fs::read_to_string(source.join("runner.py")).unwrap(),
        "# original fixture"
    );
}

#[test]
fn replacement_pins_both_files_preserves_disabled_state_and_audits_the_running_revision() {
    let (_dir, app, source, digest) = setup("# approved");
    let lib = &app.library;
    let installed = import(lib, "one", &source, &digest).unwrap();
    let running = plan(&app);
    running.event("one", "started").unwrap();
    let disabled = toggle(lib, &installed, false).unwrap();
    let change = |old: &Value, new: &str| {
        replace(lib, "one", "python", "chart", expected(old), &source, new)
    };
    let inspect_digest = || {
        inspect(&source).unwrap()["digest"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let version = YAML.replace("1.0", "2.0");
    fs::write(source.join("tool.yaml"), &version).unwrap();
    let changed_manifest = inspect_digest();
    assert_ne!(changed_manifest, digest);
    assert!(change(&disabled, &digest).is_err());
    fs::write(source.join("runner.py"), "# replacement").unwrap();
    assert!(change(&disabled, &changed_manifest).is_err());
    fs::write(
        source.join("tool.yaml"),
        version.replace("id: chart", "id: other"),
    )
    .unwrap();
    assert!(change(&disabled, &inspect_digest()).is_err());
    fs::write(source.join("tool.yaml"), &version).unwrap();
    let replacement = inspect_digest();
    assert!(change(&installed, &replacement).is_err());
    let mut wrong = disabled.clone();
    wrong["digest"] = json!(replacement);
    assert!(change(&wrong, &replacement).is_err());
    assert!(import(lib, "one", &source, &replacement).is_err());
    assert_eq!(
        show(lib, "one", "python", "chart").unwrap()["revision"],
        disabled["revision"]
    );
    let replaced = change(&disabled, &replacement).unwrap();
    assert_eq!(replaced["status"], "replaced");
    assert_eq!(replaced["enabled"], false);
    assert_ne!(replaced["revision"], disabled["revision"]);
    assert_eq!(replaced["digest"], replacement);
    assert_eq!(
        change(&replaced, &replacement).unwrap()["status"],
        "unchanged"
    );
    let shown = show(lib, "one", "python", "chart").unwrap();
    assert_eq!(shown["manifest"]["version"], "2.0");
    assert!(!shown.to_string().contains("# replacement"));
    assert_eq!(running.tool.script, b"# approved");
    assert!(running.event("one", "started").is_err());
    running.event("one", "completed").unwrap();
    let previous: (String, String) = lib
        .transaction(Some("one"), false, |tx| {
            Ok(tx.query_row(
                "SELECT revision,digest FROM external_tool_events WHERE event='completed'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();
    assert_eq!(previous.0, installed["revision"]);
    assert_eq!(previous.1, digest);
    toggle(lib, &replaced, true).unwrap();
    assert_eq!(plan(&app).tool.script, b"# replacement");
    lib.delete_workspace("one", "one").unwrap();
    lib.create_workspace("one", None).unwrap();
    let fresh = import(lib, "one", &source, &replacement).unwrap();
    assert!(running.event("one", "completed").is_err());
    assert!(toggle(lib, &replaced, false).is_err());
    assert_eq!(
        show(lib, "one", "python", "chart").unwrap()["revision"],
        fresh["revision"]
    );
    lib.transaction(Some("one"), false, |tx| {
        assert_eq!(
            tx.query_row(
                "SELECT count(*) FROM external_tool_events WHERE workspace='one'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            1
        );
        Ok(())
    })
    .unwrap();
}

#[test]
fn simultaneous_edits_from_independent_connections_have_one_winner() {
    use std::sync::Barrier;
    let (root, app, source, digest) = setup("# pending");
    let a = &app.library;
    let b = Library::open(root.path()).unwrap();
    let current = import(a, "one", &source, &digest).unwrap();
    let gate = Barrier::new(2);
    let edit = |lib: &Library| {
        gate.wait();
        toggle(lib, &current, false)
    };
    let (first, second) = std::thread::scope(|scope| {
        let other = scope.spawn(|| edit(&b));
        (edit(a), other.join().unwrap())
    });
    let (winner, rejected) = match (first, second) {
        (Ok(value), Err(err)) | (Err(err), Ok(value)) => (value, err),
        _ => panic!("only one revision may commit"),
    };
    assert!(rejected.to_string().contains("修订号"));
    let reopened = Library::open(root.path()).unwrap();
    let shown = show(&reopened, "one", "python", "chart").unwrap();
    assert_eq!(shown["revision"], winner["revision"]);
    assert_eq!(shown["enabled"], false);
    reopened.health().unwrap();
}

#[test]
fn legacy_reads_do_not_migrate_and_the_first_write_preserves_other_workspaces() {
    let (root, app, source, digest) = setup("# pre-upgrade");
    let lib = &app.library;
    let snapshot = Snapshot::inspect(&source).unwrap();
    lib.transaction(None, true, |tx| {
        tx.execute_batch(TABLES)?;
        for ws in ["one", "two"] {
            tx.execute(
                "INSERT INTO external_tools VALUES (?1,'python','chart',?2,?3,?4)",
                params![ws, digest, snapshot.yaml, snapshot.script],
            )?;
            tx.execute(
                "INSERT INTO external_tool_events(workspace,language,tool,digest,event)
                        VALUES (?1,'python','chart',?2,'imported')",
                params![ws, digest],
            )?;
        }
        Ok(())
    })
    .unwrap();
    let read = |ws| show(lib, ws, "python", "chart").unwrap();
    let one = read("one");
    let two = read("two");
    assert_eq!(one["enabled"], true);
    assert_ne!(one["revision"], two["revision"]);
    assert_eq!(
        list(lib, "one").unwrap()["tools"][0]["revision"],
        one["revision"]
    );
    let modern = || {
        lib.transaction(None, false, |tx| {
            Ok(tx.query_row(
                "SELECT count(*) FROM pragma_table_info('external_tools') WHERE name='revision'",
                [],
                |r| r.get::<_, i64>(0),
            )?)
        })
        .unwrap()
    };
    assert_eq!(modern(), 0);
    assert!(toggle(lib, &two, false).is_err());
    assert_eq!(modern(), 0);
    let off = toggle(lib, &one, false).unwrap();
    assert_eq!(modern(), 1);
    assert_eq!(read("two"), two);
    let reopened = Library::open(root.path()).unwrap();
    assert_eq!(
        show(&reopened, "one", "python", "chart").unwrap()["revision"],
        off["revision"]
    );
    assert_eq!(read("one")["enabled"], false);
    lib.transaction(None, false, |tx| {
        let retained: i64 = tx.query_row(
            "SELECT count(*) FROM external_tool_events
            WHERE event='imported' AND revision IS NULL",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(retained, 2);
        Ok(())
    })
    .unwrap();
    reopened.health().unwrap();
}

#[test]
fn failed_audit_rolls_back_state_and_partial_schemas_never_enable_tools() {
    let (_root, app, source, digest) = setup("# no changes");
    let lib = &app.library;
    let first = import(lib, "one", &source, &digest).unwrap();
    lib.transaction(None, true, |tx| {
        tx.execute_batch(
            "ALTER TABLE external_tool_events ADD COLUMN guard INTEGER
             NOT NULL DEFAULT 1 CHECK(event!='disabled');",
        )?;
        Ok(())
    })
    .unwrap();
    assert!(toggle(lib, &first, false).is_err());
    let after = show(lib, "one", "python", "chart").unwrap();
    assert_eq!(after["revision"], first["revision"]);
    assert_eq!(after["enabled"], true);
    lib.transaction(None, true, |tx| {
        tx.execute_batch("ALTER TABLE external_tool_events DROP COLUMN revision;")?;
        Ok(())
    })
    .unwrap();
    assert!(list(lib, "one").is_err());
    assert!(show(lib, "one", "python", "chart").is_err());
    assert!(prepare(&app, "one", "python", "chart", &Invocation::default()).is_err());
}
