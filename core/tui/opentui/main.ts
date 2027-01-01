import {
  BoxRenderable,
  InputRenderable,
  SyntaxStyle,
  createCliRenderer,
} from "@opentui/core"
import { createCommandOverlay, createNavigationItem, createPanel, createText } from "./components.ts"
import { createPage } from "./pages.ts"
import { ROUTES, createShellState, findRoute } from "./state.ts"
import { EDITOR_COLORS, THEME } from "./theme.ts"
import { BridgeClient, BridgeError } from "./bridge.ts"
import { createUiWorkflow } from "./workflow.ts"
import { safeAnswer, safeUiText, userFacingError } from "./ui_safety.ts"

export function mountShell(renderer, options = {}) {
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
  const brand = createText(renderer, { content: "SuperMedicine", width: 17, fg: THEME.accent })
  header.add(brand)
  const workspaceLabel = createText(renderer, { content: `工作区: ${state.workspaceName}`, width: "30%", fg: THEME.text, truncate: true })
  const providerLabel = createText(renderer, { content: `LLM: ${state.llmStatus}`, width: "20%", fg: THEME.muted, truncate: true })
  header.add(workspaceLabel)
  header.add(providerLabel)
  const serviceStatus = createText(renderer, { content: `服务: ${state.connectionStatus}`, width: "25%", fg: THEME.muted, truncate: true })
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

  const footer = createPanel(renderer, {
    id: "status-bar",
    width: "100%",
    height: 3,
    paddingX: 1,
  })
  const shortcuts = createText(renderer, { content: "", fg: THEME.muted, truncate: true })
  footer.add(shortcuts)
  root.add(footer)

  let currentPage = null
  let composer = null
  const navigation = []
  let overlay = null
  let previousFocus = null
  let routeSerial = 0
  let saved = Promise.resolve()

  const drafts = new Map()
  let activeChat = null
  let answer = ""
  let preview = ""
  let draft = ""
  let feedback = ""
  function clearChatProgress() {
    preview = ""
    if (renderer.isDestroyed) return
    const partial = renderer.root.findDescendantById("chat-preview")
    if (partial) {
      partial.visible = false
      partial.content = ""
    }
    const notice = renderer.root.findDescendantById("chat-feedback")
    if (notice) notice.content = feedback
    renderer.requestRender()
  }
  function cancelChat(message) {
    const controller = activeChat
    activeChat = null
    controller?.abort()
    feedback = message
    clearChatProgress()
  }
  function syncContext(origin = null) {
    if (renderer.isDestroyed || !options.context) return
    const workspace = options.context.workspace || "未选择"
    const changed = workspace !== state.workspaceName
    if (changed) {
      cancelChat("")
      answer = draft = ""
      drafts.clear()
    }
    state.workspaceName = workspace
    state.llmStatus = options.context.provider || "未配置"
    workspaceLabel.content = `工作区: ${state.workspaceName}`
    providerLabel.content = `LLM: ${state.llmStatus}`
    // A selection may finish after navigation. Retire the old workspace's
    // controls as well as the cached strings before accepting another input.
    if (changed && origin !== currentPage &&
        ["chat", "paper", "experience", "tool", "dialog"].includes(state.currentRoute)) {
      const prompt = renderer.root.findDescendantById("prompt-input")
      if (prompt) prompt.value = ""
      renderPage(findRoute(state.currentRoute))
      focusFirstPageControl()
    }
    return changed
  }

  function renderPage(route, view = {}) {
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
      ...view, answer, preview, markdownSyntaxStyle,
      onContextChange: syncContext,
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
        title: " 问题 ", titleColor: THEME.accent,
      })
      let prompt
      const submitFeedback = createText(renderer, {
        id: "chat-feedback",
        content: feedback || "Enter 发送   Esc 返回导航",
        fg: feedback ? THEME.warning : THEME.muted, truncate: true,
      })
      prompt = new InputRenderable(renderer, {
        id: "prompt-input",
        width: "100%",
        placeholder: "输入问题",
        ...EDITOR_COLORS,
      })
      if (draft) prompt.value = draft
      prompt.on("enter", () => {
        if (activeChat || !prompt.value.trim()) return
        const controller = new AbortController()
        const question = prompt.value
        const workspace = state.workspaceName
        activeChat = controller
        feedback = "处理中… Esc 取消"
        submitFeedback.content = feedback
        submitFeedback.fg = THEME.warning
        renderer.requestRender()
        void (async () => {
          try {
            if (!options.onSubmit) throw new BridgeError("disconnected", "连接已中断")
            const outcome = await options.onSubmit("chat", question.trim(), controller.signal, chunk => {
              if (controller.signal.aborted || activeChat !== controller || renderer.isDestroyed ||
                  workspace !== state.workspaceName || typeof chunk !== "string") return
              // The complete response and citations arrive in the final frame.
              // Keep the transient display bounded during long generations.
              preview = safeAnswer(preview + "\n" + chunk).slice(-2000)
              const partial = renderer.root.findDescendantById("chat-preview")
              if (partial && preview) {
                partial.content = "接收中（尚未完成）\n" + preview
                partial.visible = true
                renderer.requestRender()
              }
            })
            if (controller.signal.aborted) throw new BridgeError("cancelled", "已取消")
            const text = safeAnswer(typeof outcome === "string" ? outcome : outcome?.message)
            if (!text) throw new BridgeError("empty_response", "回答为空")
            syncContext()
            if (renderer.isDestroyed || activeChat !== controller || workspace !== state.workspaceName) return
            answer = text
            feedback = "已收到回答，PgUp / PgDn 滚动查看。"
            if (draft === question) draft = ""
            // Navigation replaces the composer while a request is in flight.
            // A returned user may already have typed a different question.
            const current = renderer.root.findDescendantById("prompt-input")
            if (!current) return
            if (current.value === question) current.value = ""
            const result = renderer.root.findDescendantById("chat-answer")
            renderer.root.findDescendantById("page-markdown-chat").visible = false
            result.content = text
            result.visible = true
            currentPage.scrollTo(0)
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
    serviceStatus.fg = state.connectionStatus === "已连接" ? THEME.accent : THEME.warning
    const short = width < 82
    shortcuts.content = state.menuOpen
      ? "↑↓ 选择   Enter 打开   Esc 返回"
      : tiny ? "Ctrl+K 命令   Esc 返回   ? 帮助"
      : short ? "Ctrl+K 命令  ? 帮助  M 菜单  F 最大化  Esc 返回"
      : "Ctrl+K 命令   Tab 焦点   ? 帮助   M 菜单   F 最大化   Esc 返回   Q 退出"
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

  function showOverlay(help = false) {
    if (overlay) closeOverlay()
    if (state.menuOpen) closeMenu()
    previousFocus = renderer.currentFocusedRenderable
    const commands = [
      ...ROUTES.map(route => ({ ...route, run: () => activateRoute(route.id) })),
      { id: "open_menu", label: "打开菜单", run: openMenu },
      { id: "toggle_maximize", label: state.maximized ? "还原页面" : "最大化页面", run: toggleMaximize },
      { id: "show_help", label: "快捷键帮助", run: () => showOverlay(true) },
    ]
    overlay = createCommandOverlay(renderer, commands, help, closeOverlay)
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
    if (name === "escape" && state.menuOpen) {
      event.preventDefault()
      closeMenu()
      return
    }
    if (name === "escape" && activeChat) {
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
  renderer.keyInput.on("keypress", handleShellKey)
  renderer.once("destroy", () => {
    activeChat?.abort()
    renderer.off("resize", applyLayout)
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
    savePending: () => saved, overlayOpen: () => Boolean(overlay) }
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
      process.stderr.write(`${message}\n`)
      process.exitCode = 1
    }
    return
  }

  let renderer
  let shell
  let bridge
  try {
    let connectionStatus = "未连接"
    const workflow = createUiWorkflow(async (request, signal, onChunk) => {
      if (!bridge) throw new BridgeError("disconnected", "服务连接已中断", true)
      await bridge.connect()
      if (shell && !renderer.isDestroyed) shell.setConnectionStatus("已连接")
      if (signal?.aborted) throw new BridgeError("cancelled", "已取消")
      if (!signal) return bridge.request("ui.request", request)
      const pending = bridge.startRequest("ui.request", { ...request, stream: true }, (event, data) => {
        if (event === "chunk" && typeof data === "string" && !signal.aborted) onChunk?.(data)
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
      process.stderr.write("SuperMedicine TUI 遇到错误，已安全退出。\n")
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
    process.stderr.write(`SuperMedicine OpenTUI runtime failed: ${userFacingError(error)}\n`)
    process.exitCode = 1
  }
}
