const CONTROL_OR_ESCAPE = /\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07]*(?:\x07|\x1b\\))|[\x00-\x1f\x7f-\x9f\u202a-\u202e\u2066-\u2069]/g
const SENSITIVE_ASSIGNMENT = /\b(api[_-]?key|token|password|secret|authorization)\b\s*[:=]\s*[^\s,;]+/gi

function hideSecrets(text) {
  return text.replace(/\bBearer\s+\S+/gi, "[已隐藏]")
    .replace(/((?:\b(?:authorization|auth)\s*[:=]\s*)?\bbasic\s+)([A-Za-z0-9+/_=-]+)/gi, (match, prefix, token) => {
      if (prefix.trim().toLowerCase() === "basic" && /^[A-Z]?[a-z]{1,16}$/.test(token)) {
        try {
          if (!atob(token).includes(":")) return match
        } catch { return match }
      }
      return "[已隐藏]"
    })
    .replace(SENSITIVE_ASSIGNMENT, "$1=[已隐藏]")
}

function looksLikeInternalSerialization(text) {
  if (/^(?:BridgeError|[A-Z][A-Za-z]+Error):/.test(text) || /\bat\s+.*\.[cm]?[jt]s:\d+(?::\d+)?\b/.test(text)) {
    return true
  }
  if (!text.startsWith("{") && !text.startsWith("[")) return false
  try {
    const parsed = JSON.parse(text)
    return parsed !== null && typeof parsed === "object"
  } catch {
    return false
  }
}

export function safeUiText(value, fallback = "记录") {
  if (typeof value !== "string" && typeof value !== "number" && typeof value !== "boolean") {
    return fallback
  }
  const text = String(value).replace(CONTROL_OR_ESCAPE, " ").replace(/\s+/g, " ").trim()
  if (!text || looksLikeInternalSerialization(text)) return fallback
  return hideSecrets(text).slice(0, 160)
}

export function runtimeFailure(message) {
  return "[ERROR]TUI_RUNTIME_FAILED: " + safeUiText(message, "OpenTUI 启动失败。") + "\n"
}

export function userFacingError(error) {
  const code = typeof error?.code === "string" ? error.code : ""
  if (code === "disconnected") return "服务连接已中断，请退出后重新启动。"
  if (code === "client_timeout" || code === "timeout") return "服务响应超时，请重试。"
  if (code === "permission_denied") return "权限不足，操作未执行。"
  if (code === "cancelled") return "操作已取消。"
  if (code === "workspace_not_selected" || code === "paper_input_required") return "请先选择工作区。"
  if (code === "context_empty") return "暂无可压缩的对话。"
  if (code === "context_expired") return "上下文已失效，输入 /new 开始新对话。"
  if (code === "context_full") return "上下文已满，输入 /compact 压缩或 /new 重新开始。"
  if (code === "model_changed") return "请在模型配置页重新选择模型，再确认发送。"
  if (code === "remote_consent_required") return "请检查模型配置并确认发送。"
  if (code === "missing_provider") return "请先配置模型提供方。"
  if (code === "workspace_changed" || code === "stale_workspace") return "工作区已变更，请重新选择工作区后重试。"
  if (code === "workspace_exists") return "工作区已存在，请选择已有工作区或更换 ID。"
  if (code === "invalid_workspace_id") return "请检查工作区 ID 的格式。"
  if (code === "experience_input_required") return "请先选择工作区并输入笔记内容。"
  if (code === "invalid_log_limit") return "日志容量须为正整数字节。"
  if (code === "invalid_tool_candidate") return "工具未导入，请重新扫描并选择可用工具。"
  if (code === "invalid_tool_language") return "工具语言仅支持 python 或 r。"
  if (code === "invalid_agent_mode") return "请输入 multi:on 或 multi:off。"
  if (code === "provider_exists") return "提供方已存在，输入名称即可切换。"
  if (code === "provider_not_found") return "未找到该提供方，请先添加。"
  if (code === "missing_api_key") return "未读取到密钥，请检查环境变量并重新启动。"
  if (code === "invalid_provider_input") return "请输入 add:名称 BaseURL 模型 密钥环境变量名，本机可省略密钥。"
  if (code === "invalid_base_url") return "请检查 BaseURL、端口及接口格式。"
  if (code === "invalid_provider_options") return "请检查接口格式、超时和生成参数。"
  if (code === "config_conflict") return "配置已在其他窗口修改，请刷新后重试。"
  if (code === "incomplete_response") return "回复中断或长度超限，请检查生成上限后重试。"
  if (code === "paper_query_required") return "请输入论文检索词。"
  if (code === "online_paper_unavailable") return "在线检索服务不可用，请稍后重试。"
  if (code === "paper_source_missing") return "未找到论文文件，请检查路径。"
  if (code === "llm_configuration_error") return "请先配置可用的模型提供方。"
  if (code === "llm_error" || code === "chat_unavailable") return "模型请求失败，请检查配置后重试。"
  if (code === "harness_unavailable") return "审计服务不可用，任务未完成。"
  if (code === "runtime_invariant_error") return "运行检查未通过，请先查看诊断。"
  if (code === "empty_response") return "没有收到可显示的回答，请重试。"
  if (code === "frame_too_large") return "内容超过传输上限，请缩小范围后重试。"
  return "操作未完成，请重试。"
}

export function presentationRecord(record) {
  if (typeof record === "string") return { label: safeUiText(record), activation: record }
  if (!record || typeof record !== "object") return { label: "记录", activation: null }
  return {
    label: safeUiText(record.label),
    activation: record.activation && typeof record.activation === "object" ? record.activation : null,
  }
}

// Labels are bounded to one line. Answers are separate, scrollable text and
// must retain both paragraph structure and evidence at the end of a response.
export function safeAnswer(value) {
  if (typeof value !== "string") return ""
  const text = value.replace(/\r\n?/g, "\n")
    .replace(/\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\))/g, "")
    .replace(/[\x00-\x08\x0b-\x1f\x7f-\x9f\u202a-\u202e\u2066-\u2069]/g, "")
    .trim()
  if (!text || looksLikeInternalSerialization(text)) return ""
  return hideSecrets(text)
}
