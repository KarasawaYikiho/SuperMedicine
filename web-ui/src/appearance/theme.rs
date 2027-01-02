use serde_json::{Value, json};
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Theme {
    pub mode: String,
    pub accent: String,
    pub background: String,
    pub opacity: u8,
    pub image: Rc<str>,
    pub glass: bool,
    pub motion: bool,
    pub fold: bool,
}
impl Default for Theme {
    fn default() -> Self {
        Self {
            mode: "system".into(),
            accent: String::new(),
            background: String::new(),
            opacity: 32,
            image: Rc::from(""),
            glass: true,
            motion: true,
            fold: true,
        }
    }
}
pub(super) fn image_url(value: &str) -> bool {
    let Some(data) = value.strip_prefix("data:image/jpeg;base64,") else {
        return false;
    };
    if value.len() > 1_500_000
        || !data.len().is_multiple_of(4)
        || !data.starts_with("/9j/")
        || data.len() < 8
    {
        return false;
    }
    let unpadded = data.trim_end_matches('=');
    data.len() - unpadded.len() <= 2
        && unpadded
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/'))
}
fn valid_mode(mode: &str) -> bool {
    matches!(mode, "system" | "light" | "dark")
}
pub(super) fn color(raw: &str) -> bool {
    raw.len() == 7 && raw.starts_with('#') && raw[1..].bytes().all(|c| c.is_ascii_hexdigit())
}

pub(super) enum Edit {
    Mode(String),
    Accent(String),
    Background(String),
    Opacity(u8),
    Glass(bool),
    Motion(bool),
    Fold(bool),
    Image(Rc<str>),
    Reset,
}
impl Theme {
    pub fn restore(data: &Value) -> Self {
        let mut theme = Self::default();
        let string = |k: &str| data.get(k).and_then(Value::as_str).unwrap_or_default();
        let enabled = |k: &str| data.get(k).and_then(Value::as_bool).unwrap_or(true);
        theme.apply(&Edit::Mode(string("mode").to_owned()));
        theme.apply(&Edit::Accent(string("accent").to_owned()));
        theme.apply(&Edit::Background(string("background").to_owned()));
        if let Some(value) = data
            .get("opacity")
            .and_then(Value::as_u64)
            .filter(|n| *n <= 100)
        {
            theme.opacity = value as u8;
        }
        if image_url(string("image")) {
            theme.image = Rc::from(string("image"));
        }
        theme.glass = enabled("glass");
        theme.motion = enabled("motion");
        theme.fold = enabled("fold");
        theme
    }
    pub fn apply(&mut self, change: &Edit) {
        match change {
            Edit::Mode(value) if valid_mode(value) => self.mode.clone_from(value),
            Edit::Accent(value) if value.is_empty() || color(value) => {
                self.accent.clone_from(value)
            }
            Edit::Background(value) if value.is_empty() || color(value) => {
                self.background.clone_from(value)
            }
            Edit::Opacity(value) if *value <= 100 => self.opacity = *value,
            Edit::Glass(value) => self.glass = *value,
            Edit::Motion(value) => self.motion = *value,
            Edit::Fold(value) => self.fold = *value,
            Edit::Image(value) if value.is_empty() || image_url(value) => {
                self.image = Rc::clone(value)
            }
            Edit::Reset => *self = Self::default(),
            _ => (),
        }
    }
    pub fn payload(&self, unchanged: Option<&str>) -> Value {
        let mut data = json!({"mode":self.mode,"accent":self.accent,"background":self.background,
            "opacity":self.opacity,"glass":self.glass,"motion":self.motion,"fold":self.fold});
        if Some(&*self.image) != unchanged {
            data["image"] = Value::String(self.image.to_string());
        }
        data
    }
    pub fn dark(&self, system_dark: bool) -> bool {
        self.mode == "dark" || (self.mode == "system" && system_dark)
    }
}

