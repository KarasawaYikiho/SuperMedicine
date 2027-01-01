// Exercise the production reader controller without a browser, desktop or network.
import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import vm from "node:vm"
import { contextState, loadChat } from "./web_chat_dom.mjs"

class Control extends EventTarget {
  value = ""
  children = []
  classList = {
    toggle(name, on) { this[name] = Boolean(on) },
    contains(name) { return Boolean(this[name]) },
  }
  set textContent(value) { this.raw = value; this.children = [] }
  get textContent() { return (this.raw || "") + this.children.map(child => child.textContent).join("") }
  replaceChildren(...nodes) { this.raw = ""; this.children = []; this.append(...nodes) }
  append(...nodes) {
    for (let node of nodes) {
      if (typeof node === "string") node = Object.assign(new Control(), { textContent: node })
      node.parent = this
      this.children.push(node)
    }
  }
  appendChild(node) { this.append(node) }
  remove() { this.parent.children = this.parent.children.filter(node => node !== this) }
  setAttribute(key, value) { this[key] = value }
  querySelectorAll() { return [] }
  querySelector(name) { return this.children.find(n => n.className?.split(" ").includes(name.slice(1))) }
  emit(name) { this.dispatchEvent(new Event(name)) }
  dataset = {}
  showModal() { this.open = true }
  close() { this.open = false }
  select() {}
  scrollIntoView() {}
}
const tick = () => new Promise(resolve => setImmediate(resolve))
const nodes = new Map()
function id(name) {
  if (!nodes.has(name)) nodes.set(name, new Control())
  return nodes.get(name)
}
const el = name => id("reader-" + name)
const document = Object.assign(new EventTarget(), {
  createElement: () => new Control(),
  getElementById: id,
})
const context = loadChat({ document, setTimeout, clearTimeout }, Control)
vm.runInNewContext(readFileSync(new URL("../core/web/frontend/reader.js", import.meta.url), "utf8"), context)
const requests = []
let delay
const reader = context.createPaperReader({
  authorize: async () => ({ expected_revision: "revision" }),
  confirm: async () => true,
  toggleTheme() {},
  async api(method, path, body, signal) {
    requests.push({ method, path, body, signal })
    if (delay) return new Promise(resolve => { delay = resolve })
    const [, paper, page] = path.match(/\/papers\/([^/]+)(?:\/pages\/(\d+))?/)
    if (page) return { paper_id: paper, page: Number(page), text: "Text " + page }
    if (method === "GET") return { id: paper, pages: 2, title: paper, imported_at: "v1" }
    if (path.endsWith("/find")) {
      const hits = body.query === "Text" ? [[1, 0, 4], [2, 0, 4]] : body.query === "2" ? [[2, 5, 6]] : []
      return {paper_id: paper, pages: 2, hits, truncated: false}
    }
    return {
      context: contextState("reader-" + requests.length), status: "success", output: "An answer [2]", citations: [2],
      sources: [{ paper_id: paper, page: 1 }, { paper_id: paper, page: 2, text: "Text 2" }],
    }
  },
})
function draft(value) {
  el("question").value = value
  el("question").emit("input")
}
async function submit(value) {
  draft(value)
  el("composer").emit("submit")
  await tick()
}

await reader.open("ws", "paper")
assert.equal(reader.hasConversation(), false)
await submit("First question")
assert.equal(reader.hasConversation(), true)
assert.equal(requests.at(-1).body.page, 1)
const references = el("messages").children[0].children.filter(c => c.className === "reader-reference")
assert.equal(references.length, 1)
assert.equal(references[0].textContent, "[2] 第 2 页")
references[0].emit("click")
await tick()
assert.equal(el("text").textContent, "Text 2")
await submit("Follow-up")
const follow = requests.at(-1).body
assert.equal(follow.page, 2)
assert.equal(follow.history, undefined)
assert.equal(follow.conversation.cursor, "reader-3")
assert.doesNotMatch(JSON.stringify(follow), /An answer/)
draft("Not for other workspaces")
reader.close()
assert.equal(reader.hasDraft(), true)
assert.equal(reader.hasConversation(), true)
await reader.open("other", "paper")
assert.equal(el("question").value, "")
assert.equal(el("messages").textContent, "")
await reader.open("ws", "another")
assert.equal(el("question").value, "")
assert.equal(el("messages").textContent, "")

// A late metadata response must not expose the cached draft or repaint a new article.
delay = true
const loading = reader.open("ws", "paper")
assert.equal(el("question").disabled, true)
assert.equal(el("question").value, "")
const old = requests.at(-1)
const resolve = delay
delay = null
await reader.open("ws", "another")
resolve({id: "paper", pages: 1, imported_at: "v1", title: "Late"})
await loading
assert.equal(old.signal.aborted, true)
assert.equal(el("title").textContent, "another")
await reader.open("ws", "paper")
assert.equal(el("question").value, "Not for other workspaces")
assert.equal(el("messages").children.length, 2)
assert.equal(el("page").value, "2")

