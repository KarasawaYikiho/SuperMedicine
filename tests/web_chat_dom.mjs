// Small DOM adapter for executing the shipped conversation controls under Node.
import { readFileSync } from "node:fs"
import vm from "node:vm"

export const contextState = (cursor, extra = {}) => ({
  cursor, budget: 4096, used: 101, turns: 1, retained: 1, compacted: 0,
  method: "none", summary: "", ...extra,
})

export function loadChat(env, Control) {
  const { document } = env
  const proto = Control.prototype
  if (!("childNodes" in proto)) Object.defineProperty(proto, "childNodes", { get() { return this.children } })
  proto.append ??= function (...nodes) {
    for (let node of nodes) {
      if (typeof node === "string") node = Object.assign(new Control(), { textContent: node })
      this.appendChild(node)
    }
  }
  proto.focus ??= function () {}
  proto.getBoundingClientRect ??= () => ({ top: 520, right: 800 })
  const prepare = (node, tag) => {
    node.localName ??= tag
    node.style ??= { setProperty(key, value) { this[key] = value } }
    node.dataset ??= {}
    node.classList.add ??= function (name) { this[name] = true }
    return node
  }
  const original = document.createElement
  document.createElement = tag => prepare(original(tag), tag)
  document.createDocumentFragment = () => document.createElement("fragment")
  for (const id of ["chat-context", "reader-context"]) {
    prepare(document.getElementById(id), "div").id = id
  }
  Object.assign(env, { addEventListener() {}, AbortController, innerWidth: 900, innerHeight: 800 })
  vm.runInNewContext(readFileSync(new URL("../core/web/frontend/context.js", import.meta.url), "utf8"), env)
  return env
}