#[derive(Clone, Copy)]
struct Rgb([u8; 3]);
impl Rgb {
    fn parse(value: &str) -> Option<Self> {
        if !color(value) {
            return None;
        }
        let pair = |i| u8::from_str_radix(&value[i..i + 2], 16).ok();
        Some(Self([pair(1)?, pair(3)?, pair(5)?]))
    }
    fn as_hex(self) -> String {
        let [r, g, b] = self.0;
        format!("#{r:02x}{g:02x}{b:02x}")
    }
    fn mix(self, other: Self, ratio: f64) -> Self {
        Self(std::array::from_fn(|i| {
            (f64::from(self.0[i]) * (1.0 - ratio) + f64::from(other.0[i]) * ratio).round() as u8
        }))
    }
    fn luminance(self) -> f64 {
        let [r, g, b] = self.0.map(|c| {
            let v = f64::from(c) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    }
}
pub(super) const TOKENS: [&str; 6] = [
    "--accent",
    "--hover",
    "--accent-ink",
    "--curve",
    "--tint",
    "--banner",
];
pub(super) fn palette(dark: bool, raw: &str) -> Option<[String; 6]> {
    let input = Rgb::parse(raw)?;
    let foreground = if dark { Rgb([255; 3]) } else { Rgb([0; 3]) };
    let surface = if dark {
        Rgb([24, 34, 34])
    } else {
        Rgb([255; 3])
    };
    let mut accent = input;
    for i in 1..=20 {
        if (dark && accent.luminance() >= 0.40) || (!dark && accent.luminance() <= 0.13) {
            break;
        }
        accent = input.mix(foreground, f64::from(i) / 20.0);
    }
    Some([
        accent.as_hex(),
        accent.mix(foreground, 0.18).as_hex(),
        if dark {
            "#071213".into()
        } else {
            "#ffffff".into()
        },
        accent.as_hex(),
        surface.mix(accent, if dark { 0.15 } else { 0.10 }).as_hex(),
        surface.mix(accent, if dark { 0.10 } else { 0.08 }).as_hex(),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn untrusted_values_do_not_reach_css() {
        let bad = json!({"mode":"auto","accent":"#ff00aa;","background":"url(https://example.invalid)",
            "image":"data:image/svg+xml;base64,AAAA","opacity":-1});
        assert_eq!(Theme::restore(&bad), Theme::default());
        for value in [
            "data:image/jpeg;base64,/9j/2Q==\")",
            "https://example.invalid/pic",
            "data:image/jpeg;base64,/9j/2Q==AAAA",
            "data:image/jpeg;base64,ABCD",
        ] {
            assert!(!image_url(value));
        }
        assert!(!image_url(&format!(
            "data:image/jpeg;base64,/9j/{}",
            "a".repeat(1_500_000)
        )));
        assert!(!color("#123蓝"));
    }
    #[test]
    fn desktop_patch_and_browser_snapshot_keep_distinct_image_contracts() {
        let image = "data:image/jpeg;base64,/9j/2Q==";
        let mut theme =
            Theme::restore(&json!({"image":image,"mode":"dark","fold":false,"opacity":0}));
        assert_eq!(theme.payload(None)["image"], image);
        assert!(theme.payload(Some(image)).get("image").is_none());
        assert_eq!(theme.opacity, 0);
        assert!(theme.dark(false));
        assert!(!theme.fold);
        theme.apply(&Edit::Reset);
        assert_eq!(theme.payload(Some(image))["image"], "");
        assert!(!theme.dark(false));
        assert!(theme.dark(true));
    }
    #[test]
    fn accent_is_legible_on_both_surfaces() {
        for dark in [true, false] {
            for raw in [
                "#000000", "#ffffff", "#111111", "#ad3d58", "#10ff00", "#789abc",
            ] {
                let colors = palette(dark, raw).unwrap();
                let light = Rgb::parse(&colors[0]).unwrap().luminance();
                assert!(if dark { light >= 0.4 } else { light <= 0.13 });
                assert!(colors.iter().all(|v| color(v)));
            }
        }
        assert_eq!(palette(false, "#111111").unwrap()[0], "#111111");
        assert!(palette(false, "").is_none());
    }
}
