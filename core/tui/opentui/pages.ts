import { InputRenderable, MarkdownRenderable, ScrollBoxRenderable } from "@opentui/core"
import { createActionButton, createListItem, createPanel, createText } from "./components.ts"
import { EDITOR_COLORS, THEME } from "./theme.ts"
import { presentationRecord, safeUiText, userFacingError } from "./ui_safety.ts"

const PAGE_CONTENT = Object.freeze({
  settings: ["暂无设置摘要", "留空提交可刷新设置。"],
  chat: ["暂无对话", "在下方输入问题。"],
  dashboard: ["暂无运行状态", "刷新查看工作区、模型与插件状态。"],
  workspace: ["暂无工作区", "输入 ID 后按 Enter 创建。"],
  paper: ["暂无论文", "选择工作区后可导入论文。"],
  experience: ["暂无笔记", "选择工作区后可添加笔记。"],
  tool: ["暂无工具", "选择工作区后可扫描已授权的工具。"],
  dialog: ["暂无对话历史", "此页显示脱敏摘要。"],
  llm: ["暂无模型配置", "请输入密钥环境变量名。"],
  experiment: ["暂无实验", "刷新以读取实验步骤。"],
  log: ["暂无日志", "在下方输入日志内容。"],
  permission: ["暂无权限状态", "留空提交可刷新权限。"],
  "self-evolution": ["暂无可预览变更", "写入前需单独确认。"],
  diagnose: ["暂无诊断记录", "刷新以检查运行环境与配置。"],
})

const FORM_ROUTES = Object.freeze({
  settings: ["日志总上限（字节）", "输入正整数，例如 1073741824"],
  workspace: ["工作区 ID", "例如 study-a"],
  paper: ["在线检索会将关键词发送至 PubMed 或 Crossref。使用 search:关键词 或 search:crossref:关键词。", "导入本地路径、pubmed:ID 或 crossref:DOI"],
  experience: ["笔记内容", "输入研究笔记"],
  tool: ["留空扫描全部，输入 python 或 r 筛选，输入 init 初始化。", "add:语言/工具ID 导入，check:语言/工具ID 预检"],
  llm: ["输入模型提供方名称切换。添加用 add:名称 地址 模型 密钥环境变量名", "可附加 max_tokens=4096 等选项，勿输入密钥"],
  permission: ["输入 multi:on 启用多智能体，输入 multi:off 关闭。", "留空刷新权限状态"],
  experiment: ["实验协议", "输入协议名称"],
  log: ["日志内容", "输入脱敏日志内容"],
})
const ACTION_LABELS = Object.freeze({
  settings: "应用日志上限",
  dashboard: "刷新状态",
  workspace: "创建工作区",
  paper: "检索 / 导入论文",
  experience: "添加笔记",
  tool: "扫描 / 管理工具",
  dialog: "刷新历史",
  llm: "配置 / 切换模型",
  experiment: "开始实验",
  log: "写入日志",
  permission: "刷新权限 / 应用协作设置",
  "self-evolution": "刷新预览",
  diagnose: "开始诊断",
})

function addEmptyState(renderer, page, route, notice = "") {
  const [title, body] = PAGE_CONTENT[route.id]
  const empty = createPanel(renderer, {
    id: `page-empty-${route.id}`,
    width: "100%",
    height: "auto", minHeight: 4, flexShrink: 0,
    flexDirection: "column",
    paddingX: 1,
  })
  empty.add(createText(renderer, { content: title }))
  empty.add(createText(renderer, {
    content: safeUiText(notice, body),
    fg: notice ? THEME.warning : THEME.muted,
    height: "auto", wrapMode: "char",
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
    contentOptions: { flexDirection: "column", gap: 1, paddingX: 2, paddingY: 1 },
    verticalScrollbarOptions: { trackOptions: { backgroundColor: THEME.surfaceRaised } },
  })
  page.focusable = false
  const records = Array.isArray(resources.pageFixtures?.[route.id])
    ? resources.pageFixtures[route.id]
    : []
  const subheading = route.id !== "chat" && records.length ? `${records.length} 条记录` : ""
  page.add(createText(renderer, {
    content: route.label + (subheading ? "   /   " + subheading : ""),
    fg: THEME.accent, wrapMode: "none", truncate: true,
  }))

  if (route.id === "chat") {
    page.add(createText(renderer, {
      id: "chat-preview", content: resources.preview ? "接收中（尚未完成）\n" + resources.preview : "",
      height: "auto", wrapMode: "word", flexShrink: 0, visible: Boolean(resources.preview), fg: THEME.muted,
    }))
    const answer = createText(renderer, {
      id: "chat-answer", content: resources.answer || "", height: "auto",
      wrapMode: "word", flexShrink: 0, visible: Boolean(resources.answer),
    })
    page.add(answer)
    page.add(new MarkdownRenderable(renderer, {
      id: "page-markdown-chat",
      visible: !resources.answer,
      width: "100%",
      height: "auto", flexShrink: 0,
      content: [
        "## 证据问答",
        "在工作区中导入文献后，可根据已索引的正文提问。",
        "远程模型可能收到问题和文献片段。发送前请确认数据授权。",
      ].join("\n\n"),
      syntaxStyle: resources.markdownSyntaxStyle,
      fg: THEME.text,
      renderNode(token) {
        if (token.type !== "heading" && token.type !== "paragraph") return undefined
        return createText(renderer, {
          content: token.text || token.raw, height: "auto", wrapMode: "char",
          fg: token.type === "heading" ? THEME.accent : THEME.text,
        })
      },
    }))
  }

  const form = FORM_ROUTES[route.id]
  let field = null
  if (form) {
    page.add(createText(renderer, {
      content: form[0], fg: THEME.muted, height: "auto", flexShrink: 0, wrapMode: "char",
    }))
    field = new InputRenderable(renderer, {
      id: `page-field-${route.id}`,
      width: "100%",
      placeholder: form[1],
      value: resources.fieldValue || "",
      ...EDITOR_COLORS,
    })
    page.add(field)
  }

  const feedback = createText(renderer, {
    id: `page-feedback-${route.id}`,
    content: resources.feedback || "",
    height: "auto",
    wrapMode: "word",
    visible: Boolean(resources.feedback), fg: THEME.warning,
  })
  let busy = false
  async function execute(operation) {
    if (busy || page.isDestroyed) return
    busy = true
    feedback.visible = true
    feedback.content = "处理中…"
    renderer.requestRender()
    try {
      const previous = field?.value || ""
      const outcome = await operation()
      const changed = resources.onContextChange?.(page)
      if (page.isDestroyed || renderer.isDestroyed) return
      const message = safeUiText(typeof outcome === "string" ? outcome : outcome?.message, "未收到有效结果。")
      const retired = changed && ["paper", "experience", "tool", "dialog"].includes(route.id)
      if (retired || outcome?.refreshed || outcome?.candidates) {
        resources.redraw({
          feedback: message,
          candidates: retired ? undefined : outcome.candidates,
          fieldValue: !retired && (field?.value !== previous || outcome?.candidates) ? field?.value : "",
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
  addRecords(records, "record")
  if (route.id !== "chat" && records.length === 0 && !resources.candidates?.length) {
    addEmptyState(renderer, page, route, resources.pageNotices?.[route.id] || "")
  }
  if (route.id !== "chat" && !hasCandidates) addButton()
  return page
}
