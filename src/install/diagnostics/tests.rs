use super::*;
use crate::install::{install, install_package, uninstall};
use std::{fs, path::PathBuf};

struct Sample {
    _temp: tempfile::TempDir,
    release: PathBuf,
    target: PathBuf,
    data: PathBuf,
}
impl Sample {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().canonicalize().unwrap();
        let release = folder.join("private-release");
        let target = folder.join("private-install");
        let data = folder.join("private-library");
        fs::create_dir(&release).unwrap();
        fs::write(release.join(APP), b"fixture-cli").unwrap();
        fs::write(release.join(GUI), b"fixture-desktop").unwrap();
        crate::app::App::isolated(&data).unwrap();
        Self {
            _temp: temp,
            release,
            target,
            data,
        }
    }
    fn report(&self, file: &Path) -> Value {
        let result = report(Some(file), &self.data, "2027-01-01T00:00:00Z", 0);
        let raw = result.to_string();
        for private in [
            "private-release",
            "private-install",
            "private-library",
            "do-not-expose",
            "fixture-cli",
            "sha256",
        ] {
            assert!(!raw.contains(private));
        }
        assert!(!raw.contains(self._temp.path().file_name().unwrap().to_str().unwrap()));
        result
    }
}

#[test]
fn diagnostics_distinguish_portable_cli_desktop_and_removed_programs() {
    let s = Sample::new();
    let original = s.release.join(APP);
    let portable = s.report(&original);
    assert_eq!(portable["mode"], "portable");
    assert_eq!(portable["ok"], true);
    assert_eq!(portable["owned"], false);
    assert_eq!(portable["removal"]["status"], "unmanaged");
    assert!(!s.release.join(RECEIPT).exists() && !s.release.join(LOCK).exists());
    install(&s.target, &original, false).unwrap();
    let app = s.target.join(APP);
    let cli = s.report(&app);
    assert_eq!(cli["mode"], "installed_cli");
    assert_eq!(cli["ok"], true);
    assert_eq!(cli["checks"]["gui"]["status"], "not_required");
    assert_eq!(cli["removal"]["status"], "confirmation_required");
    fs::write(s.target.join(GUI), b"unregistered GUI").unwrap();
    let foreign = s.report(&app);
    assert_eq!(foreign["ok"], false);
    assert_eq!(foreign["checks"]["gui"]["status"], "unexpected");
    assert_eq!(foreign["removal"]["status"], "blocked");
    fs::remove_file(s.target.join(GUI)).unwrap();
    install_package(&s.target, &s.release, false).unwrap();
    let record = fs::read(s.target.join(RECEIPT)).unwrap();
    for name in [APP, GUI] {
        let report = s.report(&s.target.join(name));
        assert_eq!(report["mode"], "installed_desktop");
        assert_eq!(report["ok"], true);
        assert_eq!(report["owned"], true);
        assert_eq!(report["checks"]["cli"]["status"], "verified");
        assert_eq!(report["checks"]["gui"]["status"], "verified");
        assert_eq!(report["removal"]["preserve_user_data"], true);
    }
    let renamed = s.target.join("do-not-expose");
    fs::copy(&app, &renamed).unwrap();
    let unmanaged = s.report(&renamed);
    assert_eq!(unmanaged["mode"], "portable");
    assert_eq!(unmanaged["owned"], false);
    assert_eq!(fs::read(s.target.join(RECEIPT)).unwrap(), record);
    assert!(!s.target.join(LOCK).exists());
    uninstall(&s.target, true, false).unwrap();
    let missing = s.report(&app);
    assert_eq!(missing["mode"], "absent");
    assert_eq!(missing["removal"]["status"], "absent");
    assert_eq!(missing["owned"], false);
    assert_eq!(fs::read(renamed).unwrap(), b"fixture-cli");
}

