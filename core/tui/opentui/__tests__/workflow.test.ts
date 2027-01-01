import { expect, test } from "bun:test"
import { createTestRenderer } from "@opentui/core/testing"
import { mountShell } from "../main.ts"
import { createUiWorkflow, importNotice } from "../workflow.ts"

test("command palette, help, navigation and maximize preserve focus and restore the saved view", async () => {
  const { renderer, mockInput, renderOnce, captureCharFrame, resize } = await createTestRenderer({ width: 100, height: 30 })
  let saved = "paper"
  const workflow = createUiWorkflow(async payload => {
    if (payload.operation === "catalog") return { ok: true, data: {
      pages: {}, runtime_state: { current_view: saved, last_workspace_id: "audit" }, current_provider: "local",
    } }
    expect(payload).toEqual({ operation: "state", action: "set", key: "current_view", value: payload.value })
    saved = payload.value
    return { ok: true }
  })
  try {
    await workflow.refreshCatalog()
    const shell = mountShell(renderer, { ...workflow, onRouteChange: workflow.saveRoute })
    await renderOnce()
    expect(shell.state.currentRoute).toBe("paper")
    expect(captureCharFrame()).toContain("工作区: audit")
    expect(captureCharFrame()).toContain("LLM: local")
    await mockInput.typeText("mf?12")
    mockInput.pressKey("k", { ctrl: true })
    await renderOnce()
    expect(renderer.currentFocusedRenderable?.id).toBe("command-search")
    await mockInput.typeText("dashboard")
    await renderOnce()
    expect(captureCharFrame()).toContain("状态看板")
    mockInput.pressEnter()
    await renderOnce()
    expect(shell.state.currentRoute).toBe("dashboard")
    await shell.savePending()
    expect(saved).toBe("dashboard")
    mockInput.pressKey("?")
    await renderOnce()
    expect(captureCharFrame()).toContain("快捷键帮助")
    await mockInput.pressKeys(["ESCAPE"], 75)
    expect(shell.overlayOpen()).toBe(false)
    mockInput.pressKey("m")
    expect(shell.state.menuOpen).toBe(true)
    expect(renderer.currentFocusedRenderable?.id).toBe("nav-dashboard")
    mockInput.pressArrow("down")
    expect(renderer.currentFocusedRenderable?.id).toBe("nav-workspace")
    await mockInput.pressKeys(["ESCAPE"], 75)
    mockInput.pressKey("f")
    await renderOnce()
    expect(shell.state.maximized).toBe(true)
    expect(renderer.root.findDescendantById("main-area").width).toBe(100)
    expect(renderer.root.findDescendantById("main-area").height).toBe(30)
    resize(60, 20)
    await renderOnce()
    expect(renderer.root.findDescendantById("main-area").height).toBe(20)
    await mockInput.pressKeys(["ESCAPE"], 75)
    await renderOnce()
    expect(shell.state.maximized).toBe(false)
    expect(renderer.root.findDescendantById("top-bar").visible).toBe(true)
    mockInput.pressKey("1")
    await renderOnce()
    expect(shell.state.currentRoute).toBe("chat")
    await mockInput.typeText("draft")
    mockInput.pressKey("k", { ctrl: true })
    await mockInput.pressKeys(["ESCAPE"], 75)
    expect(renderer.currentFocusedRenderable?.id).toBe("prompt-input")
    expect(renderer.currentFocusedRenderable.value).toBe("draft")
    await shell.savePending()
    expect(saved).toBe("chat")
  } finally {
    renderer.destroy()
  }
})

test("a cancelled stream discards the partial text, keeps the question and ignores late chunks", async () => {
  const { renderer, mockInput, renderOnce, captureCharFrame } = await createTestRenderer({ width: 100, height: 30 })
  let late
  try {
    mountShell(renderer, {
      onSubmit(route, value, signal, onChunk) {
        late = onChunk
        onChunk("unfinished text\n")
        return new Promise((_, reject) => signal.addEventListener("abort", () => reject({ code: "cancelled" })))
      },
    })
    await renderOnce()
    await mockInput.typeText("question")
    mockInput.pressEnter()
    await renderOnce()
    expect(captureCharFrame()).toContain("unfinished text")
    expect(captureCharFrame()).toContain("尚未完成")
    await mockInput.pressKeys(["ESCAPE"], 75)
    late("late chunk")
    await renderOnce()
    const frame = captureCharFrame()
    expect(frame).not.toContain("unfinished text")
    expect(frame).not.toContain("late chunk")
    expect(frame).toContain("已取消")
    expect(renderer.root.findDescendantById("prompt-input").value).toBe("question")
  } finally {
    renderer.destroy()
  }
})

