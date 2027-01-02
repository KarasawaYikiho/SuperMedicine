//! Native terminal client. Only the UI thread owns the terminal; cancellable
//! work returns via a channel and never writes into the renderer directly.
mod catalog;
mod chat;
mod diagnostics;
mod logs;
mod papers;
mod providers;
mod reader;
mod restore;
mod studies;
mod theme;
mod view;
#[cfg(windows)]
mod windows_input;

use chat::{Activity, ChatBook, Completion, Removal, Transcript};
pub use view::printable;

use crate::{
    app::{App, Error, Result},
    artifacts,
    journal::NoteEdit,
    library::{Library, ReaderTarget, Workspace},
    research::AskOptions,
};
use crossterm::{
    event::{
        self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
        Event, KeyCode as Key, KeyEvent, KeyEventKind, KeyModifiers as Mod, MouseButton,
        MouseEventKind,
    },
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{Terminal, backend::CrosstermBackend, layout::Rect};
use serde_json::Value;
#[cfg(test)]
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    io::{self, IsTerminal},
    sync::mpsc,
    time::Duration,
};
use tokio::{runtime::Runtime, task::JoinHandle};

const DIAGNOSTICS: usize = 9;
const TOOLS: usize = 11;
const MONITOR: usize = 12;
const TEMPLATES: usize = 13;
const THEME: usize = 14;
const SETTINGS: usize = 15;
const STUDIES: usize = 16;
const SCOPED_INPUTS: [usize; 7] = [2, 3, 4, 5, TOOLS, TEMPLATES, STUDIES];
const PAGES: [&str; 17] = [
    "研究概览",
    "工作区",
    "论文库",
    "检索原文",
    "证据问答",
    "研究笔记",
    "问答记录",
    "模型配置",
    "运行日志",
    "系统诊断",
    "快捷键",
    "工具清单",
    "运行监控",
    "复核模板",
    "主题设置",
    "设置与权限",
    "实验会话",
];
const PAGE_KEYS: [&str; PAGES.len()] = [
    "dashboard",
    "workspace",
    "paper",
    "search",
    "chat",
    "experience",
    "dialog history",
    "llm",
    "log",
    "diagnose",
    "help",
    "tool 内置工具 python rust",
    "monitor",
    "template",
    "theme",
    "settings permission",
    "experiment studies session",
];
const HELP: &str = concat!(
    "导航\n↑↓ 或 1–9 切换页面，Ctrl+K 搜索页面，Ctrl+T 设置主题。\n",
    "Tab 切换编辑，按底栏提示提交或刷新，Esc 返回，Ctrl+C 退出。\n",
    "PageUp / PageDown 滚动，导航时 Home / End 到首尾，Ctrl+F 展开正文。\n",
    "命令面板按 ↑↓ 或 Tab 选择，Enter 打开，Esc 返回原位。\n\n",
    "问答\n/context 用量与摘要    /compact 压缩历史    /new 新对话\n",
    "/chats [关键词] 查看对话    /switch 编号 切换    /rename 名称    /pin 切换置顶\n",
    "Ctrl+N 新建，Alt+←/→ 按编号切换，保留草稿。F3 查看对话。\n",
    "/clear 清空当前问答    /delete [编号] 删除对话和草稿，须手动输入 YES。\n",
    "每个工作区最多 32 个对话，最多保留 16 个工作区，仅在本次终端内有效。\n",
    "/history 最近八轮     /find 关键词    Ctrl+R 调回最近的匹配问题\n",
    "/save [标题] 手动输入 YES，将当前对话最近八轮保存到本地工作区。\n",
    "/archives [关键词] 检索存档标题和问答，/archive 编号 只读查看。\n",
    "存档详情按 Ctrl+R，输入问答编号，将问题复制到新对话草稿，不发送。\n",
    "/next 下一页，/prev 上一页，/back 返回存档列表，/history 返回当前对话。\n",
    "Ctrl+J 或 Shift+Enter 换行，粘贴保留分段。最多 4000 字。\n",
    "F2 展开或收起完整问题和处理步骤。Esc 取消问答并保留草稿。\n",
    "历史达到 80% 时自动生成摘要，模型不可用时在本机提取。\n\n",
    "主题\n左右键切换模式，输入 accent 或 background 加 #RRGGBB 调色。\n",
    "opacity 0 使用终端背景，1–100 设置混色强度。reset 恢复默认。\n",
    "问答中可直接输入 /theme light、/theme dark 或 /theme system。\n\n",
    "工作区与工具\n+ID 名称 新建，导航时按 Delete 并输入完整 ID 删除工作区。\n",
    "论文库输入文件路径导入，或输入 #编号 [页码] 阅读。检索原文后输入 #编号 打开命中。\n",
    "研究笔记中输入 #编号 回到摘录原文，Esc 返回笔记。输入 标题 | 内容 保存新笔记。\n",
    "阅读时 ←/→ 翻页，↑↓ 或 PageUp/PageDown 滚动，Esc 返回原位置。\n",
    "B 添加或删除本页书签，M 查看整页书签，↑↓ 选择后按 Enter 跳转。\n",
    "阅读时按 N 摘录，↑↓ 选行，Shift+↑↓ 扩选。可输入批注，保存到当前工作区。\n",
    "search:关键词 检索 PubMed，search:crossref:关键词 检索 Crossref。\n",
    "输入 pubmed:编号 或 crossref:DOI 导入，在线操作须输入 YES 确认。\n",
    "设置与权限页可调整日志上限，multi:on 或 multi:off 切换协作。\n",
    "工具清单输入 list python、list r 或 list rust 筛选。+ID 添加内置工具，show rust ID 查设置。\n",
    "set rust ID on/off 启用或停用，preview/normal 调整仅预检限制，手动输入 YES 保存。\n",
    "rust ID [JSON] 预检，history rust [ID] 查看变更。终端不执行工具或脚本。\n",
    "inspect 工具目录 核对本机脚本，手动输入 YES 可导入，按 Esc 取消。\n",
    "模型配置输入 +名称 新建，edit 名称 编辑。密钥只在隐藏输入框填写。\n",
    "输入 ollama 名称 新建本机配置，或 edit 名称 编辑。在模型名处按 F3 读取已安装模型。\n",
    "↑↓ 选择，Enter 核对，手动输入 YES 保存并选用。Esc 返回原输入。\n",
    "Ctrl+K 搜索「实验会话」管理记录复核。"
);
const HINTS: [&str; PAGES.len()] = [
    "Enter 刷新概览",
    "工作区 ID 或 +ID 名称",
    "文件路径、#编号 [页码] 或 search:关键词",
    "检索词 · #编号 打开原文",
    "输入问题 · F3 对话 · /archives 存档",
    "标题 | 笔记内容，或 #编号 查看摘录原文",
    "Enter 刷新最近记录",
    "+名称 新建 · edit 名称 编辑 · 名称 切换",
    "写入消息，/help 查看筛选和跟随命令",
    "F2 配置来源 · Enter 重新检查",
    "Esc 返回",
    "list 语言 · +ID 添加 · show rust ID · inspect 工具目录",
    "Enter 刷新运行监控",
    "模板编号",
    "Enter 自定义颜色",
    "日志上限（字节）或 multi:on / multi:off",
    "list 列表 · show 编号 · help 操作说明",
];
#[derive(Clone, Copy, PartialEq, Eq)]
enum Focus {
    Nav,
    Editor,
    Palette,
    Consent,
}

#[derive(Default)]
struct Palette {
    selected: usize,
    area: Rect,
    origin: Option<(Focus, usize)>,
}

impl Palette {
    fn first(&self) -> usize {
        (self.selected + 1).saturating_sub(usize::from(self.area.height))
    }
}

