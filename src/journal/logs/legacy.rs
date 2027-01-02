//! User-selected application logs and v1/v2 reports only. Recognized metadata is
//! inert history, never an original application audit or an authority to act.
use super::{
    Entry, Error, Library, MANUAL, Origin, Result, event, identifier, insert, level, maximum,
    preference, redact, trim,
};
use crate::{checksum::sha256, library::read_log_source};
use regex::Regex;
use serde_json::{Value, json};
use std::{path::Path, sync::LazyLock};
use time::{
    OffsetDateTime, PrimitiveDateTime, format_description::well_known::Rfc3339,
    macros::format_description,
};

const BAD: Error = Error::InvalidLog;
const MAX: usize = 10_000;

pub(super) fn valid_time(text: &str) -> bool {
    if text.len() > 48 || !text.is_ascii() {
        return false;
    }
    OffsetDateTime::parse(text, &Rfc3339).is_ok()
        || PrimitiveDateTime::parse(
            text,
            format_description!("[year]-[month]-[day] [hour]:[minute]:[second].[subsecond]"),
        )
        .is_ok()
        || PrimitiveDateTime::parse(
            text,
            format_description!("[year]-[month]-[day] [hour]:[minute]:[second]"),
        )
        .is_ok()
}
fn text<'a>(record: &'a Value, key: &str) -> Result<&'a str> {
    record[key]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or(BAD)
}
fn fallback(raw: &[u8]) -> String {
    format!("legacy-{}", &sha256(raw)[..20])
}
fn source(raw: &str) -> String {
    identifier(raw).unwrap_or("legacy").to_owned()
}
fn message(raw: &str) -> Result<String> {
    if raw.trim().is_empty() || raw.chars().count() > MAX {
        return Err(BAD);
    }
    Ok(redact(raw))
}

fn json_rows(bytes: &[u8]) -> Result<Vec<(String, Entry)>> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| BAD)?;
    if value
        .get("log_type")
        .is_some_and(|v| v != "supermedicine.log_report")
        || value
            .get("schema_version")
            .is_some_and(|v| v != 1 && v != 2)
        || (value["schema_version"] == 2 && value["log_type"] != "supermedicine.log_report")
    {
        return Err(BAD);
    }
    let report = text(&value, "report_id")?;
    if report.len() > 256 || !valid_time(text(&value, "created_at")?) {
        return Err(BAD);
    }
    let session = match &value["session_id"] {
        Value::Null => fallback(report.as_bytes()),
        Value::String(s) => identifier(s)?.to_owned(),
        _ => return Err(BAD),
    };
    let records = if let Some(items) = value.get("records") {
        items.as_array().ok_or(BAD)?.as_slice()
    } else if value["schema_version"] != 2 {
        std::slice::from_ref(&value)
    } else {
        return Err(BAD);
    };
    if records.is_empty()
        || records.len() > MAX
        || value.get("entry_count").is_some_and(|v| v != records.len())
    {
        return Err(BAD);
    }
    let mut result = Vec::new();
    for (i, record) in records.iter().enumerate() {
        if !record["session_id"].is_null() && record["session_id"] != session {
            return Err(BAD);
        }
        let id = record["entry_id"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| i.to_string());
        if id.len() > 256 || id.is_empty() {
            return Err(BAD);
        }
        let key = sha256(
            serde_json::to_string(&(report, &session, id))
                .map_err(|_| BAD)?
                .as_bytes(),
        );
        let item = Entry {
            id: 0,
            created_at: text(record, "created_at")?.to_owned(),
            session_id: session.clone(),
            level: level(record["severity"].as_str().unwrap_or("INFO"))?.into(),
            event: event(record["event"].as_str().unwrap_or("LOG_REPORT_ENTRY"))?.into(),
            source: source(
                record["source"]
                    .as_str()
                    .or_else(|| record["module"].as_str())
                    .unwrap_or("legacy"),
            ),
            module: record["module"].as_str().map(source),
            origin: Origin::Legacy,
            message: message(text(record, "message")?)?,
        };
        item.validate()?;
        result.push((key, item));
    }
    Ok(result)
}

