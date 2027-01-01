import { BoxRenderable, InputRenderable, MouseButton, ScrollBoxRenderable, TextRenderable } from "@opentui/core"
import { bindEditor, bindTheme, themeFor, themeSummary } from "./theme.ts"

function invokeActivation(onActivate, onError) {
  try {
    Promise.resolve(onActivate()).catch(onError)
  } catch (error) {
    onError(error)
  }
}

export function createText(renderer, { tone = "text", ...options }) {
  const node = new TextRenderable(renderer, { height: 1, width: "100%", ...options })
  return bindTheme(renderer, node, (item, colors) => { item.fg = colors[tone] })
}

export function createNavigationItem(renderer, route, state, activateRoute) {
  const THEME = themeFor(renderer)
  const item = new BoxRenderable(renderer, {
    id: `nav-${route.id}`,
    width: "100%",
    height: 1, flexShrink: 0,
    focusable: true,
    backgroundColor: THEME.surface,
    onMouseOver() {
      state.hoveredRoute = route.id
      item.backgroundColor = THEME.hover
      renderer.setMousePointer("pointer")
      renderer.requestRender()
    },
    onMouseOut() {
      state.hoveredRoute = null
      item.backgroundColor = state.currentRoute === route.id ? THEME.surfaceRaised : THEME.surface
      renderer.setMousePointer("default")
      renderer.requestRender()
    },
    onMouseUp(event) {
      if (event.button !== MouseButton.LEFT) return
      event.stopPropagation()
      item.focus()
      activateRoute(route.id)
    },
    onKeyDown(event) {
      if (event.name !== "enter" && event.name !== "return") return
      event.preventDefault()
      activateRoute(route.id)
    },
  })
  const label = createText(renderer, { id: `nav-label-${route.id}`, content: "" })
  item.add(label)

  const update = () => {
    const active = state.currentRoute === route.id
    label.content = `${active ? "▸" : " "} ${route.shortcut}  ${route.label}`
    label.fg = active || item.focused ? THEME.emphasis : THEME.text
    if (state.hoveredRoute !== route.id) {
      item.backgroundColor = active ? THEME.surfaceRaised : THEME.surface
    }
  }
  item.on("focused", () => {
    if (label.isDestroyed) return
    label.fg = THEME.emphasis
    renderer.requestRender()
  })
  item.on("blurred", () => {
    if (!label.isDestroyed) update()
  })
  bindTheme(renderer, item, update)
  return { item, update }
}

export function createPanel(renderer, options = {}) {
  const node = new BoxRenderable(renderer, { border: true, ...options })
  return bindTheme(renderer, node, (panel, colors) => {
    panel.borderColor = options.borderColor ? colors.accent : colors.border
    panel.focusedBorderColor = colors.accent
    panel.backgroundColor = colors.surface
    if (options.title) panel.titleColor = colors.emphasis
  })
}

