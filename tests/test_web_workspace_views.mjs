// Exercise the shipped script through its controls, with deterministic network timing.
import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import vm from "node:vm"
import { contextState, loadChat } from "./web_chat_dom.mjs"

class Element extends EventTarget {
  children = []
  value = ""
  classList = { add() {}, remove() {} }
  setAttribute(key, value) { this[key] = value }
  querySelector(selector) { return this.children.find(node => "." + node.className === selector) }
  appendChild(node) { node.parent = this; this.children.push(node) }
  remove() { if (this.parent) this.parent.children = this.parent.children.filter(node => node !== this) }
  replaceChildren(...nodes) { this.text = ""; this.children = nodes }
  set textContent(value) { this.text = value }
  get textContent() { return (this.text || "") + this.children.map(c => c.textContent).join("") }
  get innerHTML() { return this.html || this.textContent }
  set innerHTML(value) { this.html = value; this.children = [] }
  emit(type, options = {}) { this.dispatchEvent(Object.assign(new Event(type), options)) }
}
const elements = new Map()
function element(id) {
  if (!elements.has(id)) elements.set(id, new Element())
  return elements.get(id)
}
const document = Object.assign(new EventTarget(), {
  documentElement: new Element(), getElementById: element, createElement: () => new Element(),
  querySelector: () => null, querySelectorAll: () => [],
})
let socket
class Socket {
  static OPEN = 1
  constructor() { socket = this }
  send(text) { this.sent = JSON.parse(text) }
  receive(frame) { this.onmessage({ data: JSON.stringify(frame) }) }
}
const response = data => ({ ok: true, json: async () => data })
const tick = () => new Promise(resolve => setImmediate(resolve))
let complete
let submitted
let permissions
let confirmPermission
async function fetch(url, options) {
  if (url === "/api/v1/llm/current") return response({remote: false, revision: "local-v1"})
  if (url === "/api/v1/permissions") return permissions || response({ mode: "sandbox" })
  if (url === "/api/v1/permissions/mode") {
    confirmPermission = JSON.parse(options.body)
    return response({ mode: confirmPermission.mode })
  }
  if (url === "/api/v1/chat") {
    submitted = JSON.parse(options.body)
    return new Promise(resolve => { complete = resolve })
  }
  if (url === "/api/v1/workspaces") return response([{id: "a", display_name: "Study", paper_count: 2}, {id: "b", paper_count: 0}])
  if (url.endsWith("/tools") || url === "/api/v1/tools/scan") {
    return response({ r: [{id: "plot", name: "R chart", status: "ready", index: 1}] })
  }
  return response({})
}
vm.runInNewContext(readFileSync(new URL("../core/web/frontend/app.js", import.meta.url), "utf8"), loadChat({
  document, Event, WebSocket: Socket, fetch, setTimeout() {}, clearTimeout() {}, sessionStorage: { getItem() {} },
  location: { protocol: "http:", host: "localhost" },
}, Element))
await tick()
// The compatibility service can finish a previously requested status read
// after the user has begun choosing a new access mode.
let readPermission
permissions = new Promise(resolve => { readPermission = resolve })
element("btn-refresh-permissions").emit("click")
const permissionMode = element("permission-mode-select")
const confirmFull = element("permission-confirm-full")
confirmFull.checked = true
permissionMode.value = "conservative"
permissionMode.emit("change")
assert.equal(confirmFull.checked, false)
readPermission(response({ mode: "sandbox", status: "ready" }))
await tick()
assert.equal(permissionMode.value, "conservative")
assert.match(element("permission-mode-info").innerHTML, /Sandbox/)
permissions = response({ mode: "conservative" })
element("btn-set-permission").emit("click")
permissionMode.value = "sandbox"
permissionMode.emit("change")
await tick()
assert.deepEqual(confirmPermission, { mode: "conservative", confirm_full: false })
assert.equal(permissionMode.value, "sandbox")
assert.match(element("permission-mode-info").innerHTML, /Conservative/)
element("btn-refresh-permissions").emit("click")
await tick()
assert.equal(permissionMode.value, "conservative")

