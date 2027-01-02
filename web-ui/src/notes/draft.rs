//! A notebook editor belongs to one workspace and one editing session.
use super::{Note, ReaderExcerpt};
use std::rc::Rc;

#[derive(Default, PartialEq, Eq)]
pub struct Draft {
    pub(super) session: u64,
    pub(super) edit: u64,
    pub(super) old: Option<Note>,
    pub(super) source: Option<Rc<ReaderExcerpt>>,
    pub(super) scope: String,
    pub(super) title: String,
    pub(super) summary: String,
    pub(super) tags: String,
    pub(super) open: bool,
}
impl Draft {
    pub(super) fn same_revision(&self, note: Option<&Note>) -> bool {
        match (self.old.as_ref(), note) {
            (Some(old), Some(current)) => old.id == current.id && old.revision == current.revision,
            (None, None) => self.source.is_none(),
            _ => false,
        }
    }

    /// The server trims note fields and canonicalizes labels. Check that this
    /// is the receipt for the exact edit before closing or rebasing its form.
    pub(super) fn accepts(&self, receipt: &Note) -> bool {
        let correct_revision = match &self.old {
            Some(note) => {
                note.id == receipt.id && note.revision.checked_add(1) == Some(receipt.revision)
            }
            None => !receipt.id.is_empty() && receipt.revision == 1,
        };
        if !correct_revision
            || self.scope != receipt.scope
            || self.title.trim() != receipt.title
            || (self.old.is_none() && self.source.is_some() != receipt.has_source)
            || (receipt.has_source && self.scope != "workspace")
        {
            return false;
        }
        let mut expected_tags = match &self.old {
            Some(note) if self.tags == note.tags.join(", ") => note.tags.clone(),
            _ => match tags(&self.tags) {
                Ok(labels) => labels,
                Err(_) => return false,
            },
        };
        expected_tags.sort();
        expected_tags.dedup();
        let text = self.content();
        text.trim() == receipt.summary && expected_tags == receipt.tags
    }

    pub(super) fn content(&self) -> String {
        match self.source.as_deref() {
            Some(source) => source.summary(self.summary.trim()),
            None => self.summary.clone(),
        }
    }

    // Conflict recovery is an explicit local edit. Drop all authorship,
    // revision and sharing state before a new save can be requested.
    pub(super) fn private_copy(self) -> Self {
        Self {
            summary: self.content(),
            scope: "workspace".into(),
            title: self.title,
            tags: self.tags,
            open: true,
            ..Self::default()
        }
    }

    pub(super) fn can_receive_excerpt(&self) -> bool {
        self.old.is_none()
            && self.source.is_none()
            && self.scope != "general"
            && self.title.is_empty()
            && self.summary.is_empty()
            && self.tags.is_empty()
    }
    pub(super) fn acknowledge(&mut self, submitted: &Draft, mut saved: Note) {
        if self == submitted {
            *self = Self::default();
        } else if self.open
            && self.session == submitted.session
            && self.old == submitted.old
            && self.source == submitted.source
            && self.scope == submitted.scope
        {
            // Preserve input typed after submission as the next revision.
            if let Some(source) = self.source.take() {
                self.summary = textarea(&source.summary(&self.summary));
            }
            saved.summary = textarea(&saved.summary);
            self.old = Some(saved);
        }
    }
    pub fn changed(&self) -> bool {
        match &self.old {
            Some(n) => {
                self.title != n.title || self.summary != n.summary || self.tags != n.tags.join(", ")
            }
            None => {
                self.source.is_some()
                    || [&self.title, &self.summary, &self.tags]
                        .iter()
                        .any(|field| !field.trim().is_empty())
            }
        }
    }
    pub(super) fn editing(mut n: Note) -> Self {
        n.summary = textarea(&n.summary);
        Self {
            session: 0,
            edit: 0,
            source: None,
            title: n.title.clone(),
            scope: n.scope.clone(),
            summary: n.summary.clone(),
            tags: n.tags.join(", "),
            open: true,
            old: Some(n),
        }
    }
    pub(super) fn validate(&self) -> Result<(), &'static str> {
        if self.title.trim().is_empty() || (self.source.is_none() && self.summary.trim().is_empty())
        {
            return Err("请填写笔记标题和内容。");
        }
        if let Some(source) = &self.source {
            if self.scope != "workspace" || self.old.is_some() {
                return Err("原文摘录只能保存为当前工作区的新笔记。");
            }
            if source.summary(self.summary.trim()).chars().count() > 16000 {
                return Err("来源、摘录和批注合计不能超过 16000 字。");
            }
        }
        if self.title.trim().chars().count() > 256 || self.summary.trim().chars().count() > 16000 {
            return Err("标题限 256 字，内容限 16000 字。");
        }
        if self.old.as_ref().is_some_and(|n| n.scope != self.scope) {
            return Err("编辑时不能更改笔记范围。");
        }
        Ok(())
    }
}

