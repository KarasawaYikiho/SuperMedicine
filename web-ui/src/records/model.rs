//! Portable document contract and per-workspace editor state.
//! File references remain inert strings and never become browser paths.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub(super) const MAX_BYTES: usize = 128 * 1024;
pub(super) const PAGE: u32 = 40;
pub(super) type Workspace = Option<(String, String)>;

#[derive(Deserialize)]
pub(super) struct Catalog {
    pub format: String,
    pub fields: Vec<Field>,
    pub templates: Vec<Template>,
}
#[derive(Deserialize)]
pub(super) struct Field {
    pub id: String,
    pub label: String,
    pub limit: usize,
}
#[derive(Deserialize)]
pub(super) struct Template {
    pub id: String,
    pub name: String,
    pub group: String,
    pub fields: [String; 3],
}
#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub(super) struct Document {
    pub format: String,
    pub template: String,
    pub title: String,
    pub fields: BTreeMap<String, String>,
}

#[derive(Deserialize)]
pub(super) struct Record {
    pub id: String,
    pub revision: i64,
    pub data: Document,
}
#[derive(Deserialize)]
pub(super) struct Summary {
    pub id: String,
    pub template: String,
    pub title: String,
    pub updated_at: String,
}
#[derive(Deserialize)]
pub(super) struct Page {
    pub items: Vec<Summary>,
    pub more: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Identity {
    pub id: String,
    pub revision: i64,
}

pub(super) fn multiline(id: &str) -> bool {
    matches!(id, "files" | "results" | "review")
}
fn valid_text(text: &str, limit: usize, multi: bool) -> bool {
    text.encode_utf16().count() <= limit
        && !text
            .chars()
            .any(|c| c.is_control() && !(multi && matches!(c, '\n' | '\r' | '\t')))
}
fn valid_date(date: &str) -> bool {
    if date.is_empty() {
        return true;
    }
    if date.len() != 10
        || !date.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
    {
        return false;
    }
    let year = date[0..4].parse::<u32>().unwrap_or_default();
    let month = date[5..7].parse::<u32>().unwrap_or_default();
    let day = date[8..10].parse::<u32>().unwrap_or_default();
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => 0,
    };
    year > 0 && (1..=days).contains(&day)
}

impl Catalog {
    pub fn load() -> Option<Self> {
        let data: Self =
            serde_json::from_str(include_str!("../../assets/record-templates.json")).ok()?;
        (!data.templates.is_empty() && data.fields.len() >= 4).then_some(data)
    }
    pub fn blank(&self, template: &str, today: &str) -> Document {
        Document {
            format: self.format.clone(),
            template: template.into(),
            title: String::new(),
            fields: BTreeMap::from([("date".into(), today.into())]),
        }
    }
    pub fn template(&self, id: &str) -> Option<&Template> {
        self.templates.iter().find(|t| t.id == id)
    }
    pub fn search<'a>(&'a self, query: &str, group: &str) -> Vec<&'a Template> {
        let needle = query.trim().to_lowercase();
        self.templates
            .iter()
            .filter(|t| {
                (group.is_empty() || t.group == group)
                    && [&t.name, &t.group, &t.id]
                        .into_iter()
                        .chain(&t.fields)
                        .any(|s| s.to_lowercase().contains(&needle))
            })
            .collect()
    }
    pub fn valid(&self, doc: &Document) -> bool {
        doc.format == self.format
            && self.template(&doc.template).is_some()
            && !doc.title.trim().is_empty()
            && valid_text(&doc.title, 160, false)
            && doc.fields.iter().all(|(id, value)| {
                let limit = match id.as_str() {
                    "detail1" | "detail2" | "detail3" => 512,
                    _ => match self.fields.iter().find(|f| f.id == *id) {
                        Some(field) => field.limit,
                        None => return false,
                    },
                };
                valid_text(value, limit, multiline(id)) && (id != "date" || valid_date(value))
            })
    }
    pub fn import(&self, bytes: &[u8]) -> Option<Document> {
        if bytes.len() > MAX_BYTES {
            return None;
        }
        let text = std::str::from_utf8(bytes)
            .ok()?
            .trim_start_matches('\u{feff}');
        let doc = serde_json::from_str(text).ok()?;
        self.valid(&doc).then_some(doc)
    }
    pub fn read(&self, value: Value, expected: Option<&str>) -> Option<Draft> {
        let record: Record = serde_json::from_value(value).ok()?;
        if !self.valid(&record.data)
            || record.id.is_empty()
            || record.revision <= 0
            || expected.is_some_and(|id| id != record.id)
        {
            return None;
        }
        Some(Draft {
            data: record.data,
            prior: Some(Identity {
                id: record.id,
                revision: record.revision,
            }),
            dirty: false,
            writing: None,
        })
    }
}

#[derive(Debug)]
pub(super) struct Draft {
    pub data: Document,
    pub prior: Option<Identity>,
    pub dirty: bool,
    pub writing: Option<u64>,
}
impl Draft {
    pub fn new(data: Document, dirty: bool) -> Self {
        Self {
            data,
            dirty,
            prior: None,
            writing: None,
        }
    }
    pub fn pending(&self) -> bool {
        self.dirty || self.writing.is_some()
    }
    pub fn mutation(&self, document: Option<&Document>) -> Option<(&'static str, Value)> {
        match (&self.prior, document) {
            (Some(id), None) => Some(("DELETE", json!({"confirm":id.id,"revision":id.revision}))),
            (None, None) => None,
            (Some(id), Some(data)) => Some(("PUT", json!({"revision":id.revision,"data":data}))),
            (None, Some(data)) => Some(("POST", json!(data))),
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    pub workspace: Workspace,
    pub drafts: BTreeMap<Workspace, Draft>,
    pub saved: bool,
    pub offset: u32,
    pub listing: u64,
    pub selection: u64,
}
impl State {
    pub fn current(&self) -> &Draft {
        &self.drafts[&self.workspace]
    }
    pub fn current_mut(&mut self) -> &mut Draft {
        self.drafts
            .get_mut(&self.workspace)
            .expect("workspace editor mounted")
    }
    pub fn bind(&mut self, workspace: Workspace, blank: Document) -> bool {
        if self.workspace == workspace && self.drafts.contains_key(&workspace) {
            return false;
        }
        self.selection += 1;
        self.listing += 1;
        self.saved = false;
        self.offset = 0;
        // A file opened without a workspace follows the first selection, but
        // never overwrites a saved item, an in-flight write or a local draft.
        let move_file = self.workspace.is_none()
            && workspace.is_some()
            && self
                .drafts
                .get(&None)
                .is_some_and(|d| d.dirty && d.writing.is_none())
            && self
                .drafts
                .get(&workspace)
                .is_none_or(|d| !d.pending() && d.prior.is_none());
        if move_file && let Some(draft) = self.drafts.remove(&None) {
            self.drafts.insert(workspace.clone(), draft);
        }
        self.drafts
            .entry(workspace.clone())
            .or_insert_with(|| Draft::new(blank, false));
        self.workspace = workspace;
        true
    }
    pub fn finish(&mut self, key: &Workspace, token: u64, result: Option<Draft>) -> bool {
        let Some(owner) = self.drafts.get_mut(key) else {
            return false;
        };
        if owner.writing != Some(token) {
            return false;
        }
        owner.writing = None;
        if let Some(next) = result {
            *owner = next;
        }
        *key == self.workspace
    }
}
