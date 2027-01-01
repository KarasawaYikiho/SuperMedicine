import {
  BoxRenderable,
  InputRenderable,
  SyntaxStyle,
  createCliRenderer,
} from "@opentui/core"
import { createCommandOverlay, createNavigationItem, createPanel, createText, createThemeOverlay } from "./components.ts"
import { createPage, helpFor } from "./pages.ts"
import { ROUTES, createShellState, findRoute } from "./state.ts"
import { applyTheme, bindEditor, bindTheme, normalizeTheme, themeCommand, themeFor } from "./theme.ts"
import { createActivity, previewTail } from "./activity.ts"
import { BridgeClient, BridgeError } from "./bridge.ts"
import { contextLabel, createUiWorkflow } from "./workflow.ts"
import { runtimeFailure, safeAnswer, safeUiText, userFacingError } from "./ui_safety.ts"

export function mountShell(renderer, options = {}) {
  let theme = normalizeTheme(options.context?.theme)
  const THEME = themeFor(renderer)
  applyTheme(renderer, theme)
  const state = createShellState()
  const rootName = String(options.projectRoot || "").split(/[\\/]/).filter(Boolean).at(-1)
  state.workspaceName = options.context ? options.context.workspace || "未选择"
    : safeUiText(options.workspaceName || rootName, "未选择").slice(0, 24)
  state.llmStatus = options.context ? options.context.provider || "未配置" : state.llmStatus
  state.connectionStatus = options.connectionStatus || state.connectionStatus
  const markdownSyntaxStyle = SyntaxStyle.fromStyles({
    default: { fg: THEME.text },
    "markup.heading": { fg: THEME.accent, bold: true },
  }, renderer.nativeScene)
  renderer.once("destroy", () => markdownSyntaxStyle.destroy())
  const root = new BoxRenderable(renderer, {
    id: "supermedicine-root",
    width: "100%",
    height: "100%",
    flexDirection: "column",
    backgroundColor: THEME.background,
  })

  const header = createPanel(renderer, {
    id: "top-bar",
    width: "100%",
    height: 3,
    flexDirection: "row",
    paddingX: 1,
  })
  const brand = createText(renderer, { content: "SuperMedicine", width: 17, tone: "emphasis" })
  header.add(brand)
  const workspaceLabel = createText(renderer, { content: `工作区: ${state.workspaceName}`, width: "30%", tone: "text", truncate: true })
  const providerLabel = createText(renderer, { content: `LLM: ${state.llmStatus}`, width: "20%", tone: "muted", truncate: true })
  header.add(workspaceLabel)
  header.add(providerLabel)
  const serviceStatus = createText(renderer, { content: `服务: ${state.connectionStatus}`, width: "25%", tone: "muted", truncate: true })
  header.add(serviceStatus)
  root.add(header)

  const body = new BoxRenderable(renderer, {
    id: "body",
    width: "100%",
    flexGrow: 1,
    flexDirection: "row",
    backgroundColor: THEME.background,
  })
  root.add(body)

  const sidebar = createPanel(renderer, {
    id: "sidebar",
    width: 22,
    height: "100%",
    flexDirection: "column",
    paddingX: 1,
    title: " 导航 ",
    titleColor: THEME.accent,
  })
  body.add(sidebar)

  const pageColumn = new BoxRenderable(renderer, {
    id: "main-area",
    width: "auto",
    height: "100%",
    flexGrow: 1,
    flexDirection: "column",
    backgroundColor: THEME.background,
  })
  body.add(pageColumn)
  for (const panel of [root, body, pageColumn]) {
    bindTheme(renderer, panel, (node, colors) => { node.backgroundColor = colors.background })
  }

  const footer = createPanel(renderer, {
    id: "status-bar",
    width: "100%",
    height: 3,
    paddingX: 1,
  })
  const shortcuts = createText(renderer, { content: "", tone: "muted", truncate: true })
  footer.add(shortcuts)
  root.add(footer)

  let currentPage = null
  let composer = null
  const navigation = []
  let overlay = null
  let previousFocus = null
  let routeSerial = 0
  let saved = Promise.resolve()
  let themeSaved = Promise.resolve()
  let themeSerial = 0

  const drafts = new Map()
  let activeChat = null
  let activity = null
  let consent = null
  let generation = options.context?.generation
  let instance = options.context?.instance
  const transcript = []
  let visibleTurns = []
  let expanded = false
  let detail = ""
  let lastQuestion = ""
  const separator = "\n\n────────────\n\n"
  const composerTitle = () => " " + contextLabel(options.context?.usage, true) + " "
  let answer = ""
  let preview = ""
  let draft = ""
  let feedback = ""
  function showTurns(turns, heading = "", steps = false) {
    visibleTurns = turns
    detail = heading
    expanded = steps
    answer = [detail, ...turns.map(turn => {
      const trace = expanded && turn.steps.length ? "\n" + turn.steps.join(" → ") : ""
      return turn.question + trace + "\n\n" + turn.text
    })].filter(Boolean).join(separator)
  }
  function refreshSteps() {
    const header = renderer.root.findDescendantById("chat-steps")
    if (!header) return
    header.visible = !activeChat && !consent && visibleTurns.some(turn => turn.steps.length)
    header.content = (expanded ? "▾ 收起" : "▸ 展开") + "处理步骤   F2"
  }
  function toggleSteps() {
    if (!renderer.root.findDescendantById("chat-steps")?.visible) return
    showTurns(visibleTurns, detail, !expanded)
    showChatResult(null)
    renderer.requestRender()
  }
  function refreshPreview() {
    const partial = renderer.root.findDescendantById("chat-preview")
    if (!partial || consent) return
    const width = currentPage.viewport.width || renderer.terminalWidth
    const height = currentPage.viewport.height || renderer.terminalHeight - 10
    partial.visible = Boolean(preview)
    partial.content = preview ? previewTail(preview, width, height) : ""
    renderer.root.findDescendantById("page-markdown-chat").visible = !answer && !activeChat
  }
  function clearChatProgress() {
    activity?.attach(null)
    activity = null
    preview = ""
    if (renderer.isDestroyed) return
    refreshPreview()
    refreshSteps()
    const notice = renderer.root.findDescendantById("chat-feedback")
    if (notice) {
      notice.content = feedback || "Enter 发送"
      notice.fg = feedback ? THEME.warning : THEME.muted
    }
    if (composer) composer.title = composerTitle()
    renderer.requestRender()
  }
  function cancelChat(message) {
    consent = null
    const controller = activeChat
    activeChat = null
    controller?.abort()
    feedback = message
    clearChatProgress()
  }
  function syncContext(origin = null) {
    if (renderer.isDestroyed || !options.context) return
    const workspace = options.context.workspace || "未选择"
    const workspaceChanged = workspace !== state.workspaceName || instance !== options.context.instance
    const changed = workspaceChanged || generation !== options.context.generation
    instance = options.context.instance
    generation = options.context.generation
    if (changed) {
      cancelChat("")
      draft = ""
      transcript.length = 0
      showTurns([])
      lastQuestion = ""
      if (workspaceChanged) drafts.clear()
    }
    state.workspaceName = workspace
    state.llmStatus = options.context.provider || "未配置"
    workspaceLabel.content = `工作区: ${state.workspaceName}`
    providerLabel.content = `LLM: ${state.llmStatus}`
    // A selection may finish after navigation. Retire the old workspace's
    // controls as well as the cached strings before accepting another input.
    if (changed && origin !== currentPage && (state.currentRoute === "chat" ||
        (workspaceChanged && ["paper", "experience", "tool", "dialog"].includes(state.currentRoute)))) {
      const prompt = renderer.root.findDescendantById("prompt-input")
      if (prompt) prompt.value = ""
      renderPage(findRoute(state.currentRoute))
      focusFirstPageControl()
    }
    return changed
  }

  function showChatResult(question) {
    if (draft === question) draft = ""
    // Navigation can replace the composer while a request is in flight.
    const current = renderer.root.findDescendantById("prompt-input")
    if (!current) return
    if (current.value === question) current.value = ""
    const result = renderer.root.findDescendantById("chat-answer")
    renderer.root.findDescendantById("page-markdown-chat").visible = !answer
    result.content = answer
    result.visible = Boolean(answer)
    refreshSteps()
    currentPage.scrollTo(0)
  }

  function renderPage(route, view = {}) {
    if (consent) cancelChat("")
    activity?.attach(null)
    if (currentPage) {
      pageColumn.remove(currentPage)
      currentPage.destroyRecursively()
    }
    if (composer) {
      draft = renderer.root.findDescendantById("prompt-input")?.value ?? ""
      pageColumn.remove(composer)
      composer.destroyRecursively()
      composer = null
    }
    currentPage = createPage(renderer, route, {
      fieldValue: drafts.get(route.id),
      ...view, answer, toggleSteps, markdownSyntaxStyle,
      onContextChange: syncContext,
      openTheme: showTheme,
      redraw(nextView) {
        drafts.delete(route.id)
        renderPage(route, nextView)
        const focus = nextView.candidates ? `page-action-${route.id}` : `page-field-${route.id}`
        const target = renderer.root.findDescendantById(focus) || renderer.root.findDescendantById(`page-action-${route.id}`)
        focusPageControl(target)
        currentPage.scrollChildIntoView(`page-feedback-${route.id}`)
      },
      pageFixtures: options.pageFixtures,
      pageNotices: options.pageNotices,
      onAction: options.onAction,
      onActivate: options.onActivate,
    })
    pageColumn.add(currentPage)
    if (route.id === "chat") {
      composer = createPanel(renderer, {
        id: "chat-composer",
        width: "100%",
        height: 4,
        flexDirection: "column",
        paddingX: 1,
        focusedBorderColor: THEME.accent,
        title: composerTitle(), titleColor: THEME.accent,
      })
      let submitSerial = 0
      const submitFeedback = createText(renderer, {
        id: "chat-feedback",
        content: feedback || "Enter 发送",
        tone: feedback ? "warning" : "muted", truncate: true,
      })
      const prompt = bindEditor(renderer, new InputRenderable(renderer, {
        id: "prompt-input",
        width: "100%",
        placeholder: "输入问题",
      }))
      if (draft) prompt.value = draft
      prompt.on("input", () => {
        if (consent && consent.question !== prompt.value) cancelChat("")
      })
      prompt.on("enter", () => {
        if (activeChat || !prompt.value.trim()) return
        const serial = ++submitSerial
        const controller = new AbortController()
        const question = prompt.value
        const workspace = state.workspaceName
        const command = question.trim()
        if (/^\/(?:theme(?:\s|$)|help$)/i.test(command)) {
          consent = null
          prompt.value = ""
          if (draft === question) draft = ""
          feedback = ""
          clearChatProgress()
          if (command.toLowerCase() === "/help") showOverlay(true)
          else if (command.length === 6) showTheme()
          else changeTheme(command.slice(6), message => {
            if (serial !== submitSerial || prompt.isDestroyed || prompt.value || activeChat || consent) return
            feedback = message
            clearChatProgress()
          })
          return
        }
        if (command === "/history" || command === "/find" || command.startsWith("/find ")) {
          const keyword = command.slice(5).trim().toLowerCase()
          if (command === "/history") {
            showTurns(transcript, "", true)
            feedback = "最近 " + transcript.length + " 轮   /find 关键词   Ctrl+R 调回问题"
          } else if (!keyword) {
            feedback = "输入 /find 关键词，在最近八轮中查找。"
          } else {
            const matches = transcript.filter(turn =>
              [turn.question, turn.text].some(text => text.toLowerCase().includes(keyword)))
            showTurns(matches, "匹配 " + matches.length + " 轮")
            feedback = "/history 返回最近问答"
          }
          consent = null
          showChatResult(question)
          clearChatProgress()
          return
        }
        const model = options.context?.model
        const sends = model && options.context?.remote !== false && command !== "/context" && command !== "/new" &&
          (command !== "/compact" || options.context?.usage?.retained)
        if (sends && (consent?.question !== question || consent.generation !== generation)) {
          consent = { question, generation }
          const note = renderer.root.findDescendantById("chat-preview")
          const destination = [model, options.context?.origin].filter(Boolean).join("  ·  ")
          note.content = destination + "\n" + (command === "/compact"
            ? "将发送较早的对话生成摘要。"
            : "将发送问题、文献和对话上下文。自动摘要会额外调用模型。")
          note.visible = true
          refreshSteps()
          currentPage.scrollTo(0)
          feedback = "再按 Enter 确认发送   Esc 取消"
          submitFeedback.content = feedback
          submitFeedback.fg = THEME.warning
          renderer.requestRender()
          return
        }
        consent = null
        clearChatProgress()
        activeChat = controller
        feedback = ""
        activity = createActivity(renderer, options.animate)
        if (command === "/compact") activity.progress("compacting")
        activity.attach(submitFeedback)
        submitFeedback.fg = THEME.muted
        currentPage.scrollTo(0)
        refreshSteps()
        refreshPreview()
        renderer.requestRender()
        void (async () => {
          try {
            if (!options.onSubmit) throw new BridgeError("disconnected", "连接已中断")
            const outcome = await options.onSubmit("chat", question.trim(), controller.signal, chunk => {
              if (controller.signal.aborted || activeChat !== controller || renderer.isDestroyed ||
                  workspace !== state.workspaceName || typeof chunk !== "string") return
              // The complete response and citations arrive in the final frame.
              // Keep the transient display bounded during long generations.
              const text = safeAnswer(chunk)
              if (!text) return
              if (!preview) activity.progress("generating")
              preview = Array.from(preview + (preview ? "\n" : "") + text.slice(-4000)).slice(-2000).join("")
              refreshPreview()
              renderer.requestRender()
            }, Boolean(sends), stage => {
              if (controller.signal.aborted || activeChat !== controller || renderer.isDestroyed) return
              activity.progress(stage)
              renderer.requestRender()
            })
            if (controller.signal.aborted) throw new BridgeError("cancelled", "已取消")
            const text = safeAnswer(typeof outcome === "string" ? outcome : outcome?.message)
            if (!text) throw new BridgeError("empty_response", "回答为空")
            syncContext()
            if (renderer.isDestroyed || activeChat !== controller || workspace !== state.workspaceName) return
            if (outcome?.clear) {
              transcript.length = 0
              lastQuestion = ""
            } else if (!outcome?.detail) {
              lastQuestion = question
              transcript.unshift({
                question: "你 · " + (safeAnswer(question) || "提问"), text, steps: [...activity.steps],
              })
              if (transcript.length > 8) transcript.pop()
            }
            showTurns(transcript, outcome?.detail ? text : "")
            feedback = outcome?.clear ? text : ""
            showChatResult(question)
          } catch (error) {
            if (activeChat === controller && workspace === state.workspaceName) feedback = userFacingError(error)
          } finally {
            if (activeChat === controller) {
              activeChat = null
              clearChatProgress()
            }
          }
        })()
      })
      composer.add(prompt)
      composer.add(submitFeedback)
      pageColumn.add(composer)
      activity?.attach(submitFeedback)
      refreshSteps()
      refreshPreview()
    }
  }

  function activateRoute(routeId, persist = true) {
    const route = findRoute(routeId)
    const changed = state.currentRoute !== route.id
    // Keep unsent notes and import forms in memory while navigating.
    // Provider fields may contain pasted credentials, so never cache them.
    const previous = state.currentRoute
    if (["paper", "experience", "tool", "workspace", "log"].includes(previous)) {
      const field = renderer.root.findDescendantById(`page-field-${previous}`)
      if (field) drafts.set(previous, field.value)
    }
    state.currentRoute = route.id
    renderPage(route)
    updateChrome()
    for (const nav of navigation) nav.update()
    renderer.requestRender()
    focusFirstPageControl()
    if (state.menuOpen) closeMenu()
    if (changed && persist && options.onRouteChange) {
      const serial = ++routeSerial
      saved = saved.then(() => {
        if (serial === routeSerial && !renderer.isDestroyed) return options.onRouteChange(route.id)
      }).catch(() => {
        if (!renderer.isDestroyed) setConnectionStatus("页面未保存")
      })
    }
  }

  function pageControls() {
    const controls = []
    const visit = (node) => {
      if (node.focusable && node.visible) controls.push(node)
      for (const child of node.getChildren()) visit(child)
    }
    if (currentPage) visit(currentPage)
    if (composer) visit(composer)
    return controls
  }

  function focusFirstPageControl() {
    focusPageControl(renderer.root.findDescendantById("prompt-input") || pageControls()[0])
  }

  function focusPageControl(control) {
    if (overlay) return
    if (!control) return
    control.focus()
    let ancestor = control
    while (ancestor && ancestor !== currentPage) ancestor = ancestor.parent
    if (ancestor === currentPage) currentPage.scrollChildIntoView(control.id)
    renderer.requestRender()
  }

  function updateChrome(width = renderer.terminalWidth) {
    const tiny = width < 57
    brand.width = width < 35 ? 14 : 17
    workspaceLabel.width = tiny ? Math.max(1, width - (width < 35 ? 16 : 21)) : "34%"
    workspaceLabel.visible = width >= 31
    providerLabel.visible = width >= 76
    serviceStatus.visible = !tiny
    providerLabel.width = width < 80 ? "19%" : "23%"
    serviceStatus.width = width < 76 ? 16 : "21%"
    serviceStatus.fg = state.connectionStatus === "已连接" ? THEME.emphasis : THEME.warning
    shortcuts.content = state.menuOpen
      ? "↑↓ 选择   Enter 打开   Esc 返回"
      : tiny ? "Ctrl+K 命令   F1 帮助"
      : "Ctrl+K 命令   Ctrl+T 主题   F1 帮助   Esc 返回"
  }

  // A short terminal cannot show all fourteen entries. Window the menu and
  // keep the keyboard target in view rather than shrinking rows to zero.
  function revealRoute(target, height = renderer.terminalHeight) {
    const capacity = Math.max(1, height - (state.maximized ? 2 : height < 24 ? 4 : 8))
    const index = navigation.findIndex(nav => nav.item === target)
    const start = Math.max(0, Math.min(index - Math.floor(capacity / 2), navigation.length - capacity))
    navigation.forEach(({ item }, i) => { item.visible = i >= start && i < start + capacity })
    sidebar.title = capacity < navigation.length ? ` 导航 ${Math.max(0, index) + 1}/${navigation.length} ` : " 导航 "
  }

  function focusNav(item) {
    revealRoute(item)
    item.focus()
    renderer.requestRender()
  }

  function applyLayout(width = renderer.terminalWidth, height = renderer.terminalHeight) {
    const narrow = width < 80 || state.maximized
    const compressed = height < 24
    header.visible = !state.maximized
    footer.visible = !state.maximized
    header.border = !compressed
    footer.border = !compressed
    header.height = compressed ? 1 : 3
    footer.height = compressed ? 1 : 3
    sidebar.width = width >= 120 ? 26 : 20
    sidebar.position = narrow ? "absolute" : "relative"
    sidebar.left = 0
    sidebar.top = 0
    sidebar.zIndex = narrow ? 10 : 0
    sidebar.visible = narrow ? state.menuOpen : true
    pageColumn.width = narrow ? "100%" : "auto"
    pageColumn.flexGrow = 1
    updateChrome(width)
    const active = navigation.find(nav => nav.item.id === `nav-${state.currentRoute}`)?.item
    revealRoute(state.menuOpen ? renderer.currentFocusedRenderable : active, height)
    overlay?.redraw?.()
    if (preview) currentPage.afterLayout(refreshPreview)
    renderer.requestRender()
  }

  function openMenu() {
    state.menuOpen = true
    applyLayout()
    focusNav(navigation.find(nav => nav.item.id === `nav-${state.currentRoute}`).item)
  }

  function toggleMaximize() {
    state.menuOpen = false
    state.maximized = !state.maximized
    applyLayout()
    focusFirstPageControl()
  }

  function closeOverlay() {
    if (!overlay) return
    root.remove(overlay.panel)
    overlay.panel.destroyRecursively()
    overlay = null
    if (previousFocus && !previousFocus.isDestroyed) previousFocus.focus()
    else focusFirstPageControl()
    previousFocus = null
    renderer.requestRender()
  }

  function repaint() {
    applyTheme(renderer, theme)
    updateChrome()
    const notice = renderer.root.findDescendantById("chat-feedback")
    if (notice) notice.fg = feedback ? THEME.warning : THEME.muted
    overlay?.redraw?.()
  }

  function changeTheme(command, notify) {
    const serial = ++themeSerial
    const next = themeCommand(theme, command)
    if (!next) {
      notify("无效设置，请按 Ctrl+T 查看格式。")
      return false
    }
    theme = next
    repaint()
    if (!options.saveTheme) {
      notify("已应用于本次会话。")
      return true
    }
    notify("正在保存…")
    const finish = message => {
      if (serial === themeSerial && !renderer.isDestroyed) notify(message)
    }
    themeSaved = themeSaved.then(() => options.saveTheme(next))
      .then(() => finish("主题已保存。"), () => finish("已应用，未能保存。"))
    return true
  }

  function showTheme() {
    if (overlay) closeOverlay()
    if (state.menuOpen) closeMenu()
    previousFocus = renderer.currentFocusedRenderable
    overlay = createThemeOverlay(renderer, () => theme, closeOverlay, changeTheme)
    root.add(overlay.panel)
    overlay.focus()
    renderer.requestRender()
  }

  function showOverlay(help = false) {
    if (overlay) closeOverlay()
    if (state.menuOpen) closeMenu()
    previousFocus = renderer.currentFocusedRenderable
    const commands = [
      ...ROUTES.map(route => ({ ...route, run: () => activateRoute(route.id) })),
      { id: "theme", label: "主题设置", run: showTheme },
      { id: "open_menu", label: "打开菜单", run: openMenu },
      { id: "toggle_maximize", label: state.maximized ? "还原页面" : "最大化页面", run: toggleMaximize },
      { id: "show_help", label: "快捷键帮助", run: () => showOverlay(true) },
    ]
    overlay = createCommandOverlay(renderer, commands, help, closeOverlay, helpFor(findRoute(state.currentRoute)))
    root.add(overlay.panel)
    overlay.focus()
    renderer.requestRender()
  }

  function closeMenu() {
    if (!state.menuOpen) return
    state.menuOpen = false
    applyLayout()
    focusFirstPageControl()
  }

  function handleShellKey(event) {
    const name = String(event.name || "").toLowerCase()
    if (name === "t" && event.ctrl) {
      event.preventDefault()
      if (overlay?.theme) closeOverlay()
      else showTheme()
      return
    }
    if (name === "f1") {
      event.preventDefault()
      if (renderer.root.findDescendantById("shortcut-help")) closeOverlay()
      else showOverlay(true)
      return
    }
    if (name === "k" && event.ctrl) {
      event.preventDefault()
      if (overlay) closeOverlay()
      else showOverlay()
      return
    }
    if (overlay) {
      if (name === "escape") {
        event.preventDefault()
        closeOverlay()
      } else overlay.handleKey(event)
      return
    }
    if (name === "f2" && state.currentRoute === "chat" && !state.menuOpen) {
      event.preventDefault()
      toggleSteps()
      return
    }
    if (event.ctrl && name === "r" && !activeChat && !consent &&
        renderer.currentFocusedRenderable?.id === "prompt-input") {
      event.preventDefault()
      const prompt = renderer.currentFocusedRenderable
      if (prompt.value) feedback = "已保留当前草稿。请清空后再调回问题。"
      else if (!lastQuestion) feedback = "暂无可调回的问题。"
      else {
        prompt.value = lastQuestion
        feedback = "已调回问题，可编辑后发送。"
      }
      clearChatProgress()
      return
    }
    if (name === "escape" && state.menuOpen) {
      event.preventDefault()
      closeMenu()
      return
    }
    if (name === "escape" && (activeChat || consent)) {
      event.preventDefault()
      cancelChat("操作已取消。")
      return
    }
    if (name === "escape" && state.maximized) {
      event.preventDefault()
      toggleMaximize()
      return
    }
    if (name === "escape" && renderer.currentFocusedEditor) {
      event.preventDefault()
      if (renderer.terminalWidth < 80) openMenu()
      else navigation.find((nav) => nav.item.id === `nav-${state.currentRoute}`)?.item.focus()
      return
    }
    if (!renderer.currentFocusedEditor && !event.ctrl && !event.meta) {
      const route = ROUTES.find(candidate => candidate.shortcut.toLowerCase() === name)
      if (route || name === "m" || name === "f" || name === "?" || event.sequence === "?") {
        event.preventDefault()
        if (route) activateRoute(route.id)
        else if (name === "m") state.menuOpen ? closeMenu() : openMenu()
        else if (name === "f") toggleMaximize()
        else showOverlay(true)
        return
      }
    }
    const inNavigation = navigation.some(nav => nav.item === renderer.currentFocusedRenderable)
    if ((state.menuOpen || inNavigation) && (name === "up" || name === "down")) {
      event.preventDefault()
      const index = navigation.findIndex(nav => nav.item === renderer.currentFocusedRenderable)
      focusNav(navigation[(index + (name === "up" ? -1 : 1) + navigation.length) % navigation.length].item)
      return
    }
    if (name === "pageup" || name === "pagedown") {
      event.preventDefault()
      currentPage?.scrollBy(name === "pageup" ? -0.5 : 0.5, "viewport")
      return
    }
    if (name !== "tab") return
    const controls = state.menuOpen ? navigation.map((nav) => nav.item) : pageControls()
    if (controls.length === 0) return
    event.preventDefault()
    const currentIndex = controls.indexOf(renderer.currentFocusedRenderable)
    const step = event.shift ? -1 : 1
    const targetIndex = currentIndex < 0
      ? (event.shift ? controls.length - 1 : 0)
      : (currentIndex + step + controls.length) % controls.length
    if (state.menuOpen) focusNav(controls[targetIndex])
    else focusPageControl(controls[targetIndex])
  }

  for (const route of ROUTES) {
    const nav = createNavigationItem(renderer, route, state, activateRoute)
    navigation.push(nav)
    sidebar.add(nav.item)
  }

  renderer.root.add(root)
  renderer.on("resize", applyLayout)
  renderer.on("theme_mode", repaint)
  renderer.keyInput.on("keypress", handleShellKey)
  renderer.once("destroy", () => {
    activity?.attach(null)
    activeChat?.abort()
    renderer.off("resize", applyLayout)
    renderer.off("theme_mode", repaint)
    renderer.keyInput.off("keypress", handleShellKey)
  })
  applyLayout()
  const restored = ROUTES.find(route => route.id === options.context?.currentView)
  activateRoute(restored?.id || "chat", false)
  function setConnectionStatus(status) {
    state.connectionStatus = status
    serviceStatus.content = `服务: ${status}`
    updateChrome()
    renderer.requestRender()
  }
  function reportError(error) {
    setConnectionStatus(userFacingError(error))
  }
  return { root, state, activateRoute, openMenu, closeMenu, setConnectionStatus, reportError,
    savePending: () => Promise.all([saved, themeSaved]), overlayOpen: () => Boolean(overlay) }
}

