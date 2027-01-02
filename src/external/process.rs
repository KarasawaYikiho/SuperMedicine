//! Deliberately no shell, shell shims, package installation or dependency
//! probes during discovery. These limits bound what the host collects, not
//! the privileges of user-approved code.
use super::{
    Error, Invocation, Result,
    manifest::{self, Snapshot},
};
use crate::{checksum::sha256, research::sensitive_input};
use base64::{Engine, engine::general_purpose::STANDARD};
use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop};
use serde_json::{Value, json};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
    time::timeout,
};

const STREAM_LIMIT: usize = 1024 * 1024;
const FILE_LIMIT: usize = 8 * 1024 * 1024;
const FAILED: Error = Error::Invalid("无法启动外部工具，请检查运行环境。");
const OUTPUT: Error = Error::Invalid("外部工具输出缺失、格式有误、包含敏感内容或超过上限。");

pub(super) fn runtime(language: &str) -> Option<PathBuf> {
    let names: &[&str] = match (language, cfg!(windows)) {
        ("python", true) => &["python.exe", "python3.exe"],
        ("python", false) => &["python3", "python"],
        ("r", true) => &["Rscript.exe"],
        ("r", false) => &["Rscript"],
        _ => return None,
    };
    let path = env::var_os("PATH")?;
    for dir in env::split_paths(&path).filter(|dir| dir.is_absolute()) {
        // Skip Windows app execution aliases which can open the Store.
        if cfg!(windows)
            && dir
                .to_string_lossy()
                .to_ascii_lowercase()
                .contains("windowsapps")
        {
            continue;
        }
        for name in names {
            let file = dir.join(name);
            let Ok(meta) = file.metadata() else { continue };
            if !meta.is_file() || meta.len() == 0 {
                continue;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if meta.permissions().mode() & 0o111 == 0 {
                    continue;
                }
            }
            // Keep the original path to preserve virtual environment semantics.
            return Some(file);
        }
    }
    None
}

pub(super) fn identity(path: &Path) -> Result<String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    const MAX_RUNTIME: u64 = 128 * 1024 * 1024;
    let file = fs::File::open(path).map_err(|_| FAILED)?;
    let meta = file.metadata().map_err(|_| FAILED)?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_RUNTIME {
        return Err(FAILED);
    }
    let resolved = path.canonicalize().map_err(|_| FAILED)?;
    let modified = meta.modified().map_err(|_| FAILED)?;
    let mut bytes = file.take(MAX_RUNTIME + 1);
    let mut buffer = [0; 16384];
    let mut digest = Sha256::new();
    let mut seen = 0;
    loop {
        let n = bytes.read(&mut buffer).map_err(|_| FAILED)?;
        if n == 0 {
            break;
        }
        seen += n as u64;
        digest.update(&buffer[..n]);
    }
    if seen != meta.len() {
        return Err(FAILED);
    }
    let hash = crate::checksum::hex(&digest.finalize());
    Ok(sha256(
        format!("{path:?}:{resolved:?}:{hash}:{modified:?}").as_bytes(),
    ))
}

