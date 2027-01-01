//! Terminal appearance lives in four application preferences. No workspace,
//! model, conversation or host-terminal settings are changed.
use super::{Error, Library, Result};
use ratatui::style::Color;
use rusqlite::{Transaction, params};

const MODE: &str = "tui.theme.mode";
const ACCENT: &str = "tui.theme.accent";
const BACKGROUND: &str = "tui.theme.background";
const OPACITY: &str = "tui.theme.opacity";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Dark,
    Light,
    System,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Theme {
    mode: Mode,
    accent: Option<u32>,
    background: Option<u32>,
    opacity: u8,
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            mode: Mode::Dark,
            accent: None,
            background: None,
            opacity: 100,
        }
    }
}

pub(super) struct Palette {
    pub ink: Color,
    pub muted: Color,
    pub accent: Color,
    pub panel: Color,
    pub bg: Color,
    pub notice: Color,
    pub danger: Color,
}

fn rgb(value: u32) -> Color {
    let [_, r, g, b] = value.to_be_bytes();
    Color::Rgb(r, g, b)
}

fn blend(base: u32, tint: u32, percent: u8) -> u32 {
    let weight = u32::from(percent);
    let component = |shift: u32| {
        let a = (base >> shift) & 255;
        let b = (tint >> shift) & 255;
        ((a * (100 - weight) + b * weight + 50) / 100) << shift
    };
    component(16) | component(8) | component(0)
}

