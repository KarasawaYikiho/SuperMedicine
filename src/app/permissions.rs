//! Explicit policy for path previews and the CLI metadata reader. It does not
//! give models or browsers filesystem capabilities or replace tool approvals.
mod path;
mod store;
#[cfg(test)]
mod tests;

use super::{App, Error, Result};
pub(super) use path::data_root;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const SCOPE: &str = "路径策略用于访问检查和命令行文件信息核对。网页和模型不能据此打开文件或执行命令。用户主动导入文件、运行脚本及模型联网仍按各自的授权流程处理。";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Sandbox,
    Conservative,
    Full,
}
impl Mode {
    fn parse(name: &str) -> Result<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "sandbox" | "safe" => Ok(Self::Sandbox),
            "conservative" => Ok(Self::Conservative),
            "full" | "complete" => Ok(Self::Full),
            _ => Err(Error::Invalid("请选择沙盒、保守或完全访问模式。")),
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Sandbox => "sandbox",
            Self::Conservative => "conservative",
            Self::Full => "full",
        }
    }
}

struct Policy {
    mode: Mode,
    roots: Vec<(PathBuf, String)>,
}

struct Decision {
    status: &'static str,
    reason: &'static str,
    message: &'static str,
}
impl Decision {
    fn allow(reason: &'static str, message: &'static str) -> Self {
        Self {
            status: "allowed",
            reason,
            message,
        }
    }
    fn deny(reason: &'static str, message: &'static str) -> Self {
        Self {
            status: "denied",
            reason,
            message,
        }
    }
}

fn operation(raw: &str) -> Result<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "read" | "list" => Ok("read"),
        "write" | "create" | "update" => Ok("write"),
        "delete" | "remove" => Ok("delete"),
        "execute" | "exec" => Ok("execute"),
        _ => Err(Error::Invalid("请选择读取、写入、删除或执行。")),
    }
}

impl Policy {
    fn summary(&self) -> Value {
        json!({"mode":self.mode.name(),"full_mode_confirmed":self.mode==Mode::Full,
               "status":SCOPE,"root_count":self.roots.len()})
    }
    fn decide(&self, base: &Path, path: &Path, op: &str) -> Decision {
        use Decision as D;
        let internal = path.starts_with(base);
        match self.mode {
            Mode::Full => D::allow(
                "full_mode_explicitly_confirmed_current_user_access",
                "完全访问已确认，仍受当前用户的系统权限限制。",
            ),
            Mode::Sandbox if !internal => D::deny(
                "sandbox_path_must_remain_inside_project_root",
                "沙盒模式禁止访问数据目录外的路径。",
            ),
            Mode::Sandbox if op == "read" => D::allow(
                "sandbox_project_read_allowed",
                "沙盒模式允许读取数据目录内的普通文件。",
            ),
            Mode::Sandbox if op != "write" => D::deny(
                "sandbox_blocks_delete_and_execute_operations",
                "沙盒模式禁止删除和执行。",
            ),
            Mode::Sandbox => {
                if !path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|ext| {
                        ["md", "txt", "py"]
                            .iter()
                            .any(|ok| ext.eq_ignore_ascii_case(ok))
                    })
                {
                    D::deny(
                        "sandbox_file_type_not_allowed",
                        "沙盒模式仅允许生成 Markdown、纯文本或 Python 源文件。",
                    )
                } else if !["generated", "self_evolution", "tools/generated"]
                    .iter()
                    .any(|dir| path.starts_with(base.join(dir)))
                {
                    D::deny(
                        "sandbox_write_scope_not_allowed",
                        "沙盒模式仅允许写入指定生成目录。",
                    )
                } else {
                    D::allow(
                        "sandbox_write_scope_and_file_type_allowed",
                        "符合沙盒生成目录和文件类型要求。",
                    )
                }
            }
            Mode::Conservative if internal => D::allow(
                "project_path_allowed_in_conservative_mode",
                "位于数据目录内。",
            ),
            Mode::Conservative if self.grant(path).is_some() => D::allow(
                "external_directory_explicitly_authorized",
                "路径位于已授权的外部目录内。",
            ),
            Mode::Conservative if op == "read" => Decision {
                status: "prompt_required",
                reason: "external_read_requires_user_authorization",
                message: "读取前需要明确授权该外部目录。",
            },
            Mode::Conservative => D::deny(
                "external_write_requires_authorized_directory",
                "保守模式禁止对未授权的外部路径进行此操作。",
            ),
        }
    }
    fn grant(&self, path: &Path) -> Option<&(PathBuf, String)> {
        self.roots
            .iter()
            .filter(|(root, _)| path.starts_with(root))
            .max_by_key(|(root, _)| root.components().count())
    }
}