// The overlay owns focus while open. It never replaces the underlying page
// or its editor, so dismissing it leaves drafts and in-flight requests alone.
export function createCommandOverlay(renderer, commands, help, close, hints = []) {
  const THEME = themeFor(renderer)
  // Keep the underlying page mounted, but intercept clicks outside the
  // floating panel. This prevents clicks from activating a hidden control.
  const backdrop = new BoxRenderable(renderer, {
    position: "absolute", top: 0, left: 0, zIndex: 20,
    width: "100%", height: "100%", backgroundColor: "#091310bd",
    onMouseUp(event) {
      event.stopPropagation()
      if (event.button === MouseButton.LEFT && event.target === backdrop) close()
    },
  })
  const panel = createPanel(renderer, {
    id: help ? "shortcut-help" : "command-palette",
    title: help ? " 快捷键帮助 " : " 命令面板 ",
    position: "absolute", paddingX: 1, flexDirection: "column",
    borderColor: THEME.accent, titleColor: THEME.accent,
  })
  backdrop.add(panel)
  function positionPanel() {
    const width = Math.min(68, renderer.terminalWidth)
    const height = Math.min(help ? 19 : 16, renderer.terminalHeight)
    panel.width = width
    panel.height = height
    panel.top = Math.max(0, Math.floor((renderer.terminalHeight - height) / 3))
    panel.left = Math.max(0, Math.floor((renderer.terminalWidth - width) / 2))
  }
  positionPanel()
  if (help) {
    const body = new ScrollBoxRenderable(renderer, {
      id: "help-content", width: "100%", flexGrow: 1, scrollX: false, scrollY: true,
    })
    body.focusable = false
    panel.add(body)
    body.add(createText(renderer, {
      height: "auto", flexShrink: 0, wrapMode: "char",
      content: [
        "Ctrl+K  命令      Ctrl+T  主题      Tab / Shift+Tab  焦点",
        "Enter  提交      PgUp / PgDn  滚动      Esc  取消或返回",
        "离开输入框后    M 菜单    F 最大化    Q 退出",
        "",
        ...hints,
      ].join("\n"),
    }))
    const dismiss = createListItem(renderer, { id: "dismiss-help", label: "返回   ↑↓ 滚动", onActivate: close })
    panel.add(dismiss)
    return {
      panel: backdrop, focus: () => dismiss.focus(), redraw: positionPanel,
      handleKey(event) {
        if (!["up", "down", "pageup", "pagedown"].includes(event.name)) return
        event.preventDefault()
        const step = event.name.endsWith("up") ? -1 : 1
        if (event.name.startsWith("page")) body.scrollBy(step * 0.75, "viewport")
        else body.scrollBy(step)
      },
    }
  }

  const search = bindEditor(renderer, new InputRenderable(renderer, {
    id: "command-search", width: "100%", placeholder: "输入页面、命令或快捷键",
  }))
  panel.add(search)
  panel.add(createText(renderer, { content: "↑↓/Tab 选择   Enter 打开   Esc 返回", tone: "muted" }))
  const rows = []
  let matches = commands
  let index = 0
  const select = i => {
    const command = matches[i]
    if (!command) return
    close()
    command.run()
  }
  function redraw() {
    positionPanel()
    const count = Math.min(10, Math.max(1, renderer.terminalHeight - 5))
    panel.bottomTitle = matches.length ? ` ${index + 1} / ${matches.length} ` : " 无结果 "
    panel.bottomTitleAlignment = "right"
    const start = Math.max(0, index - count + 1)
    for (const [i, row] of rows.entries()) {
      const command = matches[start + i]
      row.visible = i < count && Boolean(command || (!matches.length && i === 0))
      row.content = command
        ? (index === start + i ? "› " : "  ") + command.label + (command.shortcut ? "  " + command.shortcut : "")
        : "没有匹配命令"
      const active = Boolean(command) && index === start + i
      row.fg = active ? THEME.emphasis : THEME.text
      row.bg = active ? THEME.surfaceRaised : THEME.surface
      row.commandIndex = start + i
    }
    renderer.requestRender()
  }
  for (let i = 0; i < 10; i++) {
    const row = createText(renderer, {
      id: `command-match-${i}`, content: "",
      onMouseUp(event) {
        if (event.button === MouseButton.LEFT) select(row.commandIndex)
      },
    })
    rows.push(row)
    panel.add(row)
  }
  search.on("input", () => {
    const query = search.value.trim().toLowerCase()
    matches = commands.filter(c => [c.label, c.id, c.shortcut].some(
      field => field && field.toLowerCase().includes(query)))
    index = 0
    redraw()
  })
  search.on("enter", () => select(index))
  redraw()
  return {
    panel: backdrop, focus: () => search.focus(), redraw,
    handleKey(event) {
      if (!["up", "down", "tab"].includes(event.name) || !matches.length) return
      event.preventDefault()
      const step = event.name === "up" || event.shift ? -1 : 1
      index = (index + step + matches.length) % matches.length
      redraw()
    },
  }
}

export function createActionButton(renderer, { id, label, onActivate, onError = () => {} }) {
  const THEME = themeFor(renderer)
  let hovered = false
  const button = createPanel(renderer, {
    id,
    width: "100%",
    height: 3,
    focusable: true,
    paddingX: 1,
    focusedBorderColor: THEME.accent,
    onMouseOver() {
      hovered = true
      button.backgroundColor = THEME.hover
      renderer.setMousePointer("pointer")
      renderer.requestRender()
    },
    onMouseOut() {
      hovered = false
      button.backgroundColor = THEME.surface
      renderer.setMousePointer("default")
      renderer.requestRender()
    },
    onMouseUp(event) {
      if (event.button !== MouseButton.LEFT) return
      event.stopPropagation()
      button.focus()
      invokeActivation(onActivate, onError)
    },
    onKeyDown(event) {
      if (event.name !== "enter" && event.name !== "return") return
      event.preventDefault()
      invokeActivation(onActivate, onError)
    },
  })
  const text = createText(renderer, { content: `↵  ${label}`, tone: "emphasis", truncate: true })
  button.add(text)
  button.on("blurred", () => {
    if (!hovered && !button.isDestroyed) button.backgroundColor = THEME.surface
  })
  return button
}

