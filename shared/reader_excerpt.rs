//! A note keeps its own text. The optional location refers to one verified
//! occurrence in one import, without putting coordinates into exported notes.
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ReaderExcerpt {
    pub instance_id: String,
    pub paper_id: String,
    pub imported_at: String,
    pub updated_at: String,
    pub title: String,
    pub page: u32,
    pub start_byte: usize,
    pub excerpt: String,
}

impl ReaderExcerpt {
    pub fn citation(&self) -> String {
        format!("《{}》 · 第 {} 页", self.title, self.page)
    }

    pub fn summary(&self, comment: &str) -> String {
        let mut summary = format!("{}\n\n{}", self.citation(), self.excerpt);
        if !comment.is_empty() {
            summary.push_str("\n\n批注\n");
            summary.push_str(comment);
        }
        summary
    }
}
