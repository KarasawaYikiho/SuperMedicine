//! Local review queue. A confirmation changes the state of the exact preview
//! the user saw. Nothing here evaluates input, invokes a tool or opens a path.
#[cfg(test)]
mod tests;

use crate::{
    app::{Error, Result},
    library::{Library, LibraryError},
    research::sensitive_input,
};
use rusqlite::{OptionalExtension, Row, Transaction, params};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

type DbResult<T> = std::result::Result<T, LibraryError>;
const BAD: Error = Error::Invalid("请填写 1 到 4000 字的工作说明，移除敏感信息并选择有效的模板。");

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    instruction: String,
    #[serde(rename = "type", default = "default_kind")]
    kind: String,
    workspace_id: Option<String>,
    instance_id: Option<String>,
}

fn default_kind() -> String {
    "markdown".to_owned()
}

// Bind approval to both the immutable preview digest and the version shown.
// Recreating the same request after deletion also gets a fresh random key.
struct Ticket<'a> {
    key: &'a str,
    checksum: &'a str,
    revision: u8,
    workspace: Option<&'a str>,
}

fn ticket(id: &str) -> Result<Ticket<'_>> {
    let (identity, tail) = id
        .strip_prefix("recommendation-")
        .and_then(|s| s.split_once('_'))
        .ok_or(Error::Missing)?;
    let (key, checksum) = identity.split_once('-').ok_or(Error::Missing)?;
    let (version, ws) = tail.split_once('_').ok_or(Error::Missing)?;
    if key.len() != 32
        || checksum.len() != 64
        || !key
            .bytes()
            .chain(checksum.bytes())
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        || ws.len() > 128
        || ws.starts_with('-')
        || ws.ends_with('-')
        || !ws
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err(Error::Missing);
    }
    let revision = match version {
        "1" => 1,
        "2" => 2,
        _ => return Err(Error::Missing),
    };
    Ok(Ticket {
        key,
        checksum,
        revision,
        workspace: (!ws.is_empty()).then_some(ws),
    })
}

pub fn owner(id: &str) -> Result<Option<&str>> {
    Ok(ticket(id)?.workspace)
}

fn digest(text: &str) -> String {
    crate::checksum::sha256(text.as_bytes())
}

fn valid(kind: &str, text: &str) -> bool {
    matches!(kind, "markdown" | "python_tool" | "r_tool")
        && !text.is_empty()
        && text.chars().count() <= 4000
        && !sensitive_input(text)
        && !text.contains(['\r', '\u{2028}', '\u{2029}'])
}

// Never interpolate an instruction into a program. Indented Markdown keeps
// even closing fences, remote image links and raw HTML in a literal block.
// Keep this renderer stable for stored v1 bundles when adding new templates.
fn preview_v1(kind: &str, text: &str, ws: Option<&str>) -> String {
    let note = text
        .lines()
        .map(|line| format!("    {line}\n"))
        .collect::<String>();
    let plan = [
        "核对资料来源、适用范围和使用权限。",
        "列出预期结果、检查方法和需要记录的例外情况。",
        "请第二位复核人检查依据并记录反馈，再决定是否采用。",
    ];
    let mut markdown = format!("# 工作说明\n\n{note}\n## 复核计划\n\n");
    for step in &plan {
        markdown.push_str(&format!("- [ ] {step}\n"));
    }
    markdown.push_str("\n## 复核记录\n\n- 复核人及日期\n- 依据和限制\n- 结论及后续修改\n");
    let file = |name: &str, body: &str| {
        json!({
            "path":name,"download_name":name,"content":body,"sha256":digest(body),
            "artifact_type":kind,"exists":false
        })
    };
    let mut files = Vec::new();
    let template = match kind {
        "python_tool" => Some(("template.py.txt", "# Python")),
        "r_tool" => Some(("template.R.txt", "# R")),
        _ => None,
    };
    if let Some((name, title)) = template {
        let body = format!(
            "{title} review template\n# Inputs and permissions\n# Expected result\n# Validation cases\n# Reviewer and decision\n"
        );
        files.push(file(name, &body));
        markdown.push_str("\n附带的纯文本模板只含注释，供人工补充说明。\n");
    }
    files.push(file("review.md", &markdown));
    json!({"version":1,"workspace_id":ws,"artifact_type":kind,"artifacts":files,
        "plan":{"steps":plan,"written_files":[],"executes_code":false}})
    .to_string()
}

