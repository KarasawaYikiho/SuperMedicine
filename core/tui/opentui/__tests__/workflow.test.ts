import { expect, test } from "bun:test"
import { createTestRenderer } from "@opentui/core/testing"
import { mountShell } from "../main.ts"
import { createUiWorkflow, importNotice } from "../workflow.ts"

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
    expect(requests).toEqual([{ operation: "action", route: "paper", value: "search:crossref:study" }])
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
  expect(calls).toEqual([{ operation: "action", route: "tool", value: input }])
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
      { operation: "action", route: "tool", value: "r" },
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