struct Task {
    progress: Option<Activity>,
    handle: JoinHandle<()>,
    result: mpsc::Receiver<Result<Completion>>,
    instance: Option<String>,
    page: usize,
    importing: bool,
}
impl Drop for Task {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

#[derive(Default)]
struct ParkedInputs {
    drafts: [String; SCOPED_INPUTS.len()],
    // A short tool command also depends on the language filter it was typed under.
    tools: Option<(catalog::Filter, catalog::Catalog)>,
}

struct Screen {
    logs: logs::Viewer,
    diagnostic_details: bool,
    provider: Option<providers::Form>,
    tool_filter: catalog::Filter,
    catalog: catalog::Catalog,
    tool_review: Option<catalog::Review>,
    theme: theme::Theme,
    ws: Option<Workspace>,
    page: usize,
    focus: Focus,
    drafts: [String; PAGES.len()],
    // Some inputs belong to a specific workspace generation. Never persist
    // drafts or let a newly created project inherit an old project's text.
    parked: HashMap<String, ParkedInputs>,
    chats: HashMap<String, ChatBook>,
    removal: Option<Removal>,
    archive_save: Option<chat::Save>,
    transcript: Transcript,
    reader_targets: Vec<ReaderTarget>,
    note_targets: Vec<reader::NoteTarget>,
    reader: Option<reader::Reader>,
    clip: Option<reader::Clip>,
    paused_reader: Option<reader::Paused>,
    template_ids: Vec<String>,
    previous_page: usize,
    query: String,
    palette: Palette,
    cursor: usize,
    scroll: u16,
    max_scroll: u16,
    wide: bool,
    body: String,
    notice: String,
    task: Option<Task>,
    quit_after_import: bool,
    pending: Option<AskOptions>,
    nav_width: u16,
    nav_first: usize,
    nav_y: u16,
    nav_rows: usize,
    editor_y: u16,
    editor_width: u16,
    editor_height: u16,
    body_area: Rect,
    stage_area: Rect,
}
impl Screen {
    fn new(ws: Option<Workspace>) -> Self {
        Self {
            logs: logs::Viewer::default(),
            diagnostic_details: false,
            provider: None,
            tool_filter: catalog::Filter::default(),
            catalog: catalog::Catalog::default(),
            tool_review: None,
            theme: theme::Theme::default(),
            ws,
            page: 0,
            focus: Focus::Nav,
            drafts: Default::default(),
            parked: HashMap::new(),
            chats: HashMap::new(),
            removal: None,
            archive_save: None,
            transcript: Transcript::default(),
            reader_targets: Vec::new(),
            note_targets: Vec::new(),
            reader: None,
            clip: None,
            paused_reader: None,
            template_ids: Vec::new(),
            previous_page: 0,
            query: String::new(),
            palette: Palette::default(),
            cursor: 0,
            scroll: 0,
            max_scroll: 0,
            wide: false,
            body: String::new(),
            notice: String::new(),
            task: None,
            quit_after_import: false,
            pending: None,
            nav_width: 0,
            nav_first: 0,
            nav_y: 0,
            nav_rows: 0,
            editor_y: 0,
            editor_width: 0,
            editor_height: 0,
            body_area: Rect::default(),
            stage_area: Rect::default(),
        }
    }
    fn text(&self) -> &str {
        if self.clip.is_some() || matches!(self.focus, Focus::Consent | Focus::Palette) {
            &self.query
        } else if let Some(form) = &self.provider {
            &form.input
        } else {
            &self.drafts[self.page]
        }
    }
    fn input(&mut self) -> &mut String {
        if self.clip.is_some() || matches!(self.focus, Focus::Consent | Focus::Palette) {
            &mut self.query
        } else if let Some(form) = &mut self.provider {
            &mut form.input
        } else {
            &mut self.drafts[self.page]
        }
    }
    fn focus(&mut self, focus: Focus) {
        if focus == Focus::Palette {
            self.palette = Palette {
                origin: Some((self.focus, self.cursor)),
                ..Palette::default()
            };
        }
        self.focus = focus;
        self.query.clear();
        self.cursor = self.text().len();
    }
    fn close_palette(&mut self) {
        let (focus, cursor) = self.palette.origin.take().unwrap_or((Focus::Nav, 0));
        self.focus(focus);
        self.cursor = cursor.min(self.text().len());
        self.notice.clear();
    }
    fn matching_pages(&self) -> Vec<usize> {
        let query = self.query.trim().to_ascii_lowercase();
        let number = query.parse::<usize>().ok();
        (0..PAGES.len())
            .filter(|&i| {
                PAGES[i].contains(&query) || PAGE_KEYS[i].contains(&query) || number == Some(i + 1)
            })
            .collect()
    }
    fn move_selection(&mut self, forward: bool) {
        let count = self.matching_pages().len();
        if count > 0 {
            self.palette.selected =
                (self.palette.selected + if forward { 1 } else { count - 1 }) % count;
        }
    }
    fn editor_text(text: &str, chat: bool) -> Option<String> {
        let plain: String = text
            .replace("\r\n", "\n")
            .chars()
            .map(|c| match c {
                '\r' | '\n' | '\u{2028}' | '\u{2029}' if chat => '\n',
                '\r' | '\n' | '\t' | '\u{2028}' | '\u{2029}' => ' ',
                _ => c,
            })
            .collect();
        plain
            .chars()
            .all(|c| (chat && c == '\n') || view::printable(c))
            .then_some(plain)
    }

