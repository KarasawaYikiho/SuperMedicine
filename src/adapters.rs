//! Host adapters share the same argument and JSON contract. Authority belongs
//! to the invoking host. Request bodies cannot grant access to files or tools.
mod catalog;
mod files;
mod process;
#[cfg(test)]
mod tests;

use clap::{Args, Subcommand, ValueEnum};
use regex::Regex;
use serde_json::{Value, json};
use std::{
    io::{self, IsTerminal, Read},
    path::PathBuf,
    sync::LazyLock,
};

const MAX_BYTES: usize = 1_048_576;
type Outcome<T> = Result<T, Failure>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum, Default)]
enum Platform {
    #[default]
    Standalone,
    Opencode,
    ClaudeCode,
}

impl Platform {
    fn name(self) -> &'static str {
        match self {
            Self::Standalone => "standalone",
            Self::Opencode => "opencode",
            Self::ClaudeCode => "claude-code",
        }
    }
}

#[derive(Args, Default)]
pub struct Options {
    /// 选择宿主。仅显式选择 Claude Code 才会检查其运行环境。
    #[arg(long, value_enum, default_value = "standalone")]
    platform: Platform,
    /// 本次授权的独立本地项目目录。
    #[arg(long)]
    project_dir: Option<PathBuf>,
    /// 允许在指定项目目录内读取文本和搜索。
    #[arg(long, requires = "project_dir")]
    allow_read: bool,
    /// 允许本次写入或编辑一个指定的项目内文件。
    #[arg(long, requires = "project_dir", value_name = "FILE")]
    allow_write: Option<PathBuf>,
    /// 允许本次执行一个绝对路径下的程序，参数须逐一匹配。
    #[arg(long, requires = "project_dir", value_name = "EXE")]
    allow_command: Option<PathBuf>,
    /// 按顺序重复，精确授权每个参数。参数以短横线开头时使用等号。
    #[arg(long, requires = "allow_command", value_name = "ARG")]
    allow_arg: Vec<String>,
    /// 允许通过当前 Claude Code 账号发送本次请求。
    #[arg(long, requires = "project_dir")]
    allow_claude: bool,
    /// 允许经宿主注入的编排器派发一次任务。
    #[arg(long)]
    allow_task: bool,
    #[command(subcommand)]
    action: Option<Action>,
}

#[derive(Subcommand)]
enum Action {
    /// 查看静态平台注册信息，不探测外部运行环境。
    List {
        /// 仅列出内置的独立模式
        #[arg(long)]
        core_only: bool,
    },
    /// 查看当前宿主的实际能力及限制。
    Capabilities,
    /// 查看本次授权范围，不返回本地路径。
    Permissions,
    /// 从标准输入读取工具参数 JSON。
    ToolCall {
        /// 当前宿主声明的工具 ID
        tool_id: String,
    },
    /// 查阅声明过的技能。
    SkillLoad {
        /// 要查阅的技能名称
        name: String,
    },
    /// 从标准输入读取任务 JSON。
    SubagentDispatch {
        /// 要接收任务的角色 ID
        agent_id: String,
    },
}

#[derive(Debug, Clone, Copy)]
struct Failure(&'static str, &'static str, &'static str);

const INVALID: Failure = Failure("error", "invalid_input", "请核对操作、字段类型及输入大小。");
const DENIED: Failure = Failure("denied", "permission_denied", "此次操作未获授权。");
const OUTSIDE: Failure = Failure(
    "denied",
    "sandbox_denied",
    "请使用授权项目内的普通文件和目录。",
);
const IO: Failure = Failure("error", "io_error", "无法访问指定资源，未完成操作。");
const LIMIT: Failure = Failure("error", "resource_limit", "输入或输出超过单次处理上限。");
const UNSUPPORTED: Failure = Failure("error", "unsupported_tool", "当前平台不支持此工具。");

impl Failure {
    fn json(self) -> Value {
        json!({"status":self.0,"error_code":self.1,"error":self.2,"retryable":matches!(self.0,"unavailable"|"timeout"|"runtime_error")})
    }
}

fn sensitive(text: &str) -> bool {
    static CREDENTIAL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r#"(?i)(?:authorization|password|passwd|api[_ -]?key|access[_ -]?key|private[_ -]?key|token|secret|cookie|credentials?|signature|密钥|密码)["']?\s*(?:[:=：]|$)|(?:bearer|basic)\s+[a-z0-9_.+/-]{6,}|(?:sk-|gh[pousr]_|glpat-|xox[baprs]-|ya29\.)[a-z0-9_.-]{6,}|(?:AKIA|ASIA)[0-9A-Z]{16}|https?://\S*[?@]|-----BEGIN [A-Z ]*PRIVATE KEY"#
    ).unwrap()
    });
    CREDENTIAL.is_match(text)
}

fn safe_text(text: &str) -> String {
    if sensitive(text) {
        "<redacted>".into()
    } else {
        text.to_owned()
    }
}

