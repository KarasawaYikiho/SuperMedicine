use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::{Value, json};

use super::{
    Error, INVALID, REVIEW, Result, Source, optional, parse_sources, probability, required,
    valid_text, validation,
};

#[derive(Deserialize)]
struct Checklist {
    version: String,
    items: Vec<Item>,
}
#[derive(Deserialize)]
struct Item {
    id: Value,
    section: String,
    item: String,
    description: String,
    keywords: Vec<String>,
    required: bool,
}

fn hit(word: &str, text: &str, lower: &str) -> bool {
    if word.is_ascii() {
        let acronym = word.len() <= 3 && word.bytes().all(|c| c.is_ascii_uppercase());
        let haystack = if acronym { text } else { lower };
        let needle = if acronym {
            word.to_string()
        } else {
            word.to_ascii_lowercase()
        };
        return haystack.match_indices(&needle).any(|(i, _)| {
            let left = haystack[..i].chars().next_back();
            let tail = &haystack[i + needle.len()..];
            let tail = if acronym {
                tail
            } else {
                tail.strip_prefix('s').unwrap_or(tail)
            };
            !left.is_some_and(|c| c.is_ascii_alphanumeric())
                && !tail
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_alphanumeric())
        });
    }
    lower.contains(&word.to_lowercase())
}

fn infer_type(text: &str) -> &'static str {
    let lower = text.to_lowercase();
    let any = |terms: &[&str]| terms.iter().any(|term| lower.contains(*term));
    if any(&["局限", "limitation", "limited", "不足"]) {
        "limitation"
    } else if any(&["建议", "应考虑", "suggest ", "recommend", "may consider"]) {
        "suggestion"
    } else if any(&[
        "可能",
        "提示",
        "推测",
        "inference",
        "may ",
        "might ",
        "suggests",
    ]) {
        "inference"
    } else {
        "fact"
    }
}

fn sentences(text: &str) -> Result<Vec<Value>> {
    let mut claims = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((index, c)) = chars.next() {
        if "。；;！？!?\n".contains(c)
            || (c == '.' && chars.peek().is_none_or(|(_, next)| next.is_whitespace()))
            || chars.peek().is_none()
        {
            let end = index + c.len_utf8();
            let stop = if chars.peek().is_none() && !"。；;！？!?\n.".contains(c) {
                end
            } else {
                index
            };
            let part = text[start..stop].trim();
            if !part.is_empty() {
                if claims.len() >= 4096 || !valid_text(part) {
                    return Err(INVALID);
                }
                claims.push(json!({"text":part,"claim_type":infer_type(part)}));
            }
            start = end;
        }
    }
    Ok(claims)
}

const MEDICAL_TERMS: &[&str] = &[
    "治疗",
    "诊断",
    "风险",
    "死亡",
    "有效",
    "敏感度",
    "特异度",
    "adverse",
    "diagnosis",
    "treatment",
    "mortality",
    "risk",
    "effective",
    "sensitivity",
    "specificity",
];

struct Claim<'a> {
    text: &'a str,
    kind: String,
    claim_id: String,
    confidence: Option<f64>,
    source_id: Option<&'a str>,
    location: &'a str,
    verification_status: &'a str,
    suggested_fix: &'a str,
}

fn parse_claim<'a>(item: &'a Value, i: usize, seen: &mut BTreeSet<String>) -> Result<Claim<'a>> {
    super::fields(
        item,
        &[
            "text",
            "claim_type",
            "claim_id",
            "confidence",
            "source_id",
            "location",
            "verification_status",
            "suggested_fix",
        ],
    )?;
    let text = required(item, "text")?;
    let kind = optional(item, "claim_type", "fact")?.to_lowercase();
    if !matches!(
        kind.as_str(),
        "fact" | "inference" | "suggestion" | "limitation"
    ) {
        return Err(INVALID);
    }
    let id = optional(item, "claim_id", "")?;
    let claim_id = if id.is_empty() {
        format!("C{:03}", i + 1)
    } else {
        id.to_string()
    };
    if !seen.insert(claim_id.clone()) {
        return Err(INVALID);
    }
    let confidence = match &item["confidence"] {
        Value::Null => None,
        value => Some(probability(value)?),
    };
    let source_id = optional(item, "source_id", "")?;
    let source_id = (!source_id.is_empty()).then_some(source_id);
    Ok(Claim {
        text,
        kind,
        claim_id,
        confidence,
        source_id,
        location: optional(item, "location", "")?,
        verification_status: optional(item, "verification_status", "not_checked")?,
        suggested_fix: optional(item, "suggested_fix", "")?,
    })
}

