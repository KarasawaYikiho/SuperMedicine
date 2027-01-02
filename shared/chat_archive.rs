//! The portable, read-only conversation format used by the library, CLI and
//! browser. A branch refers to a previous entry by number, never by cursor.
use serde::{Deserialize, Serialize};
use std::fmt::Write;

pub const MAX_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_TURNS: usize = 128;
pub const MAX_ARCHIVES: usize = 128;
pub const PAGE_SIZE: usize = 20;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub title: String,
    pub page: u32,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Turn {
    pub question: String,
    pub answer: String,
    pub page: Option<u32>,
    #[serde(default)]
    pub sources: Vec<Source>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<usize>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub starred: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub regenerated: bool,
}

impl Turn {
    pub fn valid_at(&self, index: usize) -> bool {
        self.parent.is_none_or(|n| (1..=index).contains(&n))
            && !self.question.trim().is_empty()
            && !self.answer.trim().is_empty()
            && self.page.is_none_or(|n| (1..=2000).contains(&n))
            && self.sources.len() <= 32
            && self
                .sources
                .iter()
                .all(|s| !s.title.trim().is_empty() && (1..=2000).contains(&s.page))
    }

    pub fn heading(&self, index: usize) -> String {
        let mut label = format!("问答 {}", index + 1);
        if let Some(page) = self.page {
            let _ = write!(label, " · 第 {page} 页");
        }
        if let Some(parent) = self.parent.filter(|&n| n != index) {
            let _ = write!(label, " · 接续问答 {parent}");
        }
        if self.regenerated {
            label.push_str(" · 重新生成");
        }
        if self.starred {
            label.push_str(" ★");
        }
        label
    }
}

#[derive(Serialize, Deserialize)]
pub struct Summary {
    pub id: String,
    pub title: String,
    pub created_at: String,
    pub turn_count: usize,
    pub verified: bool,
}

#[derive(Serialize, Deserialize)]
pub struct Page {
    pub items: Vec<Summary>,
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
}

#[derive(Serialize, Deserialize)]
pub struct Archive {
    #[serde(flatten)]
    pub summary: Summary,
    pub turns: Vec<Turn>,
}

// Metadata is plain text. Preserve the original Markdown in the Q&A body.
fn plain(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '\\' | '[' | ']' | '*' | '`' => {
                escaped.push('\\');
                escaped.push(c);
            }
            _ => escaped.push(c),
        }
    }
    escaped
}

impl Archive {
    pub fn markdown(&self) -> String {
        let mut md = format!(
            "# {}\n\n> 工作区对话存档 · {}\n\n",
            plain(&self.summary.title),
            self.summary.created_at
        );
        for (i, turn) in self.turns.iter().enumerate() {
            let _ = writeln!(md, "## {}\n", turn.heading(i));
            let _ = writeln!(md, "{}\n\n{}\n", turn.question, turn.answer);
            if !turn.sources.is_empty() {
                md.push_str("### 来源\n\n");
                for (n, source) in turn.sources.iter().enumerate() {
                    let _ = writeln!(
                        md,
                        "[{}] {} · 第 {} 页\n",
                        n + 1,
                        plain(&source.title),
                        source.page
                    );
                }
            }
        }
        md
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branch_labels_use_only_earlier_turns_and_escape_plain_metadata() {
        let mut turn: Turn = serde_json::from_str(
            r#"{"question":"A","answer":"**B**","starred":true,"regenerated":true,"parent":1}"#,
        )
        .unwrap();
        assert!(!turn.valid_at(0));
        assert!(turn.valid_at(1));
        assert_eq!(turn.heading(2), "问答 3 · 接续问答 1 · 重新生成 ★");
        turn.parent = Some(0);
        assert!(!turn.valid_at(1));
        assert_eq!(
            plain("<img> & ![name](image)"),
            r"&lt;img&gt; &amp; !\[name\](image)"
        );
    }
}
