//! One in-memory book per workspace generation. The first entry is active.
//! Its live text belongs to the editor. Inactive entries own their drafts.
use super::{App, ChatSession, Error, Focus, Result, Screen, Transcript};
use crate::terminal::printable;
use std::mem;

#[cfg(test)]
mod tests;

const WORKSPACES: usize = 16;
const LIMIT: usize = 32;

pub(in crate::terminal) struct ChatBook {
    next: u64,
    recent: Vec<ChatSession>,
}

pub(in crate::terminal) struct Removal {
    instance: String,
    id: u64,
    clear_only: bool,
}

fn label(text: &str, limit: usize) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .filter(|&c| printable(c))
        .take(limit)
        .collect::<String>()
        .trim()
        .to_owned()
}

impl ChatSession {
    fn new(id: u64) -> Self {
        Self {
            id,
            ..Self::default()
        }
    }

    fn blank(&self) -> bool {
        self.title.is_empty()
            && !self.pinned
            && self.context.is_none()
            && self.recent.is_empty()
            && self.draft.is_empty()
    }

    pub(super) fn name_from_first(&mut self, question: &str) {
        if self.title.is_empty() {
            self.title = label(question, 48);
        }
    }

    // The automatic live title may come from a turn that is no longer in
    // the visible eight. Never carry that omitted question into a snapshot.
    pub(super) fn archive_title(&self) -> String {
        if !self.named
            && let Some(first) = self.recent.back()
        {
            return label(&first.question, 48);
        }
        self.name()
    }

    fn name(&self) -> String {
        if self.title.is_empty() {
            format!("新对话 {}", self.id)
        } else {
            self.title.clone()
        }
    }

    fn matches(&self, query: &str, draft: &str) -> bool {
        query.is_empty()
            || self.name().to_lowercase().contains(query)
            || draft.to_lowercase().contains(query)
            || self.recent.iter().any(|turn| turn.matches(query))
    }
}

impl Default for ChatBook {
    fn default() -> Self {
        Self {
            next: 2,
            recent: vec![ChatSession::new(1)],
        }
    }
}

impl ChatBook {
    pub(super) fn current(&self) -> &ChatSession {
        &self.recent[0]
    }

    pub(super) fn current_mut(&mut self) -> &mut ChatSession {
        &mut self.recent[0]
    }

    pub(in crate::terminal) fn empty(&self) -> bool {
        self.recent.len() == 1 && self.current().blank()
    }

    fn index(&self, id: u64) -> Result<usize> {
        self.recent
            .iter()
            .position(|entry| entry.id == id)
            .ok_or(Error::Invalid("未找到该对话，请按 F3 查看编号。"))
    }

    pub(in crate::terminal) fn neighbor(&self, forward: bool) -> u64 {
        let mut ids = self.recent.iter().map(|entry| entry.id).collect::<Vec<_>>();
        ids.sort_unstable();
        let at = ids.partition_point(|&id| id < self.current().id);
        ids[(at + if forward { 1 } else { ids.len() - 1 }) % ids.len()]
    }

    fn create(&mut self) -> Result<usize> {
        if self.recent.len() >= LIMIT {
            return Err(Error::Invalid(
                "已达 32 个对话，请先用 /delete 编号 删除一个。",
            ));
        }
        let id = self.next;
        self.next = id.checked_add(1).ok_or(Error::Internal)?;
        self.recent.push(ChatSession::new(id));
        Ok(self.recent.len() - 1)
    }

    fn list(&self, query: &str, editing: &str) -> String {
        let query = query.trim().to_lowercase();
        let mut lines = Vec::new();
        for pinned in [true, false] {
            for (index, chat) in self
                .recent
                .iter()
                .enumerate()
                .filter(|(_, s)| s.pinned == pinned)
            {
                let draft = if index == 0 { editing } else { &chat.draft };
                if !chat.matches(&query, draft) {
                    continue;
                }
                let marker = if index == 0 { "当前" } else { "    " };
                let pin = if pinned { " · 置顶" } else { "" };
                let unsent = if draft.is_empty() { "" } else { " · 草稿" };
                let turns = chat.context.as_ref().map_or(0, |c| c.turns);
                lines.push(format!(
                    "{marker}  #{}  {}  ·  {turns} 轮{pin}{unsent}",
                    chat.id,
                    chat.name()
                ));
            }
        }
        if lines.is_empty() {
            lines.push("没有匹配的对话。".into());
        }
        format!(
            "对话 {}/{}  ·  /switch 编号  ·  /new  ·  F3 返回\nAlt+←/→ 切换并保留草稿  ·  /delete 编号\n\n{}",
            self.recent.len(),
            LIMIT,
            lines.join("\n")
        )
    }
}

