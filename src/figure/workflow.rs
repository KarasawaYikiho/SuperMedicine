//! File normalization and the eight stages of an actual chart run.
use super::{BTreeSet, DATA, Error, Kind, Result, Spec, Style, Value, files, json, table::Table};

const INVALID: Error =
    Error::Invalid("请使用带表头的 UTF-8 CSV 或 TSV。横轴和数值列必须明确且不重复。");

pub(super) fn source(action: &str, mut params: Value) -> Result<(Value, Value)> {
    let Some(file) = params.as_object_mut().and_then(|m| m.remove("file")) else {
        return Ok((params, json!({"format":"structured"})));
    };
    if !matches!(action, "figure.workflow" | "figure-profile.profile") {
        return Err(INVALID);
    }
    let (format, bytes) = files::decode(&file)?;
    let mut provenance =
        json!({"format":format,"bytes":bytes.len(),"sha256":crate::checksum::sha256(&bytes)});
    if format == "json" {
        let mut spec = files::specification(&bytes)?;
        let edits = params.as_object().ok_or(INVALID)?;
        for (key, value) in edits {
            if !matches!(
                key.as_str(),
                "formats"
                    | "title"
                    | "task"
                    | "description"
                    | "panel_label"
                    | "journal"
                    | "dpi"
                    | "width_mm"
                    | "height_mm"
                    | "font_pt"
                    | "grayscale_preview"
            ) {
                return Err(INVALID);
            }
            spec[key] = value.clone();
        }
        return Ok((spec, provenance));
    }
    let sep = match format.as_str() {
        "csv" => ",",
        "tsv" => "tab",
        _ => return Err(INVALID),
    };
    let table = Table::read(std::str::from_utf8(&bytes).map_err(|_| INVALID)?, sep, true)
        .map_err(|_| INVALID)?;
    provenance["separator"] = json!(table.separator);
    let names = table.names.as_ref().ok_or(INVALID)?;
    if !(2..=256).contains(&names.len())
        || !(1..=10000).contains(&table.rows.len())
        || names.iter().any(|s| s.is_empty() || !super::label(s))
        || names.iter().collect::<BTreeSet<_>>().len() != names.len()
        || table.rows.iter().any(|r| r.len() != names.len())
    {
        return Err(INVALID);
    }
    let options = params.as_object_mut().ok_or(INVALID)?;
    if ["series", "x", "labels"]
        .iter()
        .any(|k| options.contains_key(*k))
    {
        return Err(INVALID);
    }
    let x = match options.remove("x_column") {
        Some(v) => names
            .iter()
            .position(|n| v.as_str() == Some(n))
            .ok_or(INVALID)?,
        None => 0,
    };
    let columns: Vec<usize> = match options.remove("columns") {
        Some(v) => v
            .as_array()
            .ok_or(INVALID)?
            .iter()
            .map(|s| {
                names
                    .iter()
                    .position(|n| s.as_str() == Some(n))
                    .ok_or(INVALID)
            })
            .collect::<Result<_>>()?,
        None => (0..names.len()).filter(|&i| i != x).collect(),
    };
    if columns.is_empty()
        || columns.contains(&x)
        || columns.iter().collect::<BTreeSet<_>>().len() != columns.len()
        || columns.len() > 64
        || columns.len() * table.rows.len() > 20_000
    {
        return Err(INVALID);
    }
    if !options.contains_key("x_label") {
        params["x_label"] = json!(names[x]);
    }
    let parse = |v: &str| -> Result<f64> {
        let n = v.parse::<f64>().map_err(|_| DATA)?;
        let mantissa = v.split(['e', 'E']).next().unwrap_or_default();
        if !super::valid(n) || n == 0. && mantissa.bytes().any(|b| matches!(b, b'1'..=b'9')) {
            return Err(DATA);
        }
        let digits = v.trim_start_matches(['-', '+']).trim_start_matches('0');
        if n.abs() >= 9_007_199_254_740_992.
            && digits.bytes().all(|b| b.is_ascii_digit())
            && format!("{:.0}", n.abs()) != digits
        {
            return Err(DATA);
        }
        Ok(n)
    };
    if matches!(params["kind"].as_str(), Some("bar" | "heatmap")) {
        params["labels"] = json!(table.rows.iter().map(|r| &r[x]).collect::<Vec<_>>());
    } else {
        params["x"] = json!(
            table
                .rows
                .iter()
                .map(|r| parse(&r[x]))
                .collect::<Result<Vec<_>>>()?
        );
    }
    let mut series = Vec::new();
    for col in columns {
        let values = table
            .rows
            .iter()
            .map(|r| {
                let s = &r[col];
                if s.is_empty() || s.eq_ignore_ascii_case("NA") || s.eq_ignore_ascii_case("null") {
                    Ok(None)
                } else {
                    parse(s).map(Some)
                }
            })
            .collect::<Result<Vec<_>>>()?;
        series.push(json!({"name":names[col],"values":values}));
    }
    params["series"] = Value::Array(series);
    Ok((params, provenance))
}

