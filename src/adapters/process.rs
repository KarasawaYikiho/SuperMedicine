//! Shell-free, one-request execution. Command paths and allowed arguments
//! originate outside the JSON body. Claude prompts are sent over stdin.
use super::{DENIED, Failure, INVALID, LIMIT, MAX_BYTES, Options, Outcome, files, safe_text};
use process_wrap::std::{CommandWrap, KillOnDrop};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

const UNAVAILABLE: Failure = Failure(
    "unavailable",
    "runtime_unavailable",
    "未找到可用的 Claude Code 程序，独立模式仍可使用。",
);
const START: Failure = Failure(
    "runtime_error",
    "runtime_os_error",
    "无法启动或读取外部程序。",
);
const FAILED: Failure = Failure("runtime_error", "runtime_error", "外部程序未成功完成。");
const TIMEOUT: Failure = Failure("timeout", "timeout", "外部程序超时，已停止等待。");

fn executable(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.is_symlink() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0
            || !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            return false;
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return false;
        }
    }
    true
}

fn claude_path() -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "claude.exe"
    } else {
        "claude"
    };
    env::split_paths(&env::var_os("PATH")?)
        .filter(|directory| directory.is_absolute())
        .map(|directory| directory.join(name))
        .find(|path| executable(path))
}

pub(super) fn runtime_status() -> Value {
    json!({"command":"claude","available":claude_path().is_some(),"required_for_core":false,
        "unavailable_is_core_failure":false,"probed_by_execution":false})
}

fn timeout(params: &Value) -> Duration {
    let seconds = params["timeout"]
        .as_f64()
        .filter(|v| v.is_finite() && *v > 0.)
        .unwrap_or(30.);
    Duration::from_secs_f64(seconds.clamp(0.01, 120.))
}

fn argv(value: &Value) -> Outcome<Vec<String>> {
    let args = match value {
        Value::String(s) if !s.contains(['\'', '"']) => {
            s.split_whitespace().map(str::to_owned).collect()
        }
        Value::Array(values) => values
            .iter()
            .map(|v| v.as_str().map(str::to_owned).ok_or(INVALID))
            .collect::<Outcome<Vec<_>>>()?,
        _ => return Err(INVALID),
    };
    if args.is_empty() || args.len() > 128 || args.iter().any(|v| v.is_empty() || v.contains('\0'))
    {
        return Err(INVALID);
    }
    Ok(args)
}

pub(super) fn command(options: &Options, params: &Value) -> Outcome<Value> {
    let args = argv(&params["command"])?;
    if args[0].eq_ignore_ascii_case("echo") {
        return Ok(json!(safe_text(&(args[1..].join(" ") + "\n"))));
    }
    let path = options.allow_command.as_deref().ok_or(DENIED)?;
    if Path::new(&args[0]) != path || args[1..] != options.allow_arg || !executable(path) {
        return Err(DENIED);
    }
    let dir = files::workdir(options, params)?;
    let result = execute(path, &args[1..], &dir, None, timeout(params))?;
    Ok(json!(safe_text(&result)))
}

pub(super) fn claude(options: &Options, params: &Value) -> Outcome<Value> {
    claude_with(options, params, claude_path, execute)
}

fn claude_with(
    options: &Options,
    params: &Value,
    locate: impl FnOnce() -> Option<PathBuf>,
    launch: impl FnOnce(&Path, &[String], &Path, Option<String>, Duration) -> Outcome<String>,
) -> Outcome<Value> {
    let dry = params
        .get("dry_run")
        .map(|v| v.as_bool().ok_or(INVALID))
        .transpose()?
        .unwrap_or(false);
    if !dry && !options.allow_claude {
        return Err(DENIED);
    }
    let prompt = params
        .get("prompt")
        .or_else(|| params.get("task"))
        .and_then(Value::as_str)
        .filter(|v| !v.trim().is_empty() && v.len() <= 32_768 && !v.contains('\0'))
        .ok_or(INVALID)?;
    let duration = timeout(params);
    let path = locate().ok_or(UNAVAILABLE)?;
    let args = [
        "--print".into(),
        "--tools".into(),
        String::new(),
        "--disable-slash-commands".into(),
    ];
    if dry {
        return Ok(
            json!({"dry_run":true,"command":["claude","--print","--tools","","--disable-slash-commands"],
        "prompt_source":"stdin","timeout_seconds":duration.as_secs_f64(),"sent":false}),
        );
    }
    if super::sensitive(prompt) {
        return Err(Failure("denied", "sensitive_input", "请先移除可能的凭据。"));
    }
    let directory = files::root(options)?;
    let output = launch(&path, &args, &directory, Some(prompt.into()), duration)?;
    Ok(json!(safe_text(&output)))
}