fn number(text: &str) -> Result<u64> {
    text.strip_prefix('#')
        .unwrap_or(text)
        .parse::<u64>()
        .ok()
        .filter(|&id| id > 0)
        .ok_or(Error::Invalid("请输入有效的对话编号，按 F3 查看。"))
}

impl Screen {
    pub(in crate::terminal) fn chat_book(&mut self) -> Result<&mut ChatBook> {
        let instance = self.workspace()?.instance_id.clone();
        if self.chats.len() >= WORKSPACES && !self.chats.contains_key(&instance) {
            return Err(Error::Invalid(
                "已保留 16 个工作区的对话。请先删除其他工作区的对话并清空草稿。",
            ));
        }
        Ok(self.chats.entry(instance).or_default())
    }

    pub(in crate::terminal) fn change_chat(&mut self, id: Option<u64>, keep: bool) -> Result<()> {
        // Validate the destination before taking any text out of the editor.
        let (draft, caret) = if keep {
            (self.drafts[4].clone(), self.cursor)
        } else {
            (String::new(), 0)
        };
        let book = self.chat_book()?;
        let index = match id {
            Some(id) => book.index(id)?,
            None if draft.is_empty() && book.current().blank() => 0,
            None => book.create()?,
        };
        if index != 0 {
            let selected = book.recent.remove(index);
            book.current_mut().draft = draft;
            book.current_mut().caret = caret;
            book.recent.insert(0, selected);
            let caret = mem::take(&mut book.current_mut().caret);
            self.drafts[4] = mem::take(&mut book.current_mut().draft);
            self.cursor = caret;
        } else if !keep {
            self.drafts[4].clear();
            self.cursor = 0;
        }
        self.body = self.chat_body();
        self.notice.clear();
        self.scroll = 0;
        Ok(())
    }

    pub(super) fn start_question_draft(&mut self, question: String, caret: usize) -> Result<()> {
        // Unlike Ctrl+N, reserve a distinct slot even if the current chat is
        // blank. Nothing in the editor changes if the book is already full.
        let book = self.chat_book()?;
        let index = book.create()?;
        let next = &mut book.recent[index];
        next.recalled_draft = true;
        next.caret = question.len();
        next.draft = question;
        let id = next.id;
        self.pending = None;
        self.focus(Focus::Editor);
        self.cursor = caret;
        self.change_chat(Some(id), true)
    }

    pub(in crate::terminal) fn toggle_chats(&mut self) -> Result<()> {
        if !self.transcript.listing {
            return self.show_chats("");
        }
        self.body = self.chat_body();
        self.notice.clear();
        self.scroll = 0;
        Ok(())
    }

    fn show_chats(&mut self, query: &str) -> Result<()> {
        let book = self.chats.get(&self.workspace()?.instance_id);
        self.body = match book {
            Some(book) => book.list(query, &self.drafts[4]),
            None => ChatBook::default().list(query, &self.drafts[4]),
        };
        self.transcript = Transcript {
            listing: true,
            ..Transcript::default()
        };
        self.notice.clear();
        self.scroll = 0;
        Ok(())
    }

