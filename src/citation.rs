//! Deterministic, offline reference formatting and reporting checklist review.
//! "Linked" only means the caller supplied an eligible source identifier.
mod writing;

use crate::app::{Error, Result};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const INVALID: Error = Error::Invalid("参考文献或声明字段无效，请核对来源、作者、年份及置信度。");
const MISSING: Error = Error::Invalid("缺少有效的来源编号或文献记录，未生成引用。");
const REVIEW: &str = "请对照原文核实引用，并按所选报告规范逐项检查稿件。";

pub(crate) fn validate(action: &str, params: &Value) -> Result<()> {
    match action {
        "standard.citation.ama" | "standard.citation.vancouver" => {
            parse_reference(params).map(drop)
        }
        "standard.consort" | "standard.prisma" | "standard.stard" | "standard.strobe" => {
            writing::validate(params)
        }
        _ => Err(INVALID),
    }
}

fn fields(value: &Value, allowed: &[&str]) -> Result<()> {
    if value
        .as_object()
        .is_none_or(|o| o.keys().any(|k| !allowed.contains(&k.as_str())))
    {
        return Err(INVALID);
    }
    Ok(())
}

pub fn execute(action: &str, params: Value) -> Result<Value> {
    if !params.is_object() {
        return Err(INVALID);
    }
    let (plugin, mut output) = match action {
        "standard.citation.ama" => ("medical-citation", format_reference(&params, true)?),
        "standard.citation.vancouver" => ("medical-citation", format_reference(&params, false)?),
        "standard.consort" | "standard.prisma" | "standard.stard" | "standard.strobe" => {
            ("medical-writing", writing::check(action, &params)?)
        }
        _ => return Err(Error::Invalid("请选择支持的引用格式或写作规范。")),
    };
    output["requires_human_review"] = json!(true);
    output["not_for_clinical_advice"] = json!(true);
    output["medical_boundary"] = json!(REVIEW);
    Ok(
        json!({"status":"success","plugin":plugin,"action":action,"output":output,
      "metadata":{"requires_human_review":true,"not_for_clinical_advice":true,
          "network_lookup_performed":false,"claim_support_checked":false,"medical_boundary":REVIEW}}),
    )
}

fn valid_text(s: &str) -> bool {
    !s.trim().is_empty()
        && s.len() <= 65_536
        && !s
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
}

fn required<'a>(record: &'a Value, field: &str) -> Result<&'a str> {
    record[field]
        .as_str()
        .filter(|s| valid_text(s))
        .map(str::trim)
        .ok_or(INVALID)
}

fn optional<'a>(record: &'a Value, field: &str, default: &'a str) -> Result<&'a str> {
    match &record[field] {
        Value::Null => Ok(default),
        Value::String(s) if s.is_empty() || valid_text(s) => Ok(s.trim()),
        _ => Err(INVALID),
    }
}

fn probability(value: &Value) -> Result<f64> {
    value
        .as_f64()
        .filter(|n| (0.0..=1.0).contains(n))
        .ok_or(INVALID)
}

struct Source {
    valid: bool,
    confidence: f64,
    provenance: Value,
}

