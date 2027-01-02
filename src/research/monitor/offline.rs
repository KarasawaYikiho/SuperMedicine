//! Bounded projections of explicitly supplied legacy JSONL. These functions do
//! not have a Research instance, never open a workspace and never write files.
use super::{E, Research, Result, SAMPLE, Value, json};
use std::{
    borrow::Cow,
    collections::BTreeMap,
    path::{Component, Path},
};

const MAX_FILE: usize = 8 * 1024 * 1024;
const MAX_LINE: usize = 64 * 1024;
const MAX_LINES: usize = 100_000;
const MAX_AGENTS: usize = 4096;
const LIMIT: usize = SAMPLE as usize;

fn input<'a>(file: Option<&Path>, stdin: Option<&'a str>) -> Result<Cow<'a, str>> {
    match (file, stdin) {
        (None, Some(text)) if text.len() <= MAX_FILE => Ok(Cow::Borrowed(text)),
        (Some(path), None)
            if path
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case("jsonl"))
                && !path.components().any(|c| matches!(c, Component::ParentDir))
                && !path.to_string_lossy().chars().any(char::is_control) =>
        {
            let raw = crate::library::read_log_source(path).map_err(|_| E::Input)?;
            Ok(Cow::Owned(String::from_utf8(raw).map_err(|_| E::Input)?))
        }
        _ => Err(E::Input),
    }
}

#[derive(Default)]
struct Scan {
    warnings: Vec<Value>,
    warning_count: usize,
    matched: usize,
}

impl Scan {
    fn warn(&mut self, line: usize, code: &'static str) {
        self.warning_count += 1;
        if self.warnings.len() < LIMIT {
            self.warnings.push(json!({"line":line,"code":code}));
        }
    }
    fn finish(self, mut report: Value) -> Value {
        report["origin"] = json!("external_jsonl");
        report["verified"] = json!(false);
        report["persisted"] = json!(false);
        report["sample_limit"] = json!(SAMPLE);
        report["matched_records"] = json!(self.matched);
        report["warning_count"] = json!(self.warning_count);
        report["warnings_truncated"] = json!(self.warning_count > LIMIT);
        report["warnings"] = json!(self.warnings);
        report
    }
}

// Only the built-in role vocabulary is eligible for display. Other identities
// can be filtered exactly, but no agent-supplied text enters a report or key.
fn alias(agent: &str) -> String {
    match agent {
        "alpha" | "beta" | "gamma" | "delta" | "single" | "system" | "unknown" => agent.to_owned(),
        _ => format!("agent-{}", &crate::checksum::sha256(agent.as_bytes())[..24]),
    }
}

type Record<T> = std::result::Result<T, &'static str>;

fn scan(
    text: &str,
    agent: Option<&str>,
    mut accept: impl FnMut(usize, &Value, &str) -> Record<()>,
) -> Result<Scan> {
    if agent
        .is_some_and(|s| s.trim().is_empty() || s.len() > 256 || s.chars().any(char::is_control))
    {
        return Err(E::Input);
    }
    let mut scan = Scan::default();
    let mut agents = BTreeMap::new();
    for (index, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        if index >= MAX_LINES {
            return Err(E::Input);
        }
        let number = index + 1;
        if line.len() > MAX_LINE {
            scan.warn(number, "line_too_long");
            continue;
        }
        if line.trim().is_empty() {
            continue;
        }
        let Ok(row) = serde_json::from_str::<Value>(line) else {
            scan.warn(number, "malformed_json");
            continue;
        };
        if !row.is_object() {
            scan.warn(number, "non_object_json");
            continue;
        }
        let Some(name) = row.get("agent_id") else {
            scan.warn(number, "missing_fields");
            continue;
        };
        let Some(name) = name
            .as_str()
            .filter(|s| !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
        else {
            scan.warn(number, "invalid_agent_id");
            continue;
        };
        if agent.is_some_and(|filter| filter != name) {
            continue;
        }
        if agents.len() >= MAX_AGENTS && !agents.contains_key(name) {
            return Err(E::Input);
        }
        let id = agents.entry(name.to_owned()).or_insert_with(|| alias(name));
        match accept(number, &row, id) {
            Ok(()) => scan.matched += 1,
            Err(code) => scan.warn(number, code),
        }
    }
    Ok(scan)
}

fn action(raw: &str) -> &'static str {
    match raw.to_ascii_lowercase().as_str() {
        "read" | "read_file" | "file.read" | "fs.read" | "filesystem.read" => "read",
        "write" | "write_file" | "file.write" | "fs.write" | "filesystem.write" => "write",
        "delete" | "delete_file" | "file.delete" | "fs.delete" | "filesystem.delete" => "delete",
        "list" | "list_dir" | "directory.list" | "fs.list" | "filesystem.list" => "list",
        "move" | "rename" | "file.move" | "fs.move" | "fs.rename" => "move",
        "execute" | "exec" | "tool.execute" | "command.execute" => "execute",
        "http.request" | "network.request" | "network" => "network",
        "llm.call" | "model.request" => "model",
        _ => "other",
    }
}

