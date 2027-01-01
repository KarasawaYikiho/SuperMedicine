import { BridgeError } from "./bridge.ts"
import { safeAnswer, safeUiText } from "./ui_safety.ts"

function invalidResponse() {
  return new BridgeError("protocol_error", "服务返回了不完整的结果。")
}

export function importNotice(data) {
  const statuses = {
    imported: "已加入本地检索。",
    imported_with_index_error: "索引失败，可重新导入同一文件重试。",
    ocr_required: "需要 OCR，当前无法检索正文。",
    not_indexed: "仅保存元数据，未建立正文索引。",
  }
  const status = Object.hasOwn(statuses, data?.index_status) ? statuses[data.index_status] : "索引状态未知。"
  const warnings = Array.isArray(data?.warnings) ? data.warnings.length : 0
  return (data?.duplicate ? "论文已存在。" : "论文已保存。") + status +
    (warnings ? ` 导入提示：${warnings} 条。` : "")
}

function toolCandidates(response) {
  if (!Array.isArray(response.data) || !response.meta?.workspace_id) throw invalidResponse()
  const candidates = response.data.filter(item => item?.status === "ready").map(item => {
    const { language, id } = item
    if (!["python", "r"].includes(language) || typeof id !== "string" || !id) throw invalidResponse()
    return {
      label: safeUiText(`${language}/${id} · ${safeUiText(item.name, id)}`),
      activation: { workspace_id: response.meta.workspace_id, language, id },
    }
  })
  return {
    candidates,
    message: candidates.length ? `可导入工具：${candidates.length} 个，Tab 选择后按 Enter 导入。` : "未找到可导入的工具。",
  }
}

function toolNotice(data) {
  if (data?.status === "partial") return "仅部分工具已导入，请重新扫描。"
  if (data?.status !== "imported" || !data.imported?.length) {
    throw new BridgeError("invalid_tool_candidate", "工具未导入。")
  }
  return data.imported.every(item => item.status === "exists") ? "工具已存在。" : "工具已导入。"
}

function searchCandidates(response) {
  if (!Array.isArray(response.data) || !response.meta?.workspace_id) throw invalidResponse()
  const candidates = response.data.map((item) => {
    if (!["pubmed", "crossref"].includes(item?.source) ||
        typeof item.external_id !== "string" || !item.external_id.trim()) throw invalidResponse()
    const title = safeUiText(item.title, "未命名论文")
    return {
      label: safeUiText(`${item.source} ${item.external_id} · ${title}`),
      activation: { workspace_id: response.meta.workspace_id, source: item.source, external_id: item.external_id },
    }
  })
  return {
    candidates,
    message: candidates.length ? `找到 ${candidates.length} 条候选，Tab 选择后按 Enter 导入。` : "未找到匹配论文。",
  }
}

// Shared by the native shell and the integration tests. The catalog contains
// local records only; a search must never silently turn into a local refresh.
export function createUiWorkflow(callUi) {
  const pageFixtures = {}
  const pageNotices = {}
  const context = { workspace: "", provider: "", currentView: "chat" }
  let refreshSerial = 0
  let workspaceId = ""

  async function request(payload, signal?, onChunk?) {
    // Each bridge worker reads the shared last selection. Bind actions to
    // the catalog shown in this terminal, including an explicit global chat.
    if ((payload.operation === "submit" && payload.route === "chat") ||
        (payload.operation === "action" && ["paper", "experience", "tool", "dialog"].includes(payload.route))) {
      payload.workspace_id = workspaceId
    }
    const response = await callUi(payload, signal, onChunk)
    if (response?.ok !== true) throw new BridgeError(response?.error?.code || "operation_failed", "操作未完成")
    return response
  }

  async function refreshCatalog(signal?) {
    const serial = ++refreshSerial
    const { data } = await request({ operation: "catalog" })
    if (!data?.pages || typeof data.pages !== "object" || Array.isArray(data.pages)) throw invalidResponse()
    if (serial !== refreshSerial || signal?.aborted) return
    for (const key of Object.keys(pageFixtures)) delete pageFixtures[key]
    for (const key of Object.keys(pageNotices)) delete pageNotices[key]
    Object.assign(pageFixtures, data.pages)
    Object.assign(pageNotices, data.notices || {})
    workspaceId = data.runtime_state?.last_workspace_id || ""
    context.workspace = safeUiText(workspaceId, "")
    context.provider = safeUiText(data.current_provider, "")
    context.currentView = data.runtime_state?.current_view || "chat"
  }

  async function afterAction(route, message, signal?) {
    try {
      await refreshCatalog(signal)
      if (pageNotices[route]) return { message: message + " 页面数据暂时无法读取。" }
      return { message, refreshed: true }
    } catch {
      // A successful write/answer must not look failed merely because a
      // subsequent read failed. Do not silently repeat the operation.
      return { message: message + " 页面刷新失败，请稍后刷新。" }
    }
  }

  return {
    pageFixtures, pageNotices, context, refreshCatalog,
    saveRoute(route) {
      return request({ operation: "state", action: "set", key: "current_view", value: route })
    },
    async onActivate(route, record) {
      const { data } = await request({ operation: "activate", route, record })
      if (route === "tool") return afterAction(route, toolNotice(data))
      return afterAction(route, route === "paper" ? importNotice(data) : "已更新。")
    },
    async onSubmit(route, value, signal?, onChunk?) {
      const { data } = await request({ operation: "submit", route, value }, signal, onChunk)
      if (signal?.aborted) throw new BridgeError("cancelled", "已取消")
      const answer = safeAnswer(data?.message)
      if (!answer) throw invalidResponse()
      return afterAction(route, answer, signal)
    },
    async onAction(route, input) {
      const value = input.trim()
      const response = await request({ operation: "action", route, value })
      if (route === "tool") {
        if (value.startsWith("check:")) {
          const plan = response.data
          if (plan?.status !== "prepared" || plan.dry_run !== true || !plan.tool_id) throw invalidResponse()
          const runtime = plan.missing_runtime ? "未找到运行环境。" : "依赖未检查。"
          return { message: safeUiText(plan.tool_id) + " 命令已准备，未执行。" + runtime }
        }
        if (value === "init") return afterAction(route, "工具目录已初始化。")
        if (value.startsWith("add:")) return afterAction(route, toolNotice(response.data))
        return toolCandidates(response)
      }
      if (route === "paper" && /^search:/i.test(value)) return searchCandidates(response)
      const message = route === "paper" && value ? importNotice(response.data) : "操作完成。"
      return afterAction(route, message)
    },
  }
}