test("chat can retry before a cancelled bridge call finishes without losing the new preview", async () => {
  const { renderer, mockInput, renderOnce, captureCharFrame } = await createTestRenderer({ width: 100, height: 30 })
  const calls = []
  try {
    mountShell(renderer, {
      onSubmit(route, question, signal, chunk) {
        return new Promise(resolve => calls.push({ resolve, signal, chunk }))
      },
    })
    await renderOnce()
    const input = renderer.root.findDescendantById("prompt-input")
    input.value = "old question"
    input.submit()
    await mockInput.pressKeys(["ESCAPE"], 75)
    expect(calls[0].signal.aborted).toBe(true)
    input.value = "new question"
    input.submit()
    expect(calls).toHaveLength(2)
    calls[1].chunk("new preview")
    calls[0].resolve("old answer")
    await Bun.sleep(0)
    await renderOnce()
    expect(captureCharFrame()).toContain("new preview")
    expect(captureCharFrame()).not.toContain("old answer")
    calls[1].resolve("new answer")
    await Bun.sleep(0)
    await renderOnce()
    expect(captureCharFrame()).toContain("new answer")
    expect(input.value).toBe("")
  } finally {
    renderer.destroy()
  }
})

test("a cancelled catalog read cannot secretly rebind the following question", async () => {
  const controller = new AbortController()
  const targets = []
  let finishRead
  let second = false
  const catalog = workspace => ({ ok: true, data: { pages: {}, runtime_state: { last_workspace_id: workspace } } })
  const workflow = createUiWorkflow(async payload => {
    if (payload.operation === "catalog") {
      if (!second) return catalog("visible")
      return new Promise(resolve => { finishRead = () => resolve(catalog("other")) })
    }
    targets.push(payload.workspace_id)
    return { ok: true, data: { message: "answer" } }
  })
  await workflow.refreshCatalog()
  second = true
  const request = workflow.onSubmit("chat", "question", controller.signal)
  await Bun.sleep(0)
  controller.abort()
  finishRead()
  await request
  expect(workflow.context.workspace).toBe("visible")
  second = false
  await workflow.onSubmit("chat", "next")
  expect(targets).toEqual(["visible", "visible"])
})

test("a workspace changed in the same page's refresh cannot inherit a new note draft", async () => {
  const { renderer, renderOnce } = await createTestRenderer({ width: 100, height: 30 })
  const context = { workspace: "first" }
  let finishWrite
  try {
    const shell = mountShell(renderer, {
      context,
      onAction: () => new Promise(resolve => { finishWrite = resolve }),
    })
    shell.activateRoute("experience")
    await renderOnce()
    const field = renderer.root.findDescendantById("page-field-experience")
    field.value = "pending"
    field.submit()
    field.value = "next private draft"
    context.workspace = "other"
    finishWrite({ refreshed: true, message: "saved" })
    await Bun.sleep(0)
    await renderOnce()
    expect(shell.state.workspaceName).toBe("other")
    expect(renderer.root.findDescendantById("page-field-experience").value).toBe("")
  } finally {
    renderer.destroy()
  }
})

test("a failed or empty result preserves the question; the next reply scrolls to its final source", async () => {
  const { renderer, mockInput, renderOnce, captureCharFrame } = await createTestRenderer({ width: 80, height: 24 })
  const replies = [
    { ok: false, error: { code: "permission_denied", message: "token=never-render" } },
    { ok: true, data: { message: "" } },
    { ok: true, data: { message: "第一段\n" + "行\n".repeat(80) + "\x1b[31mtoken=private-key\n[来源 9]" } },
  ]
  const workflow = createUiWorkflow(async ({ operation }) => {
    if (operation === "catalog") throw new Error("unavailable")
    return replies.shift()
  })
  try {
    mountShell(renderer, workflow)
    await renderOnce()
    const prompt = renderer.root.findDescendantById("prompt-input")
    const answer = renderer.root.findDescendantById("chat-answer")
    await mockInput.typeText("问题")
    for (const notice of ["权限不足", "操作未完成"]) {
      mockInput.pressEnter()
      await Bun.sleep(0)
      await renderOnce()
      expect(captureCharFrame()).toContain(notice)
      expect(prompt.value).toBe("问题")
      expect(answer.visible).toBe(false)
    }
    mockInput.pressEnter()
    await Bun.sleep(0)
    await renderOnce()
    await renderOnce()
    expect(prompt.value).toBe("")
    expect(captureCharFrame()).toContain("第一段")
    expect(answer.height).toBeGreaterThan(70)
    const page = renderer.root.findDescendantById("page-chat")
    page.scrollTo(page.scrollHeight)
    await renderOnce()
    const frame = captureCharFrame()
    expect(frame).toContain("[来源 9]")
    expect(frame).toContain("页面刷新失败")
    expect(frame).not.toContain("private-key")
    expect(frame).not.toContain("never-render")
  } finally {
    renderer.destroy()
  }
})

