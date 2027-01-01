import { InputRenderable, MarkdownRenderable, MouseButton, ScrollBoxRenderable } from "@opentui/core"
import { createActionButton, createListItem, createText } from "./components.ts"
import { bindEditor, bindTheme, themeFor } from "./theme.ts"
import { presentationRecord, safeUiText, userFacingError } from "./ui_safety.ts"

const EMPTY = Object.freeze({
  settings: "暂无设置摘要", dashboard: "暂无运行状态", workspace: "暂无工作区",
  paper: "暂无论文", experience: "暂无笔记", tool: "暂无工具", dialog: "暂无对话历史",
  llm: "暂无模型配置", experiment: "暂无实验", log: "暂无日志",
  permission: "暂无权限状态", "self-evolution": "暂无可预览变更", diagnose: "暂无诊断记录",
})

const FORM_ROUTES = Object.freeze({
  settings: ["日志上限（字节）", "正整数"],
  workspace: ["工作区 ID", "例如 study-a"],
  paper: ["在线检索会向 PubMed 或 Crossref 发送检索词。", "论文路径或 search:关键词"],
  experience: ["笔记内容", "输入研究笔记"],
  tool: ["工具", "留空扫描，或输入语言"],
  llm: ["模型提供方", "输入名称切换，添加请按 F1"],
  permission: ["多智能体", "multi:on 或 multi:off"],
  experiment: ["实验协议", "输入协议名称"],
  log: ["日志内容", "输入脱敏日志内容"],
})

const HINTS = Object.freeze({
  settings: ["Ctrl+T 打开主题设置。", "输入日志上限（字节），留空可刷新。"],
  chat: [
    "/context  查看历史用量、已压缩轮数和摘要",
    "/compact  立即压缩     /new  新对话",
    "F2  展开或收起处理步骤",
    "/history  最近八轮和处理步骤     /find 关键词  查找问答",
    "Ctrl+R  调回上一个问题     /theme  主题设置",
    "历史用量达到 80% 时自动摘要，模型失败时在本机提取。",
  ],
  workspace: ["输入 ID 新建工作区，选择已有工作区后按 Enter 打开。"],
  paper: ["search:关键词 或 search:crossref:关键词 在线检索。", "输入路径、pubmed:ID 或 crossref:DOI 导入论文。"],
  tool: ["留空扫描，输入 python 或 r 筛选，init 初始化。", "add:语言/工具ID 导入，check:语言/工具ID 预检。"],
  llm: ["输入提供方名称切换。添加格式如下。", "add:名称 BaseURL 模型 [密钥环境变量名]",
    "本机示例  add:local http://127.0.0.1:11434/v1 模型名",
    "可附加 api_format=responses 或 max_tokens=4096。", "远程服务需指定密钥环境变量，请勿粘贴密钥。"],
  permission: ["multi:on 启用多智能体，multi:off 关闭，留空刷新。"],
  dialog: ["此页显示脱敏事件。对话页可用 /history 查看最近问答。"],
})

export function helpFor(route) {
  return [route.label, ...(HINTS[route.id] || [ACTION_LABELS[route.id]])]
}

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
  page.add(createText(renderer, {
    id: "page-empty-" + route.id, content: safeUiText(notice, EMPTY[route.id]),
    tone: notice ? "warning" : "muted", height: "auto", wrapMode: "char",
  }))
}

export function createPage(renderer, route, resources) {
  const THEME = themeFor(renderer)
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
  })
  bindTheme(renderer, page, (node, colors) => {
    node.backgroundColor = colors.background
    node.verticalScrollBar.trackOptions = { backgroundColor: colors.surfaceRaised, foregroundColor: colors.emphasis }
  })
  page.focusable = false
  const records = Array.isArray(resources.pageFixtures?.[route.id])
    ? resources.pageFixtures[route.id]
    : []
  const subheading = route.id !== "chat" && records.length ? `${records.length} 条记录` : ""
  page.add(createText(renderer, {
    content: route.label + (subheading ? "   /   " + subheading : ""),
    tone: "emphasis", wrapMode: "none", truncate: true,
  }))

  if (route.id === "chat") {
    page.add(createText(renderer, {
      id: "chat-preview", content: "", height: "auto", wrapMode: "char",
      flexShrink: 0, visible: false, tone: "muted",
    }))
    page.add(createText(renderer, {
      id: "chat-steps", content: "", visible: false, tone: "emphasis", truncate: true,
      onMouseOver() { renderer.setMousePointer("pointer") },
      onMouseOut() { renderer.setMousePointer("default") },
      onMouseUp(event) {
        if (event.button !== MouseButton.LEFT) return
        event.stopPropagation()
        resources.toggleSteps()
      },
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
      content: "导入文献后，可根据正文提问。",
      syntaxStyle: resources.markdownSyntaxStyle,
      fg: THEME.text,
      renderNode(token) {
        if (token.type !== "heading" && token.type !== "paragraph") return undefined
        return createText(renderer, {
          content: token.text || token.raw, height: "auto", wrapMode: "char",
          tone: token.type === "heading" ? "emphasis" : "text",
        })
      },
    }))
  }

  const form = FORM_ROUTES[route.id]
  let field = null
  if (form) {
    page.add(createText(renderer, {
      content: form[0], tone: "muted", height: "auto", flexShrink: 0, wrapMode: "char",
    }))
    field = bindEditor(renderer, new InputRenderable(renderer, {
      id: `page-field-${route.id}`,
      width: "100%",
      placeholder: form[1],
      value: resources.fieldValue || "",
    }))
    page.add(field)
  }

  if (route.id === "settings" && resources.openTheme) {
    page.add(createActionButton(renderer, {
      id: "page-theme", label: "主题设置", onActivate: resources.openTheme,
    }))
  }

  const feedback = createText(renderer, {
    id: `page-feedback-${route.id}`,
    content: resources.feedback || "",
    height: "auto",
    wrapMode: "word",
    visible: Boolean(resources.feedback), tone: "warning",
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
      page.add(createText(renderer, { content: route.id === "paper" ? "本地论文" : "工作区工具", tone: "emphasis" }))
    }
  }
  addRecords(records, "record")
  if (route.id !== "chat" && records.length === 0 && !resources.candidates?.length) {
    addEmptyState(renderer, page, route, resources.pageNotices?.[route.id] || "")
  }
  if (route.id !== "chat" && !hasCandidates) addButton()
  return page
}