fn parse_sources(raw: &Value, writing: bool) -> Result<BTreeMap<String, Source>> {
    let mut sources = BTreeMap::new();
    if raw.is_null() && writing {
        return Ok(sources);
    }
    let map = raw.as_object().ok_or(INVALID)?;
    if map.len() > 4096 {
        return Err(INVALID);
    }
    for (id, record) in map {
        if !valid_text(id)
            || id.len() > 512
            || id.trim() != id
            || record
                .get("source_id")
                .is_some_and(|v| v.as_str() != Some(id.as_str()))
        {
            return Err(INVALID);
        }
        if writing && record.is_string() {
            if !record.as_str().is_some_and(valid_text) {
                return Err(INVALID);
            }
        } else {
            if !record.is_object() {
                return Err(INVALID);
            }
            const METADATA: &[&str] = &[
                "source_id",
                "confidence",
                "valid",
                "note",
                "source_type",
                "location",
                "authority",
                "verification_status",
                "reference",
            ];
            const BIBLIOGRAPHY: &[&str] = &[
                "type",
                "reference_type",
                "authors",
                "year",
                "title",
                "journal",
                "publisher",
                "edition",
                "volume",
                "issue",
                "pages",
                "doi",
            ];
            if writing {
                fields(record, METADATA)?;
                required(record, "reference")?;
            } else if let Some(reference) = record.get("reference") {
                fields(record, &[METADATA, &["type", "reference_type"]].concat())?;
                fields(reference, BIBLIOGRAPHY)?;
            } else {
                fields(record, &[METADATA, BIBLIOGRAPHY].concat())?;
            }
        }
        let confidence = record
            .get("confidence")
            .map(probability)
            .transpose()?
            .unwrap_or(1.0);
        let valid = match record.get("valid") {
            None => true,
            Some(v) => v.as_bool().ok_or(INVALID)?,
        };
        optional(record, "note", "")?;
        let provenance = json!({"source_id":id, "valid":valid,"confidence":confidence,
            "source_type":optional(record,"source_type","provided_source")?,
            "location":optional(record,"location","")?,
            "authority":optional(record,"authority","unspecified")?,
            "verification_status":optional(record,"verification_status","provided_not_rechecked")?});
        sources.insert(
            id.clone(),
            Source {
                valid,
                confidence,
                provenance,
            },
        );
    }
    Ok(sources)
}

fn validation(id: Option<&str>, source: Option<&Source>) -> Value {
    let (status, message) = match source {
        Some(s) if s.valid && s.confidence >= 0.7 => ("ok", "已关联用户提供的来源，尚未核对原文。"),
        Some(s) if s.valid => ("warning", "来源置信度较低，请在引用前复核。"),
        _ => ("error", "未提供可用来源，未生成引用。"),
    };
    json!({"source_id":id,"status":status,"message":message,"confidence":source.map(|s|s.confidence)})
}

fn doi(value: &str) -> Result<&str> {
    if value.is_empty() {
        return Ok("");
    }
    let lower = value.to_ascii_lowercase();
    let prefixes = [
        "https://doi.org/",
        "http://doi.org/",
        "https://dx.doi.org/",
        "http://dx.doi.org/",
        "doi:",
    ];
    let raw = prefixes
        .iter()
        .find(|&&prefix| lower.starts_with(prefix))
        .map_or(value, |prefix| value[prefix.len()..].trim());
    let (registrant, suffix) = raw
        .strip_prefix("10.")
        .and_then(|s| s.split_once('/'))
        .ok_or(INVALID)?;
    if !(4..=9).contains(&registrant.len())
        || !registrant.bytes().all(|b| b.is_ascii_digit())
        || suffix.is_empty()
        || raw.chars().any(char::is_whitespace)
        || raw.len() > 2048
    {
        return Err(INVALID);
    }
    Ok(raw)
}

fn author_parts(raw: &str) -> Result<(&str, &str)> {
    let text = raw.trim();
    if let Some((family, given)) = text.split_once(',') {
        if family.trim().is_empty() || given.trim().is_empty() || given.contains(',') {
            return Err(INVALID);
        }
        return Ok((family.trim(), given.trim()));
    }
    Ok(match text.rsplit_once(char::is_whitespace) {
        Some((given, family)) => (family, given),
        None => (text, ""),
    })
}

fn authors(value: &Value, ama: bool) -> Result<String> {
    let names = value
        .as_array()
        .filter(|v| !v.is_empty() && v.len() <= 10_000)
        .ok_or(INVALID)?;
    let mut list = Vec::new();
    // AMA abbreviates seven or more authors after the first three. For
    // Vancouver use the journal convention of six before "et al".
    let limit = if ama && names.len() > 6 { 3 } else { 6 };
    for name in names.iter().take(limit) {
        let raw = name.as_str().filter(|s| valid_text(s)).ok_or(INVALID)?;
        let (family, given) = author_parts(raw)?;
        let initials: String = given
            .split_whitespace()
            .flat_map(|part| part.split('-'))
            .filter_map(|word| word.chars().next())
            .flat_map(char::to_uppercase)
            .collect();
        list.push(if initials.is_empty() {
            family.to_owned()
        } else {
            format!("{family} {initials}")
        });
    }
    if names.len() > 6 {
        list.push("et al".to_owned());
    }
    Ok(list.join(", "))
}

