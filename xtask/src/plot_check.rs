//! Real plotting tools on Windows x64. Keep packages, caches and deliberately
//! broken fixtures in one disposable tree. Never install into a host runtime.
use crate::{Result, local};
use std::{
    env, fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

const TEST: &str =
    "external::tests::examples::shipped_plots_probe_and_render_or_report_unavailable_packages";
const CRAN: &str = "https://packagemanager.posit.co/cran/2026-12-30";
const R_PACKAGES: &[&str] = &["jsonlite", "readr", "ggplot2", "pheatmap", "umap"];
// Complete Windows wheel set for the interpreter pinned in ci.yml. Keep
// NumPy below 2.6 for Numba 0.68.1. pip check verifies the dependency closure.
const WHEELS: &[&str] = &[
    "cloudpickle==3.1.3",
    "colorama==0.4.6",
    "contourpy==1.4.0",
    "cycler==0.12.1",
    "fonttools==4.69.1",
    "joblib==1.6.0",
    "kiwisolver==1.5.1",
    "llvmlite==0.50.0",
    "matplotlib==3.11.2",
    "narwhals==2.31.0",
    "numba==0.68.1",
    "numpy==2.5.5",
    "packaging==26.4",
    "pandas==3.1.2",
    "pillow==13.0.0",
    "pynndescent==0.8.2",
    "pyparsing==3.3.4",
    "python-dateutil==4.0.0",
    "scikit-learn==1.10.0",
    "scipy==1.18.1",
    "seaborn==0.13.2",
    "threadpoolctl==3.8.0",
    "tqdm==4.70.2",
    "tzdata==2026.6",
    "umap-learn==0.6.1",
];

fn runtime(name: &str) -> Result<PathBuf> {
    let path = env::var_os("PATH").ok_or("missing PATH")?;
    env::split_paths(&path)
        .filter(|dir| {
            dir.is_absolute()
                && !dir
                    .file_name()
                    .is_some_and(|s| s.eq_ignore_ascii_case("WindowsApps"))
        })
        .map(|dir| dir.join(name))
        .find(|exe| exe.metadata().is_ok_and(|m| m.is_file() && m.len() > 0))
        .ok_or_else(|| format!("plot-check requires {name} on PATH").into())
}

fn command(exe: &Path) -> Command {
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd.stdin(Stdio::null());
    cmd
}

fn isolated(exe: &Path, work: &Path) -> Result<Command> {
    let mut cmd = command(exe);
    cmd.env_clear().current_dir(work);
    for key in ["SystemRoot", "WINDIR", "PROCESSOR_ARCHITECTURE"] {
        if let Some(value) = env::var_os(key) {
            cmd.env(key, value);
        }
    }
    for key in [
        "HOME",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "R_USER",
        "TMPDIR",
        "TMP",
        "TEMP",
        "XDG_CACHE_HOME",
    ] {
        cmd.env(key, work);
    }
    let bin = exe.parent().ok_or("missing interpreter directory")?;
    cmd.env("PATH", bin).env("PIP_CONFIG_FILE", "NUL");
    Ok(cmd)
}

fn require(cmd: &mut Command, stage: &str) -> Result<()> {
    let status = cmd.status().map_err(|e| format!("{stage}: {e}"))?;
    if !status.success() {
        return Err(format!("{stage} failed ({status})").into());
    }
    Ok(())
}

fn r_home(script: &Path) -> Result<&Path> {
    let parent = script.parent().ok_or("missing Rscript directory")?;
    let bin = if parent
        .file_name()
        .is_some_and(|s| s.eq_ignore_ascii_case("x64"))
    {
        parent.parent().ok_or("missing R bin directory")?
    } else {
        parent
    };
    if !bin
        .file_name()
        .is_some_and(|s| s.eq_ignore_ascii_case("bin"))
    {
        return Err("select the bin or bin/x64 directory of a Windows R distribution".into());
    }
    bin.parent().ok_or_else(|| "missing R home".into())
}

// Copy regular files, never junctions or links back to a shared installation.
fn copy_tree(src: &Path, dest: &Path) -> Result<()> {
    fs::create_dir(dest)?;
    for item in fs::read_dir(src)? {
        let item = item?;
        let name = item.file_name();
        let path = local(src, name.to_str().ok_or("invalid R runtime file name")?)?;
        let target = dest.join(name);
        if item.file_type()?.is_dir() {
            copy_tree(&path, &target)?;
        } else if item.file_type()?.is_file() {
            fs::copy(path, target)?;
        } else {
            return Err("unexpected file in R distribution".into());
        }
    }
    Ok(())
}

fn copy_r(source: &Path, dest: &Path) -> Result<()> {
    // In particular, never recurse into our own temporary folder.
    if dest
        .parent()
        .ok_or("missing temporary directory")?
        .canonicalize()?
        .starts_with(source.canonicalize()?)
    {
        return Err("choose a temporary directory outside the R distribution".into());
    }
    fs::create_dir(dest)?;
    for dir in ["bin", "etc", "modules", "share"] {
        copy_tree(&local(source, dir)?, &dest.join(dir))?;
    }
    let library = local(source, "library")?;
    fs::create_dir(dest.join("library"))?;
    for item in fs::read_dir(&library)? {
        let item = item?;
        if !item.file_type()?.is_dir() {
            continue;
        }
        let name = item.file_name();
        let pkg = local(&library, name.to_str().ok_or("invalid R package name")?)?;
        let metadata = local(&pkg, "DESCRIPTION")?;
        if metadata.is_file()
            && (name == "translations"
                || fs::read_to_string(metadata)?
                    .lines()
                    .any(|s| matches!(s.trim(), "Priority: base" | "Priority: recommended")))
        {
            copy_tree(&pkg, &dest.join("library").join(name))?;
        }
    }
    Ok(())
}

// Only one extra worker. Keep Cargo and all three regression modes outside
// this scope, and always wait for both runtimes before testing or cleanup.
fn python_and_r(
    python: impl FnOnce() -> Result<()> + Send,
    r: impl FnOnce() -> Result<()>,
) -> Result<()> {
    std::thread::scope(|scope| {
        // xtask errors need not be Send. Transfer only the worker's diagnostic.
        let worker = std::thread::Builder::new()
            .name("plot-python".into())
            .spawn_scoped(scope, move || python().map_err(|e| e.to_string()))?;
        let r = r();
        let python = worker
            .join()
            .unwrap_or_else(|_| Err("worker panicked".into()));
        match (python, r) {
            (Ok(()), Ok(())) => Ok(()),
            (Err(py), Ok(())) => Err(format!("Python: {py}").into()),
            (Ok(()), Err(r)) => Err(format!("R: {r}").into()),
            (Err(py), Err(r)) => Err(format!("Python: {py}\nR: {r}").into()),
        }
    })
}

fn install_python(work: &Path, scratch: &Path) -> Result<()> {
    let python = local(work, "p/Scripts/python.exe")?;
    let pip = || -> Result<Command> {
        let mut cmd = isolated(&python, scratch)?;
        cmd.args([
            "-I",
            "-B",
            "-m",
            "pip",
            "--isolated",
            "--require-virtualenv",
            "--disable-pip-version-check",
            "--no-cache-dir",
        ]);
        Ok(cmd)
    };
    require(
        pip()?
            .args([
                "install",
                "--only-binary=:all:",
                "--no-deps",
                "--no-compile",
                "--index-url",
                "https://pypi.org/simple",
            ])
            .args(WHEELS),
        "install plotting wheels",
    )?;
    require(pip()?.arg("check"), "verify plotting wheels")
}

fn install_r(work: &Path, scratch: &Path) -> Result<()> {
    // Supply the destination and repository as argv, never R source. Both
    // the selected interpreter and its library live in this temporary tree.
    let r = work.join("r");
    let library = local(&r, "library")?;
    let script = local(&r, "bin/x64/Rscript.exe")?;
    const INSTALL: &str = concat!(
        "options(timeout=300); .libPaths(.Library, include.site=FALSE); ",
        "a <- commandArgs(TRUE); ",
        "install.packages(a[-c(1,2)], lib=a[1], repos=a[2], type='binary')"
    );
    require(
        isolated(&script, scratch)?
            .env("R_HOME", &r)
            .args(["--vanilla", "-e", INSTALL])
            .arg(&library)
            .arg(CRAN)
            .args(R_PACKAGES),
        "install R plotting packages",
    )?;
    // install.packages can exit successfully after warning about failed downloads.
    for pkg in R_PACKAGES {
        if !local(&library, &format!("{pkg}/DESCRIPTION"))?.is_file() {
            return Err(format!("R package {pkg} was not installed").into());
        }
    }
    Ok(())
}

fn damage(work: &Path) -> Result<()> {
    for relative in [
        "p/Lib/site-packages/seaborn/__init__.py",
        "p/Lib/site-packages/umap/__init__.py",
        "r/library/readr/libs",
    ] {
        let path = local(work, relative)?;
        fs::rename(&path, path.with_extension("disabled"))?;
    }
    Ok(())
}

fn passed(log: &[u8]) -> bool {
    String::from_utf8_lossy(log)
        .lines()
        .any(|s| s.starts_with("test result: ok. 1 passed; 0 failed; 0 ignored;"))
}

fn test(root: &Path, work: &Path, mode: &str) -> Result<()> {
    println!("[INFO]PLOT_CHECK_STARTED: Testing plotting tools with SM_TEST_PLOTS={mode}");
    let mut path = vec![work.join("p/Scripts"), work.join("r/bin/x64")];
    for (bin, file) in path.iter().zip(["python.exe", "Rscript.exe"]) {
        if !bin.join(file).is_file() {
            return Err(format!("missing private interpreter {file}").into());
        }
    }
    path.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = command(Path::new(&cargo))
        .current_dir(root)
        .env("PATH", env::join_paths(path)?)
        // Keep fixture databases here even if a Windows file handle outlives
        // its TempDir. The parent removes the tree after the test exits.
        .env("TMP", work)
        .env("TEMP", work)
        .env("TMPDIR", work)
        .env("SM_TEST_PLOTS", mode)
        .args([
            "test",
            "--locked",
            "-p",
            "supermedicine",
            "--lib",
            TEST,
            "--",
            "--exact",
            "--nocapture",
            "--color",
            "never",
        ])
        .stderr(Stdio::inherit())
        .output()?;
    io::stdout().write_all(&output.stdout)?;
    if !output.status.success() || !passed(&output.stdout) {
        return Err(format!("plot test did not pass in mode {mode}").into());
    }
    Ok(())
}

fn check_paths(work: &Path) -> Result<()> {
    // Native wheel members still need room under MAX_PATH on older Windows
    // configurations. Count UTF-16 units, not UTF-8 bytes.
    let longest = work.join("p/Lib/site-packages/sklearn/metrics/_pairwise_distances_reduction/_radius_neighbors_classmode.cp315-win_amd64.pyd");
    if longest.to_string_lossy().encode_utf16().count() >= 260 {
        return Err("choose a shorter TMP and TEMP directory for the plotting wheels".into());
    }
    Ok(())
}

fn with_fixture(check: impl FnOnce(&Path) -> Result<()>) -> Result<()> {
    let temp = tempfile::Builder::new().prefix("sm-p").tempdir()?;
    let result = check(temp.path());
    // TempDir::drop cannot report a cleanup failure, including when a check fails.
    match (result, temp.close()) {
        (result, Ok(())) => result,
        (Ok(()), Err(cleanup)) => Err(format!("plot fixture cleanup: {cleanup}").into()),
        (Err(check), Err(cleanup)) => {
            Err(format!("{check}\nplot fixture cleanup: {cleanup}").into())
        }
    }
}

pub(super) fn run(root: &Path) -> Result<()> {
    if !cfg!(all(windows, target_arch = "x86_64")) {
        return Err("plot-check uses Windows x64 binary packages".into());
    }
    let python = runtime("python.exe")?;
    let script = runtime("Rscript.exe")?;
    let source = r_home(&script)?;
    with_fixture(|work| {
        check_paths(work)?;
        // The installers must not share a working directory, HOME or temp files.
        let py_temp = work.join("py-tmp");
        let r_temp = work.join("r-tmp");
        fs::create_dir(&py_temp)?;
        fs::create_dir(&r_temp)?;
        python_and_r(
            || {
                require(
                    isolated(&python, &py_temp)?
                        .args(["-I", "-B", "-m", "venv"])
                        .arg(work.join("p")),
                    "create the plotting venv",
                )
            },
            || copy_r(source, &work.join("r")),
        )?;
        test(root, work, "missing")?;
        python_and_r(
            || install_python(work, &py_temp),
            || install_r(work, &r_temp),
        )?;
        test(root, work, "1")?;
        damage(work)?;
        test(root, work, "unusable")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preparation_overlaps_and_waits_for_both_errors_before_cleanup() {
        use std::{sync::mpsc, time::Duration};
        let (ready, started) = mpsc::channel();
        let (release, resume) = mpsc::channel();
        let timeout = Duration::from_secs(10);
        let mut fixture = PathBuf::new();
        let err = with_fixture(|work| {
            fixture = work.to_owned();
            let result = python_and_r(
                move || {
                    ready.send(())?;
                    resume.recv_timeout(timeout)?;
                    fs::write(work.join("finished"), b"done")?;
                    Err("wheel failed".into())
                },
                || {
                    started.recv_timeout(timeout)?;
                    release.send(())?;
                    Err("package failed".into())
                },
            );
            assert!(work.join("finished").is_file());
            result
        })
        .unwrap_err()
        .to_string();
        assert!(err.contains("Python: wheel failed") && err.contains("R: package failed"));
        assert!(!fixture.exists());
    }

    #[test]
    fn neither_installer_can_mask_a_failure() -> Result<()> {
        python_and_r(|| Ok(()), || Ok(()))?;
        assert!(python_and_r(|| Err("pip check".into()), || Ok(())).is_err());
        assert!(python_and_r(|| Ok(()), || Err("CRAN download".into())).is_err());
        Ok(())
    }

    #[test]
    fn accepts_windows_r_layouts_and_measures_utf16_path_lengths() {
        let root = Path::new("绘图 依赖");
        for relative in ["bin/Rscript.exe", "BIN/X64/Rscript.exe"] {
            assert_eq!(r_home(&root.join(relative)).unwrap(), root);
        }
        assert!(r_home(&root.join("Scripts/Rscript.exe")).is_err());
        assert!(check_paths(&root.join("图".repeat(85))).is_ok());
        assert!(check_paths(&root.join("图".repeat(150))).is_err());
    }

    #[test]
    fn a_filter_that_runs_no_tests_is_not_success() {
        assert!(passed(b"running 1 test\r\ntest result: ok. 1 passed; 0 failed; 0 ignored; 99 filtered out\r\n"));
        assert!(!passed(b"test result: ok. 0 passed; 0 failed; 0 ignored;"));
        assert!(!passed(b"test result: ok. 11 passed; 0 failed; 0 ignored;"));
        assert!(!passed(
            b"test result: FAILED. 1 passed; 1 failed; 0 ignored;"
        ));
    }

    #[test]
    fn r_copy_excludes_extra_packages_and_fixture_changes_never_reach_source() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let source = temp.path().join("原始 R");
        let dest = temp.path().join("临时 副本");
        for dir in [
            "bin/x64",
            "etc",
            "modules",
            "share",
            "library/base",
            "library/Matrix",
            "library/readr",
        ] {
            fs::create_dir_all(source.join(dir))?;
        }
        for (package, priority) in [
            ("base", "base"),
            ("Matrix", "recommended"),
            ("readr", "optional"),
        ] {
            fs::write(
                source.join("library").join(package).join("DESCRIPTION"),
                format!("Priority: {priority}\n"),
            )?;
        }
        copy_r(&source, &dest)?;
        assert!(dest.join("library/Matrix/DESCRIPTION").is_file());
        assert!(!dest.join("library/readr").exists());
        let file = "library/base/DESCRIPTION";
        fs::write(dest.join(file), "modified")?;
        assert_eq!(fs::read_to_string(source.join(file))?, "Priority: base\n");
        assert!(copy_r(&source, &source.join("recursive")).is_err());
        Ok(())
    }

    #[test]
    fn plot_manifests_have_matching_package_pins() -> Result<()> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let mut pinned = std::collections::BTreeSet::new();
        for wheel in WHEELS {
            let (name, version) = wheel.split_once("==").unwrap();
            assert!(pinned.insert(name) && !version.is_empty());
        }
        for tool in ["heatmap", "umap", "r_heatmap", "r_umap"] {
            let yaml = crate::read(root, &format!("external-tools/{tool}/tool.yaml"))?;
            let manifest: serde_json::Value = yaml_serde::from_str(&yaml)?;
            for dependency in manifest["dependencies"].as_array().unwrap() {
                let name = dependency.as_str().unwrap();
                if manifest["language"] == "python" {
                    assert!(pinned.contains(name), "{name}");
                } else {
                    assert!(R_PACKAGES.contains(&name), "{name}");
                }
            }
        }
        Ok(())
    }
}
