use std::{collections::BTreeSet, fmt::Write};

use unicode_width::UnicodeWidthStr;

use super::{Audit, DATA, Error, Kind, PALETTE, Result, Spec, Style};

pub(super) struct Chart {
    pub svg: String,
    pub glyphs: BTreeSet<char>,
    pub texts: usize,
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}
fn width(text: &str, pt: f64) -> f64 {
    text.width() as f64 * pt * 0.56
}
fn num(n: f64) -> String {
    if n == 0. {
        return "0".into();
    }
    if n.abs() < 0.001 || n.abs() >= 1e5 {
        return format!("{n:.3e}");
    }
    format!("{n:.6}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .into()
}

#[derive(Clone, Copy)]
struct Range {
    lo: f64,
    hi: f64,
}
impl Range {
    fn values(data: impl Iterator<Item = f64>, zero: bool) -> Result<Self> {
        let (mut lo, mut hi) = data.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
            (lo.min(x), hi.max(x))
        });
        if !lo.is_finite() {
            return Err(DATA);
        }
        if zero {
            lo = lo.min(0.);
            hi = hi.max(0.);
        }
        if lo == hi {
            let pad = if lo == 0. { 1. } else { lo.abs() * 0.1 };
            lo -= pad;
            hi += pad;
        }
        Ok(Self { lo, hi })
    }
    fn pad(self, zero: bool) -> Self {
        let pad = (self.hi - self.lo) * 0.06;
        Self {
            lo: if zero && self.lo == 0. {
                0.
            } else {
                self.lo - pad
            },
            hi: if zero && self.hi == 0. {
                0.
            } else {
                self.hi + pad
            },
        }
    }
    fn relative(self, n: f64) -> f64 {
        ((n - self.lo) / (self.hi - self.lo)).clamp(0., 1.)
    }
    fn ticks(self, desired: usize) -> Result<Vec<f64>> {
        let raw = (self.hi - self.lo) / desired as f64;
        let power = 10f64.powf(raw.log10().floor());
        let step = [1., 2., 2.5, 5., 10.]
            .into_iter()
            .find(|v| *v * power >= raw)
            .unwrap_or(10.)
            * power;
        let start = (self.lo / step).ceil();
        let ticks: Vec<_> = (0..=desired + 1)
            .map(|i| (start + i as f64) * step)
            .filter(|&n| n >= self.lo - step * 1e-10 && n <= self.hi + step * 1e-10)
            .collect();
        if ticks.len() < 2 || ticks.windows(2).any(|pair| num(pair[0]) == num(pair[1])) {
            return Err(Error::Invalid(
                "刻度过于接近，请先换算单位或减去共同基准值。",
            ));
        }
        Ok(ticks)
    }
}

fn luminance(c: &str) -> f64 {
    let channel = |i: usize| {
        let v = f64::from(u8::from_str_radix(&c[i..i + 2], 16).expect("validated RGB")) / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5)
}
fn shade(f: f64) -> String {
    let blend = |light: f64, dark: f64| (light + (dark - light) * f).round() as u8;
    format!(
        "#{:02X}{:02X}{:02X}",
        blend(238., 0.),
        blend(246., 65.),
        blend(249., 100.)
    )
}

impl Chart {
    fn text(&mut self, x: f64, y: f64, pt: f64, anchor: &str, label: &str, weight: u32) {
        if label.is_empty() {
            return;
        }
        self.glyphs
            .extend(label.chars().filter(|c| !c.is_whitespace()));
        self.texts += 1;
        let _ = write!(
            self.svg,
            r#"<text x="{x:.3}" y="{y:.3}" font-size="{pt:.3}" font-weight="{weight}" text-anchor="{anchor}">{}</text>"#,
            escape(label)
        );
    }
    fn rect(&mut self, x: f64, y: f64, w: f64, h: f64, c: &str) {
        let _ = write!(
            self.svg,
            r#"<rect x="{x:.3}" y="{y:.3}" width="{w:.3}" height="{h:.3}" fill="{c}"/>"#
        );
    }
    fn line(&mut self, x: f64, y: f64, x2: f64, y2: f64, c: &str, stroke: f64) {
        let _ = write!(
            self.svg,
            r#"<path d="M{x:.3} {y:.3} L{x2:.3} {y2:.3}" fill="none" stroke="{c}" stroke-width="{stroke:.3}"/>"#
        );
    }
    fn marker(&mut self, x: f64, y: f64, r: f64, c: &str, index: usize) {
        match index % 3 {
            0 => {
                let _ = write!(
                    self.svg,
                    r#"<circle cx="{x:.3}" cy="{y:.3}" r="{r:.3}" fill="{c}"/>"#
                );
            }
            1 => self.rect(x - r * 0.9, y - r * 0.9, 1.8 * r, 1.8 * r, c),
            _ => {
                let _ = write!(
                    self.svg,
                    r#"<path d="M{x:.3} {:.3} L{:.3} {:.3} L{:.3} {:.3} Z" fill="{c}"/>"#,
                    y - 1.25 * r,
                    x - r,
                    y + r,
                    x + r,
                    y + r
                );
            }
        }
    }
}

