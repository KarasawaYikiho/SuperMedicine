//! Read-only checks of explicitly supplied bytes. Neither opening a host
//! path nor rendering external vector content is part of this interface.
mod bitmap;
#[cfg(test)]
mod tests;
mod vector;

use super::{Audit, Deserialize, Error, Result, Value, json};
use base64::{Engine, engine::general_purpose::STANDARD};

pub const FILE_LIMIT: usize = 1_500_000;
const INVALID: Error =
    Error::Invalid("无法核对图表内容。请确认文件完整、格式匹配，且不超过 1.5 MB。");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File<'a> {
    format: &'a str,
    base64: &'a str,
}
pub(super) fn decode(file: &Value) -> Result<(String, Vec<u8>)> {
    let input = File::deserialize(file).map_err(|_| INVALID)?;
    if input.base64.len() > FILE_LIMIT.div_ceil(3) * 4 || input.format.len() > 8 {
        return Err(INVALID);
    }
    let bytes = STANDARD.decode(input.base64).map_err(|_| INVALID)?;
    if bytes.is_empty() || bytes.len() > FILE_LIMIT {
        return Err(INVALID);
    }
    Ok((input.format.to_ascii_lowercase(), bytes))
}
pub(super) fn specification(bytes: &[u8]) -> Result<Value> {
    let text = std::str::from_utf8(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes))
        .map_err(|_| INVALID)?;
    // A saved report can also contain rounded summary statistics. Only
    // the original specification supplies data for the next chart.
    #[derive(Deserialize)]
    struct Report<'a> {
        #[serde(borrow)]
        output: Output<'a>,
    }
    #[derive(Deserialize)]
    struct Output<'a> {
        #[serde(borrow)]
        spec: &'a serde_json::value::RawValue,
    }
    let source =
        serde_json::from_str::<Report<'_>>(text).map_or(text, |report| report.output.spec.get());
    let v = crate::analysis::numeric_json::parse(source).map_err(|_| INVALID)?;
    if !v.is_object() || v.get("series").is_none() {
        return Err(INVALID);
    }
    Ok(v)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Options {
    file: Value,
    min_dpi: Option<u32>,
    target_inches: Option<[f64; 2]>,
}
pub(super) struct Inspection {
    format: String,
    bytes: Vec<u8>,
    min: u32,
    target: Option<[f64; 2]>,
}

pub(super) fn audit_request(params: &Value) -> Result<Inspection> {
    let options = Options::deserialize(params).map_err(|_| INVALID)?;
    let (format, bytes) = decode(&options.file)?;
    let min = options.min_dpi.unwrap_or(300);
    if !(1..=9600).contains(&min)
        || options
            .target_inches
            .is_some_and(|dims| dims.iter().any(|n| !(0.01..=1000.).contains(n)))
    {
        return Err(Error::Invalid("请提供有效的最低分辨率和目标宽高（英寸）。"));
    }
    if !matches!(
        format.as_str(),
        "png" | "tif" | "tiff" | "jpg" | "jpeg" | "pdf" | "svg" | "eps"
    ) {
        return Err(Error::Invalid(
            "请提供 PNG、TIFF、JPEG、SVG、PDF 或 EPS 图表。",
        ));
    }
    Ok(Inspection {
        format,
        bytes,
        min,
        target: options.target_inches,
    })
}
impl Inspection {
    pub(super) fn run(&self) -> Result<Value> {
        let mut audit = Audit::default();
        let vector = matches!(self.format.as_str(), "svg" | "pdf" | "eps");
        let mut out = json!({"ext":self.format,"category":if vector{"vector"}else{"raster"},
            "size_bytes":self.bytes.len(),"sha256":crate::checksum::sha256(&self.bytes),
            "min_dpi":self.min,"target_inches":self.target,"size_px":null,"dpi":null});
        if vector {
            vector::inspect(&self.format, &self.bytes, &mut out, &mut audit)?;
        } else {
            let (size, dpi) = bitmap::inspect(&self.format, &self.bytes, &mut audit)?;
            if size.contains(&0) {
                return Err(INVALID);
            }
            out["size_px"] = json!(size);
            if let Some([dx, dy]) = dpi {
                if !(dx > 0. && dy > 0. && dx.is_finite() && dy.is_finite()) {
                    return Err(INVALID);
                }
                out["dpi"] = json!([dx, dy]);
                out["size_inches"] = json!([f64::from(size[0]) / dx, f64::from(size[1]) / dy]);
                if dx.min(dy).round() < f64::from(self.min) {
                    audit.issue(
                        "FAIL",
                        "文件记录的分辨率低于最低要求，请从原始数据重新导出。",
                    );
                }
            } else {
                audit.issue("WARN", "文件没有可用的物理分辨率记录，请确认最终印刷尺寸。")
            }
            if let Some([w, h]) = self.target {
                let effective = [f64::from(size[0]) / w, f64::from(size[1]) / h];
                out["effective_dpi"] = json!(effective);
                if effective[0].min(effective[1]).round() < f64::from(self.min) {
                    audit.issue("FAIL", "按目标图幅换算的有效分辨率不足。")
                }
            }
        }
        if let Some([w, h]) = self.target
            && let Some(actual) = out["size_inches"].as_array()
            && ((actual[0].as_f64().ok_or(INVALID)? - w).abs() > 0.1
                || (actual[1].as_f64().ok_or(INVALID)? - h).abs() > 0.1)
        {
            audit.issue("WARN", "文件实际图幅与目标宽高相差超过 0.1 英寸。");
        }
        let mut report = audit.report();
        report["scope"] = json!("existing_file");
        out["verdict"] = report["verdict"].clone();
        out["issues"] = report["issues"].clone();
        out["audit"] = report;
        Ok(
            json!({"action":"figure-check.audit","backend":"rust","status":if audit.failed{"error"}else{"success"},"output":out}),
        )
    }
}
