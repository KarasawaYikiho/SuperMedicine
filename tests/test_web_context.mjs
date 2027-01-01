import assert from "node:assert/strict"
import { contextState, loadChat } from "./web_chat_dom.mjs"

class Control extends EventTarget {
  children = []
  classList = {}
  attributes = {}
  get textContent() { return (this.valueText ?? "") + this.children.map(c => c.textContent).join("") }
  set textContent(value) { this.valueText = value; this.children = [] }
  appendChild(node) { node.parentNode = this; this.children.push(node) }
  replaceChildren(...nodes) { this.textContent = ""; this.append(...nodes) }
  setAttribute(key, value) { this.attributes[key] = value }
  querySelector(selector) { return this.find(node => node.localName === selector) }
  find(test) {
    if (test(this)) return this
    for (const child of this.children) {
      const found = child.find(test)
      if (found) return found
    }
  }
  emit(type) { this.dispatchEvent(new Event(type)) }
}
const nodes = new Map()
const document = Object.assign(new EventTarget(), {
  createElement: () => new Control(),
  getElementById(id) {
    if (!nodes.has(id)) nodes.set(id, new Control())
    return nodes.get(id)
  },
})
let copied, exported, compactCount = 0, cleared = 0
const kit = loadChat({
  document, TextDecoder, navigator: { clipboard: { async writeText(text) { copied = text } } },
  setTimeout() {},
}, Control).SMChat
const first = {}, second = {}
let owner = first
const turns = [{ message: "Q1", answer: "A1", references: ["[1] Original"], marks: [] }]
const mount = nodes.get("chat-context")
const panel = kit.panel({
  mount, getOwner: () => owner, busy: () => false, turns: () => turns,
  compact: () => compactCount++, clear: () => cleared++,
  download: (text, type, name) => { exported = { text, type, name } }, hint: assert.fail,
})
panel.update()
const byClass = name => mount.find(node => node.className === name)
const trigger = byClass("context-trigger")
assert.equal(trigger.textContent, "0%")
assert.equal(panel.slash("/context"), true)
assert.equal(trigger.attributes["aria-expanded"], "true")
const budget = mount.querySelector("select")
budget.value = "1024"
budget.emit("change")
const auto = mount.querySelector("input")
auto.checked = false
auto.emit("change")
assert.deepEqual({...kit.payload(first)}, { auto: false, budget: 1024 })
assert.equal(kit.accept(first, {
  context: contextState("private-cursor", {used: 1025, budget: 1024}),
  metadata: {usage: {prompt_tokens: 310, completion_tokens: 20}},
}), null)
panel.update()
assert.equal(trigger.textContent, "100%")
assert.equal(mount.dataset.level, "full")
assert.match(mount.textContent, /超出预算/)
assert.equal(byClass("context-progress").attributes["aria-valuenow"], "100")
assert.match(mount.textContent, /输入 310.*输出 20/)
assert.equal(kit.payload(first, null).cursor, undefined)
assert.equal(kit.payload(first).cursor, "private-cursor")
let posted
const grant = {allow_remote: true, expected_revision: "revision"}
const condensed = {budget: 1024, used: 180, compacted: 1, retained: 0, method: "local", summary: "<b>本地</b>"}
const result = await kit.action(async (...args) => {
  posted = args
  return {status: "success", context: contextState("next-private-cursor", condensed)}
}, first, {workspace_id: "w", paper_id: "p"}, "compact", grant)
assert.equal(posted[0], "POST")
assert.equal(posted[1], "/api/v1/chat/context")
assert.equal(posted[2].conversation.cursor, "private-cursor")
assert.equal(posted[2].expected_revision, "revision")
assert.equal(posted[2].paper_id, "p")
assert.doesNotMatch(JSON.stringify(posted), /Q1|A1|summary|history/)
const mark = kit.accept(first, result, true)
turns[0].marks.push(mark)
panel.update()
assert.equal(trigger.textContent, "17%")
assert.equal(mount.dataset.level, "normal")
assert.match(mount.textContent, /本地摘要/)
const box = kit.marker(mark)
assert.equal(box.querySelector("b"), undefined)
box.querySelector("button").emit("click")
assert.equal(copied, "<b>本地</b>")
assert.equal(panel.slash("/export"), true)
assert.match(exported.type, /markdown/)
assert.match(exported.text, /Q1[\s\S]*A1[\s\S]*Original[\s\S]*本地/)
assert.doesNotMatch(exported.text, /cursor|revision|allow_remote/)
// A checkpoint can sit far below the original answer after revisiting a branch.
let centered = false
box.isConnected = true
box.scrollIntoView = ({block}) => { centered = block === "center" }
panel.find()
const query = mount.find(node => node.type === "search")
query.value = "本地"
query.emit("input")
const match = byClass("chat-match")
assert.match(match.textContent, /摘要.*Q1/)
match.emit("click")
assert.equal(box.open, true)
assert.equal(centered, true)
panel.find()
owner = second
panel.update()
assert.equal(query.value, "")
assert.equal(trigger.attributes["aria-expanded"], "false")
assert.equal(trigger.textContent, "0%")
assert.doesNotMatch(mount.textContent, /<b>本地/)
assert.deepEqual({...kit.payload(second)}, { auto: true, budget: 4096 })
assert.equal(panel.slash("/unknown"), false)
assert.equal(panel.slash("/compact"), true)
assert.equal(compactCount, 1)
assert.equal(panel.slash("/new"), true)
assert.equal(cleared, 1)
const automatic = kit.accept(second, {context: contextState("auto", {
  ...condensed, method: "model", summary: "short", turns: 2, retained: 1,
})})
assert.match(kit.marker(automatic).textContent, /已自动压缩.*模型摘要/)
assert.equal(kit.accept(second, {context: contextState("follow", {
  ...condensed, method: "model", summary: "short", turns: 3, retained: 2,
})}), null)
assert.throws(() => kit.accept(first, {context: {...result.context, used: -1}}, true))
assert.equal(kit.payload(first).cursor, "next-private-cursor")
const expired = () => { throw Object.assign(new Error(), {code: "context_expired"}) }
await assert.rejects(kit.action(expired, first, {}, "compact", grant))
await kit.action(expired, first, {}, "clear", {})
kit.reset(first)
assert.equal(kit.payload(first).cursor, undefined)
assert.equal(kit.payload(first).auto, false)
assert.equal(kit.session(first).usage, null)

