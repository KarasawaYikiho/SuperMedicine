//! Local manifest review, confirmed import, and argument validation.
//! Preflight never invokes a script and returns no executable approval.
mod native;
use super::{App, Error, Focus, Library, Result, Runtime, Screen, Workspace, field};
use crate::external::{self, Invocation};
use crate::tools;
#[cfg(test)]
use serde_json::json;
use std::path::PathBuf;
#[path = "../../shared/tool_state.rs"]
mod state;
use state::ToolState;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Filter {
    #[default]
    All,
    Rust,
    Python,
    R,
}

const HELP: &str = concat!(
    "list all · list rust · list python · list r\n",
    "+ID 添加内置工具，show rust ID 查设置，rust ID [JSON] 预检。\n",
    "set rust ID on/off 启用或停用，preview/normal 设为仅预检或解除限制。\n",
    "history rust [ID] 查变更。终端不会执行工具或脚本。\n",
    "inspect 工具目录 核对本机脚本，手动确认后才导入。\n",
    "show python ID 查看清单和修订号，python ID 或 r ID 后可附加 JSON 请求。\n",
    "外部工具的启用、停用和替换请在本机命令行操作。"
);
const STALE: Error =
    Error::Invalid("工具已更改或移除。请用 list 刷新，再用 show 核对当前清单和修订号。");
const DISABLED: Error = Error::Invalid("工具已停用。请先在本机命令行启用，再用 show 重新核对。");

#[derive(Default)]
pub(super) struct Catalog {
    native: native::Observed,
    seen: std::collections::BTreeMap<(String, String), ToolState>,
    pub(super) pending: Option<Check>,
}

#[derive(Clone)]
pub(super) struct Check {
    lang: String,
    id: String,
    state: ToolState,
}

impl Check {
    fn current(lib: &Library, ws: &str, lang: &str, id: &str) -> Result<ToolState> {
        let list = external::list(lib, ws)?;
        if list["workspace_id"] != ws {
            return Err(STALE);
        }
        list["tools"]
            .as_array()
            .ok_or(Error::Internal)?
            .iter()
            .find(|tool| tool["language"] == lang && tool["id"] == id)
            .and_then(ToolState::read)
            .ok_or(STALE)
    }

    pub(super) fn verify(&self, lib: &Library, ws: &str) -> Result<()> {
        let now = Self::current(lib, ws, &self.lang, &self.id)?;
        if !now.enabled {
            return Err(DISABLED);
        }
        if self.state != now {
            return Err(STALE);
        }
        Ok(())
    }
}
const BAD: Error = Error::Invalid("请用 list rust、list python、list r 或 list all 筛选。");
const INVALID_REQUEST: Error =
    Error::Invalid("请输入有效的 JSON 预检请求。不得指定脚本、路径或执行授权。");

impl Filter {
    fn parse(input: &str) -> Option<Self> {
        match input.to_ascii_lowercase().as_str() {
            "all" => Some(Self::All),
            "rust" => Some(Self::Rust),
            "python" => Some(Self::Python),
            "r" => Some(Self::R),
            _ => None,
        }
    }
    fn language(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Rust => "rust",
            Self::Python => "python",
            Self::R => "r",
        }
    }
    pub(super) fn list(
        self,
        lib: &Library,
        ws: &str,
        catalog: Option<&mut Catalog>,
    ) -> Result<String> {
        // Only replace observed revisions once every requested section is
        // valid. A failed list must not silently authorize a newer policy.
        let mut native = native::Observed::default();
        let mut seen = Vec::new();
        let mut sections = vec![HELP.to_owned()];
        if matches!(self, Self::All | Self::Rust) {
            sections.push(native::list(
                lib,
                ws,
                catalog.is_some().then_some(&mut native),
            )?);
        }
        if self != Self::Rust {
            let imported = external::list(lib, ws)?;
            if imported["workspace_id"] != ws {
                return Err(STALE);
            }
            let rows = imported["tools"].as_array().ok_or(Error::Internal)?;
            for (lang, label) in [(Self::Python, "Python"), (Self::R, "R")] {
                if self != Self::All && self != lang {
                    continue;
                }
                let mut items = Vec::new();
                for tool in rows.iter().filter(|v| v["language"] == lang.language()) {
                    let id = field(tool, "id")?;
                    let state = ToolState::read(tool).ok_or(STALE)?;
                    items.push(format!(
                        "  {} {id}   ·   {}   ·   修订 {}…",
                        lang.language(),
                        state.label(),
                        &state.revision[..12]
                    ));
                    seen.push(((lang.language().into(), id.into()), state));
                }
                sections.push(format!(
                    "{label} · 已导入 {} 项\n{}",
                    items.len(),
                    items.join("\n")
                ));
            }
        }
        if let Some(catalog) = catalog {
            if matches!(self, Self::All | Self::Rust) {
                catalog.native = native;
            }
            catalog.seen.extend(seen);
        }
        Ok(sections.join("\n\n"))
    }
}

