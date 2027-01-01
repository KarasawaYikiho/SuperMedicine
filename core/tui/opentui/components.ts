import { BoxRenderable, InputRenderable, MouseButton, TextRenderable } from "@opentui/core"
import { EDITOR_COLORS, THEME } from "./theme.ts"

function invokeActivation(onActivate, onError) {
  try {
    Promise.resolve(onActivate()).catch(onError)
  } catch (error) {
    onError(error)
  }
}

export function createText(renderer, options) {
  return new TextRenderable(renderer, {
    fg: THEME.text,
    height: 1,
    width: "100%",
    ...options,
  })
}

export function createNavigationItem(renderer, route, state, activateRoute) {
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
    label.fg = active ? THEME.accent : THEME.text
    if (state.hoveredRoute !== route.id) {
      item.backgroundColor = active ? THEME.surfaceRaised : THEME.surface
    }
  }
  item.on("focused", () => {
    if (label.isDestroyed) return
    label.fg = THEME.accent
    renderer.requestRender()
  })
  item.on("blurred", () => {
    if (!label.isDestroyed) update()
  })
  update()
  return { item, update }
}

export function createPanel(renderer, options = {}) {
  return new BoxRenderable(renderer, {
    border: true,
    borderColor: THEME.border,
    backgroundColor: THEME.surface,
    ...options,
  })
}

// The overlay owns focus while open. It never replaces the underlying page
// or its editor, so dismissing it leaves drafts and in-flight requests alone.
export function createCommandOverlay(renderer, commands, help, close) {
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
    const height = Math.min(help ? 17 : 16, renderer.terminalHeight)
    panel.width = width
    panel.height = height
    panel.top = Math.max(0, Math.floor((renderer.terminalHeight - height) / 3))
    panel.left = Math.max(0, Math.floor((renderer.terminalWidth - width) / 2))
  }
  positionPanel()
  if (help) {
    const shortcuts = commands.filter(c => c.shortcut).map(c => c.shortcut + "  " + c.label)
    panel.add(createText(renderer, {
      height: "auto", wrapMode: "word",
      content: [
        "Ctrl+K  搜索页面和命令    Tab / Shift+Tab  移动焦点",
        "Enter  提交或打开    PgUp / PgDn  滚动",
        "Esc  关闭浮层、取消对话、还原页面或返回导航",
        "输入框外使用以下快捷键",
        "M  导航菜单    F  最大化或还原    ?  帮助    Q  退出",
        ...shortcuts.filter((_, i) => i % 2 === 0).map((line, i) => line + "    " + (shortcuts[i * 2 + 1] || "")),
      ].join("\n"),
    }))
    const dismiss = createListItem(renderer, { id: "dismiss-help", label: "返回", onActivate: close })
    panel.add(dismiss)
    return { panel: backdrop, focus: () => dismiss.focus(), redraw: positionPanel, handleKey() {} }
  }

  const search = new InputRenderable(renderer, {
    id: "command-search", width: "100%", placeholder: "输入页面、命令或快捷键",
    ...EDITOR_COLORS,
  })
  panel.add(search)
  panel.add(createText(renderer, { content: "↑↓/Tab 选择   Enter 打开   Esc 返回", fg: THEME.muted }))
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
      row.fg = active ? THEME.accent : THEME.text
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
  const text = createText(renderer, { content: `↵  ${label}`, fg: THEME.accent, truncate: true })
  button.add(text)
  button.on("blurred", () => {
    if (!hovered && !button.isDestroyed) button.backgroundColor = THEME.surface
  })
  return button
}

export function createListItem(renderer, { id, label, onActivate = () => {}, onError = () => {} }) {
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
    text.fg = THEME.accent
    item.backgroundColor = THEME.surfaceRaised
    renderer.requestRender()
  })
  item.on("blurred", () => {
    if (item.isDestroyed || text.isDestroyed) return
    text.fg = THEME.text
    item.backgroundColor = THEME.surface
    renderer.requestRender()
  })
  return item
}