// Textareas expose LF even for a CLI note or paper imported with CRLF.
fn textarea(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

pub(super) fn tags(raw: &str) -> Result<Vec<String>, &'static str> {
    let mut tags = Vec::new();
    for s in raw
        .split([',', '，', '、', '\n'])
        .map(str::trim)
        .filter(|v| !v.is_empty())
    {
        if s.chars().count() > 64 {
            return Err("每个标签限 64 字。");
        }
        if !tags.iter().any(|tag| tag == s) {
            tags.push(s.to_owned());
        }
        if tags.len() > 32 {
            return Err("最多可添加 32 个标签。");
        }
    }
    Ok(tags)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reader_excerpt_is_private_dirty_and_rebased_once_when_typing_during_save() {
        let source = Rc::new(ReaderExcerpt {
            instance_id: "lab".into(),
            paper_id: "paper".into(),
            imported_at: "v1".into(),
            updated_at: "v2".into(),
            title: "论文".into(),
            page: 3,
            start_byte: 4,
            excerpt: "原文\n第二行".into(),
        });
        let form = || Draft {
            session: 3,
            edit: 1,
            scope: "workspace".into(),
            source: Some(source.clone()),
            title: "摘录".into(),
            open: true,
            ..Default::default()
        };
        let mut draft = form();
        assert!(Draft::default().can_receive_excerpt());
        assert!(!draft.can_receive_excerpt() && draft.changed());
        assert!(draft.validate().is_ok());
        draft.scope = "general".into();
        assert!(draft.validate().is_err());
        draft.scope = "workspace".into();
        draft.summary = "字".repeat(16000);
        assert!(draft.validate().is_err());
        draft.summary = "继续输入 ".into();
        let saved = Note {
            id: "new".into(),
            title: "摘录".into(),
            scope: "workspace".into(),
            summary: source.summary(""),
            has_source: true,
            tags: vec![],
            revision: 1,
            updated_at: "".into(),
        };
        assert!(form().accepts(&saved));
        assert!(!draft.accepts(&saved));
        let copy = form().private_copy();
        assert_eq!(copy.summary, saved.summary);
        assert!(copy.old.is_none() && copy.source.is_none() && copy.changed());
        draft.acknowledge(&form(), saved);
        assert!(draft.changed() && draft.old.is_some() && draft.source.is_none());
        assert_eq!(
            draft.summary,
            "《论文》 · 第 3 页\n\n原文\n第二行\n\n批注\n继续输入 "
        );
    }

    #[test]
    fn even_partial_note_input_blocks_a_reader_transfer() {
        for draft in [
            Draft {
                title: " ".into(),
                ..Default::default()
            },
            Draft {
                summary: "内容".into(),
                ..Default::default()
            },
            Draft {
                tags: "标签".into(),
                ..Default::default()
            },
            Draft {
                scope: "general".into(),
                ..Default::default()
            },
        ] {
            assert!(!draft.can_receive_excerpt());
        }
    }
    #[test]
    fn tags_are_unique_bounded_and_accept_chinese_separators() {
        assert_eq!(
            tags(" 数据、数据，文献,图表\n 写作 ").unwrap(),
            ["数据", "文献", "图表", "写作"]
        );
        assert!(tags(&"甲".repeat(65)).is_err());
        assert!(tags(&(0..33).map(|i| i.to_string()).collect::<Vec<_>>().join(",")).is_err());
    }
    #[test]
    fn revision_and_scope_stay_with_the_original() {
        let n = Note {
            has_source: false,
            id: "n".into(),
            scope: "workspace".into(),
            title: "t".into(),
            summary: "ABC\r\nnext".into(),
            tags: vec!["检索".into()],
            revision: 42,
            updated_at: "".into(),
        };
        assert!(n.matches("abc") && n.matches("检索"));
        let mut draft = Draft::editing(n.clone());
        let mut refreshed = n;
        assert!(draft.same_revision(Some(&refreshed)));
        refreshed.revision += 1;
        assert!(!draft.same_revision(Some(&refreshed)));
        assert_eq!(draft.summary, "ABC\nnext");
        assert!(!draft.changed());
        draft.scope = "general".into();
        assert!(draft.validate().is_err());
        draft.summary.push('x');
        assert!(draft.changed());
    }

    #[test]
    fn undo_during_a_crlf_excerpt_save_keeps_a_clean_editor() {
        let source = Rc::new(ReaderExcerpt {
            instance_id: "ws".into(),
            paper_id: "paper".into(),
            imported_at: "v1".into(),
            updated_at: "v1".into(),
            title: "阅读".into(),
            page: 1,
            start_byte: 0,
            excerpt: "第一行\r\n第二行".into(),
        });
        let form = |edit| Draft {
            session: 5,
            edit,
            scope: "workspace".into(),
            source: Some(source.clone()),
            title: "摘录".into(),
            open: true,
            ..Default::default()
        };
        let saved = Note {
            id: "new".into(),
            title: "摘录".into(),
            scope: "workspace".into(),
            summary: source.summary(""),
            has_source: true,
            tags: Vec::new(),
            revision: 1,
            updated_at: "v1".into(),
        };
        let mut draft = form(2);
        assert!(!draft.same_revision(None));
        draft.acknowledge(&form(0), saved);
        assert!(draft.open && draft.old.is_some() && draft.source.is_none());
        assert!(!draft.changed());
        assert_eq!(draft.summary, "《阅读》 · 第 1 页\n\n第一行\n第二行");
    }

    #[test]
    fn a_late_ack_rebases_only_the_original_editor() {
        let draft = |session, summary: &str| Draft {
            session,
            scope: "workspace".into(),
            title: "N".into(),
            summary: summary.into(),
            open: true,
            ..Default::default()
        };
        let saved = Note {
            id: "n".into(),
            has_source: false,
            scope: "workspace".into(),
            title: "N".into(),
            summary: "one".into(),
            tags: vec![],
            revision: 1,
            updated_at: String::new(),
        };
        let submitted = draft(7, "one");
        assert!(submitted.accepts(&saved));
        let mut changed_back = draft(7, "one");
        changed_back.edit = 2;
        changed_back.acknowledge(&submitted, saved.clone());
        assert!(changed_back.open && changed_back.old.is_some());
        assert!(!changed_back.changed());
        let mut unchanged = draft(7, "one");
        unchanged.acknowledge(&submitted, saved.clone());
        assert!(!unchanged.open && !unchanged.changed());
        let mut continued = draft(7, "one\ntwo");
        continued.acknowledge(&submitted, saved.clone());
        assert_eq!(continued.summary, "one\ntwo");
        assert_eq!(continued.old.unwrap().revision, 1);
        let mut replacement = draft(8, "one");
        replacement.acknowledge(&submitted, saved);
        assert!(replacement.old.is_none() && replacement.open);
    }

    #[test]
    fn delayed_receipts_keep_newer_notes_and_the_database_sort_order() {
        let note = |id: &str, revision, time: &str| Note {
            id: id.into(),
            scope: "workspace".into(),
            title: "标题".into(),
            summary: format!("版本 {revision}"),
            tags: Vec::new(),
            revision,
            updated_at: time.into(),
            has_source: false,
        };
        let mut items = vec![note("c", 1, "03"), note("b", 1, "02"), note("a", 1, "01")];
        assert!(note("a", 2, "03").apply_receipt(&mut items));
        assert!(note("d", 1, "03").apply_receipt(&mut items));
        assert!(!note("a", 1, "04").apply_receipt(&mut items));
        assert!(!note("a", 2, "05").apply_receipt(&mut items));
        assert_eq!(items[0].summary, "版本 2");
        assert_eq!(items[0].updated_at, "03");
        let ids: Vec<_> = items.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, ["a", "c", "d", "b"]);
    }

    #[test]
    fn receipts_check_identity_revision_scope_normalized_text_and_tags() {
        let mut saved = Note {
            id: "one".into(),
            has_source: false,
            scope: "general".into(),
            title: "记录".into(),
            summary: "内容".into(),
            tags: vec!["a".into(), "b".into()],
            revision: 8,
            updated_at: "then".into(),
        };
        let mut draft = Draft::editing(saved.clone());
        draft.summary = " 后续内容  ".into();
        draft.tags = "b、a、b".into();
        saved.summary = "后续内容".into();
        assert!(!draft.accepts(&saved));
        saved.revision += 1;
        assert!(draft.accepts(&saved));
        saved.id = "other".into();
        assert!(!draft.accepts(&saved));
        saved.id = "one".into();
        saved.tags.clear();
        assert!(!draft.accepts(&saved));
        let copy = draft.private_copy();
        assert!(copy.open && copy.changed() && copy.old.is_none());
        assert_eq!(copy.scope, "workspace");
        assert_eq!(copy.summary, " 后续内容  ");
        assert_eq!(copy.tags, "b、a、b");
    }
}