test("chat keeps the question across navigation and delivers to the current view", async () => {
  const { renderer, mockInput, renderOnce, captureCharFrame } = await createTestRenderer({ width: 100, height: 30 })
  let complete
  try {
    const shell = mountShell(renderer, { onSubmit: () => new Promise(resolve => { complete = resolve }) })
    await renderOnce()
    await mockInput.typeText("未完成问题")
    mockInput.pressEnter()
    shell.activateRoute("paper")
    shell.activateRoute("chat")
    await renderOnce()
    const input = renderer.root.findDescendantById("prompt-input")
    expect(input.value).toBe("未完成问题")
    input.value = "下一条"
    complete("返回的回答")
    await Bun.sleep(0)
    await renderOnce()
    expect(captureCharFrame()).toContain("返回的回答")
    expect(input.value).toBe("下一条")
  } finally {
    renderer.destroy()
  }
})

test("requests carry the visible workspace and a late selection retires the previous composer", async () => {
  const { renderer, mockInput, renderOnce, captureCharFrame } = await createTestRenderer({ width: 110, height: 30 })
  let workspace = "first"
  let finishSelection
  const calls = []
  const workflow = createUiWorkflow(async payload => {
    if (payload.operation === "catalog") return {
      ok: true, data: { pages: {}, runtime_state: { last_workspace_id: workspace } },
    }
    calls.push(payload)
    if (payload.route === "workspace") return new Promise(resolve => {
      finishSelection = () => { workspace = "next"; resolve({ ok: true }) }
    })
    return { ok: true, data: { message: "first answer" } }
  })
  try {
    await workflow.refreshCatalog()
    const shell = mountShell(renderer, workflow)
    await renderOnce()
    await mockInput.typeText("question")
    mockInput.pressEnter()
    await Bun.sleep(0)
    await renderOnce()
    expect(calls[0].workspace_id).toBe("first")
    expect(captureCharFrame()).toContain("first answer")
    await mockInput.typeText("first draft")
    shell.activateRoute("workspace")
    await renderOnce()
    await mockInput.typeText("next")
    mockInput.pressEnter()
    shell.activateRoute("chat")
    await renderOnce()
    expect(renderer.root.findDescendantById("prompt-input").value).toBe("first draft")
    finishSelection()
    await Bun.sleep(0)
    await renderOnce()
    expect(shell.state.workspaceName).toBe("next")
    expect(renderer.root.findDescendantById("prompt-input").value).toBe("")
    expect(captureCharFrame()).not.toContain("first answer")
    shell.activateRoute("experience")
    await renderOnce()
    await mockInput.typeText("next note")
    mockInput.pressEnter()
    await Bun.sleep(0)
    expect(calls.at(-1).workspace_id).toBe("next")
  } finally {
    renderer.destroy()
  }
})

test("search shows selectable remote candidates and refreshes the visible local list only after import", async () => {
  const { renderer, mockInput, renderOnce, captureCharFrame } = await createTestRenderer({ width: 110, height: 31 })
  const requests = []
  const workflow = createUiWorkflow(async (payload) => {
    requests.push(payload)
    if (payload.operation === "action") return {
      ok: true, meta: { workspace_id: "study" },
      data: [{ source: "crossref", external_id: "10.0000/abc", title: "检索候选 A" }],
    }
    if (payload.operation === "activate") return { ok: true, data: { index_status: "ocr_required" } }
    return { ok: true, data: { pages: { paper: [{ label: "更新后的本地论文" }] }, runtime_state: { last_workspace_id: "study" } } }
  })
  try {
    const shell = mountShell(renderer, workflow)
    shell.activateRoute("paper")
    await renderOnce()
    await mockInput.typeText("search:crossref:study")
    mockInput.pressEnter()
    await Bun.sleep(0)
    await renderOnce()
    expect(requests).toEqual([{ operation: "action", route: "paper", value: "search:crossref:study", workspace_id: "" }])
    expect(captureCharFrame()).toContain("检索候选 A")
    mockInput.pressTab()
    expect(renderer.currentFocusedRenderable?.id).toBe("page-candidate-paper-0")
    mockInput.pressEnter()
    await Bun.sleep(0)
    await renderOnce()
    expect(requests.slice(1)).toEqual([
      { operation: "activate", route: "paper", record: { source: "crossref", external_id: "10.0000/abc", workspace_id: "study" } },
      { operation: "catalog" },
    ])
    const frame = captureCharFrame()
    expect(frame).toContain("更新后的本地论文")
    expect(frame).toContain("需要 OCR")
    expect(frame).not.toContain("检索候选 A")
    expect(frame).not.toContain("已加入本地检索")
    expect(frame).toContain("工作区: study")
  } finally {
    renderer.destroy()
  }
})