impl Research {
    pub fn offline_audit(
        file: Option<&Path>,
        stdin: Option<&str>,
        agent: Option<&str>,
        threshold: u64,
    ) -> Result<Value> {
        let text = input(file, stdin)?;
        let mut counts = BTreeMap::<String, usize>::new();
        let mut actions = BTreeMap::<&str, usize>::new();
        let (mut entries, mut refusals) = (Vec::new(), Vec::new());
        let (mut allowed, mut denied, mut other) = (0usize, 0usize, 0usize);
        let scan = scan(&text, agent, |line, row, id| {
            let result = row
                .get("result")
                .ok_or("missing_fields")?
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or("invalid_result")?;
            let op = row
                .get("action")
                .ok_or("missing_fields")?
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or("invalid_action")?;
            let action = action(op);
            let decision = match result.trim().to_ascii_lowercase().as_str() {
                "allowed" => {
                    allowed += 1;
                    "allowed"
                }
                "denied" => {
                    denied += 1;
                    "denied"
                }
                _ => {
                    other += 1;
                    "other"
                }
            };
            *counts.entry(id.to_owned()).or_default() += 1;
            *actions.entry(action).or_default() += 1;
            if entries.len() < LIMIT || (decision == "denied" && refusals.len() < LIMIT) {
                let mut entry =
                    json!({"line":line,"agent_id":id,"action":action,"result":decision});
                if let Some(timestamp) = row["timestamp"]
                    .as_str()
                    .filter(|v| v.len() <= 48)
                    .and_then(|v| {
                        time::OffsetDateTime::parse(
                            v,
                            &time::format_description::well_known::Rfc3339,
                        )
                        .ok()
                    })
                {
                    entry["recorded"] = json!(timestamp.unix_timestamp());
                }
                if decision == "denied" && refusals.len() < LIMIT {
                    refusals.push(entry.clone());
                }
                if entries.len() < LIMIT {
                    entries.push(entry);
                }
            }
            Ok(())
        })?;
        let mut anomalies = Vec::new();
        let mut total = 0usize;
        for (id, count) in counts {
            if count as u64 > threshold {
                total += 1;
                if anomalies.len() < LIMIT {
                    anomalies.push(json!({"type":"high_frequency","agent_id":id,"count":count}));
                }
            }
        }
        let matched = scan.matched;
        Ok(scan.finish(json!({
            "permission_audit":{"entries":entries,"total":matched,"truncated":matched>LIMIT,
                "allowed":allowed,"denied":denied,"other":other,"by_action":actions},
            "denied_actions":{"entries":refusals,"total":denied,"truncated":denied>LIMIT},
            "anomalies":anomalies,"anomaly_count":total,"anomalies_truncated":total>LIMIT,
            "anomaly_threshold":threshold,"frequency_scope":"per_agent_whole_input"
        })))
    }
}

#[derive(Default)]
struct Stats {
    total: u64,
    succeeded: u64,
    mean: f64,
    retries: u64,
    streak: usize,
}
#[derive(Default)]
struct Failures {
    total: usize,
    preview: Vec<Value>,
}
impl Failures {
    fn finish_streak(&mut self, id: &str, stats: &mut Stats) {
        let count = std::mem::take(&mut stats.streak);
        if count >= 3 {
            self.total += 1;
            if self.preview.len() < LIMIT {
                self.preview
                    .push(json!({"agent_id":id,"consecutive_failures":count}));
            }
        }
    }
}
fn one_decimal(n: f64) -> f64 {
    if n > f64::MAX / 10.0 {
        n
    } else {
        (10.0 * n).round() / 10.0
    }
}
impl Research {
    pub fn offline_performance(
        file: Option<&Path>,
        stdin: Option<&str>,
        agent: Option<&str>,
    ) -> Result<Value> {
        let text = input(file, stdin)?;
        let mut stats = BTreeMap::<String, Stats>::new();
        let mut failures = Failures::default();
        let scan = scan(&text, agent, |_, row, id| {
            if ["success", "duration_ms", "retries"]
                .iter()
                .any(|k| row.get(*k).is_none())
            {
                return Err("missing_fields");
            }
            let success = row["success"].as_bool().ok_or("invalid_success")?;
            let duration = row["duration_ms"]
                .as_f64()
                .filter(|v| v.is_finite() && *v >= 0.)
                .ok_or("invalid_duration")?;
            let retries = row["retries"].as_u64().ok_or("invalid_retries")?;
            let item = stats.entry(id.to_owned()).or_default();
            item.retries = item.retries.checked_add(retries).ok_or("invalid_retries")?;
            item.total += 1;
            // Avoid overflow when several valid finite durations are near f64::MAX.
            item.mean += (duration - item.mean) / item.total as f64;
            if success {
                item.succeeded += 1;
                failures.finish_streak(id, item);
            } else {
                item.streak += 1;
            }
            Ok(())
        })?;
        let mut rows = json!({});
        let count = stats.len();
        for (index, (id, mut item)) in stats.into_iter().enumerate() {
            failures.finish_streak(&id, &mut item);
            if index < LIMIT {
                rows[id] = json!({"total":item.total,"success":item.succeeded,
                    "success_rate":one_decimal(100.*item.succeeded as f64/item.total as f64),
                    "avg_duration_ms":one_decimal(item.mean),"total_retries":item.retries});
            }
        }
        Ok(scan.finish(
            json!({"stats":rows,"agent_count":count,"stats_truncated":count>LIMIT,
            "success_rate_unit":"percent","failures":failures.preview,
            "failure_count":failures.total,"failures_truncated":failures.total>LIMIT}),
        ))
    }
}