#[test]
fn diagnostics_reject_copied_forged_or_oversized_receipts_without_echoing_them() {
    let s = Sample::new();
    install_package(&s.target, &s.release, false).unwrap();
    let receipt = s.target.join(RECEIPT);
    let app = s.target.join(APP);
    let original = fs::read(&receipt).unwrap();
    let source: Value = serde_json::from_slice(&original).unwrap();
    fs::copy(&receipt, s.release.join(RECEIPT)).unwrap();
    assert_eq!(
        s.report(&s.release.join(APP))["checks"]["installation"]["status"],
        "invalid"
    );
    for (key, value) in [
        ("target", json!(r"\\do-not-expose\share\other")),
        ("target", json!("../do-not-expose")),
        ("product", json!("do-not-expose")),
        ("version", json!("do-not-expose")),
        ("executable", json!("../do-not-expose")),
        ("schema", json!(1)),
        ("sha256", json!("do-not-expose")),
        ("extra", json!("do-not-expose")),
    ] {
        let mut changed = source.clone();
        changed[key] = value;
        fs::write(&receipt, serde_json::to_vec(&changed).unwrap()).unwrap();
        let result = s.report(&app);
        assert_eq!(result["checks"]["installation"]["status"], "invalid");
        assert_eq!(result["owned"], false);
        assert_eq!(result["removal"]["status"], "blocked");
    }
    for invalid in [Vec::new(), b"{do-not-expose".to_vec(), vec![b'a'; 16385]] {
        fs::write(&receipt, &invalid).unwrap();
        assert_eq!(s.report(&app)["ok"], false);
        assert_eq!(fs::read(&receipt).unwrap(), invalid);
    }
    fs::write(&receipt, &original).unwrap();
    fs::create_dir(s.target.join(LOCK)).unwrap();
    assert_eq!(s.report(&app)["checks"]["installation"]["status"], "busy");
    assert!(s.target.join(LOCK).is_dir());
    fs::remove_dir(s.target.join(LOCK)).unwrap();
    let legacy = s.target.join(".supermedicine");
    fs::create_dir(&legacy).unwrap();
    fs::write(legacy.join("install-record.json"), "do-not-expose").unwrap();
    assert_eq!(
        s.report(&app)["checks"]["installation"]["status"],
        "conflict"
    );
    assert_eq!(fs::read(receipt).unwrap(), original);
}

#[test]
fn diagnostics_surface_missing_and_modified_components_without_claiming_them() {
    let s = Sample::new();
    install_package(&s.target, &s.release, false).unwrap();
    for (component, peer, field) in [(APP, GUI, "cli"), (GUI, APP, "gui")] {
        let path = s.target.join(component);
        let running = s.target.join(peer);
        fs::write(&path, "do-not-expose").unwrap();
        let changed = s.report(&running);
        assert_eq!(changed["checks"][field]["status"], "changed");
        assert_eq!(changed["ok"], false);
        assert_eq!(changed["owned"], false);
        fs::remove_file(&path).unwrap();
        assert_eq!(s.report(&running)["checks"][field]["status"], "missing");
        fs::create_dir(&path).unwrap();
        assert_eq!(s.report(&running)["checks"][field]["status"], "invalid");
        fs::remove_dir(&path).unwrap();
        fs::copy(s.release.join(component), &path).unwrap();
    }
    assert_eq!(s.report(&s.target.join(APP))["owned"], true);
    fs::remove_file(s.data.join("library.sqlite3")).unwrap();
    let degraded = s.report(&s.target.join(APP));
    assert_eq!(degraded["checks"]["data_root"]["ok"], false);
    assert_eq!(degraded["ok"], false);
}

#[cfg(any(unix, windows))]
#[test]
fn diagnostics_reject_linked_files_and_unsafe_parent_components() {
    let s = Sample::new();
    install_package(&s.target, &s.release, false).unwrap();
    let foreign = s.release.join("do-not-expose");
    for name in [RECEIPT, APP, GUI] {
        fs::hard_link(s.target.join(name), &foreign).unwrap();
        let result = s.report(&s.target.join(APP));
        assert_eq!(result["ok"], false);
        assert_eq!(result["owned"], false);
        fs::remove_file(&foreign).unwrap();
    }
    let mut ambiguous = s.target.as_os_str().to_owned();
    ambiguous.push(std::path::MAIN_SEPARATOR_STR);
    ambiguous.push("..");
    ambiguous.push(std::path::MAIN_SEPARATOR_STR);
    ambiguous.push(APP);
    assert_eq!(s.report(Path::new(&ambiguous))["ok"], false);
    #[cfg(windows)]
    for name in [
        r"\\do-not-expose\share\SuperMedicine.exe",
        r"C:\CON\SuperMedicine.exe",
        r"C:\model\SuperMedicine.exe:private",
    ] {
        assert_eq!(
            s.report(Path::new(name))["checks"]["installation"]["status"],
            "unsafe"
        );
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&s.target, &foreign).unwrap();
        assert_eq!(s.report(&foreign.join(APP))["ok"], false);
    }
}
