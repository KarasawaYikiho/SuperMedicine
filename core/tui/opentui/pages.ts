import { InputRenderable, MarkdownRenderable, ScrollBoxRenderable } from "@opentui/core"
import { createActionButton, createListItem, createPanel, createText } from "./components.ts"
import { THEME } from "./theme.ts"
import { presentationRecord, safeUiText, userFacingError } from "./ui_safety.ts"

const PAGE_CONTENT = Object.freeze({
  settings: ["暂无设置摘要", "集中查看日志、LLM、Agent、权限、RAG 与实验引导设置。"],
  chat: ["开始新的科研对话", "选择工作区后在下方输入问题。"],
  dashboard: ["暂无运行状态", "刷新以读取工作区、模型与插件状态。"],
  workspace: ["暂无工作区", "输入名称后可创建工作区。"],
  paper: ["暂无论文", "选择工作区后可读取论文元数据。"],
  experience: ["暂无经验记录", "选择工作区后可读取研究经验。"],
  tool: ["暂无工具", "选择工作区后可扫描已授权工具。"],
  dialog: ["暂无对话历史", "这里只显示脱敏会话摘要。"],
  llm: ["暂无模型配置", "密钥不会在此页面回显。"],
  experiment: ["暂无实验", "刷新以读取实验步骤。"],
  log: ["暂无日志报告", "输入标题可写入脱敏日志。"],
  permission: ["暂无权限状态", "高风险操作仍需明确确认。"],
  "self-evolution": ["暂无可预览变更", "写入操作需要单独明确确认。"],
  diagnose: ["暂无诊断记录", "刷新以检查运行环境与配置。"],
})

const FORM_ROUTES = Object.freeze({
  settings: ["日志总上限（字节）", "输入正整数，例如 1073741824"],
  workspace: ["工作区名称", "输入工作区名称"],
  paper: ["论文：本地路径 / search:关键词 / search:crossref:关键词", "路径、检索词或 pubmed:ID / crossref:DOI"],
  experience: ["经验摘要", "输入可复用的研究经验"],
  tool: ["留空扫描全部，或输入 python / r；init 初始化", "add:语言/工具ID 导入；check:语言/工具ID 仅检查"],
  llm: ["模型提供方：名称切换，add:名称 地址 模型 密钥环境变量名", "可附加 max_tokens=4096 等选项，勿输入密钥"],
  permission: ["Multi-Agent：multi:on 开启，multi:off 关闭", "留空刷新权限状态"],
  experiment: ["实验协议", "输入协议名称"],
  log: ["日志内容", "输入脱敏日志内容"],
})
const ACTION_LABELS = Object.freeze({
  settings: "应用日志上限",
  dashboard: "刷新状态",
  workspace: "创建工作区",
  paper: "检索 / 导入论文",
  experience: "添加经验",
  tool: "扫描 / 管理工具",
  dialog: "刷新历史",
  llm: "配置 / 切换模型",
  experiment: "开始实验",
  log: "写入日志",
  permission: "刷新权限 / 应用多 Agent 设置",
  "self-evolution": "刷新预览",
  diagnose: "开始诊断",
})

function addEmptyState(renderer, page, route, notice = "") {
  const [title, body] = PAGE_CONTENT[route.id]
  const empty = createPanel(renderer, {
    id: `page-empty-${route.id}`,
    width: "100%",
    height: 4,
    flexDirection: "column",
    paddingX: 1,
  })
  empty.add(createText(renderer, { content: title }))
  empty.add(createText(renderer, {
    content: safeUiText(notice, body),
    fg: notice ? THEME.warning : THEME.muted,
    height: 2,
  }))
  page.add(empty)
}