struct Entry {
    key: String,
    workspace: Option<String>,
    kind: String,
    instruction: String,
    revision: u8,
    bundle: String,
    checksum: String,
    confirmed: Option<String>,
}

impl Entry {
    fn read(r: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            key: r.get(0)?,
            workspace: r.get(1)?,
            kind: r.get(2)?,
            instruction: r.get(3)?,
            revision: r.get(4)?,
            bundle: r.get(5)?,
            checksum: r.get(6)?,
            confirmed: r.get(7)?,
        })
    }
    fn id(&self) -> String {
        format!(
            "recommendation-{}-{}_{}_{}",
            self.key,
            self.checksum,
            self.revision,
            self.workspace.as_deref().unwrap_or_default()
        )
    }
    fn verify(&self) -> DbResult<()> {
        if !valid(&self.kind, &self.instruction)
            || ticket(&self.id()).is_err()
            || digest(&self.bundle) != self.checksum
            || preview_v1(&self.kind, &self.instruction, self.workspace.as_deref()) != self.bundle
            || !matches!(
                (self.revision, self.confirmed.is_some()),
                (1, false) | (2, true)
            )
        {
            return Err(LibraryError::Integrity);
        }
        Ok(())
    }
    fn summary(&self) -> Value {
        json!({"id":self.id(),"workspace_id":self.workspace,"type":self.kind,
            "instruction":self.instruction,"revision":self.revision,
            "status":if self.revision==1 {"pending"} else {"success"}})
    }
}

fn entries(lib: &Library, ws: Option<&str>) -> Result<Value> {
    let rows = lib.transaction(ws, false, |tx| {
        let mut stmt = tx.prepare(
            "SELECT key,workspace,kind,instruction,revision,bundle,digest,confirmed_at FROM recommendations
             WHERE ?1 IS NULL OR workspace=?1 ORDER BY created_at DESC,key",
        )?;
        let rows = stmt.query_map([ws], Entry::read)?;
        let mut summaries = Vec::new();
        for row in rows {
            let item = row?;
            item.verify()?;
            summaries.push(item.summary());
        }
        Ok(summaries)
    })?;
    Ok(Value::Array(rows))
}

/// The local CLI may enumerate all queues. Web calls use list_for so the
/// workspace binding and the list read take place in the same transaction.
pub fn list(lib: &Library) -> Result<Value> {
    entries(lib, None)
}

pub fn list_for(lib: &Library, ws: &str) -> Result<Value> {
    entries(lib, Some(ws))
}

fn detail(tx: &Transaction<'_>, key: &str, ws: Option<&str>) -> DbResult<Option<Value>> {
    let row = tx
        .query_row(
            "SELECT key,workspace,kind,instruction,revision,bundle,digest,confirmed_at,created_at
         FROM recommendations WHERE key=?1 AND workspace IS ?2",
            params![key, ws],
            |r| Ok((Entry::read(r)?, r.get::<_, String>(8)?)),
        )
        .optional()?;
    let Some((entry, created)) = row else {
        return Ok(None);
    };
    entry.verify()?;
    let mut result: Value =
        serde_json::from_str(&entry.bundle).map_err(|_| LibraryError::Integrity)?;
    let mut record = entry.summary();
    let done = entry.confirmed.is_some();
    record["created_at"] = json!(created);
    record["confirmed_at"] = json!(entry.confirmed);
    record["sha256"] = json!(entry.checksum);
    record["source"] = json!({"kind":"manual"});
    record["output"] = result["artifacts"][0]["download_name"].clone();
    result["status"] = json!(if done { "success" } else { "preview" });
    result["mode"] = json!(if done { "confirmed" } else { "preview" });
    result["message"] = json!(if done {
        "已确认。可按建议文件名下载文本，程序未执行任何脚本。"
    } else {
        "请核对工作说明和复核计划，确认后即可下载文本。"
    });
    result["download_ready"] = json!(done);
    record["result"] = result;
    Ok(Some(record))
}

