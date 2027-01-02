//! Read-only inventory for the running copy. The only roots come from the
//! host executable and the open app. A receipt is data, never a path source.
#[cfg(test)]
mod tests;
use super::{
    APP, Error, GUI, LOCK, RECEIPT, Receipt, Result, hash_stream, inspect, open_regular,
    read_receipt,
};
use serde_json::{Value, json};
use std::{
    io::Read,
    path::{Component, Path, PathBuf},
};

#[derive(Clone, Copy)]
struct Check {
    ok: bool,
    status: &'static str,
    detail: &'static str,
}
impl Check {
    const fn pass(status: &'static str, detail: &'static str) -> Self {
        Self {
            ok: true,
            status,
            detail,
        }
    }
    const fn fail(status: &'static str, detail: &'static str) -> Self {
        Self {
            ok: false,
            status,
            detail,
        }
    }
    fn row(self, label: &'static str) -> Value {
        json!({"ok":self.ok,"status":self.status,"label":label,"detail":self.detail})
    }
}

const UNKNOWN: Check = Check::fail("unverified", "尚未核对文件归属。");
const BLOCKED: Check = Check::fail(
    "blocked",
    "无法确认完整归属，请保留现有文件并核对安装记录。",
);
const NOT_MANAGED: Check = Check::pass("unmanaged", "未登记移除操作，不自动删除任何文件。");
const PORTABLE: Check = Check::pass("portable", "当前程序可独立运行，无需安装记录。");
const INVALID: Check = Check::fail("invalid", "安装记录无效或不属于当前程序目录。");
const BUSY: Check = Check::fail("busy", "检测到安装操作标记。请等待操作结束后复查。");

struct Inventory {
    mode: &'static str,
    receipt: Check,
    current: Check,
    cli: Check,
    gui: Check,
    removal: Check,
    owned: bool,
}

fn safe_directory(path: &Path) -> Result<PathBuf> {
    if !path.is_absolute() || path.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(Error::Invalid(super::BAD_PATH));
    }
    #[cfg(windows)]
    super::check_windows_path(path)?;
    // Stop at the first link, before inspecting anything below it.
    for parent in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        if !inspect(parent)?.is_some_and(|m| m.is_dir()) {
            return Err(Error::Invalid(super::BAD_PATH));
        }
    }
    path.canonicalize().map_err(super::io_error)
}

fn same_name(exe: &Path, name: &str) -> bool {
    exe.file_name().is_some_and(|file| {
        if cfg!(windows) {
            file.eq_ignore_ascii_case(name)
        } else {
            file == name
        }
    })
}