    fn request_removal(&mut self, id: u64, clear_only: bool) -> Result<()> {
        let book = self.chat_book()?;
        let target = &book.recent[book.index(id)?];
        let action = if clear_only {
            "清空当前对话的问答和上下文，保留对话与置顶设置"
        } else {
            "删除此对话，包括问答、上下文及未发送的草稿"
        };
        self.body = format!(
            "确认{action}？\n#{id}  {}\n\n不可恢复。工作区问答记录仍保留。\n手动输入 YES 确认，Esc 取消。",
            target.name()
        );
        self.removal = Some(Removal {
            instance: self.workspace()?.instance_id.clone(),
            id,
            clear_only,
        });
        self.transcript = Transcript::default();
        self.focus(Focus::Consent);
        Ok(())
    }

    pub(super) fn confirm_removal(&mut self, app: &App, ws: &str, instance: &str) -> Result<()> {
        if self.query != "YES" {
            return Err(Error::Invalid("请手动输入 YES 确认移除，或按 Esc 取消。"));
        }
        let action = self
            .removal
            .as_ref()
            .filter(|action| action.instance == instance)
            .ok_or(Error::Forbidden)?;
        let book = self.chats.get_mut(instance).ok_or(Error::Forbidden)?;
        let index = book.index(action.id)?;
        if let Some(context) = &book.recent[index].context {
            match app.clear_conversation(ws, instance, None, &context.cursor) {
                Err(e) if e.code() != "context_expired" => return Err(e),
                _ => (),
            }
        }
        let cleared = action.clear_only;
        if cleared {
            let session = &mut book.recent[index];
            session.context = None;
            session.recent.clear();
            if !session.named {
                session.title.clear();
            }
        } else {
            if book.recent.len() == 1 {
                book.create()?;
            }
            book.recent.remove(index);
        }
        self.drafts[4] = mem::take(&mut book.current_mut().draft);
        let caret = mem::take(&mut book.current_mut().caret);
        self.removal = None;
        self.focus(Focus::Editor);
        self.cursor = caret.min(self.drafts[4].len());
        self.body = self.chat_body();
        self.notice = if cleared {
            "已清空当前问答。"
        } else {
            "已删除对话。"
        }
        .into();
        Ok(())
    }

    pub(super) fn local_chat(&mut self, app: &App, value: &str) -> Result<()> {
        let (command, args) = value
            .split_once(char::is_whitespace)
            .map_or((value, ""), |(cmd, args)| (cmd, args.trim()));
        match command {
            "/pin" | "/rename" | "/delete" | "/clear" | "/save" if self.browsing_archives() => {
                return Err(Error::Invalid(
                    "存档只读。请用 /history 返回当前对话后再操作。",
                ));
            }
            "/save" => return self.request_archive(args),
            "/archives" | "/archive" | "/next" | "/prev" | "/back" => {
                return self.browse_archives(app, command, args);
            }
            "/new" if args.is_empty() => return self.change_chat(None, false),
            "/switch" => return self.change_chat(Some(number(args)?), false),
            "/clear" if args.is_empty() => {
                let id = self.chat_book()?.current().id;
                return self.request_removal(id, true);
            }
            "/delete" => {
                let id = if args.is_empty() {
                    self.chat_book()?.current().id
                } else {
                    number(args)?
                };
                return self.request_removal(id, false);
            }
            "/pin" if args.is_empty() => {
                let session = self.chat_book()?.current_mut();
                session.pinned = !session.pinned;
            }
            "/rename" if !args.is_empty() => {
                let name = label(args, 65);
                if name.is_empty() || name.chars().count() > 64 {
                    return Err(Error::Invalid("请输入 1 至 64 字的对话名称。"));
                }
                let session = self.chat_book()?.current_mut();
                session.title = name;
                session.named = true;
            }
            "/chats" | "/find" => (),
            "/history" | "/context" | "/compact" if args.is_empty() => (),
            _ => return Err(Error::Invalid("命令或参数无效。按 F1 查看问答命令。")),
        }
        self.drafts[4].clear();
        self.cursor = 0;
        self.transcript = Transcript::default();
        self.body = match command {
            "/context" => self.context_detail(),
            "/history" => self.show_turns(None, true),
            "/find" => self.show_turns(Some(args.to_lowercase()), false),
            "/compact" => "当前没有可压缩的对话。".into(),
            _ => return self.show_chats(if command == "/chats" { args } else { "" }),
        };
        Ok(())
    }
}