    fn insert(&mut self, text: &str) {
        self.insert_text(text, false);
    }
    fn insert_text(&mut self, text: &str, recalled: bool) {
        if text.len() > 16000 {
            self.notice = "单次最多输入 4000 字，原内容已保留。".into();
            return;
        }
        if self.page == 7 && self.focus == Focus::Editor && !self.accept_provider_input(text) {
            return;
        }
        let chat = self.page == 4 && self.focus == Focus::Editor;
        let Some(plain) = Self::editor_text(text, chat) else {
            self.notice = "输入含控制字符，未插入。".into();
            return;
        };
        let chars = plain.chars().count();
        if (!self.masked_input() && chars > 4000)
            || (chat && self.text().chars().count() + chars > 4000)
        {
            self.notice = "最多输入 4000 字，本次未插入。".into();
            return;
        }
        if self.text().len() + plain.len() > 16000 {
            self.notice = "内容过长，未插入，请缩短后重试。".into();
            return;
        }
        if chat
            && self.ws.is_some()
            && self.text().is_empty()
            && let Err(error) = self.begin_chat_input(recalled)
        {
            self.notice = error.to_string();
            return;
        }
        self.notice.clear();
        let i = self.cursor;
        self.input().insert_str(i, &plain);
        self.palette.selected = 0;
        self.cursor = view::caret(self.text(), i + plain.len()).1;
    }
    fn edit(&mut self, key: Key) {
        let (prev, at, next) = view::caret(self.text(), self.cursor);
        self.cursor = match key {
            Key::Left => prev,
            Key::Right => next,
            Key::Backspace | Key::Delete => {
                let range = if key == Key::Backspace {
                    prev..at
                } else {
                    at..next
                };
                let start = range.start;
                self.input().replace_range(range, "");
                self.palette.selected = 0;
                self.notice.clear();
                view::caret(self.text(), start).1
            }
            _ => at,
        };
    }
    fn cancel(&mut self) {
        // The next list may assign the same number to another source.
        if self.reader_request() {
            self.drafts[self.page].clear();
        }
        self.reader = None;
        self.clip = None;
        self.reader_targets.clear();
        self.note_targets.clear();
        self.catalog.pending = None;
        self.provider = None;
        self.tool_review = None;
        self.task = None;
        self.quit_after_import = false;
        self.pending = None;
        let saving = self.archive_save.take().is_some();
        if self.removal.take().is_some() || saving {
            self.drafts[4].clear();
        }
        self.notice.clear();
        self.focus(Focus::Nav);
    }
    fn select(&mut self, page: usize, app: &App) {
        let auxiliary = matches!(page, 10 | THEME);
        if auxiliary && !matches!(self.page, 10 | THEME) {
            self.paused_reader = self.pause_reader();
        }
        if page != DIAGNOSTICS {
            self.diagnostic_details = false;
        }
        if self.page == 7 && page != 7 {
            // A user may have pasted a key in the provider name by mistake.
            self.drafts[7].clear();
        }
        self.cancel();
        self.transcript = Transcript::default();
        if !matches!(self.page, 10 | THEME) {
            self.previous_page = self.page;
        }
        self.page = page;
        self.cursor = self.text().len();
        self.scroll = 0;
        if !auxiliary
            && let Some(paused) = self.paused_reader.take()
            && page == self.previous_page
        {
            if let Err(error) = self.resume_reader(app, paused) {
                self.body.clear();
                self.failure(error);
            }
            return;
        }
        self.refresh_page(app, false);
    }
    fn switch_workspace(&mut self, workspace: Workspace) {
        self.paused_reader = None;
        self.cancel();
        self.transcript = Transcript::default();
        self.drafts[1].clear();
        self.template_ids.clear();
        if let Some(previous) = self.ws.take() {
            if self.drafts[4].is_empty()
                && self
                    .chats
                    .get(&previous.instance_id)
                    .is_some_and(ChatBook::empty)
            {
                self.chats.remove(&previous.instance_id);
            }
            let tools = (!self.drafts[TOOLS].is_empty())
                .then(|| (self.tool_filter, std::mem::take(&mut self.catalog)));
            let drafts = SCOPED_INPUTS.map(|i| std::mem::take(&mut self.drafts[i]));
            if drafts.iter().any(|draft| !draft.is_empty()) {
                self.parked
                    .insert(previous.instance_id, ParkedInputs { drafts, tools });
            }
        }
        let restored = self
            .parked
            .remove(&workspace.instance_id)
            .unwrap_or_default();
        (self.tool_filter, self.catalog) = restored
            .tools
            .unwrap_or((self.tool_filter, catalog::Catalog::default()));
        for (i, text) in SCOPED_INPUTS.into_iter().zip(restored.drafts) {
            self.drafts[i] = text;
        }
        self.ws = Some(workspace);
        self.body.clear();
        self.cursor = self.text().len();
    }
    fn workspace(&self) -> Result<&Workspace> {
        self.ws
            .as_ref()
            .ok_or(Error::Invalid("请先在「工作区」中选择或创建项目。"))
    }
    fn scoped(&self, app: &App) -> Result<(Library, Workspace)> {
        let ws = self.workspace()?;
        let lib = app.library.for_workspace(&ws.id, &ws.instance_id);
        let current = lib.workspace(&ws.id)?;
        Ok((lib, current))
    }
    fn editable(&self) -> bool {
        matches!(self.page, 1 | 7 | 8 | THEME | SETTINGS)
            || (SCOPED_INPUTS.contains(&self.page) && self.ws.is_some())
    }
    // Windows may turn pasted newlines into ordinary Enter presses. Protect
    // every confirmation and the editors that can write or send directly.
    fn submit_hint(&self) -> Option<&'static str> {
        if self.clip.is_some() {
            return Some(if cfg!(windows) {
                " F4保存 ↑↓选行 Shift+↑↓扩选 Esc返回"
            } else {
                " Enter保存 ↑↓选行 Shift+↑↓扩选 Esc返回"
            });
        }
        if !cfg!(windows) {
            return None;
        }
        match self.focus {
            Focus::Consent => Some(" F4 确认   Esc 取消"),
            Focus::Editor if self.page == 4 => Some(" F4 发送或执行  Enter 换行  Esc 返回"),
            Focus::Editor if self.provider.is_some() && !self.picking_model() => {
                Some(" F4 下一步   Esc 取消修改")
            }
            Focus::Editor
                if self.provider.is_none()
                    && (matches!(self.page, 7 | 8 | TOOLS | THEME | SETTINGS | STUDIES)
                        || (self.page == 1 && self.text().trim_start().starts_with('+'))
                        || (matches!(self.page, 2 | 5) && !self.reader_request())) =>
            {
                Some(" F4 提交   F1 帮助   Esc 返回")
            }
            _ => None,
        }
    }
    fn workspace_list(&mut self, app: &App) -> Result<Vec<Workspace>> {
        // Only a complete, successful listing can retire drafts from another
        // client. A recreated workspace may have the same ID but a new instance.
        let all = app.library.workspaces()?;
        let live: HashSet<_> = all.iter().map(|w| w.instance_id.as_str()).collect();
        self.parked.retain(|id, _| live.contains(id.as_str()));
        self.chats.retain(|id, _| live.contains(id.as_str()));
        Ok(all)
    }
    fn summary(&mut self, app: &App) -> Result<String> {
        if self.page == THEME {
            return Ok(self.theme.describe());
        }
        if self.page == 10 {
            return Ok(if cfg!(windows) {
                format!(
                    "Windows 下，问答中按 Enter 换行，F4 发送或执行命令。\n模型表单按 F4 进入下一步。修改书签先按 B，再按 F4。\n写入和确认操作按 F4 提交，Esc 取消。请先核对粘贴的内容。\n\n{HELP}"
                )
            } else {
                HELP.into()
            });
        }
        let lib = &app.library;
        let model = app.research.status();
        let mut lines = Vec::new();
        match self.page {
            0 => {
                let all = self.workspace_list(app)?;
                lines.push(format!(
                    "{} 个工作区    {} 篇文献",
                    all.len(),
                    all.iter().map(|w| w.paper_count).sum::<u64>()
                ));
                lines.push(format!(
                    "\n模型    {}\n协作    {}\n",
                    if model.key_locked {
                        "密钥不可用，请在桌面设置中重新输入或清除"
                    } else if model.configured {
                        model.model.as_str()
                    } else {
                        "未配置"
                    },
                    if lib.multi_agent()? {
                        "四角色复核"
                    } else {
                        "单角色"
                    }
                ));
                let next = match self.ws.as_ref() {
                    None if all.is_empty() => "按 2 新建工作区。",
                    None => "按 2 选择工作区。",
                    Some(current) => {
                        match all.iter().find(|w| w.instance_id == current.instance_id) {
                            Some(w) if w.paper_count == 0 => "按 3 导入文献。",
                            Some(_) if model.configured && !model.key_locked => {
                                "按 4 检索原文，按 5 提问。"
                            }
                            Some(_) => "按 4 检索原文，按 8 查看模型配置。",
                            None => {
                                self.retire_workspace();
                                "工作区已变更。按 2 重新选择。"
                            }
                        }
                    }
                };
                lines.push(next.to_owned());
            }
            1 => {
                let workspaces = self.workspace_list(app)?;
                if let Some(current) = &self.ws {
                    if !workspaces
                        .iter()
                        .any(|workspace| workspace.instance_id == current.instance_id)
                    {
                        return Err(crate::library::LibraryError::StaleWorkspace.into());
                    }
                    lines.push(format!("已选择 {}\n", current.id));
                }
                for w in workspaces {
                    lines.push(format!(
                        "{}   {}   ·   {} 篇",
                        w.id, w.display_name, w.paper_count
                    ));
                }
                if lines.is_empty() {
                    lines.push("新建示例    +demo 文献回顾".into());
                }
            }
            2..=6 | TOOLS | MONITOR | TEMPLATES | STUDIES => {
                let (scoped, w) = self.scoped(app)?;
                match self.page {
                    STUDIES => return studies::dispatch(&scoped, &w.id, "list"),
                    2 => {
                        self.reader_targets.clear();
                        for (i, p) in scoped.papers(&w.id)?.into_iter().enumerate() {
                            lines.push(format!(
                                "#{}   {}   ·   {} 页   {}",
                                i + 1,
                                p.title,
                                p.pages,
                                match p.status.as_str() {
                                    "imported" => "可检索",
                                    "ocr_required" => "需文字识别",
                                    _ => "未索引",
                                }
                            ));
                            self.reader_targets.push(p.into());
                        }
                    }
                    3 => {
                        self.reader_targets.clear();
                        lines.push(format!("当前工作区共 {} 篇文献。", w.paper_count));
                    }
                    4 => return Ok(self.chat_body()),
                    5 => self.list_notes(&scoped, &w.id, &mut lines)?,
                    TOOLS => {
                        // Esc and navigation refresh the visible table, but must
                        // never silently rebind a retained draft to a new version.
                        let catalog = self.drafts[TOOLS]
                            .trim()
                            .is_empty()
                            .then_some(&mut self.catalog);
                        return self.tool_filter.list(&scoped, &w.id, catalog);
                    }
                    MONITOR => {
                        let text = monitor(app, &w.instance_id)?;
                        scoped.workspace(&w.id)?;
                        return Ok(text);
                    }
                    TEMPLATES => {
                        self.template_ids.clear();
                        let list = artifacts::list_for(&scoped, &w.id)?;
                        for entry in list.as_array().ok_or(Error::Internal)? {
                            let id = field(entry, "id")?;
                            if artifacts::owner(id)? != Some(w.id.as_str()) {
                                return Err(Error::Forbidden);
                            }
                            self.template_ids.push(id.to_owned());
                            lines.push(format!(
                                "#{}  {}",
                                self.template_ids.len(),
                                template_label(entry)?
                            ));
                        }
                        if lines.is_empty() {
                            lines.push("本工作区暂无模板。可先在工作台创建待复核的说明。".into());
                        }
                    }
                    _ => {
                        for row in scoped.history(&w.id)? {
                            lines.push(format!(
                                "{}   {}",
                                row["created_at"].as_str().unwrap_or_default(),
                                row["summary"].as_str().unwrap_or_default()
                            ));
                        }
                    }
                }
            }
            7 => return providers::list(app),
            8 => return self.logs.render(lib),
            SETTINGS => {
                let policy = app.permission_summary()?;
                lines.push(format!(
                    "日志上限    {} 字节\n输入字节数设置上限（1 KiB 至 1 TiB）。降低上限可能移除旧日志。\n\n\
                     多智能体    {}\n输入 multi:on 启用四角色复核，multi:off 恢复单角色。\n\n\
                     权限    {}\n{}",
                    lib.log_limit()?,
                    if lib.multi_agent()? { "已启用" } else { "未启用" },
                    permission_label(field(&policy, "mode")?),
                    field(&policy, "status")?,
                ));
            }
            DIAGNOSTICS => {
                let config = app.diagnostics_for("config")?;
                lines.push(format!(
                    "文献库    正常\n运行记录    正常\n模型配置    {}",
                    if model.key_locked {
                        "密钥不可用，请在桌面设置中重新输入或清除"
                    } else if model.configured {
                        "已就绪"
                    } else {
                        "需配置"
                    }
                ));
                diagnostics::append(&mut lines, &config, self.diagnostic_details);
            }
            _ => return Err(Error::Missing),
        }
        Ok(if lines.is_empty() {
            "暂无记录".into()
        } else {
            lines.join("\n")
        })
    }
    fn start(
        &mut self,
        rt: &Runtime,
        work: impl std::future::Future<Output = Result<String>> + Send + 'static,
    ) -> &mut Task {
        self.start_task(rt, None, async move { work.await.map(Completion::Page) })
    }
    fn start_task(
        &mut self,
        rt: &Runtime,
        progress: Option<Activity>,
        work: impl std::future::Future<Output = Result<Completion>> + Send + 'static,
    ) -> &mut Task {
        let (tx, result) = mpsc::channel();
        let handle = rt.spawn(async move {
            let _ = tx.send(work.await);
        });
        self.notice = "正在处理…".into();
        self.task.insert(Task {
            progress,
            handle,
            result,
            instance: self.ws.as_ref().map(|w| w.instance_id.clone()),
            page: self.page,
            importing: false,
        })
    }
    fn poll(&mut self, app: &App) {
        self.poll_models();
        if self.page == 8 && self.logs.due() {
            self.refresh_page(app, false);
        }
        let Some(task) = &mut self.task else { return };
        let result = match task.result.try_recv() {
            Ok(value) => value,
            Err(mpsc::TryRecvError::Empty) => {
                if let Some(activity) = &mut task.progress
                    && let Some(w) = &self.ws
                    && task.instance.as_ref() == Some(&w.instance_id)
                {
                    self.notice = activity.status();
                }
                return;
            }
            Err(_) => Err(Error::Internal),
        };
        let same_view = task.page == self.page
            && self
                .ws
                .as_ref()
                .is_some_and(|ws| task.instance.as_ref() == Some(&ws.instance_id));
        let steps = task
            .progress
            .take()
            .map(Activity::finish)
            .unwrap_or_default();
        self.task = None;
        let check = self.catalog.pending.take();
        if !same_view {
            // A retired result has no authority to clear a newer draft or view.
            return;
        }
        let (lib, ws) = match self.scoped(app) {
            Ok(scoped) => scoped,
            Err(error) => {
                self.body.clear();
                self.failure(error);
                return;
            }
        };
        if let Ok(Completion::Search { targets, .. }) = &result
            && let Err(error) = lib.check_reader_targets(&ws.id, targets)
        {
            self.body.clear();
            self.failure(error.into());
            return;
        }
        let result = result.and_then(|value| {
            if let Some(check) = check {
                check.verify(&lib, &ws.id)?;
            }
            Ok(value)
        });
        match result {
            Ok(completed) => {
                self.body = match completed {
                    Completion::Page(body) => body,
                    Completion::Search { body, targets } => {
                        self.reader_targets = targets;
                        body
                    }
                    Completion::Chat { context, turn } => self.commit_chat(context, turn, steps),
                };
                self.scroll = 0;
                self.drafts[self.page].clear();
                self.cursor = 0;
                self.notice.clear();
            }
            Err(error) => {
                self.quit_after_import = false;
                self.transcript = Transcript::default();
                self.body = error.to_string();
                self.notice = match error.code() {
                    "context_expired" => "上下文已失效，草稿保留。Ctrl+N 新建对话。".into(),
                    "context_full" => "输入 /compact 压缩上下文，或按 Ctrl+N 新建对话。".into(),
                    _ => "操作未完成，输入已保留。".into(),
                };
            }
        }
    }
    fn failure(&mut self, error: Error) {
        self.quit_after_import = false;
        if error.code() == "workspace_changed" {
            self.retire_workspace();
        } else if self.browsing_archives()
            && matches!(error.code(), "chat_archive_not_found" | "library_integrity")
        {
            self.invalidate_archive();
        } else if matches!(self.page, 2 | 3 | 5)
            && matches!(
                error.code(),
                "paper_changed"
                    | "paper_not_found"
                    | "library_integrity"
                    | "note_changed"
                    | "note_not_found"
                    | "invalid_selection"
            )
        {
            self.discard_reader();
        }
        self.notice = error.to_string();
    }
    fn retire_workspace(&mut self) {
        self.paused_reader = None;
        self.catalog = catalog::Catalog::default();
        if let Some(workspace) = self.ws.take() {
            self.parked.remove(&workspace.instance_id);
            self.chats.remove(&workspace.instance_id);
        }
        self.body.clear();
        self.transcript = Transcript::default();
        self.template_ids.clear();
        for i in SCOPED_INPUTS {
            self.drafts[i].clear();
        }
        self.cancel();
    }
    fn request_workspace_deletion(&mut self, app: &App) -> Result<()> {
        let (_, current) = self.scoped(app)?;
        self.body = format!(
            "永久删除工作区「{}」？此操作不可恢复。\n\
             将删除 {} 篇文献、私有笔记、工具选择、问答摘要、对话存档、实验记录和候选模板。\n\
             通用笔记、模型、全局日志及独立运行审计仍保留。\n\n\
             请手动输入完整 ID 确认删除，按 Esc 取消。\n{}",
            current.id, current.paper_count, current.id
        );
        self.scroll = 0;
        self.notice.clear();
        self.focus(Focus::Consent);
        Ok(())
    }
    fn confirm_workspace_deletion(&mut self, app: &App) -> Result<()> {
        // The bound library rechecks this exact generation inside the delete
        // transaction. Windows also requires F4, even after a pasted ID.
        let workspace = self.workspace()?;
        if self.query != workspace.id {
            return Err(Error::Invalid(
                "ID 不一致，未删除。请重新输入或按 Esc 取消。",
            ));
        }
        app.library
            .for_workspace(&workspace.id, &workspace.instance_id)
            .delete_workspace(&workspace.id, &self.query)?;
        self.retire_workspace();
        self.notice = "工作区已删除。".into();
        self.body = self
            .summary(app)
            .unwrap_or_else(|_| "列表暂时无法读取，请按 Esc 刷新。".into());
        Ok(())
    }
    fn refresh_after_write(&mut self, app: &App) {
        // The write already committed. A failed refresh must not offer a
        // second submission of the same note or log entry.
        self.drafts[self.page].clear();
        self.cursor = 0;
        self.refresh_page(app, true);
    }
    fn refresh_page(&mut self, app: &App, committed: bool) {
        match self.summary(app) {
            Ok(body) => self.body = body,
            Err(error) if error.code() == "workspace_changed" => {
                self.failure(error);
                if committed {
                    self.notice = "已保存，但原工作区已变更。请重新选择工作区。".into();
                }
            }
            Err(_) if committed => {
                self.body = "已保存，但未能刷新列表。请按 Esc 重试刷新。".into();
            }
            Err(error) => self.body = error.to_string(),
        }
    }
    fn submit(&mut self, app: &App, rt: &Runtime) -> Result<()> {
        self.notice.clear();
        if self.focus == Focus::Palette {
            let page = self
                .matching_pages()
                .get(self.palette.selected)
                .copied()
                .ok_or(Error::Invalid("找不到该页面。"))?;
            self.select(page, app);
            return Ok(());
        }
        if self.choosing_question() {
            return self.copy_archive_question(app);
        }
        if self.focus == Focus::Editor && self.reader_request() {
            return self.open_reader(app);
        }
        self.scroll = 0;
        if self.provider.is_some() {
            return self.submit_provider(app);
        }
        let value = self.drafts[self.page].trim().to_owned();
        if self.page == 4
            && self.focus == Focus::Editor
            && value.starts_with('/')
            && self.recalled_draft()
        {
            return Err(Error::Invalid(
                "调回的问题以 / 开头，未执行命令。请在开头补充提问文字，或清空草稿后再输入命令。",
            ));
        }
        if self.focus == Focus::Editor && self.page == 4 && value == "/help" {
            self.drafts[self.page].clear();
            self.select(10, app);
            return Ok(());
        }
        if self.focus == Focus::Consent && self.page == 1 {
            return self.confirm_workspace_deletion(app);
        }
        if self.focus == Focus::Editor
            && (self.page == THEME
                || (self.page == 4 && (value == "/theme" || value.starts_with("/theme "))))
        {
            let command = value.strip_prefix("/theme ").unwrap_or(&value).trim();
            if !matches!(command, "" | "/theme") {
                self.update_theme(app, command)?;
            }
            self.drafts[self.page].clear();
            self.cursor = 0;
            if self.page == 4 && command == "/theme" {
                self.select(THEME, app);
            } else if self.page == THEME {
                self.focus(Focus::Nav);
            }
            return Ok(());
        }
        if value.is_empty() {
            self.body = self.summary(app)?;
            return Ok(());
        }
        match self.page {
            1 => {
                let workspace = if let Some(new) = value.strip_prefix('+') {
                    let (id, name) = new.split_once(' ').unwrap_or((new, ""));
                    app.library.create_workspace(id, Some(name))?
                } else {
                    app.library.workspace(&value)?
                };
                self.switch_workspace(workspace);
                self.select(2, app);
                return Ok(());
            }
            2..=5 => {
                let w = self.workspace()?.clone();
                let lib = app.library.for_workspace(&w.id, &w.instance_id);
                let id = w.id;
                match self.page {
                    2 => {
                        self.submit_paper(app, rt, lib, id, value)?;
                        self.reader_targets.clear();
                        return Ok(());
                    }
                    3 => {
                        self.search_reader(app, rt, lib, id, value);
                        return Ok(());
                    }
                    4 => {
                        lib.workspace(&id)?;
                        return self.submit_chat(app, rt, &id, &w.instance_id, value);
                    }
                    _ => {
                        let (title, summary) = value
                            .split_once('|')
                            .ok_or(Error::Invalid("请用 | 分开标题和内容。"))?;
                        lib.save_note(
                            &id,
                            None,
                            NoteEdit {
                                title: Some(title.into()),
                                summary: Some(summary.into()),
                                confirm: true,
                                ..Default::default()
                            },
                        )?;
                        self.refresh_after_write(app);
                    }
                }
            }
            7 => return self.provider_command(app, &value),
            8 => {
                let committed = self.logs.submit(&app.library, &value)?;
                self.drafts[self.page].clear();
                self.cursor = 0;
                self.refresh_page(app, committed);
            }
            SETTINGS => {
                match value.as_str() {
                    "multi:on" | "multi:off" => app.library.set_multi_agent(value == "multi:on")?,
                    _ => {
                        let bytes = value
                            .parse::<i64>()
                            .map_err(|_| Error::Invalid("请输入字节数、multi:on 或 multi:off。"))?;
                        if self.focus == Focus::Consent {
                            if self.query != "YES" {
                                return Err(Error::Invalid("请输入 YES 确认调整，或按 Esc 取消。"));
                            }
                            self.focus(Focus::Editor);
                        } else if bytes >= 1024 && bytes < app.library.log_limit()? {
                            self.body = format!(
                                "将日志上限降为 {bytes} 字节。超出部分的旧日志会被立即删除。\n\n输入 YES 确认，Esc 取消。"
                            );
                            self.focus(Focus::Consent);
                            return Ok(());
                        }
                        app.library.set_log_limit(bytes)?;
                    }
                }
                self.refresh_after_write(app);
            }
            TOOLS => {
                self.submit_tool(app, rt, &value)?;
                if self.task.is_some() || self.focus == Focus::Consent {
                    return Ok(());
                }
            }
            STUDIES => {
                let (lib, ws) = self.scoped(app)?;
                self.body = studies::dispatch(&lib, &ws.id, &value)?;
            }
            TEMPLATES => {
                let (lib, ws) = self.scoped(app)?;
                let idx = value
                    .trim_start_matches('#')
                    .parse::<usize>()
                    .ok()
                    .and_then(|i| i.checked_sub(1))
                    .ok_or(Error::Invalid("请输入模板编号，例如 #1。"))?;
                let id = self.template_ids.get(idx).ok_or(Error::Missing)?;
                self.body = template_detail(&lib, &ws.id, id)?;
            }
            _ => self.body = self.summary(app)?,
        }
        self.drafts[self.page].clear();
        self.cursor = 0;
        Ok(())
    }

