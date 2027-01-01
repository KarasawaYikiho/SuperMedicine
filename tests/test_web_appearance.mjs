import assert from "node:assert/strict"
import { readFileSync } from "node:fs"
import vm from "node:vm"

const script = readFileSync(new URL("../core/web/frontend/appearance.js", import.meta.url), "utf8")
const tick = () => new Promise(resolve => setImmediate(resolve))
class Control extends EventTarget {
  style = {}
  data = {}
  setAttribute(name, value) { this.data[name] = value }
  dispatch(type, value) {
    if (value !== undefined) this.value = value
    this.dispatchEvent(new Event(type))
  }
}
const fields = new Map()
function field(id) {
  if (!fields.has(id)) fields.set(id, new Control())
  return fields.get(id)
}
const style = new Map()
const scheme = new Control()
scheme.matches = true
const root = {
  dataset: { desktop: "true" },
  style: { setProperty: (k, v) => style.set(k, v), removeProperty: k => style.delete(k) },
  toggleAttribute(name, state) { this[name] = state },
}
const document = {
  documentElement: root, getElementById: field, querySelector() {}, querySelectorAll: () => [],
}
const posted = []
const image = "data:image/jpeg;base64,/9j/2Q=="
async function fetch(url, options) {
  assert.equal(url, "/api/v1/settings/appearance")
  assert.equal(options.headers["X-SuperMedicine"], "1")
  assert.equal(options.redirect, "error")
  if (options.method === "POST") posted.push(JSON.parse(options.body))
  return { ok: true, json: async () => ({
    mode: "system", accent: "#111111", background: "#113355", image, opacity: 72,
  }) }
}
vm.runInNewContext(script, { document, fetch, matchMedia: () => scheme })
await tick()
assert.equal(root.dataset.theme, "dark")
assert.equal(style.get("--wall-opacity"), "0.72")
assert.ok(style.get("--wall-image").includes(image))
assert.notEqual(style.get("--accent"), "#111111")
scheme.matches = false
scheme.dispatch("change")
assert.equal(root.dataset.theme, "light")
assert.equal(style.get("--accent"), "#111111")
field("appearance-opacity").dispatch("input", "0")
assert.equal(root["data-wall"], false)
assert.equal(field("appearance-value").textContent, "0%")
assert.equal(posted.length, 0)
field("appearance-opacity").dispatch("change", "0")
field("appearance-mode").dispatch("change", "dark")
scheme.dispatch("change")
assert.equal(root.dataset.theme, "dark")
field("appearance-remove").dispatch("click")
field("appearance-reset").dispatch("click")
await tick()
assert.equal(posted.length, 4)
assert.equal(posted[0].opacity, 0)
assert.ok(!Object.hasOwn(posted[0], "image"))
assert.equal(posted[2].image, "")
assert.equal(posted[3].mode, "system")
assert.equal(root.dataset.theme, "light")
assert.equal(style.has("--accent"), false)
assert.equal(style.get("--wall-image"), "none")
assert.equal(field("appearance-custom").hidden, true)
field("theme-switch").dispatch("click")
assert.equal(root.dataset.theme, "dark")
for (const [control, attribute] of [["glass", "data-solid"], ["motion", "data-still"], ["fold", "data-expanded"]]) {
  const box = field("appearance-" + control)
  box.checked = false
  box.dispatch("change")
  await tick()
  assert.equal(root[attribute], true)
  assert.equal(posted.at(-1)[control], false)
}

// A restored setting must never be able to introduce a CSS URL or load a remote image.
const bad = { mode: "auto", accent: "red", opacity: -1, background: "url(http://example.invalid)", image: "data:image/svg+xml;base64,AAAA" }
vm.runInNewContext(script, {
  document, matchMedia: () => new Control(), fetch: async () => ({ ok: true, json: async () => bad }),
})
await tick()
assert.equal(style.get("--wall-base"), "var(--bg)")
assert.equal(style.get("--wall-image"), "none")
assert.equal(style.get("--wall-opacity"), "0.32")
assert.equal(style.has("--accent"), false)
assert.equal(root["data-wall"], false)
console.log("Appearance restore, theme, contrast, preview, persistence and reset passed")
