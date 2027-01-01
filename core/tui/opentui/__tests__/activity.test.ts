import { expect, test } from "bun:test"
import { createTestRenderer } from "@opentui/core/testing"
import { motionAllowed, previewTail } from "../activity.ts"
import { mountShell } from "../main.ts"

test("only public progress expands by mouse, F2 or history and a completed reply keeps its evidence", async () => {
  const { renderer, mockInput, mockMouse, renderOnce, captureCharFrame, resize } =
    await createTestRenderer({ width: 108, height: 32, useMouse: true })
  const calls = []
  try {
    const shell = mountShell(renderer, {
      animate: false,
      onSubmit(_route, value, signal, chunk, _consent, stage) {
        return new Promise(resolve => calls.push({ value, signal, chunk, stage, resolve }))
      },
    })
    await renderOnce()
    const find = id => renderer.root.findDescendantById(id)
    function enter(text) {
      const input = find("prompt-input")
      input.value = text
      input.submit()
    }
    enter("first question")
    const ask = calls[0]
    ask.stage("retrieving")
    ask.stage("retrieving")
    ask.stage("unknown private text")
    await renderOnce()
    expect(captureCharFrame()).toContain("正在检索来源")
    expect(captureCharFrame()).not.toContain("private text")
    ask.stage("reviewing")
    ask.stage("generating")
    ask.chunk("provisional\n")
    await renderOnce()
    expect(captureCharFrame()).toContain("正在生成回答")
    expect(captureCharFrame()).toContain("provisional")
    ask.chunk("长段落".repeat(1300) + "预览末行")
    resize(42, 15)
    await renderOnce()
    await renderOnce()
    expect(captureCharFrame()).toContain("预览末行")
    resize(108, 32)
    shell.activateRoute("paper")
    ask.stage("reviewing")
    ask.stage("compacting")
    await renderOnce()
    expect(captureCharFrame()).not.toContain("预览末行")
    shell.activateRoute("chat")
    await renderOnce()
    expect(captureCharFrame()).toContain("正在压缩上下文")
    ask.resolve("authoritative answer\n\n检索来源\n[1] trial · 第 8 页")
    await Bun.sleep(0)
    await renderOnce()
    const steps = "检索来源 → 复核 → 生成回答 → 复核 → 压缩上下文"
    const frame = captureCharFrame()
    expect(frame).toContain("展开处理步骤")
    expect(frame).not.toContain(steps)
    expect(frame).not.toContain("预览末行")
    expect(frame).toContain("authoritative answer")
    expect(frame).toContain("[1] trial · 第 8 页")
    expect(find("chat-preview").visible).toBe(false)
    find("prompt-input").value = "next draft"
    mockInput.pressKey("\x1bOQ")
    await renderOnce()
    expect(captureCharFrame()).toContain(steps)
    expect(find("prompt-input").value).toBe("next draft")
    const header = find("chat-steps")
    await mockMouse.click(header.x + 2, header.y)
    await renderOnce()
    expect(captureCharFrame()).not.toContain(steps)
    expect(captureCharFrame()).toContain("[1] trial · 第 8 页")
    enter("/history")
    await renderOnce()
    expect(captureCharFrame()).toContain(steps)
    expect(calls).toHaveLength(1)
    enter("second question")
    calls[1].stage("retrieving")
    calls[1].resolve("second answer")
    await Bun.sleep(0)
    await renderOnce()
    expect(captureCharFrame()).not.toContain(steps)
    expect(captureCharFrame()).toContain("[1] trial · 第 8 页")
    expect(captureCharFrame()).toContain("second answer")
    enter("/find first")
    mockInput.pressKey("\x1bOQ")
    await renderOnce()
    expect(captureCharFrame()).toContain(steps)
    expect(captureCharFrame()).not.toContain("second answer")
    expect(calls).toHaveLength(2)
    enter("/new")
    calls[2].resolve({ clear: true, message: "已开始新对话。" })
    await Bun.sleep(0)
    await renderOnce()
    expect(find("chat-steps").visible).toBe(false)
    expect(captureCharFrame()).not.toContain("authoritative answer")
  } finally {
    renderer.destroy()
  }
})

test("animation clocks detach on navigation, cancellation, completion and exit without reviving old progress", async () => {
  const { renderer, mockInput, renderOnce, captureCharFrame } = await createTestRenderer({ width: 92, height: 26 })
  const callbacks = new Set()
  const subscribe = renderer.onAnimationTick.bind(renderer)
  renderer.onAnimationTick = (fps, tick, options) => {
    if (fps !== 6) return subscribe(fps, tick, options)
    callbacks.add(tick)
    return () => callbacks.delete(tick)
  }
  const requests = []
  try {
    const shell = mountShell(renderer, {
      animate: true,
      onSubmit(_route, value, signal, chunk, _consent, stage) {
        return new Promise(resolve => requests.push({ value, signal, chunk, stage, resolve }))
      },
    })
    await renderOnce()
    function submit(text) {
      const input = renderer.root.findDescendantById("prompt-input")
      input.value = text
      input.submit()
    }
    submit("old")
    requests[0].stage("retrieving")
    await renderOnce()
    expect(callbacks.size).toBe(1)
    const before = captureCharFrame()
    for (const callback of callbacks) callback(167, 1, 167)
    await renderOnce()
    expect(captureCharFrame()).not.toBe(before)
    shell.activateRoute("paper")
    expect(callbacks.size).toBe(0)
    shell.activateRoute("chat")
    expect(callbacks.size).toBe(1)
    await mockInput.pressKeys(["ESCAPE"], 75)
    expect(callbacks.size).toBe(0)
    expect(requests[0].signal.aborted).toBe(true)
    submit("retry")
    requests[1].stage("generating")
    requests[0].stage("compacting")
    requests[0].chunk("abandoned")
    requests[0].resolve("abandoned")
    await Bun.sleep(0)
    await renderOnce()
    expect(callbacks.size).toBe(1)
    expect(captureCharFrame()).toContain("正在生成回答")
    expect(captureCharFrame()).not.toMatch(/abandoned|压缩上下文/)
    requests[1].resolve("done")
    await Bun.sleep(0)
    expect(callbacks.size).toBe(0)
    submit("exit")
    expect(callbacks.size).toBe(1)
  } finally {
    renderer.destroy()
  }
  expect(callbacks.size).toBe(0)
  expect(requests.at(-1).signal.aborted).toBe(true)
})

test("non-interactive and reduced-motion terminals keep a static status and previews preserve Unicode", () => {
  expect(motionAllowed({}, true)).toBe(true)
  expect(motionAllowed({ REDUCE_MOTION: "0" }, true)).toBe(true)
  expect(motionAllowed({ REDUCE_MOTION: "1" }, true)).toBe(false)
  expect(motionAllowed({ REDUCE_MOTION: "true" }, true)).toBe(false)
  expect(motionAllowed({ TERM: "dumb" }, true)).toBe(false)
  expect(motionAllowed({}, false)).toBe(false)
  expect(previewTail("🧪".repeat(50) + "末尾", 22, 7)).toBe("接收中（尚未完成）\n…" + "🧪".repeat(5) + "末尾")
  expect(previewTail("头\n中\n尾", 22, 8)).toBe("接收中（尚未完成）\n中\n尾")
  expect(previewTail("overflow", 5, 5)).toBe("接收中（尚未完成）\n…")
})
