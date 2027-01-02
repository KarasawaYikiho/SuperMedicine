//! All surfaces export a snapshot from the same workspace-bound transaction.
use super::{Error, Library, Note, Result, Scope};
use serde::Deserialize;
use std::fmt::Write;

#[derive(Clone, Copy, Debug, Default, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum NoteFormat {
    #[default]
    Json,
    #[serde(rename = "md", alias = "markdown")]
    #[value(name = "md", alias = "markdown")]
    Markdown,
}

#[derive(Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct NoteExport {
    pub format: NoteFormat,
    pub include_general: bool,
    pub id: Option<String>,
    pub revision: Option<u64>,
}

impl NoteExport {
    pub fn select(&self, library: &Library, workspace: &str) -> Result<Vec<Note>> {
        let Some(id) = &self.id else {
            if self.revision.is_some() {
                return Err(Error::InvalidNote);
            }
            return library.notes(workspace, self.include_general);
        };
        let note = library.note(workspace, id)?;
        if note.scope == Scope::General && !self.include_general {
            return Err(Error::NoteNotFound);
        }
        if self
            .revision
            .is_some_and(|revision| revision != note.revision)
        {
            return Err(Error::StaleNote);
        }
        Ok(vec![note])
    }

    pub fn markdown(notes: &[Note]) -> String {
        let mut text = String::from("# 研究笔记\n");
        for note in notes {
            let scope = match note.scope {
                Scope::General => "通用",
                Scope::Workspace => "工作区",
            };
            writeln!(text, "\n## {}\n", inline(&note.title)).unwrap();
            writeln!(
                text,
                "{scope} · 修订 {} · {}",
                note.revision,
                inline(&note.updated_at)
            )
            .unwrap();
            if !note.tags.is_empty() {
                let tags: Vec<_> = note.tags.iter().map(|tag| inline(tag)).collect();
                writeln!(text, "\n标签　{}", tags.join("、")).unwrap();
            }
            // Notes contain plain text. A fenced block preserves spacing,
            // including tables and pasted code, without activating links or HTML.
            let longest = note
                .summary
                .split(|c| c != '~')
                .map(str::len)
                .max()
                .unwrap_or(0);
            let fence = "~".repeat(3.max(longest + 1));
            writeln!(text, "\n{fence}text\n{}\n{fence}", note.summary).unwrap();
        }
        text
    }
}

fn inline(raw: &str) -> String {
    let mut text = String::with_capacity(raw.len());
    for c in raw.chars() {
        if c.is_control() {
            text.push(' ');
        } else {
            if "\\`*_{}[]<>#!|&~".contains(c) {
                text.push('\\');
            }
            text.push(c);
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exported_plain_text_cannot_close_its_fence_or_load_remote_content() {
        let note = Note {
            id: "one".into(),
            scope: Scope::Workspace,
            title: "结论\n![a](https://example.org/)".into(),
            summary: "表 1\n~~~~\n<script>raw</script>\n\t原文".into(),
            tags: vec!["<i>tag</i>".into()],
            revision: 3,
            has_source: false,
            updated_at: "2027-01-01".into(),
        };
        let text = NoteExport::markdown(&[note]);
        assert!(text.contains("## 结论 \\!\\[a\\]"));
        assert!(text.contains("修订 3"));
        assert!(text.contains("\\<i\\>tag\\</i\\>"));
        assert!(text.ends_with("~~~~~text\n表 1\n~~~~\n<script>raw</script>\n\t原文\n~~~~~\n"));
    }
}