struct Reference<'a> {
    record: &'a Value,
    source: Source,
    id: &'a str,
    kind: &'static str,
    year: u64,
}

fn parse_reference(params: &Value) -> Result<Reference<'_>> {
    fields(params, &["source_id", "sources", "reference_type", "type"])?;
    let mut sources = parse_sources(&params["sources"], false)?;
    let id = required(params, "source_id").map_err(|_| MISSING)?;
    let source = sources.remove(id).filter(|s| s.valid).ok_or(MISSING)?;
    let record = &params["sources"][id];
    let reference = match record.get("reference") {
        None => record,
        Some(item) if item.is_object() => item,
        _ => return Err(INVALID),
    };
    let mut kind = None;
    for object in [params, record, reference] {
        for key in ["reference_type", "type"] {
            if let Some(value) = object.get(key) {
                let declared = match value.as_str().ok_or(INVALID)?.to_ascii_lowercase().as_str() {
                    "book" | "monograph" => "book",
                    "journal" | "journal_article" | "article" => "journal",
                    _ => return Err(INVALID),
                };
                if kind.is_some_and(|existing| existing != declared) {
                    return Err(INVALID);
                }
                kind = Some(declared);
            }
        }
    }
    let kind = kind.unwrap_or("journal");
    if !reference["authors"].as_array().is_some_and(|names| {
        !names.is_empty()
            && names.len() <= 10_000
            && names.iter().all(|name| {
                name.as_str()
                    .is_some_and(|raw| valid_text(raw) && author_parts(raw).is_ok())
            })
    }) {
        return Err(INVALID);
    }
    let year = match &reference["year"] {
        Value::String(s) if s.trim().bytes().all(|b| b.is_ascii_digit()) => {
            s.trim().parse::<u64>().ok()
        }
        number => number.as_u64(),
    }
    .filter(|v| (1..=9999).contains(v))
    .ok_or(INVALID)?;
    required(reference, "title")?;
    if kind == "book" {
        required(reference, "publisher")?;
        optional(reference, "edition", "")?;
    } else {
        required(reference, "journal")?;
        required(reference, "volume")?;
        for key in ["issue", "pages"] {
            optional(reference, key, "")?;
        }
        doi(optional(reference, "doi", "")?)?;
    }
    Ok(Reference {
        record: reference,
        source,
        id,
        kind,
        year,
    })
}

fn format_reference(params: &Value, ama: bool) -> Result<Value> {
    let Reference {
        record: reference,
        source,
        id,
        kind,
        year,
    } = parse_reference(params)?;
    let authors = authors(&reference["authors"], ama)?;
    let title = required(reference, "title")?;
    let mut citation = format!("{authors}. {title}");
    if !title.ends_with(['.', '?', '!', '。', '？', '！']) {
        citation.push('.');
    }
    if kind == "book" {
        let publisher = required(reference, "publisher")?;
        let edition = optional(reference, "edition", "")?;
        if !edition.is_empty() {
            citation.push_str(&format!(" {edition} ed."));
        }
        citation.push_str(&format!(" {publisher}; {year}."));
    } else {
        let journal = required(reference, "journal")?;
        let volume = required(reference, "volume")?;
        let issue = optional(reference, "issue", "")?;
        let pages = optional(reference, "pages", "")?;
        let doi = doi(optional(reference, "doi", "")?)?;
        citation.push_str(&format!(
            " {}. {year};{volume}",
            journal.trim_end_matches('.')
        ));
        if !issue.is_empty() {
            citation.push_str(&format!("({issue})"));
        }
        if !pages.is_empty() {
            citation.push_str(&format!(":{pages}"));
        }
        citation.push('.');
        if ama && !doi.is_empty() {
            citation.push_str(&format!(" doi:{doi}"));
        }
    }
    let validation = validation(Some(id), Some(&source));
    Ok(
        json!({"status":validation["status"],"validation":validation,
        "format":if ama {"AMA"} else {"Vancouver"},"reference_type":kind,
        "citation":citation,"source_id":id,"source_provenance":source.provenance}),
    )
}

#[cfg(test)]
mod tests;
