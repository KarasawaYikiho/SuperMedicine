//! Explicit local copies only. Browsing never supplies a conversation cursor,
//! issues a model request, or changes the active session.
use super::{App, ChatSession, Error, Focus, Result, Screen, Transcript};
use crate::library::{
    Library,
    chat_archives::{Archive, Page, Snapshot, Source, Turn},
};
use std::{fmt::Write, ops::Range};

#[cfg(test)]
mod tests;

pub(in crate::terminal) struct Save {
    instance: String,
    chat: u64,
    cursor: String,
    title: String,
}

impl ChatSession {
    pub(super) fn truncation(&self) -> Option<String> {
        let total = self.context.as_ref()?.turns;
        let kept = self.recent.len();
        (total > kept && kept > 0).then(|| format!(
            "共 {total} 轮，仅保留最近 {kept} 轮（第 {}–{total} 轮）。较早 {} 轮不在存档范围内。",
            total - kept + 1, total - kept
        ))
    }

    fn snapshot(&self, title: String) -> Result<Snapshot> {
        let turns = self
            .recent
            .iter()
            .rev()
            .enumerate()
            .map(|(index, t)| Turn {
                question: t.question.clone(),
                answer: t.answer.text.clone(),
                page: None,
                sources: t
                    .answer
                    .sources
                    .iter()
                    .map(|(s, _)| Source {
                        title: s.title.clone(),
                        page: s.page,
                    })
                    .collect(),
                parent: (index > 0).then_some(index),
                starred: false,
                regenerated: false,
            })
            .collect();
        let input = Snapshot::new(title, turns);
        // Do not silently redact a model answer. Reject an intact passage
        // copied anywhere in the public fields, even in a later turn.
        for excerpt in self
            .recent
            .iter()
            .flat_map(|t| &t.answer.sources)
            .map(|(_, text)| text.trim())
            .filter(|s| !s.is_empty())
        {
            if input.fields().any(|text| text.contains(excerpt)) {
                return Err(Error::Invalid(
                    "标题、问答或来源标题中包含完整原文片段，未保存。",
                ));
            }
        }
        Ok(input)
    }
}

impl Screen {
    pub(super) fn request_archive(&mut self, args: &str) -> Result<()> {
        let chat = self
            .chat()
            .filter(|c| !c.recent.is_empty())
            .ok_or(Error::Invalid("没有可保存的完整问答。"))?;
        let title = if args.is_empty() {
            chat.archive_title()
        } else {
            args.to_owned()
        };
        if title.chars().count() > 80 || title.chars().any(char::is_control) {
            return Err(Error::Invalid("请输入 1 至 80 字的单行存档标题。"));
        }
        let ws = self.workspace()?;
        let save = Save {
            instance: ws.instance_id.clone(),
            chat: chat.id,
            cursor: chat
                .context
                .as_ref()
                .ok_or(Error::ContextExpired)?
                .cursor
                .clone(),
            title,
        };
        let scope = chat
            .truncation()
            .unwrap_or_else(|| format!("共 {} 轮，全部保存。", chat.recent.len()));
        self.body = format!(
            "{scope}\n保存当前对话 #{} 到本地工作区「{}」？\n标题「{}」\n\n保存问题、回答、来源标题和页码。不会保存引用原文、草稿或上下文摘要。\n手动输入 YES 确认，Esc 取消。",
            save.chat, ws.id, save.title
        );
        self.archive_save = Some(save);
        self.transcript = Transcript::default();
        self.focus(Focus::Consent);
        Ok(())
    }

    pub(super) fn confirm_archive(&mut self, app: &App, ws: &str, instance: &str) -> Result<()> {
        if self.query != "YES" {
            return Err(Error::Invalid(
                "请手动输入 YES 确认本地存档，或按 Esc 取消。",
            ));
        }
        let save = self.archive_save.as_ref().ok_or(Error::Forbidden)?;
        let chat = self.chat().ok_or(Error::Forbidden)?;
        if save.instance != instance
            || save.chat != chat.id
            || chat
                .context
                .as_ref()
                .is_none_or(|c| c.cursor != save.cursor)
        {
            return Err(Error::Forbidden);
        }
        let input = chat.snapshot(save.title.clone())?;
        let library = app.library.for_workspace(ws, instance);
        let saved = app.save_chat_archive(&library, ws, input)?;
        self.archive_save = None;
        self.drafts[4].clear();
        self.focus(Focus::Editor);
        self.body = self.chat_body();
        self.notice = format!(
            "已保存 {} 轮。输入 /archives 查看本地存档。",
            saved.turn_count
        );
        Ok(())
    }
}

