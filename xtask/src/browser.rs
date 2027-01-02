//! Run a compiled workbench against disposable storage, a loopback model and
//! a private headless Chrome profile. No Python, WebDriver or model key needed.
mod auth;
mod cdp;
mod conversations;
mod diagnostics;
mod external_tools;
mod figures;
mod fixture;
mod lifecycle;
mod logs;
mod native_tools;
mod navigation;
mod permissions;
mod providers;
mod reader_layout;
mod scenario;
mod studies;

use crate::Result;
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const LOCAL: &str = "127.0.0.1";
const POLL: Duration = Duration::from_millis(45);
const WAIT: Duration = Duration::from_secs(20);

fn executable(
    root: &Path,
    args: &[String],
    key: &str,
    variable: &str,
    defaults: Vec<PathBuf>,
) -> Result<PathBuf> {
    let explicit = args
        .as_chunks::<2>()
        .0
        .iter()
        .find(|a| a[0] == key)
        .map(|a| PathBuf::from(&a[1]))
        .or_else(|| {
            env::var_os(variable)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        });
    let path = explicit
        .or_else(|| defaults.into_iter().find(|p| p.is_file()))
        .ok_or_else(|| format!("Specify {key} PATH or set {variable}."))?;
    let path = if path.is_absolute() {
        path
    } else {
        root.join(path)
    };
    if !path.is_file() {
        return Err(format!("{key} must point to an existing executable file").into());
    }
    Ok(path.canonicalize()?)
}

fn chrome_paths() -> Vec<PathBuf> {
    let mut paths: Vec<_> = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(env::var_os)
        .map(|p| PathBuf::from(p).join("Google/Chrome/Application/chrome.exe"))
        .collect();
    paths.extend(
        [
            "/usr/bin/google-chrome",
            "/usr/bin/google-chrome-stable",
            "/usr/bin/chromium",
            "/usr/bin/chromium-browser",
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        ]
        .into_iter()
        .map(PathBuf::from),
    );
    paths
}

struct Process(Child);
impl Process {
    fn start(mut command: Command, folder: &Path, log: &str) -> Result<Self> {
        Ok(Self(
            command
                .current_dir(folder)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(fs::File::create(folder.join(log))?)
                .spawn()?,
        ))
    }
    fn wait_for<T>(&mut self, what: &str, mut read: impl FnMut() -> Option<T>) -> Result<T> {
        let until = Instant::now() + WAIT;
        loop {
            if let Some(exit) = self.0.try_wait()? {
                return Err(format!("{what} exited early ({exit})").into());
            }
            if let Some(value) = read() {
                return Ok(value);
            }
            if Instant::now() >= until {
                return Err(format!("Timed out waiting for {what}").into());
            }
            thread::sleep(POLL);
        }
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
        }
        let _ = self.0.wait();
    }
}

fn isolated(exe: &Path, folder: &Path) -> Command {
    let mut cmd = Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd.env_clear();
    for key in [
        "Path",
        "PATH",
        "SystemRoot",
        "WINDIR",
        "COMSPEC",
        "LANG",
        "LC_ALL",
    ] {
        if let Some(value) = env::var_os(key) {
            cmd.env(key, value);
        }
    }
    for key in [
        "HOME",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "XDG_CONFIG_HOME",
        "XDG_CACHE_HOME",
        "TEMP",
        "TMP",
        "TMPDIR",
    ] {
        cmd.env(key, folder);
    }
    cmd
}

// Keep the synthetic encryption key out of the browser's environment.
fn app_process(app: &Path, dir: &Path) -> Command {
    let mut cmd = isolated(app, dir);
    cmd.env("SM_DATA_DIR", dir.join("data"));
    #[cfg(unix)]
    if dir.join("model.key").is_file() {
        cmd.env("SM_MODEL_KEY_FILE", dir.join("model.key"));
    }
    cmd
}

#[cfg(unix)]
fn create_test_key(app: &Path, dir: &Path) -> Result<()> {
    let out = app_process(app, dir)
        .current_dir(dir)
        .args(["llm", "create-key-file"])
        .arg(dir.join("model.key"))
        .stdin(Stdio::null())
        .output()?;
    if !out.status.success() || !out.stderr.is_empty() || !dir.join("model.key").is_file() {
        return Err("Unable to prepare the isolated credential store".into());
    }
    Ok(())
}

fn cli(app: &Path, dir: &Path, group: &str, args: &[&str]) -> Result<serde_json::Value> {
    let out = app_process(app, dir)
        .current_dir(dir)
        .arg(group)
        .args(args)
        .stdin(Stdio::null())
        .output()?;
    if !out.status.success() {
        return Err(format!("Fixture command failed in {group}").into());
    }
    Ok(serde_json::from_slice(&out.stdout)?)
}