    fn update_theme(&mut self, app: &App, command: &str) -> Result<()> {
        self.theme = theme::Theme::apply(&app.library, command)?;
        self.notice = format!("主题已保存 · {}", self.theme.label());
        if self.page == THEME {
            self.body = self.theme.describe();
            self.scroll = 0;
        }
        Ok(())
    }

    fn key(&mut self, k: KeyEvent, app: &App, rt: &Runtime) -> Result<bool> {
        if k.kind == KeyEventKind::Release
            || (k.kind == KeyEventKind::Repeat && matches!(k.code, Key::Enter | Key::F(2)))
        {
            return Ok(false);
        }
        let ctrl = k.modifiers.contains(Mod::CONTROL);
        let nav = self.focus == Focus::Nav;
        let chat = self.page == 4 && self.focus == Focus::Editor;
        let step = self.body_area.height.saturating_sub(1).max(1);
        match k.code {
            Key::Char('c') if ctrl && self.task.as_ref().is_some_and(|task| task.importing) => {
                self.quit_after_import = true;
                self.notice = "导入完成后退出，按 Esc 留在终端。".into();
            }
            Key::Char('c') if ctrl => return Ok(true),
            _ if self.clip.is_some() => self.clip_key(k, app)?,
            _ if self.reader.is_some()
                && nav
                && !matches!(k.code, Key::F(1) | Key::Char('?' | 'q'))
                && !(ctrl && matches!(k.code, Key::Char('k' | 't'))) =>
            {
                self.reader_key(k, app)?
            }
            Key::Esc if self.choosing_question() => {
                self.scoped(app)?;
                self.cancel_question_copy();
            }
            Key::Esc if self.picking_model() => self.close_models(),
            Key::Esc if nav && self.page == DIAGNOSTICS && self.diagnostic_details => {
                self.diagnostic_details = false;
                self.scroll = 0;
                self.refresh_page(app, false);
            }
            _ if self.picking_model() && self.focus == Focus::Editor => {
                if self.editor_width > 0 {
                    self.model_key(k.code, app)?;
                }
            }
            Key::Esc => {
                if self.task.as_ref().is_some_and(|task| task.importing) {
                    self.quit_after_import = false;
                    self.notice = "正在提交文献，请等待写入完成。".into();
                } else if self.task.is_some() {
                    // A blocking search may still hold the library mutex. Do not
                    // immediately try to acquire it on the event-loop thread.
                    self.cancel();
                    if self.page == 4 {
                        self.body = self.chat_body();
                        self.focus(Focus::Editor);
                        self.notice = "已取消，输入内容仍在编辑框。".into();
                    } else {
                        self.body = "已停止等待，输入内容仍在编辑框。".into();
                    }
                    self.scroll = 0;
                } else if self.focus == Focus::Palette {
                    self.close_palette();
                } else if self.editor_width == 0 {
                    if self.focus == Focus::Consent {
                        self.body.clear();
                    }
                    self.cancel();
                } else if self.page == 10 || (self.page == THEME && nav) {
                    self.select(self.previous_page, app);
                } else {
                    self.cancel();
                    self.refresh_page(app, false);
                }
            }
            _ if self.editor_width == 0 => (),
            Key::F(1) | Key::Tab | Key::BackTab if self.provider.is_some() => (),
            Key::Char('k' | 't') if ctrl && self.provider.is_some() => (),
            Key::Char('k') if ctrl && self.focus == Focus::Palette => self.close_palette(),
            Key::Up | Key::BackTab | Key::PageUp if self.focus == Focus::Palette => {
                self.move_selection(false)
            }
            Key::Down | Key::Tab | Key::PageDown if self.focus == Focus::Palette => {
                self.move_selection(true)
            }
            Key::PageDown => self.scroll = self.scroll.saturating_add(step).min(self.max_scroll),
            Key::PageUp => self.scroll = self.scroll.saturating_sub(step),
            Key::Home if nav => self.scroll = 0,
            Key::End if nav => self.scroll = self.max_scroll,
            Key::Char('f') if ctrl => self.wide = !self.wide,
            Key::F(2) if self.stage_title().is_some() => {
                if self.task.is_none() {
                    self.scoped(app)?;
                }
                self.toggle_steps();
            }
            _ if self.task.is_some() => (),
            Key::F(2) if nav && self.page == DIAGNOSTICS && k.modifiers == Mod::NONE => {
                self.diagnostic_details = !self.diagnostic_details;
                self.scroll = 0;
                self.refresh_page(app, false);
            }
            Key::F(1) if matches!(self.focus, Focus::Nav | Focus::Editor) => {
                self.select(
                    if self.page == 10 {
                        self.previous_page
                    } else {
                        10
                    },
                    app,
                );
            }
            Key::Char('t') if ctrl && matches!(self.focus, Focus::Nav | Focus::Editor) => {
                self.select(
                    if self.page == THEME {
                        self.previous_page
                    } else {
                        THEME
                    },
                    app,
                );
            }
            Key::Left | Key::Right if nav && self.page == THEME => {
                self.update_theme(app, self.theme.step(k.code == Key::Right))?;
            }
            Key::Char('n') if chat && k.modifiers == Mod::CONTROL => {
                if k.kind == KeyEventKind::Press {
                    self.scoped(app)?;
                    self.change_chat(None, true)?;
                }
            }
            Key::Left | Key::Right if chat && k.modifiers == Mod::ALT => {
                if k.kind == KeyEventKind::Press {
                    self.scoped(app)?;
                    let next = self.chat_book()?.neighbor(k.code == Key::Right);
                    self.change_chat(Some(next), true)?;
                }
            }
            Key::F(3) if self.provider.is_some() && self.focus == Focus::Editor => {
                if k.kind == KeyEventKind::Press && k.modifiers == Mod::NONE {
                    self.request_models(app, rt)?;
                }
            }
            Key::F(3) if chat => {
                self.scoped(app)?;
                self.toggle_chats()?;
            }
            Key::Char('r') if ctrl && chat => {
                self.scoped(app)?;
                self.recall_question();
            }
            Key::Char('k') if ctrl && self.focus != Focus::Consent => {
                self.notice.clear();
                self.focus(Focus::Palette);
            }
            Key::Char('q') if nav => return Ok(true),
            Key::Delete if nav && self.page == 1 => self.request_workspace_deletion(app)?,
            Key::Char('?') if nav => self.select(10, app),
            Key::Char(n @ '1'..='9') if nav => self.select(n as usize - '1' as usize, app),
            Key::Up if nav => self.select((self.page + PAGES.len() - 1) % PAGES.len(), app),
            Key::Down if nav => self.select((self.page + 1) % PAGES.len(), app),
            Key::Tab | Key::BackTab
                if self.focus != Focus::Consent && (!nav || self.editable()) =>
            {
                self.focus(if nav { Focus::Editor } else { Focus::Nav })
            }
            Key::Enter if nav && !self.editable() => self.select(self.page, app),
            Key::Enter if nav => self.focus(Focus::Editor),
            Key::Enter if chat && k.modifiers.contains(Mod::SHIFT) => self.insert("\n"),
            Key::Char('j') if chat && ctrl => self.insert("\n"),
            Key::Up | Key::Down if chat => {
                self.cursor = view::EditorRows::new(self.text(), self.cursor, self.editor_width)
                    .vertical(self.text(), k.code == Key::Down);
            }
            Key::Home if chat && !ctrl => {
                self.cursor = self.text()[..self.cursor].rfind('\n').map_or(0, |i| i + 1);
            }
            Key::End if chat && !ctrl => {
                self.cursor += self.text()[self.cursor..]
                    .find('\n')
                    .unwrap_or(self.text().len() - self.cursor);
            }
            Key::Enter => self.submit(app, rt)?,
            Key::Char(c) if !nav && !ctrl => self.insert(&c.to_string()),
            Key::Home if !nav => self.cursor = 0,
            Key::End if !nav => self.cursor = self.text().len(),
            Key::Left | Key::Backspace | Key::Right | Key::Delete if !nav => self.edit(k.code),
            _ => (),
        }
        Ok(false)
    }