struct Plot {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    pt: f64,
    y_range: Range,
    x_range: Option<Range>,
}
impl Plot {
    fn y_at(&self, value: f64) -> f64 {
        self.y + self.h * (1. - self.y_range.relative(value))
    }
    fn x_at(&self, spec: &Spec, i: usize) -> f64 {
        let n = spec.series[0].values.len() as f64;
        let ratio = match self.x_range {
            Some(axis) => axis.relative(spec.x[i]),
            None => (i as f64 + 0.5) / n,
        };
        self.x + ratio * self.w
    }
    fn axis(&self, spec: &Spec, chart: &mut Chart, audit: &mut Audit) -> Result<()> {
        let pt = self.pt;
        let right = self.x + self.w;
        let bottom = self.y + self.h;
        if spec.kind != Kind::Heatmap {
            let ticks = self
                .y_range
                .ticks(((self.h / (2.6 * pt)) as usize).clamp(3, 6))?;
            for value in ticks {
                let y = self.y_at(value);
                let color = if value == 0. { "#6B7D89" } else { "#D9E0E5" };
                chart.line(self.x, y, right, y, color, 0.5);
                chart.text(
                    self.x - pt * 0.7,
                    y + pt * 0.32,
                    pt,
                    "end",
                    &num(value),
                    400,
                );
            }
            chart.line(self.x, self.y, self.x, bottom, "#475665", 0.7);
            chart.line(self.x, bottom, right, bottom, "#475665", 0.7);
        }
        let labels: Vec<_> = if let Some(axis) = self.x_range {
            axis.ticks(((self.w / (5. * pt)) as usize).clamp(3, 7))?
                .into_iter()
                .map(|v| (self.x + axis.relative(v) * self.w, num(v)))
                .collect()
        } else {
            (0..spec.series[0].values.len())
                .map(|i| {
                    (
                        self.x_at(spec, i),
                        spec.labels
                            .get(i)
                            .cloned()
                            .unwrap_or_else(|| (i + 1).to_string()),
                    )
                })
                .collect()
        };
        let mut end = f64::NEG_INFINITY;
        let mut omitted = false;
        for (x, label) in labels {
            let half = width(&label, pt) * 0.5;
            if x - half <= end + pt * 0.45 {
                omitted = true;
                continue;
            }
            chart.line(x, bottom, x, bottom + pt * 0.35, "#475665", 0.6);
            chart.text(x, bottom + pt * 1.5, pt, "middle", &label, 400);
            end = x + half;
        }
        if omitted {
            if spec.labels.is_empty() {
                audit.issue("WARN", "为避免重叠，已减少横轴刻度，所有观测值仍参与绘图。");
            } else {
                audit.issue(
                    "FAIL",
                    "分类标签过密。请加宽画布或缩短标签，避免丢失分组信息。",
                );
            }
        }
        chart.text(
            self.x + self.w / 2.,
            bottom + pt * 3.3,
            pt * 1.08,
            "middle",
            &spec.x_label,
            500,
        );
        if !spec.y_label.is_empty() {
            let _ = write!(
                chart.svg,
                r#"<g transform="translate({:.3} {:.3}) rotate(-90)">"#,
                pt * 1.5,
                self.y + self.h / 2.
            );
            chart.text(0., 0., pt * 1.08, "middle", &spec.y_label, 500);
            chart.svg.push_str("</g>");
            if width(&spec.y_label, pt * 1.08) > self.h + pt * 2. {
                audit.issue("WARN", "纵轴标题偏长，请核对上下边距。");
            }
        }
        Ok(())
    }
    fn regular(&self, spec: &Spec, chart: &mut Chart, colors: &[&str], audit: &mut Audit) {
        let n = spec.series[0].values.len();
        let pt = self.pt;
        let bar_slot = self.w / (n * spec.series.len()) as f64 * 0.78;
        if spec.kind == Kind::Bar && bar_slot < 0.8 {
            audit.issue("FAIL", "柱宽不足，请增大图宽或减少分组。");
        }
        for (j, (s, &color)) in spec.series.iter().zip(colors).enumerate() {
            let mut previous = None;
            for (i, v) in s.values.iter().enumerate() {
                let Some(value) = v else {
                    previous = None;
                    continue;
                };
                let x = self.x_at(spec, i);
                let y = self.y_at(*value);
                if spec.kind == Kind::Bar {
                    let base = self.y_at(0.);
                    let offset = (j as f64 - spec.series.len() as f64 * 0.5 + 0.05) * bar_slot;
                    chart.rect(
                        x + offset,
                        y.min(base),
                        bar_slot * 0.9,
                        (y - base).abs(),
                        color,
                    );
                } else {
                    if spec.kind == Kind::Line {
                        if let Some((px, py)) = previous {
                            chart.line(px, py, x, y, color, pt * 0.14);
                        }
                        previous = Some((x, y));
                    }
                    chart.marker(x, y, if n > 100 { pt * 0.11 } else { pt * 0.24 }, color, j);
                }
            }
        }
    }
    fn heatmap(&self, spec: &Spec, chart: &mut Chart, audit: &mut Audit) {
        let cell_w = self.w / spec.series[0].values.len() as f64;
        let cell_h = self.h / spec.series.len() as f64;
        if cell_h < self.pt * 1.2 || cell_w < 1. {
            audit.issue("FAIL", "热图过密，请调整行列数或增大画布。");
        }
        for (row, s) in spec.series.iter().enumerate() {
            let y = self.y + row as f64 * cell_h;
            chart.text(
                self.x - self.pt * 0.6,
                y + cell_h * 0.5 + self.pt * 0.3,
                self.pt,
                "end",
                &s.name,
                400,
            );
            for (col, &value) in s.values.iter().enumerate() {
                let x = self.x + col as f64 * cell_w;
                if let Some(v) = value {
                    chart.rect(x, y, cell_w, cell_h, &shade(self.y_range.relative(v)));
                } else {
                    chart.rect(x, y, cell_w, cell_h, "#F4F4F4");
                    chart.line(x, y, x + cell_w, y + cell_h, "#888888", 0.5);
                    chart.line(x, y + cell_h, x + cell_w, y, "#888888", 0.5);
                }
            }
        }
        let legend_y = self.y - self.pt * 1.8;
        let left = self.x + self.w * 0.24;
        let w = self.w * 0.52;
        for i in 0..64 {
            chart.rect(
                left + i as f64 * w / 64.,
                legend_y,
                w / 64. + 0.05,
                self.pt * 0.8,
                &shade(i as f64 / 63.),
            );
        }
        chart.text(
            left - self.pt * 0.4,
            legend_y + self.pt * 0.72,
            self.pt,
            "end",
            &num(self.y_range.lo),
            400,
        );
        chart.text(
            left + w + self.pt * 0.4,
            legend_y + self.pt * 0.72,
            self.pt,
            "start",
            &num(self.y_range.hi),
            400,
        );
    }
}