fn sanitized(value: &Value) -> Value {
    match value {
        Value::String(text) => Value::String(safe_text(text)),
        Value::Array(values) => Value::Array(values.iter().map(sanitized).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, value)| {
                    let safe = safe_text(key);
                    if safe != *key {
                        (safe, json!("<redacted>"))
                    } else {
                        (safe, sanitized(value))
                    }
                })
                .collect(),
        ),
        _ => value.clone(),
    }
}

/// Bridges are supplied by trusted Rust hosts, never named or loaded by input.
pub trait Orchestrator {
    fn dispatch(&self, agent_id: &str, task: &Value) -> Result<Value, BridgeError>;
}

#[derive(Debug)]
pub struct BridgeError;

/// CLI entry point. Discovery and document reads never wait for standard input.
pub fn run(options: Options) -> Value {
    if matches!(&options.action,Some(Action::ToolCall{tool_id}) if matches!(tool_id.as_str(),"opencode.capabilities"|"claude.capabilities"|"claude.runtime_status"))
    {
        return invoke(&options, &json!({}), None);
    }
    let input = if matches!(
        options.action,
        Some(Action::ToolCall { .. } | Action::SubagentDispatch { .. })
    ) {
        let stdin = io::stdin();
        if stdin.is_terminal() {
            return INVALID.json();
        }
        match read_request(stdin.lock()) {
            Ok(input) => input,
            Err(error) => return error.json(),
        }
    } else {
        json!({})
    };
    invoke(&options, &input, None)
}

fn read_request(reader: impl Read) -> Outcome<Value> {
    let mut data = Vec::new();
    reader
        .take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut data)
        .map_err(|_| IO)?;
    if data.len() > MAX_BYTES {
        return Err(LIMIT);
    }
    serde_json::from_slice(&data).map_err(|_| INVALID)
}

/// The same protocol is available in process. Only the host can inject a bridge.
pub fn invoke(options: &Options, input: &Value, bridge: Option<&dyn Orchestrator>) -> Value {
    let platform = options.platform;
    let tool = match &options.action {
        Some(Action::ToolCall { tool_id }) => Some(tool_id.as_str()),
        Some(Action::SkillLoad { .. }) => Some("skill"),
        Some(Action::SubagentDispatch { .. }) => Some("task"),
        _ => None,
    };
    let result = if !input.is_object() {
        Err(INVALID)
    } else {
        match &options.action {
            None => Ok(catalog::registrations(false)),
            Some(Action::List { core_only }) => Ok(catalog::registrations(*core_only)),
            Some(Action::Permissions) => {
                Ok(json!({"project_selected":options.project_dir.is_some(),
                "read":options.allow_read,"write_target_selected":options.allow_write.is_some(),
                "command_selected":options.allow_command.is_some(),"claude_invoke":options.allow_claude,
                "task":options.allow_task && bridge.is_some(),"persistent":false}))
            }
            Some(Action::Capabilities) => Ok(catalog::capabilities(platform, bridge.is_some())),
            Some(Action::ToolCall { tool_id }) => call(options, tool_id, input, bridge),
            Some(Action::SkillLoad { name }) => catalog::skill(platform, name),
            Some(Action::SubagentDispatch { agent_id }) => {
                catalog::task(options, agent_id, input, bridge)
            }
        }
    };
    let mut reply = match result {
        Ok(result)
            if tool == Some("task")
                && matches!(result["status"].as_str(), Some("unavailable" | "degraded")) =>
        {
            result
        }
        Ok(result) => json!({"status":"ok","result":result}),
        Err(failure) => failure.json(),
    };
    reply["platform"] = json!(platform.name());
    if let Some(tool) = tool {
        reply["tool"] = json!(if catalog::known(tool) {
            tool
        } else {
            "unknown"
        });
        reply["metadata"] =
            json!({"security":{"permission_checked":true,"scope":"single_request"}});
    }
    reply
}

fn call(
    options: &Options,
    tool: &str,
    params: &Value,
    bridge: Option<&dyn Orchestrator>,
) -> Outcome<Value> {
    let platform = options.platform;
    if !catalog::tools(platform).contains(&tool) {
        return Err(UNSUPPORTED);
    }
    match tool {
        "opencode.capabilities" | "claude.capabilities" => {
            Ok(catalog::capabilities(platform, bridge.is_some()))
        }
        "claude.runtime_status" => Ok(process::runtime_status()),
        "claude.invoke" => process::claude(options, params),
        "bash" => process::command(options, params),
        "skill" => catalog::skill(platform, params["name"].as_str().ok_or(INVALID)?),
        "task" => {
            let role = params
                .get("agent_id")
                .or_else(|| params.get("subagent_type"))
                .map(|v| v.as_str().ok_or(INVALID))
                .transpose()?
                .unwrap_or("alpha");
            let task = params
                .get("task")
                .or_else(|| params.get("prompt"))
                .ok_or(INVALID)?;
            match task {
                Value::String(description) => {
                    catalog::task(options, role, &json!({"description":description}), bridge)
                }
                Value::Object(_) => catalog::task(options, role, task, bridge),
                _ => Err(INVALID),
            }
        }
        "read" | "write" | "edit" | "glob" | "grep" => files::tool(options, tool, params),
        _ => Err(UNSUPPORTED),
    }
}
