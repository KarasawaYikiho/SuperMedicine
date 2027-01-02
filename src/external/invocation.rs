use super::{Error, Result, manifest::Manifest};
use crate::research::sensitive_input;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const BAD: Error =
    Error::Invalid("请按清单填写工具参数。输入仅接受 CSV 或 TSV 文本，不能指定路径、命令或脚本。");
const METHODS: &[&str] = &[
    "all-light",
    "descriptive",
    "missing",
    "scale",
    "correlation",
    "linear-regression",
    "logistic-regression",
    "pca",
    "kmeans",
    "hierarchical-clustering",
    "time-series",
    "t-test",
    "chi-square",
    "anova",
    "random-forest",
    "gradient-boosting",
];

/// The caller supplies data, never local filenames, an interpreter or a shell.
#[derive(Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Invocation {
    pub parameters: BTreeMap<String, Value>,
    pub input: Option<String>,
    pub input_format: Option<String>,
    pub output_format: Option<String>,
    pub check_dependencies: bool,
}

fn scalar(value: &Value, kind: &str) -> Result<String> {
    let s = match (kind, value) {
        ("integer" | "int", v) => v.as_i64().ok_or(BAD)?.to_string(),
        ("number" | "float", Value::Number(n)) => n.to_string(),
        ("boolean" | "bool", Value::Bool(b)) => b.to_string(),
        ("string" | "text" | "", Value::String(s)) => s.trim().to_owned(),
        _ => return Err(BAD),
    };
    if s.len() > 1024
        || s.is_empty()
        || s == "."
        || s == ".."
        || s.contains(['/', '\\', ':', '\r', '\t', '\n'])
        || sensitive_input(&s)
        || (value.is_string() && s.starts_with('-'))
    {
        return Err(BAD);
    }
    Ok(s)
}

impl Invocation {
    pub(super) fn input_name(&self) -> String {
        format!("input.{}", self.input_format.as_deref().unwrap_or("csv"))
    }

    pub(super) fn output_name(&self) -> Option<String> {
        self.output_format.as_ref().map(|s| format!("output.{s}"))
    }

    pub(super) fn arguments(&self, manifest: &Manifest) -> Result<Vec<String>> {
        if self.check_dependencies {
            if self.input.is_some()
                || self.output_format.is_some()
                || self.input_format.is_some()
                || !self.parameters.is_empty()
            {
                return Err(BAD);
            }
            return Ok(vec!["--check-deps".into()]);
        }
        let mut flags = Vec::new();
        let input = manifest.inputs.iter().find(|p| p.name == "input");
        if let Some(text) = &self.input {
            if input.is_none()
                || text.is_empty()
                || text.len() > 1024 * 1024
                || sensitive_input(text)
                || !matches!(self.input_format.as_deref(), None | Some("csv" | "tsv"))
            {
                return Err(BAD);
            }
            flags.extend(["--input".into(), self.input_name()]);
        } else if self.input_format.is_some() || input.is_some_and(|p| p.required) {
            return Err(BAD);
        }
        if let Some(format) = &self.output_format {
            if !matches!(
                format.as_str(),
                "png" | "jpg" | "svg" | "json" | "txt" | "csv" | "tsv"
            ) || !manifest.outputs.iter().any(|p| p.name == "output")
            {
                return Err(BAD);
            }
            match manifest.id.as_str() {
                "python-data-analysis" if format != "json" => return Err(BAD),
                "r-data-analysis" | "r-template" if format != "txt" => return Err(BAD),
                _ => {}
            }
            flags.extend(["--output".into(), self.output_name().ok_or(BAD)?]);
        } else if manifest
            .outputs
            .iter()
            .any(|p| p.name == "output" && p.required)
        {
            return Err(BAD);
        }

        let mut params = BTreeMap::new();
        for (name, value) in &self.parameters {
            let key = name.replace('_', "-");
            let field = manifest
                .inputs
                .iter()
                .find(|p| p.name.replace('_', "-") == key)
                .ok_or(BAD)?;
            if matches!(
                key.as_str(),
                "input" | "output" | "check-deps" | "help" | "version"
            ) || params.insert(key, scalar(value, &field.kind)?).is_some()
            {
                return Err(BAD);
            }
        }
        for p in &manifest.inputs {
            if p.required && p.name != "input" && !params.contains_key(&p.name.replace('_', "-")) {
                return Err(BAD);
            }
        }
        // The shipped manifests describe the flags. Preserve the cross-field
        // restrictions and defaults from the previous Python/R workspaces.
        match manifest.id.as_str() {
            "python-data-analysis" | "r-data-analysis" => {
                let kind = params
                    .entry("tool-kind".into())
                    .or_insert_with(|| "all-light".into())
                    .clone();
                if !METHODS.contains(&kind.as_str())
                    || params
                        .keys()
                        .any(|k| !matches!(k.as_str(), "tool-kind" | "columns" | "clusters"))
                    || params.get("clusters").is_some_and(|n| {
                        kind != "kmeans" || !matches!(n.parse::<u16>(), Ok(2..=256))
                    })
                {
                    return Err(BAD);
                }
                if let Some(columns) = params.get_mut("columns") {
                    let names: Vec<_> = columns.split(',').map(str::trim).collect();
                    let count = names.len();
                    let valid = match kind.as_str() {
                        "linear-regression" | "logistic-regression" | "anova" | "chi-square" => {
                            count == 2
                        }
                        "pca" | "kmeans" if manifest.language == "python" => count == 2,
                        "time-series" | "t-test" => count == 1,
                        "correlation" | "hierarchical-clustering" | "pca" => count >= 2,
                        "random-forest" | "gradient-boosting" => false,
                        _ => true,
                    };
                    if !valid
                        || names.contains(&"")
                        || names.iter().collect::<BTreeSet<_>>().len() != count
                    {
                        return Err(BAD);
                    }
                    *columns = names.join(",");
                }
            }
            "umap" | "r-umap" => {
                if params
                    .keys()
                    .any(|k| !matches!(k.as_str(), "n-neighbors" | "n-components" | "seed"))
                {
                    return Err(BAD);
                }
                let number = |key: &str, min: i32, default: i32| -> Result<i32> {
                    params.get(key).map_or(Ok(default), |s| {
                        s.parse().ok().filter(|&n| n >= min).ok_or(BAD)
                    })
                };
                let neighbors = number("n-neighbors", 2, 15)?;
                let dimensions = number("n-components", 1, 2)?;
                number("seed", 0, 42)?;
                if (self.input.is_none() && (neighbors >= 20 || dimensions >= 19))
                    || self.output_format.as_deref().is_some_and(|fmt| {
                        fmt != "json" && (dimensions < 2 || !matches!(fmt, "jpg" | "png" | "svg"))
                    })
                {
                    return Err(BAD);
                }
                params.insert("tool-kind".into(), "umap".into());
            }
            "heatmap" | "r-heatmap" => {
                if !params.is_empty() || self.output_format.as_ref().is_some_and(|s| s != "png") {
                    return Err(BAD);
                }
                params.insert("tool-kind".into(), "heatmap".into());
            }
            _ => {}
        }
        for (key, value) in params {
            flags.extend([format!("--{key}"), value]);
        }
        if flags.iter().map(String::len).sum::<usize>() > 12_000 {
            return Err(BAD);
        }
        Ok(flags)
    }
}
