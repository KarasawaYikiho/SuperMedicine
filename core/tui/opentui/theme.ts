// High-contrast version of the desktop palette. Meaningful state is also
// carried by the nav marker and text, so monochrome terminals remain usable.
export const THEME = Object.freeze({
  background: "#101717",
  surface: "#182222",
  surfaceRaised: "#21433c",
  border: "#425e59",
  text: "#ecf4f1",
  muted: "#a7beb9",
  accent: "#7ad7be",
  hover: "#2a514a",
  warning: "#ffcb88",
})

export const EDITOR_COLORS = Object.freeze({
  textColor: THEME.text,
  backgroundColor: THEME.surface,
  focusedTextColor: THEME.text,
  focusedBackgroundColor: THEME.surfaceRaised,
  placeholderColor: THEME.muted,
  cursorColor: THEME.accent,
})
