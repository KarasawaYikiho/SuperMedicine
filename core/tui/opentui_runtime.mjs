#!/usr/bin/env bun
import { existsSync, readFileSync, statSync } from "node:fs"
import { dirname, join, resolve } from "node:path"
import { fileURLToPath } from "node:url"

function verifyRuntime() {
  const here = dirname(fileURLToPath(import.meta.url))
  // A wheel keeps npm files beside the bridge. Source and frozen apps use the root.
  const root = existsSync(join(here, "package.json")) ? here : resolve(here, "../..")
  const readPackage = (directory) => JSON.parse(readFileSync(join(directory, "package.json"), "utf8"))
  const manifest = readPackage(root)
  if (!globalThis.Bun?.semver?.satisfies(Bun.version, manifest.engines.bun)) {
    console.error(`SuperMedicine OpenTUI requires Bun ${manifest.engines.bun}.`)
    process.exit(1)
  }
  const version = manifest.dependencies["@opentui/core"]
  const suffix = process.platform === "linux" && process.env.OPENTUI_LIBC === "musl" ? "-musl" : ""
  const native = `@opentui/core-${process.platform}-${process.arch}${suffix}`
  const library = { win32: "opentui.dll", darwin: "libopentui.dylib", linux: "libopentui.so" }[process.platform]
  for (const name of ["@opentui/core", native]) {
    const dir = join(root, "node_modules", name)
    const info = readPackage(dir)
    if (!version || info.name !== name || info.version !== version) return false
    const entry = statSync(join(dir, "index.bun.js"))
    if (!entry.isFile() || !entry.size) return false
  }
  const binary = statSync(join(root, "node_modules", native, library))
  return binary.isFile() && binary.size > 0
}

// Refuse missing or stale local dependencies before loading any native code.
let ready = false
try {
  ready = verifyRuntime()
} catch {
  // Avoid exposing system paths or environment details in launcher diagnostics.
}
if (!ready) {
  console.error("OpenTUI dependencies are missing or incompatible. Run npm ci --ignore-scripts in the runtime directory or reinstall SuperMedicine.")
  process.exit(1)
}

const { runCli } = await import("./opentui/main.ts")
await runCli()