const input = element("chat-input")
const messages = element("messages")
const select = element("paper-ws-select")
function choose(id) { select.value = id; select.emit("change") }
async function submit() { element("chat-form").emit("submit"); await tick() }
choose("b")
assert.equal(element("hero-label").textContent, "导入论文")
assert.equal(element("hero-library").hidden, true)
input.value = "B draft"
choose("a")
assert.equal(element("hero-label").textContent, "发起问答")
assert.equal(element("hero-title").textContent, "Study")
assert.equal(element("hero-detail").textContent, "a · 2 篇文献")
assert.equal(element("hero-library").hidden, false)
assert.equal(input.value, "")
input.value = "A question"
input.emit("keydown", {key: "Enter", isComposing: true})
assert.equal(submitted, undefined)
await submit()
assert.equal(submitted.workspace_id, "a")
assert.equal(input.disabled, true)
element("paper-source").value = "A source"
element("paper-enrich").checked = true
choose("b")
assert.equal(element("paper-source").value, "")
assert.equal(element("paper-enrich").checked, false)
complete(response({ context: contextState("http-first"), status: "success", output: "ok", display: "A answer · 第 5 页" }))
await tick()
assert.equal(input.disabled, false)
assert.equal(input.value, "B draft")
assert.equal(messages.textContent, "")
choose("a")
assert.equal(element("paper-source").value, "A source")
assert.equal(input.value, "")
assert.match(messages.textContent, /A question.*A answer · 第 5 页/)
input.value = "HTTP failure"
await submit()
complete({ ok: false, status: 503, json: async () => ({}) })
await tick()
assert.equal(input.disabled, false)
assert.equal(input.value, "HTTP failure")
socket.readyState = Socket.OPEN
socket.onopen()
input.value = "WS question"
await submit()
assert.equal(socket.sent.workspace_id, "a")
assert.equal(socket.sent.conversation.cursor, "http-first")
assert.equal(socket.sent.expected_revision, "local-v1")
socket.receive({type: "progress", data: { kind: "status", stage: "compacting", message: "正在压缩对话上下文…" }})
assert.match(element("chat-context").textContent, /正在压缩/)
assert.doesNotMatch(messages.textContent, /正在压缩/)
choose("b")
assert.doesNotMatch(element("chat-context").textContent, /正在压缩/)
socket.receive({ type: "result", data: { context: contextState("ws-second"), status: "success", output: "WS answer" } })
assert.equal(messages.textContent, "")
assert.equal(input.value, "B draft")
choose("a")
assert.match(messages.textContent, /WS answer/)
for (const heading of ["检索来源", "检索来源（旧版标题）"]) {
  input.value = "sources"
  await submit()
  const text = "正文\n\n检索来源\n[1] 原始段落"
  socket.receive({ type: "result", data: {
    context: contextState("ws-sources"), status: "success", output: " " + text + "\n",
    display: text + "\n\n服务降级\n\n" + heading + "\n[2] 旧列表\n\n缺少引用",
    metadata: { sources: [{}, {title: "文献标题", page: 3}] },
  } })
  const answer = messages.children[0].children.at(-1)
  assert.equal(answer.querySelector(".message-body").textContent, "正文检索来源[1] 原始段落服务降级缺少引用")
  assert.match(answer.textContent, /检索来源\[2\] 文献标题 · 第 3 页/)
}
input.value = "empty sources"
await submit()
socket.receive({ type: "result", data: {
  context: contextState("ws-empty"), status: "success", output: "回答", display: "回答\n\n未检索到可用来源。", metadata: {sources: [{}]},
} })
assert.equal(messages.children[0].children.at(-1).querySelector(".source-list"), undefined)
assert.match(messages.textContent, /未检索到可用来源。/)
for (const fail of [() => socket.receive({type: "error"}), () => socket.onerror()]) {
  input.value = "WS retry"
  await submit()
  assert.equal(input.disabled, true)
  fail()
  assert.equal(input.disabled, false)
  assert.equal(input.value, "WS retry")
}
element("btn-refresh-tools").emit("click")
element("btn-scan-tools").emit("click")
await tick()
assert.match(element("tool-tbody").innerHTML, /R chart/)
assert.match(element("tool-scan-list").innerHTML, /value="r\/plot"/)