// Bound each redraw below the terminal's u16 scroll range even for an
// imported archive consisting almost entirely of newlines.
struct Detail {
    id: String,
    text: String,
    pages: Vec<Range<usize>>,
    questions: Vec<Range<usize>>,
    index: usize,
    draft_caret: usize,
    draft_scroll: u16,
}

impl Detail {
    fn new(archive: Archive) -> Self {
        let mut text = format!(
            "{}\n{}\n",
            archive.summary.title, archive.summary.created_at
        );
        let mut questions = Vec::new();
        for (i, turn) in archive.turns.into_iter().enumerate() {
            let _ = writeln!(text, "\n{}", turn.heading(i));
            let start = text.len();
            text.push_str(&turn.question);
            questions.push(start..text.len());
            let _ = writeln!(text, "\n\n{}", turn.answer);
            for (n, source) in turn.sources.iter().enumerate() {
                let _ = writeln!(text, "[{}] {} · 第 {} 页", n + 1, source.title, source.page);
            }
        }
        let mut pages = Vec::new();
        let mut start = 0;
        const PART: usize = 32 * 1024;
        while start < text.len() {
            let mut end = text.floor_char_boundary((start + PART).min(text.len()));
            if end < text.len()
                && let Some(n) = text[start..end].rfind('\n').filter(|&n| n > PART / 2)
            {
                end = start + n + 1;
            }
            end = crate::terminal::view::section_end(&text, start, end);
            pages.push(start..end);
            start = end;
        }
        Self {
            id: archive.summary.id,
            text,
            pages,
            questions,
            index: 0,
            draft_caret: 0,
            draft_scroll: 0,
        }
    }

    fn render(&self) -> String {
        format!(
            "只读存档 · 未经核验 · 第 {}/{} 页\nCtrl+R 复制问题到新草稿 · 共 {} 轮\n/prev 上一页 · /next 下一页 · /back 返回列表\n\n{}",
            self.index + 1,
            self.pages.len(),
            self.questions.len(),
            &self.text[self.pages[self.index].clone()]
        )
    }
}

pub(super) struct Browser {
    query: String,
    page: Page,
    detail: Option<Detail>,
}

impl Browser {
    fn load(lib: &Library, ws: &str, query: &str, offset: usize) -> Result<Self> {
        let mut page =
            lib.chat_archives(ws, query, offset.try_into().map_err(|_| Error::Internal)?)?;
        if offset > 0 && page.items.is_empty() {
            // A deletion in another client may have removed the last page.
            page = lib.chat_archives(ws, query, 0)?;
        }
        Ok(Self {
            query: query.to_owned(),
            page,
            detail: None,
        })
    }

    fn navigate(&mut self, lib: &Library, ws: &str, command: &str, args: &str) -> Result<()> {
        if command == "/archive" {
            // Resolve the displayed number to its immutable ID. Never re-run
            // a search and select by position after another client has saved.
            let item = args
                .strip_prefix('#')
                .unwrap_or(args)
                .parse::<usize>()
                .ok()
                .and_then(|n| n.checked_sub(self.page.offset + 1))
                .and_then(|i| self.page.items.get(i))
                .ok_or(Error::Invalid(
                    "请用 /archive 编号 打开当前列表页中的存档。",
                ))?;
            self.detail = Some(Detail::new(lib.chat_archive(ws, &item.id)?));
            return Ok(());
        }
        if !args.is_empty() {
            return Err(Error::Invalid("翻页或返回列表无需参数。"));
        }
        if command == "/back" {
            *self = Self::load(lib, ws, &self.query, self.page.offset)?;
            return Ok(());
        }
        let (offset, step, total) = match &self.detail {
            Some(doc) => {
                // A web client may have deleted the immutable archive since
                // this page was drawn. Never turn to another cached page then.
                lib.chat_archive(ws, &doc.id)?;
                (doc.index, 1, doc.pages.len())
            }
            None => (self.page.offset, self.page.limit, self.page.total),
        };
        let next = if command == "/next" {
            (offset + step < total)
                .then_some(offset + step)
                .ok_or(Error::Invalid("已是最后一页。"))?
        } else {
            offset
                .checked_sub(step)
                .ok_or(Error::Invalid("已是第一页。"))?
        };
        if let Some(doc) = &mut self.detail {
            doc.index = next;
        } else {
            *self = Self::load(lib, ws, &self.query, next)?;
        }
        Ok(())
    }