function assertAutomation(condition, message) {
  if (!condition) throw new Error(`OpenTUI automated verification failed: ${message}`)
}

export async function runAutomatedMode(mode, options = {}) {
  const { createTestRenderer, MouseButtons } = await import("@opentui/core/testing")
  const { renderer, mockInput, mockMouse, renderOnce, captureCharFrame, resize } = await createTestRenderer({
    width: 100,
    height: 30,
    useMouse: true,
    enableMouseMovement: true,
  })
  let checkedRoutes = 0
  let checkedActions = 0
  let checkedLayouts = 0
  const full = mode === "full-page-interactions" || mode === "interaction-matrix"
  const calls = []
  let cancelNext = mode === "interaction-matrix"
  try {
    // Exercise the renderer's dispatch and response paths without creating
    // workspaces, running experiments or contacting a model in a user's project.
    const shell = mountShell(renderer, full ? {
      ...options,
      async onAction(route, value) {
        calls.push({ route, value })
        return "已调用：" + route
      },
      async onSubmit(route, value, signal) {
        calls.push({ route, value })
        if (cancelNext) {
          cancelNext = false
          return new Promise((_, reject) => {
            signal.addEventListener("abort", () => reject(new BridgeError("cancelled", "已取消")), { once: true })
          })
        }
        return value + "\n" + "长回答".repeat(100) + "\n[末尾来源]"
      },
      pageFixtures: {
        ...options.pageFixtures,
        paper: Array.from({ length: 40 }, (_, index) => `交互验证记录 ${index + 1}`),
        workspace: Array.from({ length: 40 }, (_, index) => `焦点验证记录 ${index + 1}`),
      },
    } : options)
    await renderOnce()

    const workspaceNav = renderer.root.findDescendantById("nav-workspace")
    await mockMouse.moveTo(workspaceNav.x + 2, workspaceNav.y)
    assertAutomation(shell.state.hoveredRoute === "workspace", "mouse hover did not reach workspace navigation")
    await mockMouse.click(workspaceNav.x + 2, workspaceNav.y, MouseButtons.RIGHT)
    assertAutomation(shell.state.currentRoute === "chat", "right click activated navigation")
    await mockMouse.click(workspaceNav.x + 2, workspaceNav.y)
    await renderOnce()
    assertAutomation(shell.state.currentRoute === "workspace" && renderer.currentFocusedRenderable?.id === "page-field-workspace", "left click did not activate and focus the page")

    const dashboardNav = renderer.root.findDescendantById("nav-dashboard")
    dashboardNav.focus()
    mockInput.pressEnter()
    await renderOnce()
    assertAutomation(shell.state.currentRoute === "dashboard", "Enter did not match mouse activation")

    if (full) {
      for (const route of ROUTES) {
        const nav = renderer.root.findDescendantById(`nav-${route.id}`)
        await mockMouse.click(nav.x + 2, nav.y)
        await renderOnce()
        const frame = captureCharFrame()
        assertAutomation(shell.state.currentRoute === route.id, `route ${route.id} did not activate`)
        assertAutomation(renderer.root.findDescendantById(`page-${route.id}`), `route ${route.id} has no page`)
        assertAutomation(frame.includes(route.label), `route ${route.id} frame lacks its label`)
        checkedRoutes += 1
        const before = calls.length
        if (route.id === "chat") {
          const prompt = renderer.root.findDescendantById("prompt-input")
          await mockInput.typeText("文献提问")
          if (cancelNext) {
            mockInput.pressEnter()
            await mockInput.pressKeys(["ESCAPE"], 75)
            await renderOnce()
            assertAutomation(prompt.value === "文献提问" && captureCharFrame().includes("已取消"), "cancellation lost the question or did not complete")
          }
          mockInput.pressEnter()
          await Bun.sleep(0)
          await renderOnce()
          const answer = renderer.root.findDescendantById("chat-answer")
          assertAutomation(prompt.value === "" && calls.at(-1)?.value === "文献提问", "chat was not submitted")
          assertAutomation(answer.visible && answer.chunks.some((chunk) => chunk.text.includes("[末尾来源]")), "chat lost evidence on recovery")
        } else {
          const action = renderer.root.findDescendantById(`page-action-${route.id}`)
          action.focus()
          mockInput.pressEnter()
          await Bun.sleep(0)
          await renderOnce()
          const feedback = renderer.root.findDescendantById(`page-feedback-${route.id}`)
          assertAutomation(feedback.chunks.some((chunk) => chunk.text.includes("已调用：" + route.id)), `route ${route.id} did not display callback output`)
        }
        assertAutomation(calls.length > before && calls.at(-1)?.route === route.id, `route ${route.id} never dispatched`)
        checkedActions += 1
      }

      shell.activateRoute("paper")
      await renderOnce()
      const paperPage = renderer.root.findDescendantById("page-paper")
      const paperSidebar = renderer.root.findDescendantById("sidebar")
      const paperNav = renderer.root.findDescendantById("nav-paper")
      const sidebarSnapshot = { y: paperSidebar.y, navY: paperNav.y }
      const routeBeforeScroll = shell.state.currentRoute
      await mockMouse.scroll(paperPage.x + 3, paperPage.y + 3, "down")
      await renderOnce()
      assertAutomation(paperPage.scrollTop > 0, "mouse wheel did not scroll the pointed page")
      assertAutomation(shell.state.currentRoute === routeBeforeScroll, "mouse wheel changed route")
      assertAutomation(paperSidebar.y === sidebarSnapshot.y && paperNav.y === sidebarSnapshot.navY, "main wheel moved the sidebar")
      const wheelTop = paperPage.scrollTop
      await mockMouse.scroll(paperSidebar.x + 3, paperSidebar.y + 4, "down")
      await renderOnce()
      assertAutomation(paperPage.scrollTop === wheelTop, "sidebar wheel changed the main page scroll")
      assertAutomation(paperSidebar.y === sidebarSnapshot.y && paperNav.y === sidebarSnapshot.navY && shell.state.currentRoute === routeBeforeScroll, "sidebar wheel changed shell state")
      mockInput.pressKey("\x1b[6~")
      await renderOnce()
      assertAutomation(paperPage.scrollTop > wheelTop, "PageDown did not scroll the current page")

      shell.activateRoute("workspace")
      await renderOnce()
      const field = renderer.root.findDescendantById("page-field-workspace")
      await mockMouse.click(field.x + 2, field.y)
      await mockInput.typeText("中文123")
      await mockInput.pasteBracketedText("粘贴456")
      await renderOnce()
      assertAutomation(field.value.includes("中文123粘贴456"), "editor lost typed or pasted text")
      assertAutomation(shell.state.currentRoute === "workspace", "editor input triggered a route")

      const workspacePage = renderer.root.findDescendantById("page-workspace")
      for (let index = 0; index < 28; index += 1) {
        mockInput.pressTab()
        await renderOnce()
        const focused = renderer.currentFocusedRenderable
        assertAutomation(focused.y >= workspacePage.viewport.y && focused.y + focused.height <= workspacePage.viewport.y + workspacePage.viewport.height, `Tab focus ${focused.id} left the viewport`)
      }
      const forwardScrollTop = workspacePage.scrollTop
      assertAutomation(forwardScrollTop > 0, "long Tab traversal did not scroll")
      for (let index = 0; index < 20; index += 1) {
        mockInput.pressTab({ shift: true })
        await renderOnce()
        const focused = renderer.currentFocusedRenderable
        assertAutomation(focused.y >= workspacePage.viewport.y && focused.y + focused.height <= workspacePage.viewport.y + workspacePage.viewport.height, `ShiftTab focus ${focused.id} left the viewport`)
      }
      assertAutomation(workspacePage.scrollTop < forwardScrollTop, "long ShiftTab traversal did not reverse scroll")

      for (const [width, height, expectedSidebar] of [[60, 20, 0], [80, 24, 20], [120, 30, 26], [160, 45, 26]]) {
        resize(width, height)
        shell.activateRoute("dashboard")
        await renderOnce()
        const sidebar = renderer.root.findDescendantById("sidebar")
        const main = renderer.root.findDescendantById("main-area")
        const header = renderer.root.findDescendantById("top-bar")
        const footer = renderer.root.findDescendantById("status-bar")
        const frame = captureCharFrame()
        const rows = frame.split("\n").slice(0, height)
        const focused = renderer.currentFocusedRenderable
        assertAutomation((sidebar.visible ? sidebar.width : 0) === expectedSidebar, `${width}x${height} sidebar breakpoint failed`)
        assertAutomation(header.y === 0 && main.y === header.height && main.y + main.height === footer.y && footer.y + footer.height === height, `${width}x${height} chrome overlapped`)
        assertAutomation(main.x + main.width <= width && main.y + main.height <= height && focused.y >= main.y && focused.y + focused.height <= footer.y, `${width}x${height} layout or focus overflowed`)
        assertAutomation(rows.every((row) => [...row].length <= width) && frame.includes("SuperMedicine") && frame.includes("状态看板") && frame.includes("刷新状态"), `${width}x${height} frame clipped key content`)
        if (height >= 24) {
          assertAutomation(/^┌─+┐$/.test(rows[0]) && /^└─+┘$/.test(rows[header.height - 1]) && /^┌─+┐$/.test(rows[footer.y]) && /^└─+┘$/.test(rows[height - 1]), `${width}x${height} chrome border incomplete`)
          assertAutomation(/^┌─.*┐/.test(rows[main.y]) && /^└─+┘/.test(rows[footer.y - 1]), `${width}x${height} sidebar border incomplete`)
        } else {
          assertAutomation(!/[┌┐└┘]/.test(rows[0]) && !/[┌┐└┘]/.test(rows[height - 1]), `${width}x${height} compact chrome left half borders`)
        }
        checkedLayouts += 1
      }

      resize(60, 20)
      await renderOnce()
      shell.activateRoute("dashboard")
      mockInput.pressKey("m")
      await renderOnce()
      assertAutomation(shell.state.menuOpen, "M did not open the narrow overlay menu")
      await mockInput.pressKeys(["ESCAPE"], 75)
      await renderOnce()
      assertAutomation(!shell.state.menuOpen && shell.state.currentRoute === "dashboard", "Esc did not only close the top menu")
    }
    return { route: shell.state.currentRoute, frame: captureCharFrame(), checkedRoutes, checkedActions, checkedLayouts }
  } finally {
    renderer.destroy()
  }
}

