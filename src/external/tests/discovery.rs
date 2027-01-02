use super::*;

fn fixture(root: &Path, name: &str) -> std::path::PathBuf {
    let folder = root.join(name);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("tool.yaml"), YAML).unwrap();
    fs::write(
        folder.join("runner.py"),
        "raise Exception('must never run')",
    )
    .unwrap();
    folder
}

#[test]
fn shipped_sources_are_grouped_and_match_inspection_without_importing() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("external-tools");
    let report = discover(&root, None).unwrap();
    assert_eq!(report["discovery"]["manifests"], 7);
    assert_eq!(report["discovery"]["rejected"], 0);
    assert_eq!(report["discovery"]["executed"], false);
    assert_eq!(report["discovery"]["imported"], false);
    for (lang, n, other) in [("python", 3, "r"), ("r", 4, "python")] {
        let selected = discover(&root, Some(lang)).unwrap();
        assert!(selected.get(other).is_none());
        assert_eq!(report[lang], selected[lang]);
        let items = report[lang].as_array().unwrap();
        assert_eq!(items.len(), n);
        for tool in items {
            let rel = tool["source_path"].as_str().unwrap();
            assert!(Path::new(rel).is_relative());
            let path = root.join(rel);
            let inspected = inspect(&path).unwrap();
            assert_eq!(tool["digest"], inspected["digest"]);
            assert_eq!(tool["id"], inspected["manifest"]["id"]);
            assert_eq!(
                discover(&path, Some(lang)).unwrap()[lang][0]["source_path"],
                "."
            );
        }
    }
    assert!(discover(&root, Some("bash")).is_err());
}

#[test]
fn traversal_skips_private_trees_and_ignores_every_sidecar_and_custom_entry() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let valid = fixture(root, "nested/tool one");
    let original = inspect(&valid).unwrap();
    fs::write(valid.join("notes.txt"), b"private-text").unwrap();
    fixture(&valid, "nested");
    fixture(root, "depth/2/3/4/5");
    for name in [
        ".ssh/key",
        ".git/tool",
        "credentials/tool",
        "secrets/tmp",
        "token=private/value",
    ] {
        let p = fixture(root, name);
        assert!(discover(&p, None).is_err());
        assert!(inspect(&p).is_err());
    }
    let custom = fixture(root, "custom");
    fs::write(
        custom.join("tool.yaml"),
        YAML.replace("runner.py", "neighbor.py"),
    )
    .unwrap();
    fs::write(custom.join("neighbor.py"), "print('adjacent script')").unwrap();
    assert!(inspect(&custom).is_ok()); // explicitly reviewing a standalone tool still works
    let broken = fixture(root, "broken");
    fs::write(broken.join("tool.yaml"), "invalid YAML [").unwrap();
    let over = fixture(root, "oversize");
    fs::write(over.join("runner.py"), vec![b'x'; SCRIPT_BYTES + 1]).unwrap();
    let report = discover(root, None).unwrap();
    assert_eq!(report["python"].as_array().unwrap().len(), 1);
    assert_eq!(report["python"][0]["source_path"], "nested/tool one");
    assert_eq!(report["python"][0]["digest"], original["digest"]);
    assert_eq!(report["discovery"]["rejected"], 3);
    for excluded in [
        "private",
        "must never run",
        "adjacent script",
        "neighbor.py",
        "notes.txt",
        "credentials",
        ".ssh",
    ] {
        assert!(!report.to_string().contains(excluded));
    }
    assert!(discover(&root.join("nested/../nested"), None).is_err());
    for raw in [
        r"\\server\tools",
        "//server/tools",
        "C:folder",
        "NUL",
        "COM1.py",
        "bad:stream",
    ] {
        assert!(discover(Path::new(raw), None).is_err());
    }
}

#[test]
fn hardlinked_manifests_and_runners_are_rejected_before_reading() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (i, name) in ["tool.yaml", "runner.py"].iter().enumerate() {
        let folder = fixture(root, &format!("item{i}"));
        fs::hard_link(folder.join(name), root.join(name.to_string() + ".alias")).unwrap();
        assert!(inspect(&folder).is_err());
    }
    let report = discover(root, None).unwrap();
    assert_eq!(report["python"], json!([]));
    assert_eq!(report["discovery"]["rejected"], 2);
}

#[cfg(unix)]
#[test]
fn symlinked_subtrees_and_selected_ancestors_are_refused() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("selected");
    fs::create_dir(&root).unwrap();
    let other = fixture(dir.path(), "unselected/tool");
    symlink(other.parent().unwrap(), root.join("redirect")).unwrap();
    assert!(discover(&root.join("redirect/tool"), None).is_err());
    assert_eq!(discover(&root, None).unwrap()["python"], json!([]));
}

#[test]
fn both_count_and_total_read_limits_apply_to_malformed_candidates() {
    let many = tempfile::tempdir().unwrap();
    for i in 0..65 {
        let folder = many.path().join(format!("candidate{i}"));
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("tool.yaml"), "bad").unwrap();
    }
    assert!(discover(many.path(), None).is_err());
    let large = tempfile::tempdir().unwrap();
    let invalid = vec![0; SCRIPT_BYTES];
    for i in 0..8 {
        let folder = fixture(large.path(), &format!("large{i}"));
        fs::write(folder.join("runner.py"), &invalid).unwrap();
    }
    assert!(discover(large.path(), None).is_err());
    assert_eq!(discover(large.path(), Some("r")).unwrap()["r"], json!([]));
}