pub(super) fn render(spec: &Spec, style: &Style, audit: &mut Audit) -> Result<Chart> {
    let pt = style.font_pt;
    let w = style.width_mm * 72. / 25.4;
    let h = style.height_mm * 72. / 25.4;
    let mut chart = Chart {
        svg: format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="{}mm" height="{}mm" viewBox="0 0 {w:.5} {h:.5}" role="img" font-family="{}" fill="#192A35"><title>{}</title><desc>{}</desc><rect width="100%" height="100%" fill="#FFFFFF"/>"##,
            style.width_mm,
            style.height_mm,
            style.font_family,
            escape(&spec.title),
            escape(&super::workflow::caption(spec))
        ),
        glyphs: BTreeSet::new(),
        texts: 0,
    };
    if pt < 6.0 {
        audit.issue("WARN", "字号小于 6 pt，请核对最终印刷尺寸。");
    }
    if spec.x_label.is_empty() || spec.y_label.is_empty() {
        audit.issue("WARN", "轴标题不完整，请核对单位和变量名称。");
    }
    if spec
        .series
        .iter()
        .any(|s| s.values.iter().any(Option::is_none))
    {
        audit.issue("WARN", "存在缺失观测，已留空或断线。热图中交叉线代表缺失。");
    }
    if spec
        .series
        .iter()
        .any(|s| s.values.iter().all(Option::is_none))
    {
        audit.issue("WARN", "至少一个系列全部缺失，没有为其绘制观测值。");
    }
    if spec
        .labels
        .iter()
        .map(|s| super::label_key(s))
        .collect::<BTreeSet<_>>()
        .len()
        != spec.labels.len()
    {
        audit.issue("WARN", "横轴标签有重复，请确认分组是否可区分。");
    }
    let title_size = pt * 1.28;
    let mut top = pt * 1.2;
    if !spec.panel_label.is_empty() || !spec.title.is_empty() {
        chart.text(pt, pt * 2., title_size, "start", &spec.panel_label, 700);
        chart.text(w / 2., pt * 2., title_size, "middle", &spec.title, 600);
        top += pt * 2.;
        if width(&spec.title, title_size) + 2. * width(&spec.panel_label, title_size) > w - pt * 2.
        {
            audit.issue("WARN", "图题或分图标记较长，请核对图题边缘。");
        }
    }
    let heatmap = spec.kind == Kind::Heatmap;
    let mut left = pt * 2.;
    let colors: Vec<_> = spec
        .series
        .iter()
        .enumerate()
        .map(|(i, s)| s.color.as_deref().unwrap_or(PALETTE[i % PALETTE.len()]))
        .collect();
    if heatmap {
        top += pt * 2.;
        left += spec
            .series
            .iter()
            .map(|s| width(&s.name, pt))
            .fold(0., f64::max);
    } else {
        let mut cursor = pt * 1.6;
        for (i, (s, &color)) in spec.series.iter().zip(&colors).enumerate() {
            if 1.05 / (luminance(color) + 0.05) < 3.0 {
                audit.issue("WARN", "数据色与白底对比度低于 3:1，请使用更深的颜色。");
            }
            if colors[..i]
                .iter()
                .any(|other| other.eq_ignore_ascii_case(color))
            {
                audit.issue("WARN", "多个系列使用相同颜色，请核对图例与灰度表现。");
            }
            let swatch = pt * 1.4 + width(&s.name, pt);
            if cursor + swatch > w - pt {
                cursor = pt * 1.6;
                top += pt * 1.7;
            }
            chart.marker(cursor, top, pt * 0.31, color, i);
            chart.text(
                cursor + pt * 0.85,
                top + pt * 0.33,
                pt,
                "start",
                &s.name,
                400,
            );
            cursor += swatch + pt;
        }
        top += pt * 1.8;
    }
    let observed = Range::values(
        spec.series
            .iter()
            .flat_map(|s| s.values.iter().flatten().copied()),
        spec.kind == Kind::Bar,
    )?;
    let y_range = match spec.y_range {
        Some([lo, hi]) => Range { lo, hi },
        None if heatmap => observed,
        None => observed.pad(spec.kind == Kind::Bar),
    };
    if heatmap && num(y_range.lo) == num(y_range.hi) {
        return Err(Error::Invalid(
            "热图色标范围过窄，无法区分两端数值。请先换算单位或减去共同基准值。",
        ));
    }
    let plot_h = h - top - pt * 4.25;
    if !heatmap {
        left += y_range
            .ticks(((plot_h / (2.6 * pt)) as usize).clamp(3, 6))?
            .iter()
            .map(|&v| width(&num(v), pt))
            .fold(0., f64::max);
    }
    if !spec.y_label.is_empty() {
        left += pt * 0.9;
    }
    let x_range = if spec.x.is_empty() {
        None
    } else {
        Some(Range::values(spec.x.iter().copied(), false)?.pad(false))
    };
    let right = if let Some(axis) = x_range {
        let length = width(&num(axis.hi), pt).max(width(&num(axis.lo), pt));
        (length * 0.5 + pt).max(pt * 1.5)
    } else {
        pt * 1.5
    };
    let plot = Plot {
        x: left,
        y: top,
        w: w - left - right,
        h: plot_h,
        pt,
        y_range,
        x_range,
    };
    if plot.w < pt * 6. || plot.h < pt * 5. {
        return Err(Error::Invalid(
            "绘图区空间不足，请放大画布、缩短标签或减少系列。",
        ));
    }
    plot.axis(spec, &mut chart, audit)?;
    if heatmap {
        plot.heatmap(spec, &mut chart, audit);
    } else {
        plot.regular(spec, &mut chart, &colors, audit);
    }
    chart.svg.push_str("</svg>");
    Ok(chart)
}