    fn render(&self) -> String {
        if let Some(doc) = &self.detail {
            return doc.render();
        }
        let page = &self.page;
        let mut text = format!(
            "本地对话存档 · 共 {} 份 · 第 {}/{} 页\n",
            page.total,
            page.offset / page.limit + 1,
            page.total.div_ceil(page.limit).max(1)
        );
        if !self.query.is_empty() {
            let _ = writeln!(text, "检索「{}」", self.query);
        }
        text.push_str("/archive 编号 查看 · /prev 上一页 · /next 下一页\n/archives [关键词] 检索 · /history 返回当前对话\n\n");
        if page.items.is_empty() {
            text.push_str("没有匹配的存档。返回当前对话后可用 /save [标题] 保存。");
        }
        for (i, item) in page.items.iter().enumerate() {
            let _ = writeln!(
                text,
                "#{}  {} · {} 轮 · {}",
                page.offset + i + 1,
                item.title,
                item.turn_count,
                item.created_at
            );
        }
        text
    }
}

impl Screen {
    pub(in crate::terminal) fn choosing_question(&self) -> bool {
        self.focus == Focus::Consent && self.browsing_archives()
    }

    // Expose only a short, numeric choice. Other confirmation text stays masked.
    pub(in crate::terminal) fn archive_number(&self) -> Option<&str> {
        (self.choosing_question()
            && self.query.len() <= 3
            && self.query.bytes().all(|b| b.is_ascii_digit()))
        .then_some(self.query.as_str())
    }

    pub(super) fn choose_archive_question(&mut self) {
        let Some(detail) = self
            .transcript
            .archives
            .as_mut()
            .and_then(|b| b.detail.as_mut())
        else {
            self.notice = "请先用 /archive 编号 打开一份存档。".into();
            return;
        };
        detail.draft_caret = self.cursor;
        detail.draft_scroll = self.scroll;
        self.focus(Focus::Consent);
        self.notice.clear();
    }

    pub(in crate::terminal) fn cancel_question_copy(&mut self) {
        self.focus(Focus::Editor);
        if let Some(detail) = self
            .transcript
            .archives
            .as_ref()
            .and_then(|b| b.detail.as_ref())
        {
            self.cursor = detail.draft_caret;
            self.scroll = detail.draft_scroll;
        }
        self.notice.clear();
    }

    pub(in crate::terminal) fn invalidate_archive(&mut self) {
        if self.choosing_question() {
            self.cancel_question_copy();
        }
        if let Some(browser) = &mut self.transcript.archives {
            browser.detail = None;
            browser.page.items.clear();
        }
        self.body = "存档已失效。输入 /back 刷新列表，或按 Esc 返回当前对话。".into();
        self.scroll = 0;
    }

    pub(in crate::terminal) fn copy_archive_question(&mut self, app: &App) -> Result<()> {
        let (library, ws) = self.scoped(app)?;
        let detail = self
            .transcript
            .archives
            .as_ref()
            .and_then(|b| b.detail.as_ref())
            .ok_or(Error::Forbidden)?;
        let index = self
            .archive_number()
            .and_then(|text| text.parse::<usize>().ok())
            .and_then(|n| n.checked_sub(1))
            .filter(|&i| i < detail.questions.len())
            .ok_or(Error::Invalid("请输入存档中的问答编号，或按 Esc 取消。"))?;
        // Only accept the exact question the user saw, never a replacement
        // at the same position in a refreshed list or a cached, deleted turn.
        let archive = library.chat_archive(&ws.id, &detail.id)?;
        let turn = archive
            .turns
            .into_iter()
            .nth(index)
            .filter(|t| t.question == detail.text[detail.questions[index].clone()])
            .ok_or(crate::library::LibraryError::Integrity)?;
        let question = Self::editor_text(&turn.question, true)
            .ok_or(Error::Invalid("问题含不可显示的字符，未复制。"))?;
        let slash = question.trim_start().starts_with('/');
        self.start_question_draft(question, detail.draft_caret)?;
        self.notice = if slash {
            "已复制，未发送。开头的 / 会被识别为命令，请先补充提问文字。".into()
        } else {
            format!("已将问答 {} 的问题复制到新对话，尚未发送。", index + 1)
        };
        Ok(())
    }

    pub(super) fn browse_archives(&mut self, app: &App, command: &str, args: &str) -> Result<()> {
        let (library, ws) = self.scoped(app)?;
        if command == "/archives" {
            self.transcript = Transcript {
                archives: Some(Browser::load(&library, &ws.id, args, 0)?),
                ..Transcript::default()
            };
        }
        let browser = self
            .transcript
            .archives
            .as_mut()
            .ok_or(Error::Invalid("请先用 /archives [关键词] 查看存档列表。"))?;
        if command != "/archives" {
            browser.navigate(&library, &ws.id, command, args)?;
        }
        self.body = browser.render();
        self.drafts[4].clear();
        self.cursor = 0;
        Ok(())
    }
}