fn details(lib: &Library, ws: &str, lang: &str, id: &str, catalog: &mut Catalog) -> Result<String> {
    let tool = external::show(lib, ws, lang, id)?;
    let manifest = &tool["manifest"];
    if tool["workspace_id"] != ws || manifest["language"] != lang || manifest["id"] != id {
        return Err(STALE);
    }
    let state = ToolState::read(&tool).ok_or(STALE)?;
    let mut lines = vec![format!(
        "{}   ·   {lang} {id}\n{}\n",
        field(manifest, "name")?,
        field(manifest, "description")?
    )];
    lines.push(format!(
        "状态   {}\n内容摘要（SHA-256）   {}\n修订号   {}\n启用、停用和替换请在本机命令行操作。",
        state.label(),
        state.digest,
        state.revision
    ));
    for (field_name, label) in [("inputs", "输入"), ("outputs", "输出")] {
        for item in manifest[field_name].as_array().ok_or(Error::Internal)? {
            let required = if item["required"] == true {
                "必填"
            } else {
                "可选"
            };
            lines.push(format!(
                "{label}   {}   {}   {required}",
                field(item, "name")?,
                field(item, "type")?
            ));
        }
    }
    if state.enabled {
        lines.push(format!("\n预检格式    {lang} {id} {{\"parameters\":{{}}}}\n有需要时另填 input、input_format 或 output_format。\n终端只做预检，不执行脚本。"));
    } else {
        lines.push(DISABLED.to_string());
    }
    catalog.seen.insert((lang.into(), id.into()), state);
    Ok(lines.join("\n"))
}

fn preflight(app: &App, ws: &str, check: Check, request: Invocation) -> Result<String> {
    let (lang, id) = (check.lang.as_str(), check.id.as_str());
    let plan = external::prepare_selected(
        app,
        ws,
        lang,
        id,
        &request,
        external::Expected {
            digest: &check.state.digest,
            revision: &check.state.revision,
        },
    )?;
    if !check.state.matches_plan(&plan, ws, lang, id) {
        return Err(STALE);
    }
    let status = match field(&plan, "dependency_status")? {
        "none_declared" => "未声明依赖",
        "missing_runtime" => "未找到运行环境",
        "unchecked" => "依赖未经安装检查",
        _ => return Err(Error::Internal),
    };
    let deps = plan["dependencies"]
        .as_array()
        .ok_or(Error::Internal)?
        .iter()
        .map(|v| v.as_str().ok_or(Error::Internal))
        .collect::<Result<Vec<_>>>()?;
    Ok(format!(
        "{lang} {id}   ·   已启用\n修订号   {}\n参数校验通过，未执行脚本。\n{status}\n{}\n\n启动外部工具需要单独在命令行审核和授权。",
        check.state.revision,
        deps.join("、")
    ))
}

fn part(command: &str) -> (&str, &str) {
    command
        .split_once(char::is_whitespace)
        .map(|(head, tail)| (head, tail.trim()))
        .unwrap_or((command, ""))
}

pub(super) enum Review {
    Import(ImportReview),
    Native(native::Change),
}