test("tool checks only accept dry-run acknowledgements, never commands", async () => {
  const input = 'check:python/python-data-analysis {"tool_kind":"kmeans","clusters":3}'
  const calls = []
  const workflow = createUiWorkflow(async request => {
    calls.push(request)
    return { ok: true, data: { tool_id: "python-data-analysis", status: "prepared",
      dry_run: calls.length === 1, command: ["private-path"] } }
  })
  const result = await workflow.onAction("tool", input)
  expect(result.message).toContain("未执行")
  expect(result.message).not.toContain("private-path")
  expect(calls).toEqual([{ operation: "action", route: "tool", value: input, workspace_id: "" }])
  await expect(workflow.onAction("tool", input)).rejects.toThrow()
})

test("filtered tool scans import the selected language/id, not its transient row number", async () => {
  const { renderer, mockInput, renderOnce, captureCharFrame } = await createTestRenderer({ width: 105, height: 30 })
  const requests = []
  const workflow = createUiWorkflow(async payload => {
    requests.push(payload)
    if (payload.operation === "action") return {
      ok: true, meta: { workspace_id: "study" },
      data: [
        { language: "r", id: "bad", status: "invalid" },
        { language: "r", id: "selected", name: "R Tool", status: "ready", index: 1 },
      ],
    }
    if (payload.operation === "activate") return { ok: true, data: { status: "imported", imported: [{ status: "imported" }] } }
    return { ok: true, data: { pages: { tool: [{ label: "已安装工具" }] } } }
  })
  try {
    mountShell(renderer, workflow).activateRoute("tool")
    await renderOnce()
    await mockInput.typeText("r")
    mockInput.pressEnter()
    await Bun.sleep(0)
    await renderOnce()
    expect(captureCharFrame()).toContain("r/selected")
    expect(captureCharFrame()).not.toContain("r/bad")
    mockInput.pressTab()
    mockInput.pressEnter()
    await Bun.sleep(0)
    await renderOnce()
    expect(requests).toEqual([
      { operation: "action", route: "tool", value: "r", workspace_id: "" },
      { operation: "activate", route: "tool", record: { workspace_id: "study", language: "r", id: "selected" } },
      { operation: "catalog" },
    ])
    expect(captureCharFrame()).toContain("已安装工具")
  } finally {
    renderer.destroy()
  }
})

test("a page without a service cannot claim a successful refresh", async () => {
  const { renderer, mockInput, renderOnce, captureCharFrame } = await createTestRenderer({ width: 100, height: 30 })
  try {
    const shell = mountShell(renderer)
    shell.activateRoute("dashboard")
    await renderOnce()
    mockInput.pressEnter()
    await Bun.sleep(0)
    await renderOnce()
    expect(captureCharFrame()).toContain("服务连接已中断")
    expect(captureCharFrame()).not.toContain("已刷新")
  } finally {
    renderer.destroy()
  }
})

test("only a confirmed index state warrants a searchable notice", () => {
  expect(importNotice({ index_status: "imported", duplicate: true })).toContain("已存在。已加入本地检索")
  expect(importNotice({ index_status: "imported_with_index_error" })).toContain("索引失败")
  expect(importNotice({ index_status: "not_indexed" })).toContain("仅保存元数据")
  expect(importNotice({})).toContain("索引状态未知")
})

test("research titles survive redaction but auth strings and display controls do not", async () => {
  const { safeAnswer, safeUiText } = await import("../ui_safety.ts")
  for (const render of [safeAnswer, safeUiText]) {
    expect(render("Basic Medicine and Basic science")).toBe("Basic Medicine and Basic science")
    expect(render("Basic dXNlcjpwYXNz")).not.toContain("dXNlcjpwYXNz")
    expect(render("Authorization: Basic password")).not.toContain("password")
    expect(render("A\u202eB\u009bC")).not.toMatch(/[\u202e\u009b]/)
  }
})