export function createListItem(renderer, { id, label, onActivate = () => {}, onError = () => {} }) {
  const THEME = themeFor(renderer)
  const item = new BoxRenderable(renderer, {
    id,
    width: "100%",
    height: "auto", minHeight: 1, flexShrink: 0,
    focusable: true,
    backgroundColor: THEME.surface,
    onMouseOver() {
      item.backgroundColor = THEME.hover
      renderer.setMousePointer("pointer")
      renderer.requestRender()
    },
    onMouseOut() {
      if (!item.focused) item.backgroundColor = THEME.surface
      renderer.setMousePointer("default")
      renderer.requestRender()
    },
    onMouseUp(event) {
      if (event.button !== MouseButton.LEFT) return
      event.stopPropagation()
      item.focus()
      invokeActivation(onActivate, onError)
    },
    onKeyDown(event) {
      if (event.name !== "enter" && event.name !== "return") return
      event.preventDefault()
      invokeActivation(onActivate, onError)
    },
  })
  const text = createText(renderer, {
    content: `› ${label}`, height: "auto", flexShrink: 0, wrapMode: "char",
  })
  item.add(text)
  item.on("focused", () => {
    if (item.isDestroyed || text.isDestroyed) return
    text.fg = THEME.emphasis
    text.content = "▸ " + label
    item.backgroundColor = THEME.surfaceRaised
    renderer.requestRender()
  })
  item.on("blurred", () => {
    if (item.isDestroyed || text.isDestroyed) return
    text.fg = THEME.text
    text.content = "› " + label
    item.backgroundColor = THEME.surface
    renderer.requestRender()
  })
  return bindTheme(renderer, item, (node, colors) => {
    text.fg = node.focused ? colors.emphasis : colors.text
    node.backgroundColor = node.focused ? colors.surfaceRaised : colors.surface
  })
}

export function createThemeOverlay(renderer, current, close, apply) {
  const backdrop = new BoxRenderable(renderer, {
    position: "absolute", top: 0, left: 0, zIndex: 20,
    width: "100%", height: "100%", backgroundColor: "#091310bd",
    onMouseUp(event) {
      event.stopPropagation()
      if (event.button === MouseButton.LEFT && event.target === backdrop) close()
    },
  })
  const panel = createPanel(renderer, {
    id: "theme-panel", title: " 主题设置 ", position: "absolute",
    paddingX: 1, flexDirection: "column", borderColor: themeFor(renderer).accent,
  })
  backdrop.add(panel)
  const summary = createText(renderer, {
    id: "theme-summary", content: themeSummary(current()), height: "auto", wrapMode: "char",
  })
  panel.add(summary)
  const presets = new BoxRenderable(renderer, {
    width: "100%", height: 1, flexShrink: 0, flexDirection: "row",
  })
  panel.add(presets)
  const field = bindEditor(renderer, new InputRenderable(renderer, {
    id: "theme-input", placeholder: "例如 accent #37bfa1", width: "100%",
  }))
  const notice = createText(renderer, { id: "theme-notice", content: "", tone: "warning", truncate: true })
  function submit(value) {
    if (apply(value, message => {
      if (panel.isDestroyed) return
      summary.content = themeSummary(current())
      notice.content = message
      renderer.requestRender()
    })) field.value = ""
    field.focus()
  }
  const buttons = [["dark", "深色"], ["light", "浅色"], ["system", "终端"], ["reset", "重置"]].map(([id, label]) => {
    const button = createListItem(renderer, { id: "theme-" + id, label, onActivate: () => submit(id) })
    button.width = "25%"
    presets.add(button)
    return button
  })
  const details = createText(renderer, {
    tone: "muted", height: "auto", wrapMode: "char",
  })
  panel.add(details)
  panel.add(field)
  panel.add(notice)
  const shortcuts = createText(renderer, {
    content: "Enter 应用   Tab 切换   Esc 返回", tone: "muted", truncate: true,
  })
  panel.add(shortcuts)
  function redraw() {
    const width = Math.min(68, renderer.terminalWidth)
    const height = Math.min(width < 60 ? 12 : 11, renderer.terminalHeight)
    panel.width = width
    panel.height = height
    panel.top = Math.max(0, Math.floor((renderer.terminalHeight - height) / 3))
    panel.left = Math.max(0, Math.floor((renderer.terminalWidth - width) / 2))
    panel.paddingX = width < 30 ? 0 : 1
    shortcuts.visible = height >= 11
    shortcuts.content = width < 38 ? "Enter 应用   Esc 返回" : "Enter 应用   Tab 切换   Esc 返回"
    summary.visible = height >= 10
    details.visible = height >= 8
    details.content = height < 12 || width < 46
      ? "accent #RRGGBB\nbackground #RRGGBB\nopacity 0–100  0 为终端背景"
      : "accent #RRGGBB  主题色\nbackground #RRGGBB  背景色\nopacity 0–100  混合强度，0 使用终端背景。"
  }
  redraw()
  field.on("enter", () => submit(field.value))
  return {
    panel: backdrop, focus: () => field.focus(), redraw, theme: true,
    handleKey(event) {
      if (event.name !== "tab") return
      event.preventDefault()
      const controls = [field, ...buttons]
      const i = controls.indexOf(renderer.currentFocusedRenderable)
      controls[(i + (event.shift ? controls.length - 1 : 1)) % controls.length].focus()
    },
  }
}