impl Review {
    pub(super) fn hint(&self) -> &'static str {
        match self {
            Self::Import(_) => "确认本机导入 · 手动输入 YES · Esc 取消",
            Self::Native(_) => "确认工具设置 · 手动输入 YES · Esc 取消",
        }
    }
}

pub(super) struct ImportReview {
    folder: PathBuf,
    instance: String,
    workspace: String,
    digest: String,
    language: Filter,
    id: String,
}

impl ImportReview {
    fn inspect(input: &str, ws: &Workspace) -> Result<(Self, String)> {
        let path = input
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(input);
        if path.is_empty() {
            return Err(Error::Invalid(
                "请在 inspect 后填写含有 tool.yaml 的本机目录。",
            ));
        }
        let folder = PathBuf::from(path);
        let report = external::inspect(&folder)?;
        let manifest = &report["manifest"];
        let digest = field(&report, "digest")?.to_owned();
        let lang = field(manifest, "language")?;
        let id = field(manifest, "id")?.to_owned();
        let language = Filter::parse(lang).ok_or(Error::Internal)?;
        let deps = manifest["dependencies"]
            .as_array()
            .ok_or(Error::Internal)?
            .iter()
            .map(|v| v.as_str().ok_or(Error::Internal))
            .collect::<Result<Vec<_>>>()?;
        let packages = if deps.is_empty() {
            "未声明".to_owned()
        } else {
            deps.join("、")
        };
        let entry = field(manifest, "entrypoint")?;
        let body = format!(
            "核对本机工具   ·   {lang} {id}\n目标工作区   {}\n来源目录   {path}\n入口文件   {entry}\n内容摘要   {digest}\n依赖   {packages}\n\n\
             目前只读取了清单和入口脚本，尚未导入。请先核对来源和脚本内容。\n\
             手动输入 YES 后按底栏提示确认，仅将这份快照保存到当前工作区。按 Esc 取消。\n\
             导入不会启动解释器。以后运行脚本须在本机命令行另行授权。",
            ws.id
        );
        Ok((
            Self {
                folder,
                instance: ws.instance_id.clone(),
                workspace: ws.id.clone(),
                digest,
                language,
                id,
            },
            body,
        ))
    }
}

impl Screen {
    fn confirm_tool_review(&mut self, app: &App, lib: &Library, ws: &Workspace) -> Result<()> {
        if self.query != "YES" {
            return Err(Error::Invalid("请手动输入 YES 确认，或按 Esc 取消。"));
        }
        let reviewed = self.tool_review.take().ok_or(Error::Forbidden)?;
        self.focus(Focus::Editor);
        let reviewed = match reviewed {
            Review::Import(review) => review,
            Review::Native(change) => {
                self.body = native::STALE.to_string();
                self.notice = change.save(lib, ws)?;
                self.tool_filter = Filter::Rust;
                self.refresh_after_write(app);
                return Ok(());
            }
        };
        self.body = "确认已失效。请重新核对本机工具目录。".into();
        if ws.id != reviewed.workspace || ws.instance_id != reviewed.instance {
            return Err(Error::Forbidden);
        }
        let result = external::import(lib, &ws.id, &reviewed.folder, &reviewed.digest)?;
        let status = match field(&result, "status")? {
            "imported" => "已导入",
            "exists" => "当前工作区已存在相同快照",
            _ => return Err(Error::Internal),
        };
        self.notice = format!(
            "{status} · {} {}，未执行脚本。",
            reviewed.language.language(),
            reviewed.id
        );
        self.tool_filter = reviewed.language;
        self.refresh_after_write(app);
        Ok(())
    }