// Regeneration can start a new lineage. A subsequent clear must revoke both.
const branch = { turns: [] }
const append = (message, cursor, replay) => {
  const turn = { message, answer: "ok", ...kit.start(branch, branch.turns, replay) }
  kit.record(branch, branch.turns, turn, { context: contextState(cursor) })
  return turn
}
const start = append("Goal", "A")
const follow = append("Follow", "B")
assert.equal(follow.before, "A")
assert.equal(append("Retry follow", "C", follow).before, "A")
assert.equal(append("Retry first", "D", start).before, null)
kit.checkpoint(branch, branch.turns, {context: contextState("E", condensed)})
assert.equal(branch.turns.at(-1).marks.length, 1)
const clearedCursors = []
await kit.action(async (_, path, data) => {
  assert.equal(path, "/api/v1/chat/context")
  assert.equal(data.allow_remote, undefined)
  clearedCursors.push(data.conversation.cursor)
  return { status: "success" }
}, branch, { workspace_id: "demo" }, "clear", {})
assert.deepEqual(clearedCursors, ["C", "E"])
kit.session(branch).info = start.after
kit.checkpoint(branch, branch.turns, {context: contextState("A-new", condensed)})
const retried = []
await kit.action(async (_, path, data) => {
  const cursor = data.conversation.cursor
  retried.push(cursor)
  if (cursor === "A-new") expired()
  return { status: "success" }
}, branch, { workspace_id: "demo" }, "clear", {})
assert.deepEqual(retried, ["A-new", "C", "E"])

// New chat retains the workspace and budget but must forget the search text and results.
owner = branch
turns.splice(0, turns.length, ...branch.turns)
panel.find()
query.value = "Retry"
query.emit("input")
assert.match(byClass("chat-matches").textContent, /Retry/)
panel.close()
kit.reset(owner)
turns.length = 0
panel.update()
assert.equal(query.value, "")
assert.equal(byClass("chat-matches").textContent, "")

// Progress is optional and scoped. A late GET must not update the next request.
let timer, finish, respond
const id = "1f737ac1-fd32-4b75-a035-a7c5d5c455ab"
const progressEnv = loadChat({
  document, URLSearchParams, crypto: { randomUUID: () => id },
  setTimeout(cb) { timer = cb; return 1 }, clearTimeout() { timer = null },
}, Control)
document.documentElement = { dataset: { runtime: "rust" } }
const phases = []
const conversation = progressEnv.SMChat.post(async (method, path, data) => {
  if (method === "POST") {
    assert.equal(data.request_id, id)
    return new Promise(resolve => { finish = resolve })
  }
  assert.equal(path, "/api/v1/chat/progress/" + id + "?workspace_id=w&paper_id=a%2Fb")
  return new Promise(resolve => { respond = resolve })
}, "/ask", {}, new AbortController().signal, {
  workspace: "w", paper: "a/b", update: status => phases.push(status),
})
const polling = timer()
respond({phase: "compacting"})
await polling
assert.deepEqual(phases, ["正在压缩…"])
const late = timer()
finish({status: "success"})
await conversation
respond({phase: "generating"})
await late
assert.equal(timer, null)
assert.deepEqual(phases, ["正在压缩…"])

