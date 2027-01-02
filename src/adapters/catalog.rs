//! Static discovery does not touch a user's account, environment or workspace.
use super::{
    DENIED, Failure, INVALID, Options, Orchestrator, Outcome, Platform, process, sanitized,
};
use serde_json::{Value, json};

const ROLES: [(&str, &str, &str); 4] = [
    (
        "alpha",
        "alpha-analyst.md",
        include_str!("../../adapters/opencode/agents/alpha-analyst.md"),
    ),
    (
        "beta",
        "beta-reviewer.md",
        include_str!("../../adapters/opencode/agents/beta-reviewer.md"),
    ),
    (
        "gamma",
        "gamma-writer.md",
        include_str!("../../adapters/opencode/agents/gamma-writer.md"),
    ),
    (
        "delta",
        "delta-orchestrator.md",
        include_str!("../../adapters/opencode/agents/delta-orchestrator.md"),
    ),
];
const SKILLS: [(&str, &str); 6] = [
    (
        "rag-query",
        include_str!("../../adapters/opencode/skills/rag-query.md"),
    ),
    (
        "harness-monitor",
        include_str!("../../adapters/opencode/skills/harness-monitor.md"),
    ),
    (
        "medical-citation",
        include_str!("../../adapters/opencode/skills/medical-citation.md"),
    ),
    (
        "medical-writing",
        include_str!("../../adapters/opencode/skills/medical-writing.md"),
    ),
    (
        "python-stats",
        include_str!("../../adapters/opencode/skills/python-stats.md"),
    ),
    (
        "r-survival",
        include_str!("../../adapters/opencode/skills/r-survival.md"),
    ),
];

pub(super) fn registrations(core_only: bool) -> Value {
    let mut entries = vec![
        json!({"platform":"standalone","status":"core_default","core":true,"default":true,"optional":false,
        "requires_core_runtime":true,"capability_tool":null,"native_dispatch":false}),
    ];
    if !core_only {
        entries.push(json!({"platform":"opencode","status":"optional_add_on","core":false,"default":false,"optional":true,
            "requires_core_runtime":false,"capability_tool":"opencode.capabilities","native_dispatch":false}));
        entries.push(json!({"platform":"claude-code","status":"optional_minimal","core":false,"default":false,"optional":true,
            "requires_core_runtime":false,"capability_tool":"claude.capabilities","requires_local_runtime_for_invoke":true,"native_dispatch":false}));
    }
    json!({"default":"standalone","adapters":entries})
}

pub(super) fn tools(platform: Platform) -> &'static [&'static str] {
    match platform {
        Platform::Standalone => &[
            "bash", "read", "write", "edit", "glob", "grep", "skill", "task",
        ],
        Platform::Opencode => &[
            "bash",
            "read",
            "write",
            "edit",
            "glob",
            "grep",
            "skill",
            "task",
            "opencode.capabilities",
        ],
        Platform::ClaudeCode => &[
            "claude.capabilities",
            "claude.runtime_status",
            "claude.invoke",
        ],
    }
}

pub(super) fn known(tool: &str) -> bool {
    tools(Platform::Opencode).contains(&tool) || tools(Platform::ClaudeCode).contains(&tool)
}

