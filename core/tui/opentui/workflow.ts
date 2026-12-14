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
  const context = { workspace: "", provider: "" }
  let refreshSerial = 0

  async function request(payload, signal?) {
    const response = await callUi(payload, signal)
    if (response?.ok !== true) throw new BridgeError(response?.error?.code || "operation_failed", "操作未完成")
    return response
  }

  async function refreshCatalog() {
    const serial = ++refreshSerial
    const { data } = await request({ operation: "catalog" })
    if (!data?.pages || typeof data.pages !== "object" || Array.isArray(data.pages)) throw invalidResponse()
    if (serial !== refreshSerial) return
    for (const key of Object.keys(pageFixtures)) delete pageFixtures[key]
    for (const key of Object.keys(pageNotices)) delete pageNotices[key]
    Object.assign(pageFixtures, data.pages)
    Object.assign(pageNotices, data.notices || {})
    context.workspace = safeUiText(data.runtime_state?.last_workspace_id, "")
    context.provider = safeUiText(data.current_provider, "")
  }

  async function afterAction(route, message) {
    try {
      await refreshCatalog()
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
    async onActivate(route, record) {
      const { data } = await request({ operation: "activate", route, record })
      return afterAction(route, route === "paper" ? importNotice(data) : "已更新。")
    },
    async onSubmit(route, value, signal?) {
      const { data } = await request({ operation: "submit", route, value }, signal)
      const answer = safeAnswer(data?.message)
      if (!answer) throw invalidResponse()
      return afterAction(route, answer)
    },
    async onAction(route, input) {
      const value = input.trim()
      const response = await request({ operation: "action", route, value })
      if (route === "paper" && /^search:/i.test(value)) return searchCandidates(response)
      const message = route === "paper" && value ? importNotice(response.data) : "操作完成。"
      return afterAction(route, message)
    },
  }
}