pub(super) fn caption(spec: &Spec) -> String {
    if !spec.description.trim().is_empty() {
        return spec.description.clone();
    }
    let kind = match spec.kind {
        Kind::Line => "折线图",
        Kind::Bar => "柱状图",
        Kind::Scatter => "散点图",
        Kind::Heatmap => "热图",
    };
    let n = spec.series.first().map_or(0, |s| s.values.len());
    let missing = spec
        .series
        .iter()
        .flat_map(|s| &s.values)
        .filter(|v| v.is_none())
        .count();
    format!(
        "{kind}，{} 个系列，{n} 个观测位置，{missing} 个缺失值。",
        spec.series.len()
    )
}

pub(super) fn record(out: &mut Value, spec: &Spec, style: &Style, source: &Value, params: &Value) {
    let failed = out["audit"]["verdict"] == "FAIL";
    let labels: Vec<_> = (!spec.panel_label.is_empty())
        .then_some(&spec.panel_label)
        .into_iter()
        .collect();
    let files: Vec<_> = [
        ("svg", "svg"),
        ("png", "png_base64"),
        ("grayscale_png", "grayscale_png_base64"),
    ]
    .into_iter()
    .filter_map(|(format, key)| out.get(key).map(|_| format))
    .collect();
    let profile = &out["profile"];
    let caption = caption(spec);
    let steps = json!({
        "step_0_intent":{"status":"success","task":spec.task,"kind":spec.kind,"description":caption},
        "step_1_profile":{"status":"success","source":source,"n_rows":profile["n_rows"],"n_cols":profile["n_cols"],"shape":format!("{} x {}",profile["n_rows"],profile["n_cols"])},
        "step_2_chart_select":{"status":"success","selected":spec.kind,"recommendations":[profile["suggested_chart"]]},
        "step_3_journal_spec":{"status":"success","journal":spec.journal,"width_mm":style.width_mm,"height_mm":style.height_mm,"dpi":style.dpi},
        "step_4_style":{"status":"success","info":style},
        "step_5_plot_recipe":{"status":"success","kind":spec.kind,"x_label":spec.x_label,"y_label":spec.y_label,"vector_bytes":out["vector_bytes"],"description":caption},
        "step_6_layout_labels":{"status":if labels.is_empty() {"skipped"} else {"success"},"count":labels.len(),"labels_placed":labels,"layout":out["layout"]},
        "step_6_qa":{"status":if failed {"error"} else {"success"},"report":out["audit"]},
        "step_7_export":{"status":if failed {"skipped"} else {"success"},"formats":files,"reason":failed.then_some("请先处理质量检查中列出的问题。")}
    });
    out["steps"] = steps;
    out["description"] = json!(caption);
    out["spec"] = params.clone();
    out["failed_steps"] = if failed {
        json!(["step_6_qa"])
    } else {
        json!([])
    };
}