    fn event(&mut self, event: Event, app: &App, rt: &Runtime) -> Result<bool> {
        if matches!(
            event,
            Event::Key(KeyEvent {
                kind: KeyEventKind::Press,
                ..
            }) | Event::Paste(_)
                | Event::Mouse(_)
        ) {
            let skip = self.revealing()
                && matches!(
                    event,
                    Event::Key(KeyEvent {
                        code: Key::Char(' '),
                        modifiers: Mod::NONE,
                        ..
                    })
                );
            self.finish_reveal();
            if skip {
                return Ok(false);
            }
        }
        match event {
            Event::Key(key) => return self.key(key, app, rt),
            _ if self.editor_width == 0 => (),
            _ if self.picking_model() && self.focus == Focus::Editor => (),
            Event::Paste(s)
                if self.task.is_none() && matches!(self.focus, Focus::Editor | Focus::Palette) =>
            {
                self.insert(&s)
            }
            Event::Mouse(m) if self.clip.is_some() => self.clip_mouse(m),
            Event::Mouse(m) if self.focus == Focus::Palette => match m.kind {
                MouseEventKind::Down(MouseButton::Left) => {
                    let area = self.palette.area;
                    if area.contains((m.column, m.row).into()) {
                        let target = self.palette.first() + usize::from(m.row - area.y);
                        if let Some(&page) = self.matching_pages().get(target) {
                            self.select(page, app);
                        }
                    } else if m.row == self.editor_y && (1..=self.editor_width).contains(&m.column)
                    {
                        self.cursor =
                            view::hit(self.text(), self.cursor, self.editor_width, m.column - 1);
                    }
                }
                MouseEventKind::ScrollDown => self.move_selection(true),
                MouseEventKind::ScrollUp => self.move_selection(false),
                _ => (),
            },
            Event::Mouse(m)
                if m.kind == MouseEventKind::Down(MouseButton::Left)
                    && self.stage_area.contains((m.column, m.row).into())
                    && self.stage_title().is_some() =>
            {
                return self.key(KeyEvent::new(Key::F(2), Mod::NONE), app, rt);
            }
            Event::Mouse(m) if self.focus != Focus::Palette => match m.kind {
                MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
                    if self.body_area.contains((m.column, m.row).into())
                        && self.reader.as_ref().is_some_and(|r| {
                            r.menu_open()
                                || (m.kind == MouseEventKind::ScrollUp && self.scroll == 0)
                                || (m.kind == MouseEventKind::ScrollDown
                                    && self.scroll == self.max_scroll)
                        }) =>
                {
                    let key = if m.kind == MouseEventKind::ScrollUp {
                        Key::Up
                    } else {
                        Key::Down
                    };
                    self.reader_key(KeyEvent::new(key, Mod::NONE), app)?;
                }
                MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
                    if self.body_area.contains((m.column, m.row).into()) =>
                {
                    self.scroll = if m.kind == MouseEventKind::ScrollUp {
                        self.scroll.saturating_sub(3)
                    } else {
                        self.scroll.saturating_add(3).min(self.max_scroll)
                    };
                }
                MouseEventKind::Down(MouseButton::Left)
                    if self.task.is_none() && self.focus != Focus::Consent =>
                {
                    if m.column < self.nav_width
                        && m.row >= self.nav_y
                        && usize::from(m.row - self.nav_y) < self.nav_rows
                    {
                        self.select(self.nav_first + usize::from(m.row - self.nav_y), app);
                    } else if self.editable()
                        && (self.editor_y..self.editor_y + self.editor_height).contains(&m.row)
                        && (1..=self.editor_width).contains(&m.column)
                    {
                        let offset = if self.page == 4 {
                            view::EditorRows::new(self.text(), self.cursor, self.editor_width)
                                .click(
                                    self.text(),
                                    self.editor_height,
                                    m.row - self.editor_y,
                                    m.column - 1,
                                )
                        } else {
                            view::hit(self.text(), self.cursor, self.editor_width, m.column - 1)
                        };
                        self.focus(Focus::Editor);
                        self.cursor = offset;
                    }
                }
                _ => (),
            },
            _ => (),
        }
        Ok(false)
    }
}