fn audit(claims: &[Value], sources: &BTreeMap<String, Source>) -> Result<Value> {
    let mut records = Vec::new();
    let mut warnings = Vec::new();
    let mut errors = Vec::new();
    let mut states = Vec::new();
    let mut seen = BTreeSet::new();
    let mut copied = 0;
    for (i, item) in claims.iter().enumerate() {
        let Claim {
            text,
            kind,
            claim_id,
            confidence,
            source_id,
            location,
            verification_status,
            suggested_fix,
        } = parse_claim(item, i, &mut seen)?;
        let lower = text.to_lowercase();
        let needed = kind == "fact" && MEDICAL_TERMS.iter().any(|term| hit(term, text, &lower));
        let mut record = json!({
            "text":text,"claim_type":kind,"claim_id":claim_id,"confidence":confidence,
            "source_id":source_id,"requires_citation":needed,
            "location":location,"verification_status":verification_status,"suggested_fix":suggested_fix,
        });
        if needed {
            let source = source_id.and_then(|id| sources.get(id));
            let state = validation(source_id, source);
            let issue_type = match state["status"].as_str() {
                Some("ok") => None,
                Some("warning") => Some("low_confidence_source"),
                _ if source_id.is_none() => Some("missing_source_id"),
                _ => Some("source_unavailable_or_invalid"),
            };
            record["citation_status"] = state["status"].clone();
            record["citation_issue_type"] = json!(issue_type);
            record["source_provenance"] =
                source.map(|s| s.provenance.clone()).unwrap_or_else(|| {
                    json!({
                 "source_id":null,"source_type":null,"location":null,"authority":null,
                 "verification_status":"source_not_available","confidence":null,"valid":false})
                });
            copied += record["source_provenance"].to_string().len();
            if copied > 4_194_304 {
                return Err(INVALID);
            }
            if issue_type.is_some() {
                let mut issue = state.clone();
                issue["claim_id"] = json!(claim_id);
                issue["claim"] = json!(text);
                issue["citation_issue_type"] = json!(issue_type);
                if state["status"] == "error" {
                    errors.push(issue);
                } else {
                    warnings.push(issue);
                }
            }
            states.push(state);
        }
        records.push(record);
    }
    let gate = if !errors.is_empty() {
        "blocked"
    } else if !warnings.is_empty() {
        "review_required"
    } else {
        "pass"
    };
    let summary = json!({
        "audit_mode":"provided_sources_only","network_lookup_performed":false,
        "total_claims":records.len(),"citation_required_claims":states.len(),
        "linked_claims":states.len()-errors.len()-warnings.len(),
        "needs_human_review_claims":warnings.len(),"blocked_claims":errors.len(),"gate_status":gate
    });
    Ok(
        json!({"claim_annotations":records, "claim_audit_summary":summary,
        "citation_warnings":warnings,"citation_errors":errors,"source_states":states,
        "human_review_message":REVIEW}),
    )
}

struct Input<'a> {
    text: &'a str,
    sources: BTreeMap<String, Source>,
    explicit: Option<&'a [Value]>,
}

fn parse(params: &Value) -> Result<Input<'_>> {
    super::fields(params, &["text", "sources", "claims"])?;
    let text = params["text"]
        .as_str()
        .filter(|s| !s.trim().is_empty() && s.len() <= 1_048_576)
        .ok_or(Error::Invalid("请提供正文，长度不能超过 1 MiB。"))?;
    let sources = parse_sources(&params["sources"], true)?;
    let explicit = match &params["claims"] {
        Value::Null => None,
        Value::Array(items) if items.is_empty() => None,
        Value::Array(items) if items.len() <= 4096 => Some(items.as_slice()),
        _ => return Err(INVALID),
    };
    Ok(Input {
        text,
        sources,
        explicit,
    })
}

pub(super) fn validate(params: &Value) -> Result<()> {
    let data = parse(params)?;
    let mut seen = BTreeSet::new();
    if let Some(claims) = data.explicit {
        for (i, claim) in claims.iter().enumerate() {
            parse_claim(claim, i, &mut seen)?;
        }
    }
    Ok(())
}

pub(super) fn check(action: &str, params: &Value) -> Result<Value> {
    let name = action
        .strip_prefix("standard.")
        .ok_or(INVALID)?
        .to_uppercase();
    let mut all: BTreeMap<String, Checklist> =
        serde_json::from_str(include_str!("checklists.json")).map_err(|_| Error::Internal)?;
    let checklist = all.remove(&name).ok_or(Error::Internal)?;
    let Input {
        text,
        sources,
        explicit,
    } = parse(params)?;
    let mut output = if let Some(claims) = explicit {
        audit(claims, &sources)?
    } else {
        audit(&sentences(text)?, &sources)?
    };
    let lower = text.to_lowercase();
    let mut details = Vec::new();
    let mut missing = Vec::new();
    let mut found = 0usize;
    for item in checklist.items {
        let matches = item.keywords.iter().any(|word| hit(word, text, &lower));
        let detail = json!({"item_id":item.id,"section":item.section,"item":item.item,
                          "description":item.description,"found":matches});
        if matches {
            found += 1;
        } else if item.required {
            missing.push(detail.clone());
        }
        details.push(detail);
    }
    if details.is_empty() {
        return Err(Error::Internal);
    }
    output["standard"] = json!(name);
    output["version"] = json!(checklist.version);
    output["total_items"] = json!(details.len());
    output["found_items"] = json!(found);
    output["compliance_rate"] = json!((found as f64 * 1000. / details.len() as f64).round() / 10.);
    output["assessment_method"] = json!("keyword_screening_only");
    output["details"] = Value::Array(details);
    output["required_missing"] = Value::Array(missing);
    Ok(output)
}