fn lines(bytes: &[u8]) -> Result<Vec<(String, Entry)>> {
    static CURRENT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"^\[(?<level>[A-Z]+)\](?<event>[A-Z][A-Z0-9_]*): (?<message>.*)\t\[(?<time>[^\]]+)\] \[(?<surface>[A-Z0-9_-]+)\] \[(?<module>[A-Za-z0-9_.-]+)\]$"
    ).unwrap()
    });
    static PRIOR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"^\[(?<time>[^\]]+)\] \[(?<level>[A-Z]+)\] \[(?<surface>[A-Z0-9_-]+)\] \[(?<module>[^\]]+)\] (?<message>.*)$"
    ).unwrap()
    });
    let text = std::str::from_utf8(bytes).map_err(|_| BAD)?;
    let mut out = Vec::new();
    let group = fallback(text.lines().next().ok_or(BAD)?.as_bytes());
    let mut block = false;
    for (index, line) in text.lines().enumerate() {
        if index >= MAX || line.len() > 65536 {
            return Err(BAD);
        }
        let c = CURRENT
            .captures(line)
            .or_else(|| PRIOR.captures(line))
            .ok_or(BAD)?;
        let module = &c["module"];
        let direct = module.strip_prefix("session.");
        let session = direct.map(identifier).transpose()?.unwrap_or(&group);
        let code = c
            .name("event")
            .map(|m| m.as_str())
            .unwrap_or(if direct.is_some() {
                MANUAL
            } else {
                "APPLICATION_EVENT"
            });
        let raw = &c["message"];
        block |= raw.contains("-----BEGIN ") && raw.contains("KEY-----");
        let content = if block {
            "已省略可能含凭据的日志内容".to_owned()
        } else if raw.is_empty() {
            "（空行）".to_owned()
        } else {
            message(raw)?
        };
        if raw.contains("-----END ") && raw.contains("KEY-----") {
            block = false
        }
        let item = Entry {
            id: 0,
            created_at: c["time"].into(),
            session_id: session.into(),
            level: level(&c["level"])?.into(),
            event: event(code)?.into(),
            source: source(&c["surface"].to_ascii_lowercase()),
            module: Some(source(module)),
            origin: Origin::Legacy,
            message: content,
        };
        item.validate()?;
        let key = sha256(format!("{group}:{index}:{line}").as_bytes());
        out.push((key, item));
    }
    if out.is_empty() {
        return Err(BAD);
    }
    Ok(out)
}

impl Library {
    pub fn import_log(&self, file: &Path, confirm: bool) -> Result<Value> {
        if !confirm {
            return Err(Error::ConfirmationMismatch);
        }
        let extension = file
            .extension()
            .and_then(|e| e.to_str())
            .ok_or(BAD)?
            .to_ascii_lowercase();
        if !matches!(extension.as_str(), "log" | "json") {
            return Err(BAD);
        }
        let raw = read_log_source(file)?;
        let bytes = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&raw);
        let mut rows = if extension == "json" {
            json_rows(bytes)?
        } else {
            lines(bytes)?
        };
        if raw != read_log_source(file)? {
            return Err(BAD);
        }
        self.transaction(None, true, |tx| {
            let limit = preference(tx, "log-limit", 1 << 30)?;
            let mut bytes = 0_i64;
            let mut imported = 0;
            let mut id = maximum(tx)?;
            for (key, row) in &mut rows {
                let exists: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM journal_details WHERE import_key=?1)",
                    [&*key],
                    |r| r.get(0),
                )?;
                if exists {
                    continue;
                }
                bytes += row.bytes() as i64;
                if bytes > limit {
                    return Err(BAD);
                }
                id = id.checked_add(1).ok_or(BAD)?;
                insert(tx, row, id, Some(key))?;
                imported += 1;
            }
            if imported > 0 {
                trim(tx, limit)?;
            }
            Ok(json!({"imported":imported,"duplicates":rows.len()-imported,"origin":"legacy","verified":false}))
        })
    }
}