async fn collect(stream: impl AsyncRead + Unpin) -> io::Result<Vec<u8>> {
    let mut buf = Vec::new();
    stream
        .take(STREAM_LIMIT as u64 + 1)
        .read_to_end(&mut buf)
        .await?;
    if buf.len() > STREAM_LIMIT {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    Ok(buf)
}

fn safe_text(data: Vec<u8>) -> Result<String> {
    let text = String::from_utf8(data).map_err(|_| OUTPUT)?;
    if sensitive_input(&text) || text.contains("Traceback (most recent call last)") {
        return Err(OUTPUT);
    }
    Ok(text)
}

// Failure reports are untrusted. Publish only declared package names and
// host-written guidance, never interpreter errors, stack traces or paths.
fn dependency_failure(result: &mut Value, stdout: &[u8], declared: &[String]) {
    let Ok(report) = serde_json::from_slice::<Value>(stdout) else {
        return;
    };
    let Some(packages) = report["packages"].as_array() else {
        return;
    };
    if packages.is_empty() || packages.len() > declared.len() {
        return;
    }
    let mut names = Vec::new();
    for package in packages {
        let Some(name) = package.as_str() else { return };
        if !manifest::safe_name(name)
            || sensitive_input(name)
            || !declared.iter().any(|dep| dep == name)
            || names.contains(&name)
        {
            return;
        }
        names.push(name);
    }
    let names = names.join("、");
    let (key, guidance) = match report["status"].as_str() {
        Some("missing") => (
            "missing_dependencies",
            format!("缺少依赖包 {names}，请在所选解释器环境中补齐后重新检查。"),
        ),
        Some("unusable") => (
            "unusable_dependencies",
            format!(
                "依赖包 {names} 无法加载或缺少所需功能，请检查包版本、关联依赖和解释器兼容性。"
            ),
        ),
        _ => return,
    };
    result["dependency_status"] = report["status"].clone();
    result[key] = json!(packages);
    result["dependency_message"] = json!(guidance);
}

fn child_path(executable: &Path, language: &str) -> Result<std::ffi::OsString> {
    let dir = executable.parent().ok_or(FAILED)?;
    // Unix Rscript delegates to the R launcher, which needs system tools
    // such as uname. Do not inherit a shell profile or the user's full PATH.
    if cfg!(unix) && language == "r" {
        env::join_paths([dir, Path::new("/usr/bin"), Path::new("/bin")]).map_err(|_| FAILED)
    } else {
        Ok(dir.as_os_str().to_owned())
    }
}

// Catch wrong extensions and truncated files before the host labels the
// download. A signature check does not establish the safety of its contents.
pub(super) fn validate_output(format: &str, bytes: &[u8]) -> Result<()> {
    let valid = match format {
        "png" => {
            bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
                && bytes.ends_with(b"\0\0\0\0IEND\xaeB`\x82")
        }
        "jpg" => bytes.starts_with(b"\xff\xd8\xff") && bytes.ends_with(b"\xff\xd9"),
        "json" | "svg" | "txt" | "csv" | "tsv" => {
            let text = std::str::from_utf8(bytes).map_err(|_| OUTPUT)?;
            if sensitive_input(text) || text.contains("Traceback (most recent call last)") {
                return Err(OUTPUT);
            }
            match format {
                "json" => serde_json::from_slice::<serde::de::IgnoredAny>(bytes).is_ok(),
                "svg" => {
                    use quick_xml::events::Event;
                    let mut reader = quick_xml::Reader::from_reader(bytes);
                    reader.config_mut().trim_text(true);
                    loop {
                        match reader.read_event() {
                            Ok(Event::Start(tag) | Event::Empty(tag)) => {
                                break tag.local_name().as_ref() == "svg";
                            }
                            Ok(
                                Event::Decl(_)
                                | Event::Comment(_)
                                | Event::DocType(_)
                                | Event::PI(_),
                            ) => {}
                            _ => break false,
                        }
                    }
                }
                _ => true,
            }
        }
        _ => false,
    };
    valid.then_some(()).ok_or(OUTPUT)
}

// Also signal the process group on future cancellation. A venv launcher can
// be a separate process from the interpreter that owns the data and pipes.
struct Running {
    child: Box<dyn ChildWrapper>,
    finished: bool,
}

impl Drop for Running {
    fn drop(&mut self) {
        if !self.finished {
            let _ = self.child.start_kill();
        }
    }
}

pub(super) async fn execute(
    executable: &Path,
    tool: &Snapshot,
    request: &Invocation,
    args: &[String],
    limit: Duration,
) -> Result<Value> {
    execute_until(executable, tool, request, args, async move {
        tokio::time::sleep(limit).await;
    })
    .await
}

// Start the deadline when the pipes and process group are ready. A cancelled
// request drops Running and reaps the same group as a deadline expiry.
pub(super) async fn execute_until(
    executable: &Path,
    tool: &Snapshot,
    request: &Invocation,
    args: &[String],
    expires: impl Future<Output = ()>,
) -> Result<Value> {
    let dir = tempfile::tempdir().map_err(|_| FAILED)?;
    let root = dir.path();
    let runner = tool.manifest.runner();
    fs::write(root.join(runner), &tool.script).map_err(|_| FAILED)?;
    if let Some(text) = &request.input {
        fs::write(root.join(request.input_name()), text).map_err(|_| FAILED)?;
    }
    let output = request.output_name().map(|name| root.join(name));
    let mut command = Command::new(executable);
    command
        .current_dir(root)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for key in [
        "HOME",
        "USERPROFILE",
        "R_USER",
        "TMP",
        "TEMP",
        "TMPDIR",
        "MPLCONFIGDIR",
        "NUMBA_CACHE_DIR",
        "XDG_CACHE_HOME",
    ] {
        command.env(key, root);
    }
    command.env("MPLBACKEND", "Agg");
    command.env("PATH", child_path(executable, &tool.manifest.language)?);
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if tool.manifest.language == "r" {
        #[cfg(target_os = "linux")]
        command.env("LC_ALL", "C.UTF-8");
        #[cfg(target_os = "macos")]
        command.env("LC_ALL", "en_US.UTF-8");
    }
    #[cfg(windows)]
    {
        // Several Windows R packages use this non-sensitive architecture
        // flag even when unloading. Without it R can crash after printing.
        for key in ["SystemRoot", "WINDIR", "PROCESSOR_ARCHITECTURE"] {
            if let Some(value) = env::var_os(key) {
                command.env(key, value);
            }
        }
    }
    if tool.manifest.language == "python" {
        command.args(["-I", "-B", "-X", "utf8"]);
    } else {
        command.arg("--vanilla");
    }
    command.arg(runner).args(args);
    let mut command = CommandWrap::from(command);
    command.wrap(KillOnDrop);
    #[cfg(windows)]
    command
        .wrap(process_wrap::tokio::CreationFlags(0x08000000)) // CREATE_NO_WINDOW
        .wrap(process_wrap::tokio::JobObject);
    #[cfg(unix)]
    command.wrap(process_wrap::tokio::ProcessGroup::leader());
    let mut running = Running {
        child: command.spawn().map_err(|_| FAILED)?,
        finished: false,
    };
    let child = &mut running.child;
    let stdout = child.stdout().take().ok_or(FAILED)?;
    let stderr = child.stderr().take().ok_or(FAILED)?;
    let wait = async {
        let drain = async { tokio::try_join!(collect(stdout), collect(stderr), child.wait()) };
        tokio::pin!(drain);
        loop {
            tokio::select! {
                result = &mut drain => return result,
                () = tokio::time::sleep(Duration::from_millis(50)), if output.is_some() => {
                    if let Some(path) = &output && fs::symlink_metadata(path).is_ok_and(|m| m.len() > FILE_LIMIT as u64) {
                        return Err(io::ErrorKind::FileTooLarge.into());
                    }
                }
            }
        }
    };
    let outcome = tokio::select! {
        result = wait => Some(result),
        () = expires => None,
    };
    let (stdout, _, status) = match outcome {
        Some(Ok(result)) => result,
        problem => {
            // Explicitly reap on the error path as well. kill_on_drop also
            // covers cancellation when the owning request future is dropped.
            let _ = child.start_kill();
            running.finished = matches!(
                timeout(Duration::from_secs(2), child.wait()).await,
                Ok(Ok(_))
            );
            return Err(if problem.is_none() {
                Error::Invalid("外部工具运行超时，已停止等待。")
            } else {
                OUTPUT
            });
        }
    };
    running.finished = true;
    // Never return raw stderr, interpreter diagnostics or an unsuccessful file.
    let success = status.success();
    let mut result = json!({
        "status":if success {"completed"} else {"failed"},
        "exit_code":status.code(), "tool_id":tool.manifest.id, "language":tool.manifest.language,
        "digest":tool.digest,
        "dependency_status":if !request.check_dependencies {"unchecked"} else if success {"check_completed"} else {"check_failed"},
    });
    if success {
        result["stdout"] = Value::String(safe_text(stdout)?);
        if let Some(path) = output {
            let bytes = manifest::read_file(&path, FILE_LIMIT).map_err(|_| OUTPUT)?;
            validate_output(request.output_format.as_deref().ok_or(OUTPUT)?, &bytes)?;
            result["output"] = json!({"format":request.output_format,"bytes":bytes.len(),"base64":STANDARD.encode(bytes)});
        }
    } else if status.code() == Some(2) {
        dependency_failure(&mut result, &stdout, &tool.manifest.dependencies);
    }
    Ok(result)
}

#[test]
fn dependency_reports_must_match_the_manifest_and_omit_private_details() {
    let declared = ["readr".to_owned(), "umap".to_owned()];
    for packages in [
        json!([]),
        json!(["other"]),
        json!(["umap", "umap"]),
        json!(["readr", 1]),
        json!(["../private"]),
        json!("readr"),
    ] {
        let mut result = json!({});
        let report = json!({"status":"missing","packages":packages});
        dependency_failure(&mut result, report.to_string().as_bytes(), &declared);
        assert_eq!(result, json!({}));
    }
    let mut result = json!({});
    dependency_failure(
        &mut result,
        br#"{"status":"unusable","packages":["readr"],"error":"private"}"#,
        &declared,
    );
    assert_eq!(result["dependency_status"], "unusable");
    assert_eq!(result["unusable_dependencies"], json!(["readr"]));
    assert!(
        result["dependency_message"]
            .as_str()
            .unwrap()
            .contains("兼容性")
    );
    assert!(!result.to_string().contains("private"));
}

#[cfg(all(test, unix))]
#[test]
fn only_r_gets_a_minimal_system_path_for_its_launcher() {
    let bin = Path::new("/opt/custom runtime/bin");
    let path = child_path(&bin.join("Rscript"), "r").unwrap();
    assert_eq!(
        env::split_paths(&path).collect::<Vec<_>>(),
        [bin, Path::new("/usr/bin"), Path::new("/bin")]
    );
    assert_eq!(
        child_path(&bin.join("python3"), "python").unwrap(),
        bin.as_os_str()
    );
}
