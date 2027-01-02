use super::*;
use std::fs;
use tempfile::tempdir;

#[test]
fn sandbox_default_and_generation_scope_are_explicit() {
    let folder = tempdir().unwrap();
    fs::write(
        folder.path().join("config.json"),
        r#"{"file_access":{"mode":"full","full_mode_confirmed":true}}"#,
    )
    .unwrap();
    let app = App::isolated(folder.path()).unwrap();
    assert_eq!(app.permission_status().unwrap()["mode"], "sandbox");
    for (name, op, status) in [
        ("journal.txt", "read", "allowed"),
        ("journal.txt", "write", "denied"),
        ("generated/help.MD", "write", "allowed"),
        ("tools/generated/help.py", "write", "allowed"),
        ("self_evolution/a.txt", "create", "allowed"),
        ("self_evolution-extra/a.txt", "write", "denied"),
        ("generated/help.exe", "write", "denied"),
        ("generated/help.py", "execute", "denied"),
        ("generated/help.py", "delete", "denied"),
    ] {
        assert_eq!(
            app.permission_check(name, op).unwrap()["status"],
            status,
            "{name} {op}"
        );
    }
    assert!(!folder.path().join("generated").exists());
    assert!(app.permission_mode("full", false).is_err());
    assert!(app.permission_mode("complete", false).is_err());
    assert!(app.permission_mode("unknown", true).is_err());
    assert!(app.permission_check("journal.txt", "parse").is_err());
    assert_eq!(
        app.permission_mode("full", true).unwrap()["full_mode_confirmed"],
        true
    );
    assert_eq!(
        app.permission_check("journal.txt", "execute").unwrap()["status"],
        "allowed"
    );
    assert_eq!(
        app.permission_mode("safe", false).unwrap()["full_mode_confirmed"],
        false
    );
}

#[test]
fn metadata_reader_honors_directory_identity_revoke_and_restart() {
    let folder = tempdir().unwrap();
    let data = folder.path().join("data");
    let outside = folder.path().join("grant");
    let path = outside.join("report.txt");
    fs::create_dir(&outside).unwrap();
    fs::write(&path, b"secret!").unwrap();
    let input = path.to_str().unwrap();
    let name = outside.to_str().unwrap();
    let app = App::isolated(&data).unwrap();
    assert_eq!(
        app.permission_check(input, "read").unwrap()["status"],
        "denied"
    );
    app.permission_mode("conservative", false).unwrap();
    assert_eq!(
        app.permission_check(input, "read").unwrap()["status"],
        "prompt_required"
    );
    for op in ["write", "delete", "execute"] {
        assert_eq!(app.permission_check(input, op).unwrap()["status"], "denied");
    }
    assert!(app.permission_inspect(input).is_err());
    assert!(app.permission_authorize(input, false).is_err());
    assert!(
        app.permission_authorize(data.to_str().unwrap(), false)
            .is_err()
    );
    assert!(
        app.permission_authorize(folder.path().to_str().unwrap(), false)
            .is_err()
    );
    app.permission_authorize(name, false).unwrap();
    app.permission_authorize(&format!("\"{name}\""), false)
        .unwrap();
    assert_eq!(app.permission_status().unwrap()["root_count"], 1);
    assert!(
        !app.settings().unwrap()["permission"]
            .to_string()
            .contains(name)
    );
    drop(app);
    let app = App::isolated(&data).unwrap();
    let checked = app.permission_inspect(input).unwrap();
    assert_eq!(checked["size_bytes"], 7);
    assert!(!checked.to_string().contains("secret!"));
    let near = folder.path().join("grant-extra/report.txt");
    assert_eq!(
        app.permission_check(near.to_str().unwrap(), "read")
            .unwrap()["status"],
        "prompt_required"
    );
    app.permission_mode("sandbox", false).unwrap();
    assert!(app.permission_inspect(input).is_err());
    app.permission_mode("conservative", false).unwrap();
    fs::rename(&outside, folder.path().join("old")).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(&path, b"new").unwrap();
    assert_eq!(
        app.permission_check(input, "read").unwrap()["reason"],
        "directory_changed"
    );
    assert!(app.permission_inspect(input).is_err());
    fs::remove_file(&path).unwrap();
    fs::remove_dir(&outside).unwrap();
    assert_eq!(app.permission_revoke(name).unwrap()["root_count"], 0);
    assert_eq!(app.permission_revoke(name).unwrap()["changed"], false);
}

#[test]
fn tickets_are_bound_to_one_directory_single_use_expiring_and_revocable() {
    let root = tempdir().unwrap();
    let first = tempdir().unwrap();
    let second = tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    let a = first.path().to_str().unwrap();
    let b = second.path().to_str().unwrap();
    let prepare = || {
        app.permission_authorize(a, true).unwrap()["code"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let old = prepare();
    let code = prepare();
    assert_eq!(app.permission_status().unwrap()["root_count"], 0);
    assert!(app.permission_redeem(a, &old).is_err());
    assert!(app.permission_redeem(b, &code).is_err());
    assert_eq!(app.permission_redeem(a, &code).unwrap()["root_count"], 1);
    assert!(app.permission_redeem(a, &code).is_err());
    let code = prepare();
    app.permission_revoke(a).unwrap();
    assert!(app.permission_redeem(a, &code).is_err());
    let code = prepare();
    app.library
        .transaction(None, true, |tx| {
            tx.execute("UPDATE path_tickets SET expires=0", [])?;
            Ok(())
        })
        .unwrap();
    assert!(app.permission_redeem(a, &code).is_err());
}

#[test]
fn invalid_devices_unsafe_paths_and_hardlinks_fail_closed_even_in_full_mode() {
    let root = tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    app.permission_mode("full", true).unwrap();
    for value in [
        "",
        "..",
        "docs/../notes",
        "docs/test:secret",
        r"\\server\share\file",
        r"\\?\C:\file",
        r"\\.\NUL",
        "//server/share",
        "x.invalid.",
        "prn.txt",
        "com¹",
        "a/aux",
        "notes\0txt",
        "https://example.invalid/",
    ] {
        assert!(app.permission_check(value, "read").is_err(), "{value:?}");
    }
    fs::write(root.path().join("one"), b"abc").unwrap();
    fs::hard_link(root.path().join("one"), root.path().join("two")).unwrap();
    assert_eq!(
        app.permission_check("two", "read").unwrap()["status"],
        "denied"
    );
    assert!(app.permission_inspect("one").is_err());
    assert!(app.permission_inspect("unavailable").is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(root.path(), root.path().join("alias")).unwrap();
        assert!(app.permission_inspect("alias/one").is_err());
        assert_eq!(
            app.permission_check("alias/another", "read").unwrap()["status"],
            "denied"
        );
    }
}

#[test]
fn corrupt_state_cannot_select_full_mode() {
    let root = tempdir().unwrap();
    let app = App::isolated(root.path()).unwrap();
    app.permission_mode("sandbox", false).unwrap();
    app.library.transaction(None,true,|tx|{
        tx.execute_batch("PRAGMA ignore_check_constraints=ON; UPDATE path_policy SET mode='full'; PRAGMA ignore_check_constraints=OFF;")?;
        Ok(())
    }).unwrap();
    assert!(app.permission_status().is_err());
    assert!(app.permission_check("example.txt", "read").is_err());
}