impl App {
    pub(crate) fn permission_summary(&self) -> Result<Value> {
        Ok(self.policy()?.summary())
    }

    pub fn permission_status(&self) -> Result<Value> {
        let policy = self.policy()?;
        let mut result = policy.summary();
        result["authorized_external_roots"] =
            json!(policy.roots.iter().map(|(p, _)| p).collect::<Vec<_>>());
        Ok(result)
    }

    pub fn permission_mode(&self, mode: &str, confirm_full: bool) -> Result<Value> {
        let mode = Mode::parse(mode)?;
        if mode == Mode::Full && !confirm_full {
            return Err(Error::Invalid("完全访问需要明确确认，请核对风险后再选择。"));
        }
        self.save_mode(mode)
    }

    fn external_root(&self, input: &str) -> Result<PathBuf> {
        let candidate = path::parse(input, None)?;
        if candidate.parent().is_none()
            || candidate.starts_with(&self.data_root)
            || self.data_root.starts_with(&candidate)
        {
            return Err(Error::Invalid(
                "请选择独立于数据目录的外部目录，不可授权磁盘根目录或数据目录的上级。",
            ));
        }
        Ok(candidate)
    }

    /// Direct CLI grant or a single-use, five-minute proof to present in Web.
    pub fn permission_authorize(&self, input: &str, prepare: bool) -> Result<Value> {
        let root = self.external_root(input)?;
        let identity = path::directory(&root)?;
        // Resolve aliases such as Windows short names only on the local CLI
        // and only after the full path has passed the link checks.
        let resolved = data_root(&root)?;
        if resolved.starts_with(&self.data_root) || self.data_root.starts_with(&resolved) {
            return Err(path::BAD);
        }
        self.save_root(&root, &identity, prepare)
    }

    /// Does not touch the target path, even for a valid ticket. An actual local
    /// operation must revalidate the recorded directory identity on every call.
    pub(crate) fn permission_redeem(&self, input: &str, code: &str) -> Result<Value> {
        let root = self.external_root(input)?;
        self.redeem(&root, code)
    }

    pub fn permission_revoke(&self, input: &str) -> Result<Value> {
        let root = path::parse(input, None)?;
        self.remove_root(&root)
    }

    pub(crate) fn permission_preview(&self, input: &str, op: &str) -> Result<Value> {
        self.permission_decision(input, op, false, false)
    }
    pub fn permission_check(&self, input: &str, op: &str) -> Result<Value> {
        self.permission_decision(input, op, true, false)
    }
    pub fn permission_inspect(&self, input: &str) -> Result<Value> {
        self.permission_decision(input, "read", true, true)
    }

    fn permission_decision(
        &self,
        input: &str,
        op: &str,
        local: bool,
        inspect: bool,
    ) -> Result<Value> {
        let op = operation(op)?;
        let path = path::parse(input, Some(&self.data_root))?;
        let policy = self.policy()?;
        let mut decision = policy.decide(&self.data_root, &path, op);
        let mut size = None;
        if local && decision.status == "allowed" {
            let grant = policy
                .grant(&path)
                .filter(|_| policy.mode == Mode::Conservative);
            let valid = grant
                .is_none_or(|(dir, id)| path::directory(dir).is_ok_and(|actual| actual == *id));
            if !valid {
                decision =
                    Decision::deny("directory_changed", "授权目录已变更，请撤销后重新核对。");
            } else {
                match path::inspect(&path) {
                    Ok(Some(entry)) if entry.file => size = Some(entry.size),
                    Ok(_) if !inspect => {}
                    _ => {
                        decision = Decision::deny(
                            "unavailable_path",
                            "无法核对普通文件，请检查目录和链接。",
                        )
                    }
                }
            }
        }
        if inspect && decision.status != "allowed" {
            return Err(Error::FileAccessDenied);
        }
        let mut result = json!({"status":decision.status,"allowed":decision.status=="allowed","mode":policy.mode.name(),
            "operation":op,"reason":decision.reason,"message":decision.message,
            "preview":!local,"helper":"路径检查不执行请求的操作，也不验证当前用户的系统权限。"});
        if inspect {
            result["size_bytes"] = json!(size.ok_or(Error::FileAccessDenied)?);
            result["helper"] = json!("仅核对普通文件的字节数，未读取文件内容。");
        }
        Ok(result)
    }
}