fn receive(mut reader: impl Read) -> Outcome<Vec<u8>> {
    let mut bytes = Vec::new();
    reader
        .by_ref()
        .take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| START)?;
    if bytes.len() > MAX_BYTES {
        return Err(LIMIT);
    }
    Ok(bytes)
}

fn execute(
    path: &Path,
    args: &[String],
    dir: &Path,
    input: Option<String>,
    timeout: Duration,
) -> Outcome<String> {
    let mut command = Command::new(path);
    command
        .args(args)
        .current_dir(dir)
        .env_clear()
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        });
    for key in [
        "PATH",
        "SystemRoot",
        "WINDIR",
        "TEMP",
        "TMP",
        "TMPDIR",
        "HOME",
        "USERPROFILE",
        "LOCALAPPDATA",
        "APPDATA",
        "LANG",
        "LC_ALL",
    ] {
        if let Some(value) = env::var_os(key) {
            command.env(key, value);
        }
    }
    // An adapter can launch helpers that inherit its pipes. Give one request
    // its own process group so a timeout also closes those descendant pipes.
    let mut group = CommandWrap::from(command);
    #[cfg(windows)]
    group
        .wrap(process_wrap::std::CreationFlags(0x0800_0000))
        .wrap(process_wrap::std::JobObject);
    #[cfg(unix)]
    group.wrap(process_wrap::std::ProcessGroup::leader());
    let mut child = group.wrap(KillOnDrop).spawn().map_err(|_| START)?;
    let end = Instant::now() + timeout;
    let outcome = (|| -> Outcome<String> {
        let stdout = child.stdout().take().ok_or(START)?;
        let stderr = child.stderr().take().ok_or(START)?;
        let (sender, receiver) = mpsc::channel();
        let out = sender.clone();
        thread::Builder::new()
            .spawn(move || {
                let _ = out.send((true, receive(stdout)));
            })
            .map_err(|_| START)?;
        let err = sender.clone();
        thread::Builder::new()
            .spawn(move || {
                let _ = err.send((false, receive(stderr)));
            })
            .map_err(|_| START)?;
        let count = if let Some(input) = input {
            let mut stdin = child.stdin().take().ok_or(START)?;
            thread::Builder::new()
                .spawn(move || {
                    let sent = stdin
                        .write_all(input.as_bytes())
                        .map(|_| Vec::new())
                        .map_err(|_| START);
                    let _ = sender.send((false, sent));
                })
                .map_err(|_| START)?;
            3
        } else {
            2
        };
        let mut output = Vec::new();
        for _ in 0..count {
            let (is_output, result) = receiver
                .recv_timeout(end.saturating_duration_since(Instant::now()))
                .map_err(|_| TIMEOUT)?;
            let data = result?;
            if is_output {
                output = data
            }
        }
        loop {
            if let Some(status) = child.try_wait().map_err(|_| START)? {
                if !status.success() {
                    return Err(FAILED);
                }
                return Ok(String::from_utf8_lossy(&output).into_owned());
            }
            if Instant::now() >= end {
                return Err(TIMEOUT);
            }
            thread::sleep(Duration::from_millis(5));
        }
    })();
    if outcome.is_err() {
        let _ = child.kill();
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    // The test executable doubles as a helper without a shell or an extra
    // runtime. The test runner accepts an arbitrary --skip marker.
    fn helper_args(role: &str, port: u16) -> Vec<String> {
        vec![
            "--exact".into(),
            "adapters::process::tests::process_tree_fixture".into(),
            "--skip".into(),
            format!("sm-adapter-{role}-{port}"),
        ]
    }

    #[test]
    fn process_tree_fixture() {
        let Some(marker) =
            env::args().find_map(|s| s.strip_prefix("sm-adapter-").map(str::to_owned))
        else {
            return;
        };
        let (role, port) = marker.split_once('-').unwrap();
        let port: u16 = port.parse().unwrap();
        if role == "parent" {
            let mut command = Command::new(env::current_exe().unwrap());
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                command.creation_flags(0x0800_0000);
            }
            command.args(helper_args("leaf", port)).status().unwrap();
        } else if role == "leaf" {
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            stream.write_all(b"ready").unwrap();
            thread::sleep(Duration::from_secs(8));
            drop(stream);
        }
    }

    #[test]
    fn adapter_timeout_stops_the_descendant_holding_the_pipe() {
        use std::io::ErrorKind;
        let temp = tempfile::tempdir().unwrap();
        let server = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = server.local_addr().unwrap().port();
        // Read the handshake before process termination. Windows can discard
        // unread data when an aborted socket is reset.
        let runner = thread::spawn(move || {
            execute(
                &env::current_exe().unwrap(),
                &helper_args("parent", port),
                temp.path(),
                None,
                Duration::from_secs(2),
            )
        });
        server.set_nonblocking(true).unwrap();
        let mut socket = loop {
            match server.accept() {
                Ok((socket, _)) => break socket,
                Err(e) if e.kind() == ErrorKind::WouldBlock && !runner.is_finished() => {
                    thread::sleep(Duration::from_millis(10))
                }
                Err(e) => panic!("descendant did not start: {e}"),
            }
        };
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(1)))
            .unwrap();
        let mut ready = [0; 5];
        socket.read_exact(&mut ready).unwrap();
        assert_eq!(&ready, b"ready");
        assert_eq!(runner.join().unwrap().unwrap_err().1, "timeout");
        match socket.read(&mut ready) {
            Ok(0) => (),
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::ConnectionAborted | ErrorKind::ConnectionReset
                ) => {}
            other => panic!("descendant still holds a socket after timeout: {other:?}"),
        }
    }

    #[test]
    fn process_runs_only_an_exactly_granted_argument_vector() {
        let temp = tempfile::tempdir().unwrap();
        let test_program = std::env::current_exe().unwrap();
        let filter = "process_runs_only_an_exactly_granted_argument_vector";
        let options = Options {
            project_dir: Some(temp.path().into()),
            allow_command: Some(test_program.clone()),
            allow_arg: vec!["--list".into(), filter.into()],
            ..Default::default()
        };
        let refused = json!({"command":[test_program,"--help"]});
        assert_eq!(
            command(&options, &refused).unwrap_err().1,
            "permission_denied"
        );
        let denied = json!({"command":[test_program,"--list",filter],"workdir":".."});
        assert_eq!(command(&options, &denied).unwrap_err().1, "sandbox_denied");
        let allowed = json!({"command":[test_program,"--list",filter]});
        let output = command(&options, &allowed).unwrap();
        assert!(output.as_str().unwrap().contains(filter));
    }
    #[test]
    fn check_consent_before_runtime_and_preview_without_leaking_prompt() {
        let options = Options::default();
        let reply = claude_with(
            &options,
            &json!({"prompt":"hello"}),
            || panic!("probed before consent"),
            execute,
        );
        assert_eq!(reply.unwrap_err().1, "permission_denied");
        let data = json!({"dry_run":true,"prompt":"private sample","timeout":500});
        let result = claude_with(
            &options,
            &data,
            || Some("fixture".into()),
            |_, _, _, _, _| panic!("dry run started an external process"),
        )
        .unwrap();
        assert_eq!(result["timeout_seconds"], 120.);
        assert!(!result.to_string().contains("private sample"));
        assert_eq!(
            claude_with(&options, &data, || None, execute)
                .unwrap_err()
                .1,
            "runtime_unavailable"
        );
    }
    #[test]
    fn authorized_runtime_is_bounded_and_decoupled_from_credentials() {
        let temp = tempfile::tempdir().unwrap();
        let options = Options {
            project_dir: Some(temp.path().into()),
            allow_claude: true,
            ..Default::default()
        };
        let args = json!({"prompt":"synthetic task","timeout":-1});
        let result = claude_with(
            &options,
            &args,
            || Some("fixture".into()),
            |path, argv, cwd, input, timeout| {
                assert_eq!(path, Path::new("fixture"));
                assert_eq!(cwd, temp.path().canonicalize().unwrap());
                assert_eq!(timeout, Duration::from_secs(30));
                assert_eq!(input.as_deref(), Some("synthetic task"));
                assert!(!argv.iter().any(|arg| arg.contains("synthetic task")));
                Ok("token=private_marker".into())
            },
        )
        .unwrap();
        assert_eq!(result, "<redacted>");
        assert_eq!(
            claude_with(
                &options,
                &args,
                || Some("fixture".into()),
                |_, _, _, _, _| Err(TIMEOUT)
            )
            .unwrap_err()
            .1,
            "timeout"
        );
        assert_eq!(
            claude_with(
                &options,
                &json!({"prompt":"api_key=private_marker"}),
                || Some("fixture".into()),
                |_, _, _, _, _| panic!("secret sent")
            )
            .unwrap_err()
            .1,
            "sensitive_input"
        );
    }
}