pub fn run(root: &Path, args: &[String]) -> Result<()> {
    let (pairs, rest) = args.as_chunks::<2>();
    if !rest.is_empty()
        || ["--bin", "--chrome", "--scenario"]
            .iter()
            .any(|flag| pairs.iter().filter(|pair| pair[0] == *flag).count() > 1)
        || pairs.iter().any(|a| match a[0].as_str() {
            "--bin" | "--chrome" => a[1].is_empty(),
            "--scenario" => !matches!(a[1].as_str(), "diagnostics" | "access" | "notes"),
            _ => true,
        })
    {
        return Err(
            "Expected browser [--bin PATH] [--chrome PATH] [--scenario diagnostics|access|notes]"
                .into(),
        );
    }
    let scenario = pairs
        .iter()
        .find(|p| p[0] == "--scenario")
        .map(|p| p[1].as_str());
    let diagnostics_only = scenario == Some("diagnostics");
    let app = executable(
        root,
        args,
        "--bin",
        "SM_DEV_BIN",
        ["debug", "release"]
            .into_iter()
            .map(|p| {
                root.join("target")
                    .join(p)
                    .join(format!("supermedicine{}", env::consts::EXE_SUFFIX))
            })
            .collect(),
    )?;
    let chrome = executable(root, args, "--chrome", "CHROME_PATH", chrome_paths())?;
    let folder = tempfile::Builder::new().prefix("sm-browser-").tempdir()?;
    #[cfg(unix)]
    let canonical = folder.path().canonicalize()?;
    #[cfg(unix)]
    let dir = canonical.as_path();
    #[cfg(not(unix))]
    let dir = folder.path();
    let downloads = dir.join("downloads");
    fs::create_dir(&downloads)?;
    if scenario == Some("access") {
        return auth::run(&app, &chrome, dir, &downloads);
    }
    #[cfg(unix)]
    if !diagnostics_only {
        create_test_key(&app, dir)?;
    }
    let model = fixture::Model::start()?;
    let mut server = app_process(&app, dir);
    server
        .args(["web", "--port", "0", "--allow-shutdown"])
        .env("SM_LLM_BASE_URL", model.url())
        .env("SM_LLM_PROVIDER", "demo")
        .env("SM_LLM_MODEL", "local")
        .env("SM_LLM_API_FORMAT", "openai");
    if diagnostics_only {
        diagnostics::configure(&mut server, dir, &model.url())?;
    }
    let mut server = Process::start(server, dir, "server.log")?;
    let port = server.wait_for("workbench server", || {
        let log = fs::read_to_string(dir.join("server.log")).ok()?;
        let address = log.split_once("WEB_SERVER_STARTED: http://127.0.0.1:")?.1;
        address
            .split_whitespace()
            .next()?
            .parse::<u16>()
            .ok()
            .filter(|p| *p > 0)
    })?;
    let origin = format!("http://{LOCAL}:{port}");
    let mut page = cdp::Page::launch(&chrome, dir, &downloads, &origin)?;
    let outcome = diagnostics::check(&mut page, diagnostics_only);
    let outcome = if diagnostics_only {
        outcome
    } else if scenario == Some("notes") {
        outcome.and_then(|()| lifecycle::editor(&mut page, &app, dir))
    } else {
        outcome
            .and_then(|()| permissions::check(&mut page, &app, dir))
            .and_then(|()| lifecycle::editor(&mut page, &app, dir))
            .and_then(|()| external_tools::check(&mut page, &app, dir))
            .and_then(|()| logs::check(&mut page, &app, dir))
            .and_then(|()| scenario::check(&mut page, &app, dir, &downloads, &model))
            .and_then(|()| providers::conflict(&mut page, &app, dir, &model))
            .and_then(|()| navigation::check(&mut page))
            .and_then(|()| figures::check(&mut page, &app, dir, &downloads))
            .and_then(|()| lifecycle::stop(&mut page, &mut server))
    };
    if outcome.is_err() {
        page.diagnostics();
        if let Err(reason) = model.check_requests(false) {
            crate::diagnostic::error("BROWSER_MODEL_FAILED", reason);
        }
    }
    page.close();
    drop(page);
    if server.0.try_wait()?.is_none() {
        fixture::shutdown(port, &mut server);
    }
    outcome?;
    if scenario.is_some() {
        model.inventories(0)?;
        return model.check_idle();
    }
    model.verify()?;
    println!(
        "[INFO]BROWSER_TESTS_PASSED: Headless Chrome checked workspace isolation, records, uploads, reader, chat, downloads, theme and statistics."
    );
    Ok(())
}
