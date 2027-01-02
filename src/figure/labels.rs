//! Number existing, reusable chart specifications. Only our own renderer
//! produces the images. Supplied markup never enters a composed panel.
use super::{
    BTreeSet, Deserialize, Journal, LABELS, Result, Spec, Style, Value, files, json, label, panel,
};

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Params {
    style: Option<String>,
    journal: Journal,
    count: Option<usize>,
    labels: Vec<String>,
    fig: Option<Value>,
    panels: Option<Vec<Value>>,
    file: Option<Value>,
    formats: Option<String>,
    columns: Option<usize>,
}

pub(super) struct Plan {
    labels: Vec<String>,
    specs: Vec<Value>,
    columns: usize,
    style: Style,
}

pub(super) fn plan(params: Value) -> Result<Plan> {
    let p: Params = serde_json::from_value(params).map_err(|_| LABELS)?;
    let style = Style::new(&Spec {
        journal: p.journal,
        ..Spec::default()
    })?;
    let mut specs = match (p.fig, p.panels, p.file) {
        (Some(fig), None, None) => vec![fig],
        (None, Some(panels), None) if !panels.is_empty() => panels,
        (None, None, Some(file)) => {
            let (format, bytes) = files::decode(&file)?;
            if format != "json" {
                return Err(LABELS);
            }
            vec![files::specification(&bytes)?]
        }
        (None, None, None) => vec![],
        _ => return Err(LABELS),
    };
    let count = p.count.unwrap_or_else(|| specs.len().max(p.labels.len()));
    let columns = p
        .columns
        .unwrap_or_else(|| (count as f64).sqrt().ceil() as usize);
    if !(1..=4096).contains(&count)
        || p.formats
            .as_ref()
            .is_some_and(|f| specs.is_empty() || f != "svg" && (f != "png" || specs.len() > 1))
        || !p.labels.is_empty() && p.labels.len() != count
        || p.labels.iter().any(|s| !label(s) || s.trim().is_empty())
        || p.labels
            .iter()
            .map(|s| super::label_key(s))
            .collect::<BTreeSet<_>>()
            .len()
            != p.labels.len()
        || specs.is_empty() && p.columns.is_some()
        || !specs.is_empty()
            && (specs.len() != count || count > 16 || !(1..=count).contains(&columns))
    {
        return Err(LABELS);
    }
    let (journal, upper_paren) = match p.style.as_deref() {
        None => (p.journal, false),
        Some("general" | "nature") => (Journal::Nature, false),
        Some("upper" | "science") => (Journal::Science, false),
        Some("paren" | "ieee") => (Journal::Ieee, false),
        Some("upper_paren") => (Journal::Science, true),
        _ => return Err(LABELS),
    };
    let labels = if p.labels.is_empty() {
        (1..=count)
            .map(|n| {
                let s = panel(n, journal);
                if upper_paren { format!("({s})") } else { s }
            })
            .collect()
    } else {
        p.labels
    };
    let mut values = 0;
    let multi = specs.len() > 1;
    for (chart, mark) in specs.iter_mut().zip(&labels) {
        Spec::deserialize(&*chart).map_err(|_| LABELS)?.png()?;
        let target = chart.as_object_mut().ok_or(LABELS)?;
        target.insert("panel_label".into(), json!(mark));
        if let Some(format) = &p.formats {
            target.insert("formats".into(), json!(format));
        }
        if multi {
            target.insert("formats".into(), json!("svg"));
            target.remove("grayscale_preview");
        }
        let (s, _, _) = super::prepare("figure-layout.finalize", chart)?;
        values += s.series.len() * s.series[0].values.len();
        if values > 20_000 {
            return Err(super::DATA);
        }
    }
    Ok(Plan {
        labels,
        specs,
        columns,
        style,
    })
}

pub(super) fn apply(params: Value) -> Result<Value> {
    let Plan {
        labels,
        specs,
        columns,
        style,
    } = plan(params)?;
    let mut out = json!({"labels":labels,"count":labels.len(),"style":style});
    let mut failed = false;
    if !specs.is_empty() {
        let mut panels = Vec::new();
        let mut images = Vec::new();
        let mut cell = [0.0_f64; 2];
        let mut audit = super::Audit::default();
        for chart in &specs {
            let mut rendered =
                super::execute("figure-layout.finalize", chart.clone())?["output"].take();
            for (index, name) in ["width_mm", "height_mm"].iter().enumerate() {
                cell[index] = cell[index].max(rendered["style"][name].as_f64().ok_or(LABELS)?);
            }
            for issue in rendered["audit"]["issues"].as_array().ok_or(LABELS)? {
                audit.issue(
                    issue["severity"].as_str().ok_or(LABELS)?,
                    issue["message"].as_str().ok_or(LABELS)?,
                );
            }
            if specs.len() > 1 {
                if let Value::String(svg) = rendered["svg"].take() {
                    images.push(svg);
                }
                panels.push(
                    json!({"spec":chart,"audit":rendered["audit"],"layout":rendered["layout"]}),
                );
            } else {
                for field in [
                    "svg",
                    "png_base64",
                    "grayscale_png_base64",
                    "style",
                    "layout",
                    "size_px",
                    "dpi",
                ] {
                    if let Some(value) = rendered.get_mut(field) {
                        out[field] = value.take();
                    }
                }
                out["fig"] = chart.clone();
            }
        }
        failed = audit.failed;
        if specs.len() > 1 {
            if !failed {
                let width = cell[0] * columns as f64;
                let height = cell[1] * specs.len().div_ceil(columns) as f64;
                if images.len() != specs.len() {
                    return Err(LABELS);
                }
                let mut combined = String::new();
                for (i, svg) in images.iter().enumerate() {
                    let offset = format!(
                        "<svg x=\"{}mm\" y=\"{}mm\" ",
                        (i % columns) as f64 * cell[0],
                        (i / columns) as f64 * cell[1]
                    );
                    combined.push_str(&svg.replacen("<svg ", &offset, 1));
                }
                out["svg"] = json!(format!(
                    "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}mm\" height=\"{height}mm\">{combined}</svg>"
                ));
            }
            out["panels"] = Value::Array(panels);
        }
        out["audit"] = audit.report();
        out["labels_placed"] = json!(labels);
    }
    Ok(
        json!({"action":"figure-layout.labels","backend":"rust","status":if failed{"error"}else{"success"},"output":out}),
    )
}