fn field<'a>(record: &'a Value, key: &str) -> Result<&'a str> {
    record[key].as_str().ok_or(Error::Internal)
}

fn permission_label(mode: &str) -> &str {
    match mode {
        "sandbox" => "Sandbox",
        "conservative" => "Conservative",
        "full" => "Full",
        other => other,
    }
}

fn monitor(app: &App, instance: &str) -> Result<String> {
    fn utc(timestamp: i64) -> Result<String> {
        time::OffsetDateTime::from_unix_timestamp(timestamp)
            .map_err(|_| Error::Internal)?
            .format(time::macros::format_description!(
                "[year]-[month]-[day] [hour]:[minute]:[second]"
            ))
            .map_err(|_| Error::Internal)
    }
    let report = app.research.monitor(instance)?;
    let counts = &report["checkpoints"];
    let count = |values: &Value, key: &str| values[key].as_u64().ok_or(Error::Internal);
    let mut lines = vec![
        format!(
            "问答任务 {}    尝试 {}    运行中 {}",
            count(counts, "runs")?,
            count(counts, "attempts")?,
            count(counts, "running")?
        ),
        format!(
            "模型请求    已授权 {}    已拒绝 {}",
            count(&report["permission_audit"], "allowed")?,
            count(&report, "denied_actions")?
        ),
    ];
    for (key, title) in [("single", "单角色"), ("multi", "四角色复核")] {
        let row = &report["performance"][key];
        if !row.is_null() {
            lines.push(format!(
                "{title}    成功 {}    失败 {}    取消 {}    平均 {:.0} 毫秒",
                count(row, "success")?,
                count(row, "failed")?,
                count(row, "cancelled")?,
                row["avg_duration_ms"].as_f64().ok_or(Error::Internal)?
            ));
        }
    }
    if let Some(rows) = report["role_checkpoints"]
        .as_object()
        .filter(|m| !m.is_empty())
    {
        lines.push("\n各角色最近通过的检查点（UTC）".into());
        for (role, label) in [
            ("delta", "Delta"),
            ("alpha", "Alpha"),
            ("beta", "Beta"),
            ("gamma", "Gamma"),
        ] {
            if let Some(row) = rows.get(role) {
                let when = utc(row["recorded"].as_i64().ok_or(Error::Internal)?)?;
                lines.push(format!(
                    "{label}    {when}    第 {} 次尝试    任务 {}",
                    count(row, "attempt")?,
                    row["run_id"].as_str().ok_or(Error::Internal)?
                ));
            }
        }
    }
    let runs = app.research.runs(instance, 20)?;
    lines.push(
        if runs.is_empty() {
            "\n暂无运行记录"
        } else {
            "\n最近记录（UTC）"
        }
        .into(),
    );
    for run in runs {
        let when = utc(run.updated)?;
        let state = match run.state.as_str() {
            "completed" => "完成",
            "failed" => "失败",
            "cancelled" => "已取消",
            "running" => "进行中",
            _ => "未知状态",
        };
        lines.push(format!(
            "{}    {state}    尝试 {} 次    {} 毫秒",
            when, run.attempts, run.duration_ms
        ));
    }
    Ok(lines.join("\n"))
}

fn template_label(entry: &Value) -> Result<String> {
    let kind = match field(entry, "type")? {
        "markdown" => "复核说明",
        "python_tool" => "Python 注释模板",
        "r_tool" => "R 注释模板",
        _ => return Err(Error::Internal),
    };
    let state = if entry["status"] == "success" {
        "已确认"
    } else {
        "待复核"
    };
    let instruction = field(entry, "instruction")?;
    if crate::research::sensitive_input(instruction) {
        return Err(Error::Forbidden);
    }
    let first = instruction
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .take(48)
        .collect::<String>();
    Ok(format!("{kind}    {state}    {first}"))
}

fn template_detail(lib: &Library, ws: &str, id: &str) -> Result<String> {
    if artifacts::owner(id)? != Some(ws) {
        return Err(Error::Forbidden);
    }
    let entry = artifacts::show(lib, id)?;
    if field(&entry, "workspace_id")? != ws || entry["result"]["plan"]["executes_code"] != false {
        return Err(Error::Forbidden);
    }
    let mut lines = vec![
        template_label(&entry)?,
        "只读预览。按 Esc 返回列表。".into(),
    ];
    for item in entry["result"]["artifacts"]
        .as_array()
        .ok_or(Error::Internal)?
    {
        lines.push(format!("\n{}", field(item, "content")?));
    }
    Ok(lines.join("\n"))
}

