// Progress is a small, local view of public stages. Only the terminal result
// can become a saved answer. Unknown events never become labels or content.
const STAGES = Object.freeze({
  retrieving: "检索来源",
  reviewing: "复核",
  generating: "生成回答",
  compacting: "压缩上下文",
})
const SPINNER = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"]

export function motionAllowed(env = process.env, interactive = process.stdout.isTTY) {
  return Boolean(interactive) && env.TERM !== "dumb" &&
    /^(?:0|false|no|off)?$/i.test(env.REDUCE_MOTION || "")
}

export function createActivity(renderer, animate = motionAllowed()) {
  let notice = null
  let stop = null
  let frame = 0
  const steps = []
  function paint() {
    if (!notice || notice.isDestroyed || renderer.isDestroyed) return
    const phase = steps.length ? "正在" + steps.at(-1) : "处理中"
    notice.content = (animate ? SPINNER[frame] + " " : "") + phase + "…   Esc 取消"
  }
  return {
    steps,
    progress(stage) {
      if (typeof stage !== "string" || !Object.hasOwn(STAGES, stage)) return
      const label = STAGES[stage]
      if (steps.at(-1) === label) return
      steps.push(label)
      paint()
    },
    // The shared renderer clock pauses with the terminal. Detach when the
    // composer leaves the screen, including cancellation and renderer exit.
    attach(node) {
      stop?.()
      stop = null
      notice = node
      if (!notice) return
      paint()
      if (animate) stop = renderer.onAnimationTick(6, (_dt, ticks) => {
        frame = (frame + ticks) % SPINNER.length
        paint()
      })
    },
  }
}

// Keep a short tail visible even when a generated paragraph fills the screen.
// Splitting by code point preserves supplementary Unicode at the left edge.
export function previewTail(text, width, height) {
  let remaining = Math.max(1, Math.min(6, height - 6))
  const columns = Math.max(1, Math.floor((width - 6) / 2))
  const lines = text.split("\n")
  const visible = []
  for (let i = lines.length - 1; i >= 0 && remaining > 0; i--) {
    const chars = Array.from(lines[i])
    const capacity = remaining * columns
    if (chars.length > capacity) {
      visible.unshift("…" + chars.slice(chars.length - capacity + 1).join(""))
      break
    }
    visible.unshift(lines[i])
    remaining -= Math.max(1, Math.ceil(chars.length / columns))
  }
  return "接收中（尚未完成）\n" + visible.join("\n")
}