function parseArgs(argv) {
  const parsed = { mode: "interactive", projectRoot: undefined }
  for (let index = 0; index < argv.length; index += 1) {
    const value = argv[index]
    if (value === "--smoke") parsed.mode = "smoke"
    else if (value === "--automated-nav") parsed.mode = "automated-nav"
    else if (value === "--full-page-interactions") parsed.mode = "full-page-interactions"
    else if (value === "--interaction-matrix") parsed.mode = "interaction-matrix"
    else if (value === "--project-root") parsed.projectRoot = argv[++index]
  }
  return parsed
}

export async function runCli(argv = process.argv.slice(2)) {
  const args = parseArgs(argv)
  if (["automated-nav", "full-page-interactions", "interaction-matrix"].includes(args.mode)) {
    try {
      const result = await runAutomatedMode(args.mode, { projectRoot: args.projectRoot })
      if (args.mode === "interaction-matrix") {
        let transport = "renderer"
        if (BridgeClient.environmentConfigured()) {
          const client = BridgeClient.fromEnvironment()
          try {
            await client.connect()
            const pending = client.startRequest("self-test.never")
            pending.cancel()
            const code = await pending.promise.then(() => "", (error) => error.code)
            assertAutomation(code === "cancelled", "bridge cancellation failed")
            const recovered = await client.request("ui.request", { operation: "catalog" })
            assertAutomation(recovered?.ok && recovered?.data?.pages?.paper, "bridge catalog did not recover")
            transport = "python"
          } finally {
            client.close()
          }
        }
        process.stdout.write(`SUPERMEDICINE_OPENTUI_MATRIX_OK viewport=80x24>120x30 mouse=true cancel=true recovered=true actions=${result.checkedActions} transport=${transport}\n`)
        return
      }
      const signal = args.mode === "automated-nav" ? "NAV" : "FULL_PAGE"
      process.stdout.write(`SUPERMEDICINE_OPENTUI_${signal}_OK route=${result.route}\n`)
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error)
      process.stderr.write(runtimeFailure(message))
      process.exitCode = 1
    }
    return
  }

  let renderer
  let shell
  let bridge
  try {
    let connectionStatus = "未连接"
    const workflow = createUiWorkflow(async (request, signal, onChunk, onProgress) => {
      if (!bridge) throw new BridgeError("disconnected", "服务连接已中断", true)
      await bridge.connect()
      if (shell && !renderer.isDestroyed) shell.setConnectionStatus("已连接")
      if (signal?.aborted) throw new BridgeError("cancelled", "已取消")
      if (!signal) return bridge.request("ui.request", request)
      const pending = bridge.startRequest("ui.request", { ...request, stream: true }, (event, data) => {
        if (event === "chunk" && typeof data === "string" && !signal.aborted) onChunk?.(data)
        if (event === "progress" && typeof data?.kind === "string" && !signal.aborted) onProgress?.(data.kind)
      })
      const cancel = () => {
        try { pending.cancel() } catch { /* socket closure rejects pending requests */ }
      }
      signal.addEventListener("abort", cancel, { once: true })
      try { return await pending.promise }
      finally { signal.removeEventListener("abort", cancel) }
    })
    if (BridgeClient.environmentConfigured()) {
      bridge = BridgeClient.fromEnvironment()
      try {
        await bridge.connect()
        await workflow.refreshCatalog()
        connectionStatus = "已连接"
      } catch {
        connectionStatus = "桥断开，可重试"
      }
    }
    renderer = await createCliRenderer({
      exitOnCtrlC: true,
      clearOnShutdown: true,
      useMouse: true,
      enableMouseMovement: true,
      targetFps: 30,
      consoleMode: "disabled",
      screenMode: "alternate-screen",
    })
    shell = mountShell(renderer, {
      projectRoot: args.projectRoot,
      connectionStatus,
      ...workflow,
      onRouteChange: workflow.saveRoute,
    })
    if (bridge) bridge.onDisconnect = () => shell.setConnectionStatus("桥断开，可重试")
    const onUnhandledRejection = (error) => shell.reportError(error)
    const onUncaughtException = () => {
      if (!renderer.isDestroyed) renderer.destroy()
      process.stderr.write(runtimeFailure("SuperMedicine TUI 遇到错误，已安全退出。"))
      process.exitCode = 1
    }
    process.on("unhandledRejection", onUnhandledRejection)
    process.on("uncaughtException", onUncaughtException)
    renderer.keyInput.on("keypress", (event) => {
      const name = String(event.name || "").toLowerCase()
      if (name === "q" && !renderer.currentFocusedEditor && !shell.overlayOpen()) {
        event.preventDefault()
        void Promise.race([shell.savePending(), Bun.sleep(1500)]).then(() => {
          if (!renderer.isDestroyed) renderer.destroy()
        })
        return
      }
    })
    renderer.once("destroy", () => {
      process.off("unhandledRejection", onUnhandledRejection)
      process.off("uncaughtException", onUncaughtException)
      bridge?.close()
      if (args.mode === "smoke") process.stdout.write("SUPERMEDICINE_OPENTUI_SMOKE_OK\n")
    })
    renderer.start()
    renderer.requestRender()
    if (args.mode === "smoke") setTimeout(() => renderer.destroy(), 175)
  } catch (error) {
    bridge?.close()
    if (renderer && !renderer.isDestroyed) renderer.destroy()
    process.stderr.write(runtimeFailure(userFacingError(error)))
    process.exitCode = 1
  }
}
