import { RGBA } from "@opentui/core"

const DEFAULT = Object.freeze({ mode: "dark", accent: "", background: "", opacity: 100 })
const HEX = /^#[0-9a-f]{6}$/i
const MODE_LABELS = { dark: "深色", light: "浅色", system: "终端默认" }
const sessions = new WeakMap()

export function normalizeTheme(value = null) {
  if (!value || typeof value.mode !== "string" || !Object.hasOwn(MODE_LABELS, value.mode) ||
      !Number.isInteger(value.opacity) || value.opacity < 0 || value.opacity > 100 ||
      ![value.accent, value.background].every(c => typeof c === "string" && (!c || HEX.test(c)))) return { ...DEFAULT }
  const { mode, accent, background, opacity } = value
  return { mode, accent, background, opacity }
}

export function themeCommand(theme, value) {
  const [key, argument, ...extra] = value.trim().toLowerCase().split(/\s+/)
  if (extra.length) return null
  if (key === "reset" && !argument) return { ...DEFAULT }
  if (Object.hasOwn(MODE_LABELS, key) && !argument) return { ...theme, mode: key }
  if (key === "opacity" && /^\d{1,3}$/.test(argument) && Number(argument) <= 100) {
    return { ...theme, opacity: Number(argument) }
  }
  if ((key === "accent" || key === "background") && (argument === "default" || HEX.test(argument))) {
    return { ...theme, [key]: argument === "default" ? "" : argument }
  }
  return null
}

export function themeSummary(theme) {
  const bg = theme.opacity === 0 || theme.mode === "system" ? "终端" : (theme.background || "默认")
  return [MODE_LABELS[theme.mode], "主题色 " + (theme.accent || "默认"),
    "背景 " + bg, "强度 " + theme.opacity + "%"].join("  ·  ")
}

function rgb(hex) {
  return [1, 3, 5].map(i => Number.parseInt(hex.slice(i, i + 2), 16))
}

function mix(base, target, amount) {
  const source = rgb(base)
  return "#" + rgb(target).map((value, i) =>
    Math.round(source[i] + (value - source[i]) * amount).toString(16).padStart(2, "0")).join("")
}

function luminance(hex) {
  const [r, g, b] = rgb(hex).map(v => v < 11 ? v / 3294.6 : ((v / 255 + 0.055) / 1.055) ** 2.4)
  return r * 0.2126 + g * 0.7152 + b * 0.0722
}

function palette(settings, terminalMode) {
  if (settings.mode === "system" || settings.opacity === 0) {
    const text = RGBA.defaultForeground()
    const background = RGBA.defaultBackground()
    const accent = settings.accent || (terminalMode === "light" ? "#086f65" : "#72e0c3")
    return {
      background, surface: background, surfaceRaised: background, text, accent,
      emphasis: settings.accent || text, border: text, muted: text, hover: background, warning: text,
    }
  }
  const base = settings.mode === "light" ? "#f6f8fa" : "#0f1b1e"
  const bg = mix(base, settings.background || base, settings.opacity / 100)
  const light = luminance(bg) > 0.179
  const ink = light ? "#000000" : "#ffffff"
  const fill = light ? "#ffffff" : "#000000"
  const accent = settings.accent || (light ? "#086f65" : "#72e0c3")
  const surface = mix(bg, fill, 0.12)
  const tint = mix(surface, accent, 0.16)
  const raised = (luminance(tint) > 0.179) === light ? tint : mix(surface, fill, 0.16)
  const hover = mix(raised, fill, 0.1)
  // Keep focused labels and validation errors readable on custom colors.
  const backgrounds = [bg, surface, raised, hover].map(luminance)
  function visible(source, minimum) {
    for (let i = 0; i < 20; i++) {
      const candidate = mix(source, ink, i / 20)
      const level = luminance(candidate)
      if (backgrounds.every(b => (Math.max(level, b) + 0.05) / (Math.min(level, b) + 0.05) >= minimum)) {
        return candidate
      }
    }
    return ink
  }
  const emphasis = visible(accent, 3.5)
  return {
    background: bg, surface, surfaceRaised: raised, text: visible(mix(bg, ink, 0.9), 4.5),
    accent: emphasis, emphasis, border: visible(mix(bg, ink, 0.42), 2),
    muted: visible(mix(bg, ink, 0.62), 3.5), hover, warning: visible(light ? "#865800" : "#ffdd80", 4.5),
  }
}

// Keep palette changes local to one renderer. Repaint live controls in place
// so an edit, scroll position or a pending response survives a theme switch.
function session(renderer) {
  if (!sessions.has(renderer)) sessions.set(renderer, {
    colors: palette(DEFAULT, renderer.themeMode), paint: new Set(),
  })
  return sessions.get(renderer)
}

export function themeFor(renderer) {
  return session(renderer).colors
}

export function applyTheme(renderer, settings) {
  const { colors, paint } = session(renderer)
  Object.assign(colors, palette(settings, renderer.themeMode))
  renderer.setBackgroundColor(colors.background)
  for (const update of paint) update()
  renderer.requestRender()
}

export function bindTheme(renderer, node, update) {
  const { colors, paint } = session(renderer)
  const apply = () => {
    if (!node.isDestroyed) update(node, colors)
  }
  paint.add(apply)
  node.once("destroyed", () => paint.delete(apply))
  apply()
  return node
}

export function bindEditor(renderer, input) {
  return bindTheme(renderer, input, (node, colors) => {
    Object.assign(node, {
      textColor: colors.text, backgroundColor: colors.surface,
      focusedTextColor: colors.text, focusedBackgroundColor: colors.surfaceRaised,
      placeholderColor: colors.muted, cursorColor: colors.accent,
    })
  })
}