pub fn generate(lib: &Library, body: Value) -> Result<Value> {
    let request: Request = serde_json::from_value(body).map_err(|_| BAD)?;
    let kind = request.kind.as_str();
    let text = request
        .instruction
        .trim()
        .replace("\r\n", "\n")
        .replace('\r', "\n");
    let ws = request.workspace_id.as_deref();
    if !valid(kind, &text) {
        return Err(BAD);
    }
    let bound;
    let lib = if let Some(instance) = request.instance_id {
        bound = lib.for_workspace(ws.ok_or(BAD)?, &instance);
        &bound
    } else {
        lib
    };
    let bundle = preview_v1(kind, &text, ws);
    let value = lib.transaction(ws, true, |tx| {
        let existing: Option<String> = tx
            .query_row(
                "SELECT key FROM recommendations WHERE workspace IS ?1 AND kind=?2 AND instruction=?3",
                params![ws, kind, text],
                |r| r.get(0),
            )
            .optional()?;
        let key = if let Some(key) = existing {
            key
        } else {
            let key = Uuid::new_v4().simple().to_string();
            tx.execute(
                "INSERT INTO recommendations(key,workspace,kind,instruction,bundle,digest)
                 VALUES(?1,?2,?3,?4,?5,?6)",
                params![key, ws, kind, text, bundle, digest(&bundle)],
            )?;
            key
        };
        detail(tx, &key, ws)?.ok_or(LibraryError::Integrity)
    })?;
    Ok(value)
}

fn read_or_confirm(lib: &Library, id: &str, approve: bool) -> Result<Value> {
    let ref_id = ticket(id)?;
    let value = lib.transaction(ref_id.workspace, approve, |tx| {
        let Some(value) = detail(tx, ref_id.key, ref_id.workspace)? else {
            return Ok(None);
        };
        if value["sha256"] != ref_id.checksum {
            return Err(LibraryError::ConfirmationMismatch);
        }
        if value["revision"] == 2 {
            // A lost response may be retried using the original preview ID.
            return Ok(Some(value));
        }
        if ref_id.revision != 1 {
            return Ok(None);
        }
        if !approve {
            return Ok(Some(value));
        }
        let changed = tx.execute(
            "UPDATE recommendations SET revision=2,confirmed_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
             WHERE key=?1 AND workspace IS ?2 AND revision=1 AND digest=?3",
            params![ref_id.key, ref_id.workspace, value["sha256"].as_str()],
        )?;
        if changed != 1 {
            return Err(LibraryError::ConfirmationMismatch);
        }
        detail(tx, ref_id.key, ref_id.workspace)
    })?;
    value.ok_or(Error::Missing)
}

pub fn show(lib: &Library, id: &str) -> Result<Value> {
    read_or_confirm(lib, id, false)
}

pub fn confirm(lib: &Library, id: &str) -> Result<Value> {
    read_or_confirm(lib, id, true)
}

pub fn delete(lib: &Library, id: &str, confirm: &str) -> Result<Value> {
    if id != confirm {
        return Err(LibraryError::ConfirmationMismatch.into());
    }
    let ref_id = ticket(id)?;
    let removed = lib.transaction(ref_id.workspace, true, |tx| {
        let Some(value) = detail(tx, ref_id.key, ref_id.workspace)? else {
            return Ok(false);
        };
        if value["id"] != id {
            return Err(LibraryError::ConfirmationMismatch);
        }
        let changed = tx.execute(
            "DELETE FROM recommendations WHERE key=?1 AND workspace IS ?2 AND revision=?3",
            params![ref_id.key, ref_id.workspace, ref_id.revision],
        )?;
        Ok(changed == 1)
    })?;
    if !removed {
        return Err(Error::Missing);
    }
    Ok(json!({"success":true,"id":id,"message":"本地候选记录已删除，下载的副本不受影响。"}))
}
