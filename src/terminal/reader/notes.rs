//! Number only saved locations. A title or a pasted citation is never a link.
use super::{App, Library, ReaderPage, ReaderTarget, Result, Screen};
use crate::{app::Error, journal::Scope};

#[derive(Clone)]
pub(in crate::terminal) struct NoteTarget {
    id: String,
    revision: u64,
}

impl NoteTarget {
    pub(super) fn open(
        &self,
        lib: &Library,
        ws: &str,
        resume: Option<&ReaderTarget>,
    ) -> Result<(ReaderTarget, ReaderPage)> {
        Ok(lib.note_reader_page(ws, &self.id, self.revision, resume)?)
    }
}

impl Screen {
    pub(in crate::terminal) fn list_notes(
        &mut self,
        lib: &Library,
        ws: &str,
        lines: &mut Vec<String>,
    ) -> Result<()> {
        self.note_targets.clear();
        for note in lib.notes(ws, true)? {
            let label = match note.scope {
                Scope::General => "通用".into(),
                Scope::Workspace if !note.has_source => "工作区".into(),
                Scope::Workspace => {
                    self.note_targets.push(NoteTarget {
                        id: note.id,
                        revision: note.revision,
                    });
                    format!("原文 #{}", self.note_targets.len())
                }
            };
            lines.push(format!(
                "{label}   ·   {}   ·   {}\n{}\n",
                note.title,
                note.tags.join(" / "),
                note.summary
            ));
        }
        Ok(())
    }

    pub(super) fn open_note_source(&mut self, app: &App) -> Result<()> {
        let note = self.text().trim()[1..]
            .parse::<usize>()
            .ok()
            .and_then(|n| n.checked_sub(1))
            .and_then(|i| self.note_targets.get(i))
            .cloned()
            .ok_or(Error::Invalid("请按笔记旁的原文编号输入，例如 #1。"))?;
        let (lib, ws) = self.scoped(app)?;
        let (target, page) = note.open(&lib, &ws.id, None)?;
        self.show_reader(target, page, Some(note));
        Ok(())
    }
}