// The embedded Rust service deliberately offers HTTP only. Verify that its
// browser adapter carries instance identity on reads and writes, that a
// cancelled reply cannot complete a later request, and that a reused slug
// never inherits drafts, sources, or messages from the previous workspace.
{
  class NativeElement extends Element {
    focus() {}
    close() {}
    append(...nodes) { this.children.push(...nodes) }
    showModal() { modal = this }
  }
  class TestFile {}
  const nodes = new Map()
  const get = id => {
    if (!nodes.has(id)) nodes.set(id, new NativeElement())
    return nodes.get(id)
  }
  const dom = Object.assign(new EventTarget(), {
    documentElement: { dataset: { runtime: "rust" } },
    body: new NativeElement(),
    createElement: () => new NativeElement(),
    getElementById: get,
    querySelector: () => null,
    querySelectorAll: selector => selector === 'a[href="/statistics"]' ? [get("open-statistics")] : [],
  })
  const sent = []
  const requests = []
  const held = new Map()
  const sizes = new EventTarget()
  sizes.matches = false
  let dirtyRecord = false
  let destination
  let notify
  const timers = new Set()
  let modal
  let instance = "first-instance"
  let storage
  let enabled = false
  const note = { id: "note", title: "Title", summary: "Text".repeat(200) + "\nLast paragraph", scope: "workspace", revision: 4 }
  const model = {
    provider: "example", model: "sample", remote: true, revision: "model-v1",
    base_url: "https://model.example.invalid", configured: true,
  }
  async function nativeFetch(url, options) {
    requests.push({ url, ...options })
    const slot = options.method + " " + url
    if (held.has(slot)) return held.get(slot)
    if (url === "/api/v1/status") return response({ model, credential_storage: storage })
    if (url === "/api/v1/workspaces") return response([{ id: "same", instance_id: instance }])
    if (url === "/api/v1/chat") return new Promise(resolve => sent.push({ resolve, ...options }))
    if (url === "/api/v1/settings") return response({
      agents: { mode: enabled ? "multi" : "single" }, application_log: { max_total_bytes: 4096 },
    })
    if (url === "/api/v1/multi-agent") {
      if (options.body) enabled = JSON.parse(options.body).enabled
      return response({ enabled })
    }
    if (url === "/api/v1/llm/providers") return response({ providers: [{ ...model, read_only: !model.key_locked, current: true }] })
    if (url === "/api/v1/llm/providers/example") return response({
      ...model, has_api_key: true, api_key: "secret-value", headers: { "internal": "secret-value" },
      base_url: "https://user:secret-value@example.invalid?key=secret-value",
    })
    if (url.includes("/experiences?")) return response([note])
    if (url.endsWith("/experiences/note") && options.method === "GET") return response(note)
    if (url.endsWith("/papers")) return response([])
    if (url.includes("/papers/upload?")) return response({ index_status: "imported" })
    return response({})
  }
  vm.runInNewContext(readFileSync(new URL("../core/web/frontend/app.js", import.meta.url), "utf8"), loadChat({
    document: dom, Event, fetch: nativeFetch, File: TestFile, AbortController, URLSearchParams, URL,
    setTimeout(fn) { timers.add(fn); return fn }, clearTimeout(fn) { timers.delete(fn) },
    matchMedia: () => sizes, location: { assign(url) { destination = url } },
    createStudyRecords: context => {
      notify = context.notify
      return { hasDraft: () => dirtyRecord, bind() {}, retire() {} }
    },
  }, NativeElement))
  await tick()
  function action(dataset) {
    const event = new Event("click")
    Object.defineProperty(event, "target", { value: {
      classList: { contains: () => false }, closest: () => ({ dataset }),
    } })
    dom.dispatchEvent(event)
  }
  function acceptDialog() { modal.children[0].children.at(-1).children.at(-1).emit("click") }
  const stats = get("open-statistics")
  stats.href = "/statistics"
  function followStats() {
    return stats.dispatchEvent(new Event("click", { cancelable: true }))
  }
  assert.equal(followStats(), true)
  dirtyRecord = true
  assert.equal(followStats(), false)
  assert.match(modal.textContent, /未保存/)
  modal.emit("cancel")
  await tick()
  assert.equal(destination, undefined)
  assert.equal(followStats(), false)
  acceptDialog()
  await tick()
  assert.equal(destination, "/statistics")
  dirtyRecord = false
  const toasts = get("toast-container")
  get("btn-add-experience").emit("click")
  get("btn-add-experience").emit("click")
  assert.equal(toasts.children.length, 1)
  assert.match(toasts.textContent, /请先选择工作区/)
  assert.equal(timers.size, 1)
  get("btn-save-workspace").emit("click")
  get("btn-save-llm").emit("click")
  get("btn-save-artifact").emit("click")
  assert.equal(toasts.children.length, 3)
  sizes.matches = true
  sizes.dispatchEvent(new Event("change"))
  assert.equal(toasts.children.length, 1)
  assert.match(toasts.textContent, /请先选择工作区/)
  get("btn-save-workspace").emit("click")
  assert.equal(toasts.children.length, 1)
  notify("保存失败", "error")
  notify("已刷新", "success")
  notify("请检查配置", "warning")
  notify("保存失败", "info")
  assert.equal(toasts.children.length, 1)
  assert.equal(toasts.children[0].className, "toast error")
  assert.equal(toasts.textContent, "保存失败")
  assert.equal(timers.size, 1)
  toasts.children[0].emit("click")
  assert.equal(toasts.children.length, 0)
  assert.equal(timers.size, 0)
  notify("自动关闭")
  for (const expire of timers) expire()
  assert.equal(toasts.children.length, 0)
  sizes.matches = false
  sizes.dispatchEvent(new Event("change"))
  assert.match(get("credential-storage").textContent, /未额外加密/)
  storage = "windows_dpapi_user"
  get("web-auth-save").emit("click")
  get("btn-refresh-settings").emit("click")
  await tick()
  assert.match(get("credential-storage").textContent, /Windows 为当前用户加密/)
  assert.doesNotMatch(get("llm-tbody").innerHTML, /delete-llm|edit-llm/)
  action({ action: "show-llm", provider: "example" })
  await tick()
  assert.match(modal.textContent, /已配置密钥：是/)
  assert.doesNotMatch(modal.textContent, /secret-value/)
  acceptDialog()
  model.key_locked = true
  get("btn-refresh-llm").emit("click")
  await tick()
  assert.match(get("llm-current-info").textContent, /密钥不可用/)
  assert.match(get("llm-tbody").innerHTML, /恢复密钥/)
  assert.doesNotMatch(get("llm-tbody").innerHTML, /switch-llm/)
  action({ action: "edit-llm", provider: "example" })
  await tick()
  assert.equal(get("llm-key-locked").hidden, false)
  assert.equal(get("llm-api-key").value, "")
  assert.equal(get("llm-clear-key").checked, false)
  get("btn-cancel-llm").emit("click")
  model.key_locked = false
  const limit = get("settings-log-limit-gib")
  assert.equal(Number(limit.value) * 2 ** 30, 4096)
  get("btn-save-log-settings").emit("click")
  await tick()
  assert.deepEqual(JSON.parse(requests.find(r => r.url.endsWith("/settings/application-log")).body), { max_total_bytes: 4096 })
  limit.value = "0.25"
  limit.emit("input")
  get("multi-agent-enabled").value = "true"
  get("multi-agent-enabled").emit("change")
  get("btn-set-multi-agent").emit("click")
  await tick()
  assert.equal(limit.value, "0.25")
  assert.match(get("settings-overview-info").innerHTML, /四角色协作/)

  let finishCreate
  held.set("POST /api/v1/workspaces", new Promise(resolve => { finishCreate = resolve }))
  get("ws-id").value = "new"
  get("btn-save-workspace").emit("click")
  get("btn-save-workspace").emit("click")
  assert.equal(requests.filter(r => r.url.endsWith("/workspaces") && r.method === "POST").length, 1)
  get("ws-id").value = "next"
  finishCreate(response({ id: "new", instance_id: "created" }))
  await tick()
  assert.equal(get("ws-id").value, "next")
  assert.equal(get("paper-ws-select").value, "")
  get("paper-ws-select").value = "same"
  get("paper-ws-select").emit("change")
  const file = Object.assign(new TestFile(), { size: 128, name: "研究 & review.pdf" })
  get("paper-file").files = [file]
  get("btn-save-paper").emit("click")
  await tick()
  const upload = requests.find(item => item.url.includes("/papers/upload?"))
  assert.equal(upload.body, file)
  assert.equal(new URL(upload.url, "http://localhost").searchParams.get("filename"), file.name)
  let finishUpload
  held.set("POST " + upload.url, new Promise(resolve => { finishUpload = resolve }))
  get("paper-file").files = [file]
  get("btn-save-paper").emit("click")
  const nextFile = Object.assign(new TestFile(), { size: 18, name: "next.txt" })
  get("paper-file").files = [nextFile]
  get("paper-title").value = "Next title"
  finishUpload(response({ index_status: "imported" }))
  await tick()
  assert.equal(get("paper-title").value, "Next title")
  assert.equal(get("paper-file").files[0], nextFile)
  const prompt = get("chat-input")
  const log = get("messages")
  async function ask(text, accept) {
    prompt.value = text
    get("chat-form").emit("submit")
    await tick()
    assert.match(modal.textContent, /model\.example\.invalid/)
    modal.children[0].children.at(-1).children[Number(accept)].emit("click")
    await tick()
  }
  await ask("declined", false)
  assert.equal(sent.length, 0)
  assert.equal(prompt.value, "declined")
  await ask("first", true)
  assert.deepEqual(JSON.parse(sent[0].body), {
    conversation: {budget: 4096, auto: true},
    workspace_id: "same", message: "first", allow_remote: true, expected_revision: "model-v1",
  })
  get("cancel-chat").emit("click")
  assert.equal(sent[0].signal.aborted, true)
  assert.equal(prompt.value, "first")
  await ask("second", true)
  sent[0].resolve(response({ status: "success", output: "stale" }))
  await tick()
  assert.equal(prompt.disabled, true)
  assert.doesNotMatch(log.textContent, /stale/)
  sent[1].resolve(response({
    context: contextState("native-cursor"), status: "success", output: "review [2]", citations: [2],
    sources: [{}, { paper_id: "paper", title: "article", page: 12, text: "evidence" }],
  }))
  await tick()
  assert.match(log.textContent, /\[2\] article · 第 12 页 · 已引用/)
  assert.equal(prompt.disabled, false)
  assert.equal(followStats(), false)
  assert.match(modal.textContent, /问答和收藏/)
  modal.emit("cancel")
  await tick()
  assert.match(log.textContent, /article/)
  for (const {url, headers} of requests) {
    assert.equal(headers["X-SuperMedicine"], "1")
    if (url.includes("/workspaces/same") || url.endsWith("/chat")) {
      assert.equal(headers["X-Workspace-Instance"], "first-instance")
    }
  }
  get("btn-refresh-experiences").emit("click")
  await tick()
  assert.match(get("experience-tbody").innerHTML, /data-revision="4"/)
  action({ action: "view-experience", workspace: "same", id: "note" })
  await tick()
  assert.match(modal.textContent, /Text\nLast paragraph/)
  acceptDialog()
  const deletion = { action: "delete-experience", workspace: "same", id: "note", scope: "workspace", revision: "4" }
  action(deletion)
  acceptDialog()
  await tick()
  const deletes = () => requests.filter(r => r.url.endsWith("/experiences/note") && r.method === "DELETE")
  assert.deepEqual(JSON.parse(deletes()[0].body), { scope: "workspace", confirm: "note", revision: 4 })
  await ask("private draft", true)
  action(deletion)
  assert.match(modal.textContent, /确定要删除/)
  instance = "replacement"
  get("btn-refresh-workspaces").emit("click")
  await tick()
  get("paper-ws-select").value = "same"
  get("paper-ws-select").emit("change")
  acceptDialog()
  sent[2].resolve(response({ status: "success", output: "retired answer" }))
  await tick()
  assert.equal(deletes().length, 1)
  assert.equal(sent[2].signal.aborted, true)
  assert.equal(prompt.disabled, false)
  assert.equal(prompt.value, "")
  assert.equal(log.textContent, "")
}