export function createPage(renderer, route, resources) {
  const page = new ScrollBoxRenderable(renderer, {
    id: `page-${route.id}`,
    width: "100%",
    height: "100%",
    flexGrow: 1,
    scrollY: true,
    scrollX: false,
    focusable: false,
    border: false,
    backgroundColor: THEME.background,
    contentOptions: { flexDirection: "column", gap: 1, padding: 1 },
    verticalScrollbarOptions: { trackOptions: { backgroundColor: THEME.surfaceRaised } },
  })
  page.focusable = false
  page.add(createText(renderer, { content: route.label, fg: THEME.accent }))

  if (route.id === "chat") {
    const answer = createText(renderer, {
      id: "chat-answer", content: resources.answer || "", height: "auto",
      wrapMode: "word", flexShrink: 0, visible: Boolean(resources.answer),
    })
    page.add(answer)
    page.add(new MarkdownRenderable(renderer, {
      id: "page-markdown-chat",
      visible: !resources.answer,
      width: "100%",
      height: 5,
      content: "## 开始新的科研对话\n\n选择工作区后在下方输入问题。",
      syntaxStyle: resources.markdownSyntaxStyle,
      fg: THEME.text,
      renderNode(token) {
        if (token.type !== "heading" && token.type !== "paragraph") return undefined
        return createText(renderer, {
          content: token.text || token.raw,
          fg: token.type === "heading" ? THEME.accent : THEME.text,
        })
      },
    }))
  }

  const form = FORM_ROUTES[route.id]
  let field = null
  if (form) {
    page.add(createText(renderer, { content: form[0], fg: THEME.muted }))
    field = new InputRenderable(renderer, {
      id: `page-field-${route.id}`,
      width: "100%",
      placeholder: form[1],
      value: resources.fieldValue || "",
      fg: THEME.text,
      backgroundColor: THEME.surface,
    })
    page.add(field)
  }

  const feedback = createText(renderer, {
    id: `page-feedback-${route.id}`,
    content: resources.feedback || "",
    height: "auto",
    wrapMode: "word",
    fg: THEME.warning,
  })
  let busy = false
  async function execute(operation) {
    if (busy || page.isDestroyed) return
    busy = true
    feedback.content = "处理中…"
    renderer.requestRender()
    try {
      const previous = field?.value || ""
      const outcome = await operation()
      resources.onContextChange?.()
      if (page.isDestroyed || renderer.isDestroyed) return
      const message = safeUiText(typeof outcome === "string" ? outcome : outcome?.message, "未收到有效结果。")
      if (outcome?.refreshed || outcome?.candidates) {
        resources.redraw({
          feedback: message,
          candidates: outcome.candidates,
          fieldValue: field?.value !== previous || outcome.candidates ? field?.value : "",
        })
        return
      }
      feedback.content = message
    } catch (error) {
      if (page.isDestroyed || renderer.isDestroyed) return
      feedback.content = userFacingError(error)
    } finally {
      busy = false
    }
    if (!page.isDestroyed) {
      page.scrollChildIntoView(feedback.id)
      renderer.requestRender()
    }
  }

  function submit() {
    return execute(() => {
      if (!resources.onAction) throw { code: "disconnected" }
      return resources.onAction(route.id, field?.value || "")
    })
  }

  function addButton() {
    page.add(createActionButton(renderer, {
      id: `page-action-${route.id}`,
      label: ACTION_LABELS[route.id],
      onActivate: submit,
    }))
    page.add(feedback)
  }

  function addRecords(items, kind) {
    for (const [index, record] of items.entries()) {
      const presented = presentationRecord(record)
      page.add(createListItem(renderer, {
        id: `page-${kind}-${route.id}-${index}`,
        label: presented.label,
        onActivate() {
          if (!presented.activation || !resources.onActivate) return
          return execute(() => resources.onActivate(route.id, presented.activation))
        },
      }))
    }
  }

  field?.on("enter", submit)
  const hasCandidates = route.id === "paper" || route.id === "tool"
  if (hasCandidates) {
    addButton()
    if (resources.candidates?.length) {
      addRecords(resources.candidates, "candidate")
      page.add(createText(renderer, { content: route.id === "paper" ? "本地论文" : "工作区工具", fg: THEME.accent }))
    }
  }
  const records = Array.isArray(resources.pageFixtures?.[route.id])
    ? resources.pageFixtures[route.id]
    : []
  addRecords(records, "record")
  if (route.id !== "chat" && records.length === 0) {
    addEmptyState(renderer, page, route, resources.pageNotices?.[route.id] || "")
  }
  if (route.id !== "chat" && !hasCandidates) addButton()
  return page
}