    pub(super) fn submit_tool(&mut self, app: &App, rt: &Runtime, value: &str) -> Result<()> {
        let (lib, ws) = self.scoped(app)?;
        if self.focus == Focus::Consent {
            return self.confirm_tool_review(app, &lib, &ws);
        }
        let (command, rest) = part(value);
        if command == "inspect" {
            let (review, body) = ImportReview::inspect(rest, &ws)?;
            self.body = body;
            self.tool_review = Some(Review::Import(review));
            self.focus(Focus::Consent);
            return Ok(());
        }
        if command == "set" {
            let (change, body) = self
                .catalog
                .native
                .review(&lib, &ws, rest)
                .inspect_err(|error| self.body = error.to_string())?;
            self.body = body;
            self.tool_review = Some(Review::Native(change));
            self.focus(Focus::Consent);
            return Ok(());
        }
        if command == "history" {
            self.body = native::history(&lib, &ws.id, rest)?;
            return Ok(());
        }
        if value == "init" {
            tools::initialize(&lib, &ws.id)?;
            self.body = self
                .tool_filter
                .list(&lib, &ws.id, Some(&mut self.catalog))?;
            self.notice = "工作区工具目录已就绪。".into();
            return Ok(());
        }
        if let Some(id) = value
            .strip_prefix('+')
            .or_else(|| value.strip_prefix("add:"))
        {
            if id.starts_with("python/") || id.starts_with("r/") {
                return Err(Error::Invalid(
                    "请用 inspect 工具目录 核对本机脚本后确认导入。",
                ));
            }
            let enabled = tools::enable(&lib, &ws.id, &[id.trim().to_owned()])?;
            self.notice = if enabled["added_count"] == 1 {
                "已在当前工作区启用。"
            } else {
                "已启用，无需重复添加。"
            }
            .into();
            self.tool_filter = Filter::Rust;
            self.refresh_after_write(app);
            return Ok(());
        }
        if command == "list" || Filter::parse(value).is_some() {
            let filter = if !rest.is_empty() {
                Filter::parse(rest).ok_or(BAD)?
            } else {
                Filter::parse(command).unwrap_or_default()
            };
            self.body = filter.list(&lib, &ws.id, Some(&mut self.catalog))?;
            self.tool_filter = filter;
            return Ok(());
        }
        let show = command == "show";
        let request = if show { rest } else { value };
        let (first, remaining) = part(request);
        let (mode, tool) = if let Some(check) = request.strip_prefix("check:") {
            let (lang, id) = check.split_once('/').ok_or(BAD)?;
            (
                Filter::parse(lang)
                    .filter(|f| *f != Filter::All)
                    .ok_or(BAD)?,
                id,
            )
        } else {
            match Filter::parse(first) {
                Some(lang) if !remaining.is_empty() => (lang, remaining),
                _ => (self.tool_filter, request),
            }
        };
        let (id, raw) = part(tool);
        if matches!(mode, Filter::All | Filter::Rust) {
            self.body = self
                .catalog
                .native
                .display(&lib, &ws.id, id, raw, show)
                .inspect_err(|error| self.body = error.to_string())?;
        } else if show {
            if !raw.is_empty() {
                return Err(INVALID_REQUEST);
            }
            self.body.clear();
            self.body = details(&lib, &ws.id, mode.language(), id, &mut self.catalog)?;
        } else {
            let request = if raw.is_empty() {
                Invocation::default()
            } else {
                serde_json::from_str(raw).map_err(|_| INVALID_REQUEST)?
            };
            let lang = mode.language();
            let key = (lang.to_owned(), id.to_owned());
            self.body.clear();
            let state = Check::current(&lib, &ws.id, lang, id)?;
            if !state.enabled {
                self.body = DISABLED.to_string();
                return Err(DISABLED);
            }
            if self.catalog.seen.get(&key).is_some_and(|old| old != &state) {
                self.body = STALE.to_string();
                return Err(STALE);
            }
            self.catalog.seen.insert(key, state.clone());
            let check = Check {
                lang: lang.into(),
                id: id.into(),
                state,
            };
            self.catalog.pending = Some(check.clone());
            let mut scoped = app.clone();
            scoped.library = lib;
            let worker = scoped.clone();
            self.start(rt, async move {
                scoped
                    .blocking(move || preflight(&worker, &ws.id, check, request))
                    .await
            });
        }
        Ok(())
    }
}