struct Restore;
impl Drop for Restore {
    fn drop(&mut self) {
        let _ = execute!(
            io::stdout(),
            DisableBracketedPaste,
            DisableMouseCapture,
            LeaveAlternateScreen,
            crossterm::cursor::Show
        );
        let _ = disable_raw_mode();
    }
}
pub fn require_interactive() -> Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return Err(Error::Invalid("请从交互终端启动。"));
    }
    Ok(())
}
pub fn run(app: App, workspace: Option<&str>, rt: &Runtime) -> Result<()> {
    require_interactive()?;
    let mut state = restore::load(&app, workspace)?;
    let fail = |_: io::Error| Error::Invalid("终端不可用，请检查输入输出设备。");
    enable_raw_mode().map_err(fail)?;
    let _restore = Restore;
    execute!(
        io::stdout(),
        EnterAlternateScreen,
        EnableMouseCapture,
        EnableBracketedPaste
    )
    .map_err(fail)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout())).map_err(fail)?;
    #[cfg(windows)]
    let mut input = windows_input::Input::default();
    loop {
        state.poll(&app);
        if state.quit_after_import && state.task.is_none() {
            break;
        }
        terminal
            .draw(|frame| view::render(frame, &mut state))
            .map_err(fail)?;
        if !event::poll(Duration::from_millis(if state.revealing() {
            chat::REVEAL_MS
        } else if state.task.is_some() || state.loading_models() {
            80
        } else {
            500
        }))
        .map_err(fail)?
        {
            continue;
        }
        let event = event::read().map_err(fail)?;
        #[cfg(windows)]
        let Some(event) = input.normalize(event, &mut state) else {
            continue;
        };
        match state.event(event, &app, rt) {
            Ok(true) => break,
            Err(e) => state.failure(e),
            _ => (),
        }
    }
    state.cancel();
    drop(terminal);
    drop(_restore);
    restore::save(&app.library, &state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::MouseEvent;
    use ratatui::backend::TestBackend;

    #[test]
    fn permission_labels_only_change_the_display() {
        assert_eq!(permission_label("conservative"), "Conservative");
        assert_eq!(permission_label("full"), "Full");
        assert_eq!(permission_label("custom Lab 甲"), "custom Lab 甲");
        let root = tempfile::tempdir().unwrap();
        let app = App::isolated(root.path()).unwrap();
        let mut screen = Screen::new(None);
        screen.select(SETTINGS, &app);
        assert!(screen.body.contains("权限    Sandbox"));
        assert_eq!(app.permission_summary().unwrap()["mode"], "sandbox");
    }

    fn draw(state: &mut Screen, width: u16, height: u16) {
        let mut term = Terminal::new(TestBackend::new(width, height)).unwrap();
        term.draw(|frame| view::render(frame, state)).unwrap();
    }
    fn key(code: Key) -> Event {
        Event::Key(KeyEvent::new(code, Mod::NONE))
    }
    fn click(column: u16, row: u16) -> Event {
        Event::Mouse(MouseEvent {
            column,
            row,
            modifiers: Mod::NONE,
            kind: MouseEventKind::Down(MouseButton::Left),
        })
    }

    #[test]
    fn theme_and_help_are_local_and_preserve_pending_questions_and_consent() {
        let root = tempfile::tempdir().unwrap();
        let app = App::isolated(root.path()).unwrap();
        let rt = Runtime::new().unwrap();
        let workspace = app.library.create_workspace("theme", None).unwrap();
        let mut s = Screen::new(Some(workspace.clone()));
        s.select(4, &app);
        draw(&mut s, 80, 24);
        s.focus(Focus::Editor);
        s.insert("draft");
        let settings = Event::Key(KeyEvent::new(Key::Char('t'), Mod::CONTROL));
        s.event(settings.clone(), &app, &rt).unwrap();
        assert_eq!(s.page, THEME);
        s.event(key(Key::Right), &app, &rt).unwrap();
        assert_eq!(s.theme.label(), "浅色");
        s.event(key(Key::Left), &app, &rt).unwrap();
        assert_eq!(s.theme.label(), "深色");
        s.event(key(Key::Enter), &app, &rt).unwrap();
        s.event(Event::Paste("accent #56A3FF".into()), &app, &rt)
            .unwrap();
        s.event(key(Key::Enter), &app, &rt).unwrap();
        assert!(s.body.contains("#56A3FF") && s.focus == Focus::Nav);
        s.event(key(Key::Esc), &app, &rt).unwrap();
        assert_eq!(s.page, 4);
        assert_eq!(s.text(), "draft");
        assert!(!s.chat_body().contains("/compact"));
        s.event(key(Key::F(1)), &app, &rt).unwrap();
        assert!(s.body.contains("/compact") && s.body.contains("Ctrl+T"));
        s.event(key(Key::Esc), &app, &rt).unwrap();
        s.drafts[4].clear();
        s.focus(Focus::Editor);
        s.insert("/theme light");
        s.event(key(Key::Enter), &app, &rt).unwrap();
        assert_eq!(s.theme.label(), "浅色");
        assert_eq!(s.text(), "");
        s.insert("/theme typo");
        assert!(s.event(key(Key::Enter), &app, &rt).is_err());
        assert_eq!(s.text(), "/theme typo");
        assert!(s.task.is_none());
        assert!(
            app.research
                .runs(&workspace.instance_id, 10)
                .unwrap()
                .is_empty()
        );
        s.focus(Focus::Consent);
        s.event(settings, &app, &rt).unwrap();
        s.event(key(Key::F(1)), &app, &rt).unwrap();
        assert!(s.focus == Focus::Consent && s.page == 4);
    }

    #[test]
    fn compact_layout_tracks_mouse_rows_with_and_without_context_meter() {
        let root = tempfile::tempdir().unwrap();
        let app = App::isolated(root.path()).unwrap();
        let rt = Runtime::new().unwrap();
        let ws = app.library.create_workspace("a", None).unwrap();
        let mut screen = Screen::new(Some(ws));
        screen.select(0, &app);
        draw(&mut screen, 90, 28);
        screen.event(click(1, 5), &app, &rt).unwrap();
        assert_eq!(screen.page, 4);
        draw(&mut screen, 90, 28);
        screen.event(click(1, 16), &app, &rt).unwrap();
        assert_eq!(screen.page, THEME);
        for (width, height) in [(38, 12), (74, 16), (120, 36)] {
            draw(&mut screen, width, height);
            assert!(screen.editor_y < height);
        }
    }

    #[test]
    fn paste_and_edit_never_split_a_cluster_or_silently_truncate_input() {
        let mut s = Screen::new(None);
        s.page = 4;
        s.focus(Focus::Editor);
        s.insert("a字👩‍🔬e\u{301}");
        s.edit(Key::Left);
        assert_eq!(&s.text()[s.cursor..], "e\u{301}");
        s.edit(Key::Backspace);
        assert_eq!(s.text(), "a字e\u{301}");
        s.edit(Key::Delete);
        assert_eq!(s.text(), "a字");
        s.insert("\r\nb\tc");
        assert_eq!(s.text(), "a字\nb c");
        for bad in ["a".repeat(4001), "x".repeat(4000), "a\u{202e}b".into()] {
            s.insert(&bad);
            assert_eq!(s.text(), "a字\nb c");
            assert!(!s.notice.is_empty());
        }
        s.insert("👩🔬");
        s.edit(Key::Left);
        s.insert("\u{200d}");
        assert_eq!(s.cursor, s.text().len());
        s.edit(Key::Backspace);
        assert_eq!(s.text(), "a字\nb c");
    }

    #[test]
    fn chat_events_preserve_logical_lines_and_hit_test_wrapped_graphemes() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::isolated(dir.path()).unwrap();
        let rt = Runtime::new().unwrap();
        let ws = app.library.create_workspace("input", None).unwrap();
        let mut s = Screen::new(Some(ws));
        s.select(4, &app);
        draw(&mut s, 38, 24);
        s.event(key(Key::Enter), &app, &rt).unwrap();
        let full = "字".repeat(18);
        s.event(
            Event::Paste(format!("{full}👩‍🔬e\u{301}\r\n\r末尾")),
            &app,
            &rt,
        )
        .unwrap();
        draw(&mut s, 38, 24);
        assert_eq!(s.editor_height, 4);
        assert_eq!(s.text(), format!("{full}👩‍🔬e\u{301}\n\n末尾"));
        s.event(click(2, s.editor_y + 1), &app, &rt).unwrap();
        assert_eq!(s.cursor, full.len());
        s.event(key(Key::Right), &app, &rt).unwrap();
        assert!(s.text()[s.cursor..].starts_with("e\u{301}"));
        s.event(key(Key::End), &app, &rt).unwrap();
        assert_eq!(&s.text()[s.cursor..], "\n\n末尾");
        s.event(key(Key::Down), &app, &rt).unwrap();
        assert_eq!(&s.text()[s.cursor..], "\n末尾");
        s.event(key(Key::Backspace), &app, &rt).unwrap();
        s.event(key(Key::Delete), &app, &rt).unwrap();
        assert_eq!(s.text(), format!("{full}👩‍🔬e\u{301}末尾"));
        for chord in [
            KeyEvent::new(Key::Char('j'), Mod::CONTROL),
            KeyEvent::new(Key::Enter, Mod::SHIFT),
        ] {
            s.event(Event::Key(chord), &app, &rt).unwrap();
        }
        assert!(s.task.is_none() && s.pending.is_none());
        assert_eq!(s.text(), format!("{full}👩‍🔬e\u{301}\n\n末尾"));
        draw(&mut s, 38, 12);
        assert_eq!(s.editor_height, 1);
        draw(&mut s, 100, 30);
        assert_eq!(s.editor_height, 3);
        s.event(key(Key::Up), &app, &rt).unwrap();
        assert_eq!(&s.text()[s.cursor..], "\n末尾");
        let fill = "🧪".repeat(4000 - s.text().chars().count());
        s.event(Event::Paste(fill), &app, &rt).unwrap();
        let before = s.text().to_owned();
        assert_eq!(before.chars().count(), 4000);
        s.event(Event::Paste("多余".into()), &app, &rt).unwrap();
        assert_eq!(s.text(), before);
        assert!(s.notice.contains("4000"));
        s.event(key(Key::Tab), &app, &rt).unwrap();
        s.event(key(Key::Char('2')), &app, &rt).unwrap();
        s.event(key(Key::Enter), &app, &rt).unwrap();
        s.event(Event::Paste("a\r\nb".into()), &app, &rt).unwrap();
        assert_eq!(s.text(), "a b");
    }

    #[test]
    fn palette_selection_tracks_visible_rows_and_restores_the_editor_without_dispatching() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::isolated(dir.path()).unwrap();
        let rt = Runtime::new().unwrap();
        let mut s = Screen::new(None);
        s.select(1, &app);
        draw(&mut s, 38, 12);
        s.event(key(Key::Enter), &app, &rt).unwrap();
        s.event(Event::Paste("+draft".into()), &app, &rt).unwrap();
        s.event(key(Key::Left), &app, &rt).unwrap();
        let open = Event::Key(KeyEvent::new(Key::Char('k'), Mod::CONTROL));
        s.event(open.clone(), &app, &rt).unwrap();
        s.event(key(Key::BackTab), &app, &rt).unwrap();
        draw(&mut s, 38, 12);
        assert_eq!(s.palette.selected, PAGES.len() - 1);
        assert!(s.palette.first() > 0 && s.focus == Focus::Palette);
        s.event(key(Key::Tab), &app, &rt).unwrap();
        assert_eq!(s.palette.selected, 0);
        s.event(key(Key::Esc), &app, &rt).unwrap();
        assert!(s.focus == Focus::Editor && s.cursor == 5 && s.text() == "+draft");
        s.event(open.clone(), &app, &rt).unwrap();
        s.event(Event::Paste("运行".into()), &app, &rt).unwrap();
        s.event(key(Key::Down), &app, &rt).unwrap();
        s.event(key(Key::Enter), &app, &rt).unwrap();
        assert_eq!(s.page, MONITOR);
        s.event(open, &app, &rt).unwrap();
        s.event(Event::Paste("THEME".into()), &app, &rt).unwrap();
        draw(&mut s, 80, 24);
        s.event(click(s.palette.area.x + 2, s.palette.area.y), &app, &rt)
            .unwrap();
        assert_eq!(s.page, THEME);
        assert!(app.library.workspaces().unwrap().is_empty());
        s.select(7, &app);
        s.event(key(Key::Enter), &app, &rt).unwrap();
        s.event(Event::Paste("private provider draft".into()), &app, &rt)
            .unwrap();
        s.select(0, &app);
        s.select(7, &app);
        assert!(s.text().is_empty());
    }

    #[test]
    fn settings_and_remote_lookups_use_explicit_consent_without_leaking_a_draft() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::isolated(dir.path()).unwrap();
        let rt = Runtime::new().unwrap();
        let ws = app.library.create_workspace("before", None).unwrap();
        let mut s = Screen::new(Some(ws));
        s.select(SETTINGS, &app);
        draw(&mut s, 80, 24);
        s.event(key(Key::Enter), &app, &rt).unwrap();
        for (text, enabled) in [("multi:on", true), ("multi:off", false)] {
            s.event(Event::Paste(text.into()), &app, &rt).unwrap();
            s.event(key(Key::Enter), &app, &rt).unwrap();
            assert_eq!(app.library.multi_agent().unwrap(), enabled);
            assert!(s.text().is_empty());
        }
        let previous = app.library.log_limit().unwrap();
        s.event(Event::Paste("4096".into()), &app, &rt).unwrap();
        s.event(key(Key::Enter), &app, &rt).unwrap();
        assert!(s.focus == Focus::Consent && s.body.contains("旧日志"));
        s.event(Event::Paste("YES".into()), &app, &rt).unwrap();
        assert!(s.event(key(Key::Enter), &app, &rt).is_err());
        assert_eq!(app.library.log_limit().unwrap(), previous);
        for ch in "YES".chars() {
            s.event(key(Key::Char(ch)), &app, &rt).unwrap();
        }
        s.event(key(Key::Enter), &app, &rt).unwrap();
        assert_eq!(app.library.log_limit().unwrap(), 4096);
        assert!(s.body.contains("4096") && s.focus == Focus::Editor);
        s.select(2, &app);
        s.event(key(Key::Enter), &app, &rt).unwrap();
        s.event(
            Event::Paste("search:crossref:scientific publishing".into()),
            &app,
            &rt,
        )
        .unwrap();
        s.event(key(Key::Enter), &app, &rt).unwrap();
        assert!(s.body.contains("crossref") && s.body.contains("scientific publishing"));
        assert!(s.focus == Focus::Consent && s.task.is_none());
        s.event(Event::Paste("YES".into()), &app, &rt).unwrap();
        assert!(s.event(key(Key::Enter), &app, &rt).is_err());
        s.event(key(Key::Esc), &app, &rt).unwrap();
        assert_eq!(s.text(), "search:crossref:scientific publishing");
        s.event(key(Key::Enter), &app, &rt).unwrap();
        s.event(key(Key::Enter), &app, &rt).unwrap();
        app.library.delete_workspace("before", "before").unwrap();
        app.library.create_workspace("before", None).unwrap();
        for ch in "YES".chars() {
            s.event(key(Key::Char(ch)), &app, &rt).unwrap();
        }
        let error = s.event(key(Key::Enter), &app, &rt).unwrap_err();
        assert_eq!(error.code(), "workspace_changed");
        s.failure(error);
        assert!(s.task.is_none() && s.ws.is_none() && s.text().is_empty());
    }

    #[test]
    fn paging_keeps_overlap_and_wheel_scrolls_only_the_document() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::isolated(dir.path()).unwrap();
        let rt = Runtime::new().unwrap();
        let mut s = Screen::new(None);
        s.body = "文献段落\n".repeat(100);
        for (width, height) in [(38, 12), (80, 24)] {
            draw(&mut s, width, height);
            s.event(key(Key::PageDown), &app, &rt).unwrap();
            assert_eq!(s.scroll + 1, s.body_area.height);
            let wheel = |column, row| {
                Event::Mouse(MouseEvent {
                    kind: MouseEventKind::ScrollDown,
                    column,
                    row,
                    modifiers: Mod::NONE,
                })
            };
            s.event(wheel(0, 1), &app, &rt).unwrap();
            assert_eq!(s.scroll + 1, s.body_area.height);
            s.event(wheel(s.body_area.x, s.body_area.y), &app, &rt)
                .unwrap();
            assert_eq!(s.scroll, s.body_area.height + 2);
            s.event(key(Key::End), &app, &rt).unwrap();
            assert_eq!(s.scroll, s.max_scroll);
            s.event(key(Key::Home), &app, &rt).unwrap();
            assert_eq!(s.scroll, 0);
        }
    }

    #[test]
    fn a_hidden_editor_or_modal_cannot_submit_or_select_a_background_item() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::isolated(dir.path()).unwrap();
        let rt = Runtime::new().unwrap();
        let mut s = Screen::new(None);
        s.select(1, &app);
        draw(&mut s, 80, 24);
        s.focus(Focus::Editor);
        s.insert("+demo");
        draw(&mut s, 37, 12);
        for event in [key(Key::Enter), Event::Paste("extra".into()), click(1, 3)] {
            assert!(!s.event(event, &app, &rt).unwrap());
        }
        assert_eq!(s.text(), "+demo");
        assert_eq!(s.page, 1);
        assert!(app.library.workspaces().unwrap().is_empty());
        draw(&mut s, 80, 24);
        s.focus(Focus::Palette);
        s.event(click(1, 3), &app, &rt).unwrap();
        assert!(s.focus == Focus::Palette && s.page == 1);
        s.event(Event::Paste("运行监控".into()), &app, &rt).unwrap();
        s.event(key(Key::Enter), &app, &rt).unwrap();
        assert_eq!(s.page, MONITOR);
        s.event(key(Key::Char('?')), &app, &rt).unwrap();
        s.event(key(Key::Esc), &app, &rt).unwrap();
        assert_eq!(s.page, MONITOR);
        s.event(key(Key::Char('2')), &app, &rt).unwrap();
        assert_eq!(s.text(), "+demo");
    }

    #[test]
    fn scoped_drafts_do_not_cross_a_recreated_workspace_or_global_pages() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::isolated(dir.path()).unwrap();
        let a = app.library.create_workspace("a", None).unwrap();
        let b = app.library.create_workspace("b", None).unwrap();
        let mut s = Screen::new(Some(a.clone()));
        for i in SCOPED_INPUTS {
            s.drafts[i] = "private".into();
        }
        s.drafts[8] = "global".into();
        s.switch_workspace(b.clone());
        assert!(SCOPED_INPUTS.iter().all(|&i| s.drafts[i].is_empty()));
        assert_eq!(s.drafts[8], "global");
        s.switch_workspace(a);
        assert!(SCOPED_INPUTS.iter().all(|&i| s.drafts[i] == "private"));
        s.switch_workspace(b);
        app.library.delete_workspace("a", "a").unwrap();
        s.switch_workspace(app.library.create_workspace("a", None).unwrap());
        assert!(SCOPED_INPUTS.iter().all(|&i| s.drafts[i].is_empty()));
    }

    #[test]
    fn deletion_is_typed_cancellable_and_bound_to_the_open_generation() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::isolated(dir.path()).unwrap();
        let rt = Runtime::new().unwrap();
        let a = app.library.create_workspace("same", None).unwrap();
        app.library.create_workspace("other", None).unwrap();
        let mut s = Screen::new(Some(a));
        s.select(1, &app);
        draw(&mut s, 90, 24);
        s.event(key(Key::Delete), &app, &rt).unwrap();
        assert!(s.focus == Focus::Consent && s.body.contains("不可恢复"));
        s.event(Event::Paste("same".into()), &app, &rt).unwrap();
        s.event(click(1, 3), &app, &rt).unwrap();
        assert!(s.page == 1 && s.query.is_empty());
        s.insert("other");
        assert!(s.event(key(Key::Enter), &app, &rt).is_err());
        s.event(key(Key::Esc), &app, &rt).unwrap();
        assert!(s.focus == Focus::Nav && s.query.is_empty());
        assert_eq!(app.library.workspaces().unwrap().len(), 2);

        s.event(key(Key::Delete), &app, &rt).unwrap();
        app.library.delete_workspace("same", "same").unwrap();
        let replacement = app.library.create_workspace("same", None).unwrap();
        s.insert("same");
        let error = s.event(key(Key::Enter), &app, &rt).unwrap_err();
        assert_eq!(error.code(), "workspace_changed");
        s.failure(error);
        assert!(s.ws.is_none() && s.query.is_empty());
        assert_eq!(
            app.library.workspace("same").unwrap().instance_id,
            replacement.instance_id
        );

        s.switch_workspace(replacement);
        s.drafts[4] = "private".into();
        s.event(key(Key::Delete), &app, &rt).unwrap();
        for ch in "same".chars() {
            s.event(key(Key::Char(ch)), &app, &rt).unwrap();
        }
        s.event(key(Key::Enter), &app, &rt).unwrap();
        assert!(s.ws.is_none() && s.drafts[4].is_empty() && s.focus == Focus::Nav);
        assert!(app.library.workspace("same").is_err());
        assert!(app.library.workspace("other").is_ok());
    }

    #[test]
    fn selecting_or_refreshing_a_retired_workspace_drops_private_content() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::isolated(dir.path()).unwrap();
        let rt = Runtime::new().unwrap();
        let a = app.library.create_workspace("a", None).unwrap();
        let mut s = Screen::new(Some(a));
        s.select(5, &app);
        draw(&mut s, 80, 24);
        s.drafts[5] = "private".into();
        s.body = "private".into();
        let mut other = Screen::new(s.ws.clone());
        other.drafts[4] = "private".into();
        app.library.delete_workspace("a", "a").unwrap();
        app.library.create_workspace("a", None).unwrap();
        s.event(key(Key::Esc), &app, &rt).unwrap();
        other.select(4, &app);
        for state in [s, other] {
            assert!(state.ws.is_none() && state.body.is_empty() && state.text().is_empty());
            assert!(!state.notice.is_empty());
        }
    }

    #[test]
    fn a_cancelled_or_retired_response_cannot_overwrite_another_view() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::isolated(dir.path()).unwrap();
        let rt = Runtime::new().unwrap();
        let a = app.library.create_workspace("a", None).unwrap();
        let mut s = Screen::new(Some(a.clone()));
        s.select(4, &app);
        draw(&mut s, 80, 24);
        s.focus(Focus::Editor);
        s.insert("draft");
        s.start(&rt, std::future::pending());
        s.event(key(Key::Esc), &app, &rt).unwrap();
        assert!(s.task.is_none() && s.pending.is_none());
        assert_eq!(s.text(), "draft");

        let (tx, result) = mpsc::channel();
        s.task = Some(Task {
            progress: None,
            importing: false,
            result,
            page: 4,
            instance: Some(a.instance_id),
            handle: rt.spawn(std::future::pending::<()>()),
        });
        app.library.delete_workspace("a", "a").unwrap();
        app.library.create_workspace("a", None).unwrap();
        tx.send(Ok(Completion::Page("old answer".into()))).unwrap();
        s.poll(&app);
        assert!(s.ws.is_none() && s.body.is_empty() && s.text().is_empty());
    }

    #[test]
    fn tools_preflight_and_template_details_are_bound_to_the_selected_instance() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::isolated(dir.path()).unwrap();
        let rt = Runtime::new().unwrap();
        let a = app.library.create_workspace("a", None).unwrap();
        let b = app.library.create_workspace("b", None).unwrap();
        let mut s = Screen::new(Some(a.clone()));
        s.select(TOOLS, &app);
        s.focus(Focus::Editor);
        s.insert("+stats.descriptive");
        s.submit(&app, &rt).unwrap();
        assert!(s.body.contains("已启用 1 项"));
        s.insert("stats.descriptive");
        s.submit(&app, &rt).unwrap();
        assert!(s.body.contains("data = [1, 3, 6, 7]") && s.body.contains("未执行工具"));
        s.select(MONITOR, &app);
        assert!(s.body.contains("暂无运行记录"));
        let item = artifacts::generate(
            &app.library,
            json!({"workspace_id":"a","instruction":"核对原文和引用"}),
        )
        .unwrap();
        s.select(TEMPLATES, &app);
        assert!(s.body.contains("#1") && s.body.contains("核对原文和引用"));
        s.focus(Focus::Editor);
        s.insert("#1");
        s.submit(&app, &rt).unwrap();
        assert!(s.body.contains("复核计划") && s.body.contains("只读"));
        s.switch_workspace(b);
        let (lib, _) = s.scoped(&app).unwrap();
        assert!(template_detail(&lib, "b", item["id"].as_str().unwrap()).is_err());
        assert!(s.submit_tool(&app, &rt, "rust stats.descriptive").is_err());
        s.select(TEMPLATES, &app);
        assert!(s.template_ids.is_empty() && !s.body.contains("核对原文和引用"));
        s.switch_workspace(a);
        app.library.delete_workspace("a", "a").unwrap();
        app.library.create_workspace("a", None).unwrap();
        assert!(s.scoped(&app).is_err());
    }
}