fn luminance(value: u32) -> f64 {
    let [_, r, g, b] = value.to_be_bytes();
    let linear = |channel: u8| {
        let c = f64::from(channel) / 255.;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

fn contrast(a: u32, b: u32) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

fn parse_color(value: &str) -> Result<i64> {
    if value == "default" {
        return Ok(-1);
    }
    value
        .strip_prefix('#')
        .filter(|hex| hex.len() == 6 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .and_then(|hex| i64::from_str_radix(hex, 16).ok())
        .ok_or(Error::Invalid("颜色格式为 #RRGGBB。"))
}

impl Theme {
    fn read(tx: &Transaction<'_>) -> rusqlite::Result<Self> {
        let mut theme = Self::default();
        let mut stmt =
            tx.prepare("SELECT key,value FROM preferences WHERE key IN (?1,?2,?3,?4)")?;
        let mut rows = stmt.query(params![MODE, ACCENT, BACKGROUND, OPACITY])?;
        while let Some(row) = rows.next()? {
            let key: String = row.get(0)?;
            let value: i64 = row.get(1)?;
            match (key.as_str(), value) {
                (MODE, 1) => theme.mode = Mode::Light,
                (MODE, 2) => theme.mode = Mode::System,
                (ACCENT, 0..=0xffffff) => theme.accent = Some(value as u32),
                (BACKGROUND, 0..=0xffffff) => theme.background = Some(value as u32),
                (OPACITY, 0..=100) => theme.opacity = value as u8,
                _ => (),
            }
        }
        Ok(theme)
    }

    pub(super) fn load(lib: &Library) -> Result<Self> {
        Ok(lib.transaction(None, false, |tx| Ok(Self::read(tx)?))?)
    }

    pub(super) fn apply(lib: &Library, command: &str) -> Result<Self> {
        let change = match command.split_whitespace().collect::<Vec<_>>().as_slice() {
            ["dark"] => Some((MODE, 0)),
            ["light"] => Some((MODE, 1)),
            ["system"] => Some((MODE, 2)),
            ["accent", hex] => Some((ACCENT, parse_color(hex)?)),
            ["background", hex] => Some((BACKGROUND, parse_color(hex)?)),
            ["opacity", percent] => Some((
                OPACITY,
                percent
                    .parse::<u8>()
                    .ok()
                    .filter(|&p| p <= 100)
                    .map(i64::from)
                    .ok_or(Error::Invalid("混色强度须为 0 至 100 的整数。"))?,
            )),
            ["reset"] => None,
            _ => return Err(Error::Invalid("请按「主题设置」中的示例输入。")),
        };
        Ok(lib.transaction(None, true, |tx| {
            if let Some((key, value)) = change {
                tx.execute(
                    "INSERT INTO preferences(key,value) VALUES(?1,?2)
                    ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                    params![key, value],
                )?;
            } else {
                tx.execute(
                    "DELETE FROM preferences WHERE key IN (?1,?2,?3,?4)",
                    params![MODE, ACCENT, BACKGROUND, OPACITY],
                )?;
            }
            Ok(Self::read(tx)?)
        })?)
    }

    pub(super) fn step(self, forward: bool) -> &'static str {
        match (self.mode, forward) {
            (Mode::Dark, true) | (Mode::System, false) => "light",
            (Mode::Light, true) | (Mode::Dark, false) => "system",
            _ => "dark",
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self.mode {
            Mode::Dark => "深色",
            Mode::Light => "浅色",
            Mode::System => "终端默认",
        }
    }

    pub(super) fn describe(self) -> String {
        let hex = |v: Option<u32>| v.map_or_else(|| "默认".into(), |v| format!("#{v:06X}"));
        let background = if self.mode == Mode::System || self.opacity == 0 {
            "当前使用终端背景"
        } else {
            "0 使用终端背景"
        };
        format!(
            "←  {}  →\n\n主题色    {}\n背景色    {}\n混色强度  {}%  ·  {background}\n\n\
             输入示例\n  accent #28B89B\n  background #152339\n  opacity 80\n  reset  恢复默认",
            self.label(),
            hex(self.accent),
            hex(self.background),
            self.opacity
        )
    }

    pub(super) fn palette(self) -> Palette {
        if self.mode == Mode::System || self.opacity == 0 {
            return Palette {
                ink: Color::Reset,
                muted: Color::Reset,
                panel: Color::Reset,
                bg: Color::Reset,
                accent: self.accent.map_or(Color::Cyan, rgb),
                notice: Color::Yellow,
                danger: Color::Red,
            };
        }
        let base = if self.mode == Mode::Light {
            0xf6f8fa
        } else {
            0x0f1b1e
        };
        let bg = blend(base, self.background.unwrap_or(base), self.opacity);
        let light = luminance(bg) > 0.179;
        let ink = if light { 0x000000 } else { 0xffffff };
        // Keep both selected navigation and ordinary text legible even when
        // the saved accent is almost identical to the custom background.
        let panel = blend(bg, if light { 0xffffff } else { 0 }, 12);
        let visible = |source, ratio| {
            let value = (0..=100)
                .step_by(5)
                .map(|n| blend(source, ink, n))
                .find(|&c| contrast(c, bg) >= ratio && contrast(c, panel) >= ratio)
                .unwrap_or(ink);
            rgb(value)
        };
        let accent = self
            .accent
            .unwrap_or(if light { 0x086f65 } else { 0x72e0c3 });
        Palette {
            bg: rgb(bg),
            panel: rgb(panel),
            ink: visible(blend(bg, ink, 90), 4.5),
            muted: visible(blend(bg, ink, 62), 3.5),
            accent: visible(accent, 3.5),
            notice: visible(if light { 0x865800 } else { 0xffdd80 }, 4.5),
            danger: visible(if light { 0xb32033 } else { 0xff8994 }, 4.5),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_reopen_and_reset_only_the_terminal_theme() {
        let root = tempfile::tempdir().unwrap();
        let lib = Library::open(root.path()).unwrap();
        lib.set_multi_agent(true).unwrap();
        lib.set_log_limit(4096).unwrap();
        let workspace = lib.create_workspace("local", None).unwrap();
        assert!(Theme::apply(&lib.for_workspace("local", &workspace.instance_id), "dark").is_err());
        for command in [
            "light",
            "accent #A1bf29",
            "background #152339",
            "opacity 65",
        ] {
            Theme::apply(&lib, command).unwrap();
        }
        drop(lib);
        let lib = Library::open(root.path()).unwrap();
        let saved = Theme::load(&lib).unwrap();
        assert_eq!(
            saved,
            Theme {
                mode: Mode::Light,
                accent: Some(0xa1bf29),
                background: Some(0x152339),
                opacity: 65,
            }
        );
        for invalid in [
            "opacity -1",
            "opacity 101",
            "opacity 3.5",
            "accent #aabbgg",
            "accent ABCDEF",
            "accent #123",
            "background #12345678",
            "reset extra",
            "light; dark",
        ] {
            assert!(Theme::apply(&lib, invalid).is_err());
            assert_eq!(Theme::load(&lib).unwrap(), saved);
        }
        let system = Theme::apply(&lib, "system").unwrap();
        assert_eq!(system.palette().bg, Color::Reset);
        assert_eq!(Theme::apply(&lib, "light").unwrap(), saved);
        assert_eq!(
            Theme::apply(&lib, "opacity 0").unwrap().palette().bg,
            Color::Reset
        );
        assert_eq!(Theme::apply(&lib, "reset").unwrap(), Theme::default());
        assert!(lib.multi_agent().unwrap());
        assert_eq!(lib.log_limit().unwrap(), 4096);
    }

    #[test]
    fn custom_tints_preserve_contrast_and_mix_without_changing_saved_rgb() {
        for background in [0, 0x152339, 0x747474, 0x777777, 0xaaffcc, 0xffffff] {
            let theme = Theme {
                background: Some(background),
                accent: Some(background),
                ..Theme::default()
            };
            let palette = theme.palette();
            let packed = |color| match color {
                Color::Rgb(r, g, b) => u32::from_be_bytes([0, r, g, b]),
                _ => panic!("custom background should use RGB"),
            };
            assert_eq!(packed(palette.bg), background);
            assert!(contrast(packed(palette.ink), background) >= 4.5);
            assert!(contrast(packed(palette.accent), background) >= 3.5);
            assert!(contrast(packed(palette.notice), background) >= 4.5);
            assert_eq!(theme.accent, Some(background));
        }
        assert_eq!(blend(0, 0xffffff, 50), 0x808080);
        assert_eq!(blend(0, 0xffffff, 100), 0xffffff);
    }
}