delay = true
await submit("Pending question")
const pending = requests.at(-1)
reader.forget("ws")
assert.equal(pending.signal.aborted, true)
delay({ status: "success", output: "late reply" })
delay = null
await tick()
await reader.open("ws", "paper")
assert.equal(reader.hasDraft(), false)
assert.equal(reader.hasConversation(), false)
assert.equal(el("question").value, "")
assert.equal(el("messages").textContent, "")
assert.equal(el("page").value, "1")

// A failed metadata request must retain the target page and cited passage.
delay = true
const jump = reader.open("ws", "paper", 2, "xt 2")
delay({ id: "other" })
delay = null
await jump
assert.equal(el("retry").hidden, false)
el("retry").emit("click")
await tick()
assert.equal(el("page").value, "2")
const highlight = () => el("text").children.find(node => node.className === "active")?.textContent
assert.equal(highlight(), "xt 2")

// A failed page request should also preserve the citation highlight on retry.
await submit("Go to source")
const link = el("messages").children[0].children.find(node => node.className === "reader-reference")
delay = true
link.emit("click")
delay({ paper_id: "other", page: 2, text: "Wrong article" })
delay = null
await tick()
assert.equal(el("retry").hidden, false)
el("retry").emit("click")
await tick()
assert.equal(highlight(), "Text 2")

// The compatibility runtime reports citation review separately from the answer.
const answer = "Read [1](https://example.org) and [3]."
delay = true
await submit("Check citations")
const liveRow = el("messages").children.at(-1)
const liveProgress = liveRow.querySelector(".chat-process")
assert.ok(liveProgress.open)
delay({
  status: "success", output: answer, context: contextState("checked-citations"),
  metadata: {
    citation_review: { status: "unknown_reference" },
    sources: [{ paper_id: "paper", page: 2, snippet: "Text 2" }],
  },
})
delay = null
await tick()
const last = el("messages").children.at(-1)
assert.equal(last, liveRow)
assert.equal(last.querySelector(".chat-process"), liveProgress)
assert.equal(liveProgress.open, false)
assert.equal(last.className, "reader-turn")
assert.match(last.textContent, /部分引用未在检索来源中找到/)
assert.equal(last.children.find(node => node.className === "reader-reference")?.textContent, "来源 [1] 第 2 页")
await submit("Check the original")
assert.equal(requests.at(-1).body.conversation.cursor, "checked-citations")
assert.equal(requests.at(-1).body.history, undefined)
// Page find stays in the browser. The full-text toggle issues one search,
// then uses the returned offsets to wrap in either direction across pages.
await reader.open("ws", "find")
draft("Keep this draft")
el("search").emit("click")
const countBefore = requests.length
function query(value) {
  el("query").value = value
  el("query").emit("input")
}
query(".*")
assert.equal(el("count").textContent, "无匹配")
query("teXT")
assert.equal(highlight(), "Text")
assert.equal(requests.length, countBefore)
query("Text")
el("find-all").emit("click")
await tick()
assert.equal(requests.at(-1).path, "/api/v1/workspaces/ws/papers/find/find")
assert.equal(requests.at(-1).body.query, "Text")
assert.equal(el("count").textContent, "1/2")
el("find").emit("submit")
await tick()
assert.equal(el("page").value, "2")
assert.equal(el("count").textContent, "2/2")
assert.equal(highlight(), "Text")
el("find-prev").emit("click")
await tick()
assert.equal(el("page").value, "1")
assert.equal(el("count").textContent, "1/2")
assert.equal(requests.length, countBefore + 3)
query("2")
el("find").emit("submit")
await tick()
assert.equal(el("page").value, "2")
assert.equal(highlight(), "2")
assert.equal(el("question").value, "Keep this draft")
el("prev").emit("click")
await tick()
assert.equal(el("count").textContent, "共 1 处")
assert.equal(highlight(), undefined)
el("find-prev").emit("click")
await tick()
assert.equal(el("page").value, "2")

// Old results must not change another query, a closed finder or another paper.
delay = true
query("Text")
el("find").emit("submit")
const delayed = requests.at(-1)
const resume = delay
delay = null
query("absent")
el("find").emit("submit")
await tick()
assert.equal(delayed.signal.aborted, true)
resume({paper_id: "find", pages: 2, hits: [[1,0,4]], truncated: false})
await tick()
assert.equal(el("count").textContent, "无匹配")
assert.equal(el("page").value, "2")
delay = true
query("not here")
el("find").emit("submit")
const stale = requests.at(-1)
const later = delay
delay = null
el("scroll").scrollTop = 350
reader.close()
assert.equal(stale.signal.aborted, true)
await reader.open("ws", "other")
later({paper_id: "find", pages: 2, hits: [[2,0,4]], truncated: false})
await tick()
assert.equal(el("find").hidden, true)
assert.equal(el("count").textContent, "")
assert.equal(el("text").textContent, "Text 1")
await reader.open("ws", "find")
assert.equal(el("page").value, "2")
assert.equal(el("scroll").scrollTop, 350)
assert.equal(el("question").value, "Keep this draft")
console.log("Reader state, citations, cross-page find, retries, history and late responses passed")
