//! Workspace-scoped study archives. File references are inert text.
use crate::library::{Library, LibraryError as Error};
use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::OnceLock};
use uuid::Uuid;

type Result<T> = std::result::Result<T, Error>;
pub(crate) const CATALOG: &str = include_str!("../web-ui/assets/record-templates.json");

#[derive(Deserialize, Serialize)]
pub struct Field {
    id: String,
    label: String,
    limit: usize,
}
#[derive(Deserialize, Serialize)]
pub struct Template {
    id: String,
    name: String,
    group: String,
    fields: [String; 3],
}
#[derive(Deserialize, Serialize)]
pub struct Catalog {
    format: String,
    fields: Vec<Field>,
    templates: Vec<Template>,
}
impl Catalog {
    pub(crate) fn template_name(&self, id: &str) -> Option<&str> {
        self.templates
            .iter()
            .find(|t| t.id == id)
            .map(|t| t.name.as_str())
    }

    pub(crate) fn blank(&self, template: &str, title: &str) -> Document {
        Document {
            format: self.format.clone(),
            template: template.into(),
            title: title.into(),
            fields: BTreeMap::new(),
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.templates.len()
    }
}
pub fn catalog() -> &'static Catalog {
    static DATA: OnceLock<Catalog> = OnceLock::new();
    DATA.get_or_init(|| serde_json::from_str(CATALOG).expect("embedded record catalog"))
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Document {
    pub format: String,
    pub template: String,
    pub title: String,
    pub fields: BTreeMap<String, String>,
}
#[derive(Debug, Serialize)]
pub struct Record {
    pub id: String,
    pub revision: i64,
    updated_at: String,
    pub data: Document,
}

fn valid_text(text: &str, limit: usize, multiline: bool) -> bool {
    text.encode_utf16().count() <= limit
        && !text
            .chars()
            .any(|c| c.is_control() && !(multiline && matches!(c, '\n' | '\r' | '\t')))
}

pub(crate) fn validate(doc: &Document) -> Result<()> {
    let spec = catalog();
    if doc.format != spec.format
        || !spec.templates.iter().any(|t| t.id == doc.template)
        || doc.title.trim().is_empty()
        || !valid_text(&doc.title, 160, false)
    {
        return Err(Error::InvalidRecord);
    }
    for (key, value) in &doc.fields {
        let limit = match key.as_str() {
            "detail1" | "detail2" | "detail3" => 512,
            _ => {
                spec.fields
                    .iter()
                    .find(|f| f.id == *key)
                    .ok_or(Error::InvalidRecord)?
                    .limit
            }
        };
        if !valid_text(
            value,
            limit,
            matches!(key.as_str(), "files" | "results" | "review"),
        ) {
            return Err(Error::InvalidRecord);
        }
        if key == "date" && !value.is_empty() {
            let fmt = time::macros::format_description!("[year]-[month]-[day]");
            if value.len() != 10
                || value.starts_with("0000")
                || time::Date::parse(value, fmt).is_err()
            {
                return Err(Error::InvalidRecord);
            }
        }
    }
    Ok(())
}

pub(crate) fn read(tx: &Transaction<'_>, ws: &str, id: &str) -> Result<Record> {
    let item = tx
        .query_row(
            "SELECT id,revision,updated_at,template,title,fields
             FROM study_records WHERE workspace=?1 AND id=?2",
            params![ws, id],
            |row| {
                let fields: String = row.get(5)?;
                Ok(Record {
                    id: row.get(0)?,
                    revision: row.get(1)?,
                    updated_at: row.get(2)?,
                    data: Document {
                        format: catalog().format.clone(),
                        template: row.get(3)?,
                        title: row.get(4)?,
                        fields: serde_json::from_str(&fields)
                            .map_err(|_| rusqlite::Error::InvalidQuery)?,
                    },
                })
            },
        )
        .optional()?
        .ok_or(Error::RecordNotFound)?;
    validate(&item.data).map_err(|_| Error::Integrity)?;
    Ok(item)
}

pub(crate) fn insert(tx: &Transaction<'_>, ws: &str, doc: &Document) -> Result<String> {
    validate(doc)?;
    let id = Uuid::new_v4().simple().to_string();
    let fields = serde_json::to_string(&doc.fields).map_err(|_| Error::InvalidRecord)?;
    tx.execute(
        "INSERT INTO study_records(id,workspace,template,title,fields)
         VALUES(?1,?2,?3,?4,?5)",
        params![id, ws, doc.template, doc.title.trim(), fields],
    )?;
    Ok(id)
}

#[derive(Serialize)]
pub struct Summary {
    id: String,
    template: String,
    title: String,
    updated_at: String,
    revision: i64,
}
#[derive(Serialize)]
pub struct Page {
    pub items: Vec<Summary>,
    pub more: bool,
}
impl Library {
    pub fn study_records(&self, ws: &str, query: &str, offset: u32) -> Result<Page> {
        if !valid_text(query, 160, false) {
            return Err(Error::InvalidRecord);
        }
        let needle = query.trim().to_lowercase();
        let template_ids: Vec<_> = catalog()
            .templates
            .iter()
            .filter(|t| {
                !needle.is_empty()
                    && [&t.id, &t.group, &t.name]
                        .iter()
                        .any(|text| text.to_lowercase().contains(&needle))
            })
            .map(|t| &t.id)
            .collect();
        let matching = serde_json::to_string(&template_ids).map_err(|_| Error::InvalidRecord)?;
        self.transaction(Some(ws), false, |tx| {
            let mut stmt = tx.prepare(
                "SELECT id,template,title,updated_at,revision
                 FROM study_records WHERE workspace=?1 AND (
                    ?2='' OR instr(lower(title),?2)>0
                    OR template IN (SELECT value FROM json_each(?3))
                    OR EXISTS (SELECT 1 FROM json_each(study_records.fields)
                               WHERE instr(lower(value),?2)>0))
                 ORDER BY updated_at DESC,id LIMIT 41 OFFSET ?4",
            )?;
            let mut items = stmt
                .query_map(params![ws, needle, matching, offset], |r| {
                    Ok(Summary {
                        id: r.get(0)?,
                        template: r.get(1)?,
                        title: r.get(2)?,
                        updated_at: r.get(3)?,
                        revision: r.get(4)?,
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let more = items.len() > 40;
            items.truncate(40);
            Ok(Page { items, more })
        })
    }

    pub fn study_record(&self, ws: &str, id: &str) -> Result<Record> {
        self.transaction(Some(ws), false, |tx| read(tx, ws, id))
    }

    pub fn save_study_record(
        &self,
        ws: &str,
        prior: Option<(&str, i64)>,
        mut doc: Document,
    ) -> Result<Record> {
        validate(&doc)?;
        doc.title = doc.title.trim().to_string();
        self.transaction(Some(ws), true, |tx| {
            let id = if let Some((id, revision)) = prior {
                let fields =
                    serde_json::to_string(&doc.fields).map_err(|_| Error::InvalidRecord)?;
                let current = read(tx, ws, id)?;
                if current.revision != revision {
                    return Err(Error::StaleRecord);
                }
                if current.data.template != doc.template {
                    return Err(Error::InvalidRecord);
                }
                let updated = tx.execute(
                    "UPDATE study_records SET title=?1,fields=?2,revision=revision+1,
                     updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
                     WHERE workspace=?3 AND id=?4 AND revision=?5",
                    params![doc.title, fields, ws, id, revision],
                )?;
                if updated != 1 {
                    return Err(Error::StaleRecord);
                }
                id.to_string()
            } else {
                insert(tx, ws, &doc)?
            };
            read(tx, ws, &id)
        })
    }

    pub fn delete_study_record(
        &self,
        ws: &str,
        id: &str,
        revision: i64,
        confirm: &str,
    ) -> Result<()> {
        if id != confirm {
            return Err(Error::ConfirmationMismatch);
        }
        self.transaction(Some(ws), true, |tx| {
            if tx.execute(
                "DELETE FROM study_records WHERE workspace=?1 AND id=?2 AND revision=?3",
                params![ws, id, revision],
            )? != 1
            {
                read(tx, ws, id)?;
                return Err(Error::StaleRecord);
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests;