pub(super) fn capabilities(platform: Platform, has_bridge: bool) -> Value {
    let bridge = platform == Platform::Opencode && has_bridge;
    let mut result = json!({
        "platform":platform.name(),"status":"available","optional":platform!=Platform::Standalone,
        "supported_tools":tools(platform),"features":{"registration_discovery":true,"capability_reporting":true,
            "permission_checked_calls":true,"sensitive_redaction":true,"native_subagent_dispatch":false,
            "adapter_skill_file_load":platform==Platform::Opencode,"native_skill_load":false,
            "orchestrator_backed_dispatch":bridge,"native_opencode_subagent_runtime":false,
            "project_root_sandbox":platform!=Platform::ClaudeCode,"timeout_controls":true},
        "resource_limits":{"default_timeout_seconds":30,"max_timeout_seconds":120,"input_bytes":super::MAX_BYTES},
        "user_facing_agents":[{"id":"supermedicine","name":"SuperMedicine"}],
        "internal_role_contexts":ROLES.map(|(role,_,_)|role)
    });
    if platform != Platform::Standalone {
        result["ai_provider"] = json!({"supported_api_formats":{
            "openai":{"api_format":"openai","custom_base_url":true},
            "responses":{"api_format":"responses","custom_base_url":true},
            "anthropic":{"api_format":"anthropic","custom_base_url":true},
            "openrouter":{"api_format":"openrouter","wire_format":"openai","custom_base_url":true},
            "ollama":{"api_format":"ollama","custom_base_url":true,"loopback_only":true,"accepts_api_key":false}},
            "secret_redaction":{"required":true,"plain_text_keys_in_manifest_or_docs":false},
            "config_sources":["SuperMedicine settings","SM_LLM_PROVIDER","SM_LLM_MODEL","SM_LLM_API_FORMAT","SM_LLM_BASE_URL","SM_LLM_API_KEY"],
            "custom_base_url":true});
    }
    match platform {
        Platform::Standalone => result["features"]["simulated_dispatch"] = json!(true),
        Platform::Opencode => {
            result["skills"] = json!(SKILLS.map(|(name, _)| name));
            if !bridge {
                result["status"] = json!("degraded");
                result["error_code"] = json!("orchestrator_unavailable");
            }
        }
        Platform::ClaudeCode => {
            result["runtime"] = process::runtime_status();
            if result["runtime"]["available"] != true {
                result["status"] = json!("runtime_unavailable");
            }
            result["features"]["contract_invoke"] = json!(true);
            result["features"]["runtime_discovery"] = json!(true);
        }
    }
    result
}

pub(super) fn skill(platform: Platform, name: &str) -> Outcome<Value> {
    if name.is_empty()
        || name.len() > 100
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        || name.contains("..")
    {
        return Err(INVALID);
    }
    match platform {
        Platform::Standalone => Ok(
            json!({"name":name,"native_skill_loaded":false,"message":"独立模式使用内置工具，不加载宿主技能文件。"}),
        ),
        Platform::ClaudeCode => Ok(
            json!({"name":name,"native_skill_loaded":false,"message":"本适配器可检查并调用 Claude Code，未加载宿主技能。"}),
        ),
        Platform::Opencode => {
            let id = name.strip_suffix(".md").unwrap_or(name);
            SKILLS
                .iter()
                .find(|(key, _)| *key == id)
                .map(|(_, text)| json!(text))
                .ok_or(Failure("error", "skill_not_found", "未声明此技能。"))
        }
    }
}

pub(super) fn task(
    options: &Options,
    agent: &str,
    task: &Value,
    bridge: Option<&dyn Orchestrator>,
) -> Outcome<Value> {
    let Some((_, file, context)) = ROLES.iter().find(|(role, _, _)| *role == agent) else {
        return Err(Failure(
            "error",
            "unknown_agent",
            "请选择已声明的内部角色。",
        ));
    };
    match options.platform {
        Platform::Standalone => Ok(
            json!({"status":"dispatched","agent_id":agent,"platform":"standalone","simulated":true,"task":sanitized(task),"native_dispatch_executed":false}),
        ),
        Platform::ClaudeCode => Ok(
            json!({"status":"unavailable","error_code":"native_dispatch_unavailable","agent_id":agent,"internal_role_context":true,"user_facing":false,"native_dispatch_executed":false}),
        ),
        Platform::Opencode => match bridge {
            None => Ok(
                json!({"status":"degraded","agent_id":agent,"error_code":"orchestrator_unavailable","task":sanitized(task),
                "context":{"agent_file":file,"user_facing":false,"internal_role_context":true,
                    "agent_context_preview":context.chars().take(500).collect::<String>(),"native_dispatch_executed":false}}),
            ),
            Some(_) if !options.allow_task => Err(DENIED),
            Some(host) => host
                .dispatch(agent, task)
                .map(|result| sanitized(&result))
                .map_err(|_| Failure("runtime_error", "bridge_error", "宿主编排器未完成任务。")),
        },
    }
}