fn digest_format(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn component(root: &Path, name: &str, expected: Option<&str>) -> Check {
    let path = root.join(name);
    let Ok(info) = inspect(&path) else {
        return Check::fail("unsafe", "文件是链接或无法安全访问。");
    };
    let Some(expected) = expected else {
        return if info.is_some() {
            Check::fail("unexpected", "存在未登记的同名文件，不会将其视为安装组件。")
        } else {
            Check::pass("not_required", "此安装类型不包含该组件。")
        };
    };
    let Some(info) = info else {
        return Check::fail("missing", "缺少已登记的程序文件。");
    };
    if !info.is_file() || info.len() == 0 {
        return Check::fail("invalid", "程序位置不是有效的非空文件。");
    }
    // Bound the I/O even if a file grows during the check or has been
    // replaced with a sparse file much larger than a release artifact.
    const LIMIT: u64 = 512 * 1024 * 1024;
    if info.len() > LIMIT {
        return Check::fail("oversized", "文件过大，未核对摘要。");
    }
    let Ok(file) = open_regular(&path) else {
        return Check::fail("unsafe", "无法验证文件是否独立，已停止核对。");
    };
    let mut reader = file.take(info.len() + 1);
    match hash_stream(&mut reader) {
        Ok(actual) if actual == expected && reader.limit() == 1 => {
            Check::pass("verified", "文件摘要与安装记录一致。")
        }
        Ok(_) => Check::fail("changed", "文件已变化，与安装记录不一致。"),
        Err(_) => Check::fail("unreadable", "无法读取程序文件。"),
    }
}

impl Inventory {
    fn stopped(receipt: Check, current: Check) -> Self {
        Self {
            mode: "unverified",
            receipt,
            current,
            cli: UNKNOWN,
            gui: UNKNOWN,
            removal: BLOCKED,
            owned: false,
        }
    }

    fn portable(current: Check) -> Self {
        let optional = Check::pass("not_managed", "便携模式不要求相邻程序。");
        Self {
            mode: "portable",
            receipt: PORTABLE,
            current,
            cli: optional,
            gui: optional,
            removal: NOT_MANAGED,
            owned: false,
        }
    }

    fn scan(exe: &Path) -> Result<Self> {
        #[cfg(windows)]
        super::check_windows_path(exe)?;
        let root = safe_directory(exe.parent().ok_or(Error::Internal)?)?;
        let active = inspect(exe)?.is_some_and(|m| m.is_file() && m.len() > 0);
        let current = if active {
            Check::pass("present", "本机启动程序可用。")
        } else {
            Check::fail("missing", "当前程序文件已移除、移动或不可用。")
        };
        let cli = same_name(exe, APP);
        let gui = same_name(exe, GUI);
        if !cli && !gui {
            return Ok(Self::portable(current));
        }
        if inspect(&root.join(LOCK))?.is_some() {
            return Ok(Self::stopped(BUSY, current));
        }
        let record = root.join(RECEIPT);
        let Some(meta) = inspect(&record)? else {
            if !active && inspect(&root.join(APP))?.is_none() && inspect(&root.join(GUI))?.is_none()
            {
                let mut removed = Self::stopped(
                    Check::fail("absent", "程序和安装记录均已不在原位置。"),
                    current,
                );
                removed.mode = "absent";
                removed.removal = Check::pass("absent", "未发现可移除的登记组件。");
                return Ok(removed);
            }
            return Ok(Self::portable(current));
        };
        let legacy = root.join(".supermedicine");
        if inspect(&legacy)?.is_some() && inspect(&legacy.join("install-record.json"))?.is_some() {
            return Ok(Self::stopped(
                Check::fail("conflict", "同时发现旧版安装记录，无法确认程序归属。"),
                current,
            ));
        }
        if !meta.is_file() || !(1..=16384).contains(&meta.len()) {
            return Ok(Self::stopped(INVALID, current));
        }
        let Ok(receipt) = read_receipt(&record) else {
            return Ok(Self::stopped(INVALID, current));
        };
        if !valid(&receipt, &root) {
            return Ok(Self::stopped(INVALID, current));
        }
        let cli_check = component(&root, APP, Some(&receipt.sha256));
        let gui_check = component(&root, GUI, receipt.gui_sha256.as_deref());
        // An update may have started while large components were being hashed.
        // Never acquire the installer lock or turn a diagnostic into an approval.
        if inspect(&root.join(LOCK))?.is_some()
            || read_receipt(&record).ok().as_ref() != Some(&receipt)
        {
            return Ok(Self::stopped(BUSY, current));
        }
        let owned = active && cli_check.ok && gui_check.ok && (cli || receipt.gui_sha256.is_some());
        Ok(Self {
            mode: if receipt.schema == 1 {
                "installed_cli"
            } else {
                "installed_desktop"
            },
            receipt: Check::pass("matched", "产品、安装目录和组件登记一致。"),
            current,
            cli: cli_check,
            gui: gui_check,
            removal: if owned {
                Check::pass(
                    "confirmation_required",
                    "已核对登记文件。移除须关闭程序并从外部副本另行确认，研究数据保留。",
                )
            } else {
                BLOCKED
            },
            owned,
        })
    }
}

fn valid(receipt: &Receipt, root: &Path) -> bool {
    root.parent().is_some()
        && receipt.matches_target(root)
        && receipt.version == env!("CARGO_PKG_VERSION")
        && receipt.target.as_os_str() == root.as_os_str()
        && digest_format(&receipt.sha256)
        && receipt.gui_sha256.as_deref().is_none_or(digest_format)
}

fn report(exe: Option<&Path>, data_root: &Path, checked_at: &str, workspaces: usize) -> Value {
    let files = exe
        .and_then(|p| Inventory::scan(p).ok())
        .unwrap_or_else(|| {
            Inventory::stopped(
                Check::fail("unsafe", "未能安全检查安装目录或记录。"),
                Check::fail("unverified", "未能核对当前程序位置。"),
            )
        });
    let data_ready=safe_directory(data_root).is_ok() && ["library.sqlite3","research.sqlite3"].iter()
        .all(|name|matches!(inspect(&data_root.join(name)), Ok(Some(m)) if m.is_file() && m.len()>0));
    let resources = crate::web::embedded_inventory();
    let present = resources.values().filter(|&&pass| pass).count();
    let resources_ok = present == resources.len() && present != 0;
    let checks = json!({
        "entrypoints":files.current.row("启动程序"),
        "installation":files.receipt.row("安装记录"),
        "cli":files.cli.row("命令行程序"),
        "gui":files.gui.row("图形工作台"),
        "removal":files.removal.row("程序移除"),
        "resources":{"ok":resources_ok,"label":"内嵌资源","detail":format!("{} / {} 项通过格式与引用检查",present,resources.len())},
        "data_root":{"ok":data_ready,"label":"本机数据","detail":if data_ready{"已找到持久化文献库与运行记录。"}else{"本机数据目录或数据库文件不可用。"}},
        "library":{"ok":true,"label":"本地文献库","detail":format!("{workspaces} 个工作区")},
        "runtime":{"ok":true,"label":"运行记录","detail":"研究审计与检索服务检查通过。"}
    });
    let ok = checks
        .as_object()
        .is_some_and(|rows| rows.values().all(|row| row["ok"] == true));
    json!({"ok":ok,"mode":files.mode,"checked_at":checked_at,"checks":checks,
        "resources":resources,"owned":files.owned,
        "removal":{"status":files.removal.status,"preserve_user_data":true},
        "audit":{"scope":"current_executable","read_only":true},
        "database":{"persistence":"required","ephemeral_fallback":false},
        "required_runtime":{"harness":{"healthy":true},"rag":{"healthy":true}}})
}

/// Called after the application has verified both database services.
pub(crate) fn diagnose(data_root: &Path, checked_at: &str, workspaces: usize) -> Value {
    report(
        std::env::current_exe().ok().as_deref(),
        data_root,
        checked_at,
        workspaces,
    )
}