const prose = document.createElement("div")
kit.render(prose, [
  "## Header", "* **strong**", "* `code`", "> Note", "|A|B|", "|---|:---:|", "|1|2|",
  "```js", "alert('not executed')", "```", "<img src=x onerror=alert(1)>", "[click](javascript:alert(1))",
  "A|B", "|" + "-".repeat(20000) + "X",
].join("\n"))
for (const tag of ["h4", "strong", "ul", "code", "blockquote", "pre", "table", "td"]) {
  assert.ok(prose.querySelector(tag), tag)
}
for (const tag of ["img", "a", "script"]) assert.equal(prose.querySelector(tag), undefined)
prose.querySelector("button").emit("click")
assert.equal(copied, "alert('not executed')")
const png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
kit.render(prose, "![原图](" + png + ")")
assert.equal(prose.querySelector("img").src, png)
assert.equal(prose.querySelector("img").alt, "原图")
kit.render(prose, '<img src="' + png + '" alt="原图">')
assert.equal(prose.querySelector("img").src, png)
for (const content of [
  '<img src="' + png + '" onerror="alert(1)">', "![test](https://example.invalid/a.png)",
  "![test](data:image/svg+xml;base64,PHN2Zz4=)", "![test](data:image/png;base64,ZmFrZQ==)",
  "![test](file:///C:/a.png)", "`![example](" + png + ")`",
]) {
  kit.render(prose, content)
  assert.equal(prose.querySelector("img"), undefined)
}
// A transport read may split a multi-byte character or combine several frames.
const stream = frames => new ReadableStream({
  start(controller) {
    const bytes = new TextEncoder().encode(frames.map(f => JSON.stringify(f)).join("\n"))
    for (let i = 0; i < bytes.length; i += 7) controller.enqueue(bytes.slice(i, i + 7))
    controller.close()
  },
})
const observed = []
const streamEvents = {
  connected() { observed.push("connected") },
  update(label) { observed.push(label) },
  delta(text) { observed.push(text) },
}
const firstDelta = {type:"delta",text:"五月"}
const final = {type:"done",result:{status:"success",context:contextState("complete"),citations:[2]}}
const events = [{type:"phase",phase:"reviewing"}, firstDelta, {type:"delta",text:" 🌱"}, final]
const streamed = await kit.readStream(stream(events), streamEvents)
assert.deepEqual(observed, ["connected", "正在复核…", "五月", " 🌱"])
assert.equal(streamed.output, "五月 🌱")
assert.equal(streamed.context.cursor, "complete")
assert.equal(streamed.citations[0], 2)
for (const invalid of [[firstDelta], [final], [...events, final], [{type:"unexpected"}]]) {
  await assert.rejects(kit.readStream(stream(invalid), streamEvents))
}
const failed = await kit.readStream(stream([{type:"error",error:{code:"review_rejected"}}]), streamEvents)
assert.equal(failed.error.code, "review_rejected")
assert.equal(failed.output, undefined)
const cancelled = new AbortController()
cancelled.abort()
await assert.rejects(kit.readStream(stream(events), streamEvents, cancelled.signal))
const timeline = kit.processView()
timeline.update("正在检索…")
timeline.update("正在检索…")
timeline.update("正在生成…")
assert.equal(timeline.details.open, true)
assert.equal(timeline.finish().length, 2)
assert.equal(timeline.details.open, false)
assert.match(timeline.details.textContent, /检索文献.*生成回答/)
kit.render(prose, "## 分析过程\n资料对照 [1]\n## 结论\n在五月。\n## 局限性\n样本少。")
assert.equal(prose.querySelector("details").open, false)
assert.match(prose.querySelector("details").textContent, /资料对照/)
assert.doesNotMatch(prose.querySelector("details").textContent, /在五月|样本少/)
assert.match(prose.textContent, /在五月.*样本少/)
kit.render(prose, "**分析**：支持材料\n**最终答案**：结论内容")
assert.match(prose.querySelector("details").textContent, /支持材料/)
for (const content of ["## 分析\n完整回答", "## 分析\n材料\n## 结论", "```md\n## 分析\n材料\n## 结论\n内容\n```",
  "**分析**：风险尚未排除。\n**结论**：需复核。", "## 分析\n> 1. **注意事项**：需复核。\n## 结论\n是。",
  "## 分析\n注意事项：需复核。\n## 结论\n是。", "## 结论\n是。\n## 讨论\n待查。\n\n部分引用未在检索来源中找到。"]) {
  kit.render(prose, content)
  assert.equal(prose.querySelector("details"), undefined)
}
console.log("Conversation state, usage, controls, expiry, Markdown and export passed")
