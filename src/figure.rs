//! Scientific charts from structured measurements. Renderers accept neither
//! markup nor paths. The same measured layout feeds vector and raster output.
mod files;
mod labels;
mod raster;
mod svg;
mod table;
mod workflow;
pub use files::FILE_LIMIT;
#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::app::{Error, Result};
use crate::tools::moments::{Moments, correlation};

const DATA: Error = Error::Invalid("请提供等长的数值列。缺失值用 null 表示，不要用 0 替代。");
const LABELS: Error = Error::Invalid("请缩短图表文字，检查空白、重复名称和不可见字符。");
const DIMENSIONS: Error = Error::Invalid(
    "请将宽度设为 70–300 mm，高度设为 50–300 mm，字号设为 5–18 pt，分辨率设为 72–1200 dpi。",
);
const PALETTE: [&str; 8] = [
    "#006995", "#B04710", "#008165", "#833F85", "#73561B", "#244881", "#BD3458", "#414950",
];

#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    #[default]
    Line,
    Scatter,
    Bar,
    Heatmap,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Journal {
    #[default]
    General,
    Nature,
    Science,
    Ieee,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Series {
    name: String,
    values: Vec<Option<f64>>,
    color: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Formats {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Spec {
    kind: Kind,
    journal: Journal,
    title: String,
    description: String,
    task: String,
    panel_label: String,
    x_label: String,
    y_label: String,
    labels: Vec<String>,
    x: Vec<f64>,
    y_range: Option<[f64; 2]>,
    series: Vec<Series>,
    width_mm: Option<f64>,
    height_mm: Option<f64>,
    font_pt: Option<f64>,
    dpi: Option<u32>,
    formats: Option<Formats>,
    grayscale_preview: bool,
}

#[derive(Serialize)]
struct Style {
    journal: Journal,
    width_mm: f64,
    height_mm: f64,
    font_pt: f64,
    dpi: u32,
    font_family: &'static str,
}

impl Style {
    fn new(spec: &Spec) -> Result<Self> {
        let (w, h, pt, dpi) = match spec.journal {
            Journal::General => (127., 88.9, 9., 300),
            Journal::Science | Journal::Nature => (88.9, 66.675, 7., 300),
            Journal::Ieee => (88.9, 63.5, 8., 600),
        };
        let style = Self {
            journal: spec.journal,
            width_mm: spec.width_mm.unwrap_or(w),
            height_mm: spec.height_mm.unwrap_or(h),
            font_pt: spec.font_pt.unwrap_or(pt),
            dpi: spec.dpi.unwrap_or(dpi),
            font_family: if spec.journal == Journal::Ieee {
                "Times New Roman, Liberation Serif, DejaVu Serif, Noto Serif CJK SC, SimSun, serif"
            } else {
                "Arial, Helvetica, Liberation Sans, DejaVu Sans, Noto Sans CJK SC, Microsoft YaHei, PingFang SC, sans-serif"
            },
        };
        if !(70.0..=300.0).contains(&style.width_mm)
            || !(50.0..=300.0).contains(&style.height_mm)
            || !(5.0..=18.0).contains(&style.font_pt)
            || !(72..=1200).contains(&style.dpi)
        {
            return Err(DIMENSIONS);
        }
        Ok(style)
    }
}

fn label(value: &str) -> bool {
    value.chars().count() <= 256
        && !value.chars().any(|c| {
            c.is_control()
                || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'|'\u{fffe}'|'\u{ffff}')
        })
}
// Default SVG text layout collapses successive spaces. Compare visible
// names without rewriting the original labels in the reusable specification.
fn label_key(value: &str) -> String {
    value
        .trim()
        .split_ascii_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
fn valid(n: f64) -> bool {
    n.is_finite() && (n == 0. || (1e-50..=1e50).contains(&n.abs()))
}
impl Spec {
    fn svg(&self) -> bool {
        match &self.formats {
            None => true,
            Some(Formats::One(format)) => format == "svg",
            Some(Formats::Many(formats)) => formats.iter().any(|item| item == "svg"),
        }
    }
    fn png(&self) -> Result<bool> {
        let formats = match &self.formats {
            None => return Ok(false),
            Some(Formats::One(s)) => std::slice::from_ref(s),
            Some(Formats::Many(v)) => v.as_slice(),
        };
        if formats.is_empty()
            || formats.len() > 2
            || formats.iter().any(|f| !matches!(f.as_str(), "svg" | "png"))
            || (formats.len() == 2 && formats[0] == formats[1])
        {
            return Err(Error::Invalid("原生图表支持 SVG 和 PNG，请分别选择一次。"));
        }
        Ok(formats.iter().any(|f| f == "png"))
    }
    fn validate(&self) -> Result<()> {
        let n = self.series.first().ok_or(DATA)?.values.len();
        if n == 0
            || n > 10000
            || self.series.len() > if self.kind == Kind::Heatmap { 64 } else { 8 }
            || n * self.series.len() > 20_000
            || !self.x.is_empty() && !self.labels.is_empty()
            || !self.x.is_empty() && self.x.len() != n
            || !self.labels.is_empty() && self.labels.len() != n
            || self.x.iter().any(|&v| !valid(v))
            || self
                .series
                .iter()
                .any(|s| s.values.len() != n || s.values.iter().flatten().any(|&v| !valid(v)))
        {
            return Err(DATA);
        }
        if self.kind == Kind::Line && self.x.windows(2).any(|w| w[0] >= w[1]) {
            return Err(Error::Invalid(
                "折线图的横坐标须严格递增。无序数据请使用散点图。",
            ));
        }
        if !self.x.is_empty() && matches!(self.kind, Kind::Bar | Kind::Heatmap) {
            return Err(Error::Invalid(
                "分组柱图与热图使用等距分类，横轴请传 labels。",
            ));
        }
        let mut names = BTreeSet::new();
        if self.series.iter().any(|s| {
            s.name.trim().is_empty() || !label(&s.name) || !names.insert(label_key(&s.name))
        }) || self.labels.iter().any(|s| !label(s) || s.trim().is_empty())
            || [
                &self.x_label,
                &self.y_label,
                &self.title,
                &self.panel_label,
                &self.description,
                &self.task,
            ]
            .iter()
            .any(|s| !label(s))
        {
            return Err(LABELS);
        }
        for s in &self.series {
            if let Some(c) = &s.color
                && (self.kind == Kind::Heatmap
                    || c.len() != 7
                    || !c.starts_with('#')
                    || !c.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit))
            {
                return Err(Error::Invalid(
                    "系列颜色请使用 #RRGGBB。热图统一使用连续色阶。",
                ));
            }
        }
        if let Some([lo, hi]) = self.y_range
            && (!valid(lo)
                || !valid(hi)
                || lo >= hi
                || (self.kind == Kind::Bar && (lo > 0. || hi < 0.))
                || self
                    .series
                    .iter()
                    .flat_map(|s| s.values.iter().flatten())
                    .any(|&v| v < lo || v > hi))
        {
            return Err(Error::Invalid(
                "纵轴范围必须覆盖全部观测值。柱图还必须包含零基线。",
            ));
        }
        Ok(())
    }
}

fn panel(mut n: usize, journal: Journal) -> String {
    let mut seq = Vec::new();
    while n > 0 {
        n -= 1;
        seq.push((b'a' + (n % 26) as u8) as char);
        n /= 26;
    }
    let label: String = seq.into_iter().rev().collect();
    match journal {
        Journal::Science => label.to_ascii_uppercase(),
        Journal::Ieee => format!("({label})"),
        _ => label,
    }
}

fn profile(s: &Series) -> Value {
    let mut x: Vec<_> = s.values.iter().flatten().copied().collect();
    x.sort_by(f64::total_cmp);
    let n = x.len();
    if n == 0 {
        return json!({"name":s.name,"n":0,"missing":s.values.len(),"missing_rate":1.0});
    }
    let quantile = |p: f64, origin: f64| {
        let i = (n - 1) as f64 * p;
        let a = x[i.floor() as usize] - origin;
        let b = x[i.ceil() as usize] - origin;
        // Quartile weights are multiples of 1/4. The smaller weight is
        // zero or a power of two, so only the fused sum needs rounding.
        // Forming b - a first can erase the midpoint of opposite signs.
        let w = i.fract();
        if w <= 0.5 {
            (1. - w).mul_add(a, w * b)
        } else {
            w.mul_add(b, (1. - w) * a)
        }
    };
    let stats = Moments::new(&x);
    let mean = stats.mean;
    let sd = (n > 1).then(|| stats.sd());
    let (q1, q3) = (quantile(0.25, 0.), quantile(0.75, 0.));
    let outliers = (n >= 4).then(|| {
        // The displayed quartiles may round to the same number when
        // the spread is tiny relative to a shared baseline. Interpolate
        // and compare the fences relative to a recorded middle value.
        let origin = x[n / 2];
        let q1 = quantile(0.25, origin);
        let q3 = quantile(0.75, origin);
        let fence = 1.5 * (q3 - q1);
        x.iter()
            .filter(|&&v| v - origin < q1 - fence || v - origin > q3 + fence)
            .count()
    });
    json!({"name":s.name,"n":n,"missing":s.values.len()-n,"missing_rate":1.-(n as f64/s.values.len() as f64),
        "min":x[0],"max":x[n-1],"mean":mean,"median":quantile(0.5, 0.),"sd":sd,"q1":q1,"q3":q3,
        "n_outliers_iqr":outliers,"needs_log_axis":n>=5 && x[0]>0. && x[n-1]/x[0]>100.})
}

fn summarize(spec: &Spec) -> Value {
    let columns = spec.series.iter().map(profile).collect::<Vec<_>>();
    let mut pairs = Vec::new();
    for (i, a) in spec.series.iter().enumerate() {
        for b in &spec.series[i + 1..] {
            let (x, y): (Vec<_>, Vec<_>) = a
                .values
                .iter()
                .zip(&b.values)
                .filter_map(|(&x, &y)| x.zip(y))
                .unzip();
            let n = x.len();
            let r = correlation(&x, &y);
            pairs.push(json!({"a":a.name,"b":b.name,"n":n,"r":r}));
        }
    }
    let suggested = if spec.series.len() > 8 {
        "heatmap"
    } else if !spec.labels.is_empty() {
        "bar"
    } else if spec.x.windows(2).any(|p| p[1] <= p[0]) {
        "scatter"
    } else {
        "line"
    };
    json!({"n_rows":spec.series[0].values.len(),"n_cols":columns.len(),"columns":columns,
        "pearson_pairwise_complete":pairs,"suggested_chart":suggested})
}

#[derive(Default)]
struct Audit {
    issues: Vec<Value>,
    failed: bool,
}
impl Audit {
    fn issue(&mut self, severity: &str, message: &str) {
        self.failed |= severity == "FAIL";
        let issue = json!({"severity":severity,"message":message});
        if !self.issues.contains(&issue) {
            self.issues.push(issue);
        }
    }
    fn report(&self) -> Value {
        let verdict = if self.failed {
            "FAIL"
        } else if self.issues.is_empty() {
            "PASS"
        } else {
            "WARN"
        };
        json!({"verdict":verdict,"issues":self.issues,"scope":"generated_chart","requires_human_review":true})
    }
}

fn prepare(action: &str, params: &Value) -> Result<(Spec, Style, bool)> {
    let spec = Spec::deserialize(params)
        .map_err(|_| Error::Invalid("图表请求只接受结构化数据，请检查字段和类型。"))?;
    let style = Style::new(&spec)?;
    let png = spec.png()? || action == "figure-qa.preview";
    match action {
        "figure-style.setup" | "figure-style.list-fonts" => (),
        "figure-profile.profile"
        | "figure.workflow"
        | "figure-check.audit"
        | "figure-layout.finalize"
        | "figure-qa.audit"
        | "figure-qa.preview"
        | "figure-export.export" => {
            spec.validate()?;
            if action != "figure-profile.profile" {
                if !spec
                    .series
                    .iter()
                    .any(|s| s.values.iter().any(Option::is_some))
                {
                    return Err(DATA);
                }
                if png || spec.grayscale_preview {
                    raster::dimensions(
                        &style,
                        if action == "figure-qa.preview" {
                            150
                        } else {
                            style.dpi
                        },
                    )?;
                }
            }
        }
        _ => return Err(Error::Invalid("未知的图表操作。")),
    }
    Ok((spec, style, png))
}

/// Shared by tool previews and execution. It does not initialize the system
/// font database, lay out text or allocate a bitmap.
pub(crate) fn validate(action: &str, params: &Value) -> Result<()> {
    if action == "figure-layout.labels" {
        return labels::plan(params.clone()).map(drop);
    }
    if action == "figure-check.audit" && params.get("file").is_some() {
        return files::audit_request(params).map(drop);
    }
    if params.get("file").is_some() {
        let (data, _) = workflow::source(action, params.clone())?;
        return prepare(action, &data).map(drop);
    }
    prepare(action, params).map(drop)
}

pub fn execute(action: &str, params: Value) -> Result<Value> {
    if action == "figure-layout.labels" {
        return labels::apply(params);
    }
    if action == "figure-check.audit" && params.get("file").is_some() {
        return files::audit_request(&params)?.run();
    }
    let (params, source) = workflow::source(action, params)?;
    let (spec, style, png) = prepare(action, &params)?;
    let mut output = json!({"style":style});
    let mut audit = Audit::default();
    match action {
        "figure-style.setup" => (),
        "figure-style.list-fonts" => output["fonts"] = json!(raster::fonts()),
        "figure-profile.profile" => {
            output["profile"] = summarize(&spec);
        }
        "figure.workflow"
        | "figure-check.audit"
        | "figure-layout.finalize"
        | "figure-qa.audit"
        | "figure-qa.preview"
        | "figure-export.export" => {
            let profile = summarize(&spec);
            let chart = svg::render(&spec, &style, &mut audit)?;
            output["profile"] = profile;
            output["kind"] = json!(spec.kind);
            let qa_only = matches!(action, "figure-check.audit" | "figure-qa.audit");
            let preview = action == "figure-qa.preview";
            raster::check(
                &chart,
                &style,
                if preview { 150 } else { style.dpi },
                png && !qa_only,
                spec.grayscale_preview && !qa_only,
                &mut audit,
                &mut output,
            )?;
            output["audit"] = audit.report();
            output["vector_bytes"] = json!(chart.svg.len());
            if !qa_only && !audit.failed && spec.svg() {
                output["svg"] = json!(chart.svg);
            }
            if action == "figure.workflow" {
                workflow::record(&mut output, &spec, &style, &source, &params);
            }
        }
        _ => return Err(Error::Invalid("未知的图表操作。")),
    }
    Ok(
        json!({"action":action,"backend":"rust","status":if audit.failed{"error"}else{"success"},"output":output}),
    )
}
