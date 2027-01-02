//! Typed online actions share the same policy and generation-bound library as
//! the web and CLI clients. A search must never silently become an import.
use super::{App, Error, Focus, Library, Result, Runtime, Screen};
use crate::{library::ImportResult, online, research::sensitive_input};
use std::path::Path;

#[derive(Debug, PartialEq)]
enum Action<'a> {
    Search(&'static str, &'a str),
    Import(&'static str, &'a str),
}

fn action(value: &str) -> Result<Option<Action<'_>>> {
    let (search, term) = value
        .strip_prefix("search:")
        .map_or((false, value), |q| (true, q.trim()));
    let (source, query) = if let Some(id) = term.strip_prefix("crossref:") {
        ("crossref", id)
    } else if let Some(id) = term.strip_prefix("pubmed:") {
        ("pubmed", id)
    } else if search {
        ("pubmed", term)
    } else {
        return Ok(None);
    };
    let query = query.trim();
    if query.is_empty() || query.chars().count() > 500 || sensitive_input(query) {
        return Err(Error::Invalid(
            "请输入不含敏感信息的检索词或文献编号，最多 500 字。",
        ));
    }
    Ok(Some(if search {
        Action::Search(source, query)
    } else {
        Action::Import(source, query)
    }))
}

fn results(records: Vec<online::Record>) -> String {
    if records.is_empty() {
        return "未找到匹配论文，请调整检索词。".into();
    }
    let mut text = "输入标题下方的来源和编号可导入该论文。".to_owned();
    for record in records {
        if sensitive_input(&record.external_id) || sensitive_input(&record.title) {
            text.push_str("\n\n已隐藏包含敏感信息的条目。");
            continue;
        }
        text.push_str(&format!(
            "\n\n{}\n{}:{}",
            record.title, record.source, record.external_id
        ));
    }
    text
}

fn imported(r: ImportResult) -> String {
    format!(
        "{}   ·   {} 页\n{}\n{}",
        r.paper.title,
        r.paper.pages,
        if r.duplicate {
            "已存在，未重复导入"
        } else {
            "已保存到论文库"
        },
        r.warnings.join("\n")
    )
}

impl Screen {
    pub(super) fn submit_paper(
        &mut self,
        app: &App,
        rt: &Runtime,
        lib: Library,
        id: String,
        value: String,
    ) -> Result<()> {
        if let Some(action) = action(&value)? {
            lib.workspace(&id)?;
            app.research.authorize_online()?;
            let (source, query, purpose) = match action {
                Action::Search(source, q) => (source, q, "检索词"),
                Action::Import(source, q) => (source, q, "待导入的文献编号"),
            };
            if self.focus != Focus::Consent {
                self.body = format!(
                    "将向 {source} 发送以下{purpose}。\n\n{query}\n\n输入 YES 确认，Esc 取消。"
                );
                self.focus(Focus::Consent);
                return Ok(());
            }
            if self.query != "YES" {
                return Err(Error::Invalid("请输入 YES 确认联网，或按 Esc 取消。"));
            }
            self.focus(Focus::Editor);
            let query = query.to_owned();
            match action {
                Action::Search(..) => {
                    self.body = format!("正在向 {source} 检索文献。");
                    self.start(rt, async move {
                        online::search(source, &query, 10).await.map(results)
                    });
                    self.notice = "正在检索…  Esc 取消".into();
                }
                Action::Import(..) => {
                    self.body = format!("正在从 {source} 导入文献。");
                    self.start(rt, async move {
                        online::import(&lib, &id, source, &query)
                            .await
                            .map(imported)
                    })
                    .importing = true;
                }
            }
        } else {
            let worker = app.clone();
            self.start(rt, async move {
                worker
                    .blocking(move || {
                        Ok(imported(
                            lib.import_file(&id, Path::new(value.trim_matches('"')))?,
                        ))
                    })
                    .await
            })
            .importing = true;
        }
        Ok(())
    }
}

#[test]
fn typed_paper_action_distinguishes_search_import_and_local_files() {
    assert_eq!(
        action("search:中文").unwrap(),
        Some(Action::Search("pubmed", "中文"))
    );
    assert_eq!(
        action("pubmed:23").unwrap(),
        Some(Action::Import("pubmed", "23"))
    );
    assert_eq!(
        action("crossref:10.1000/test").unwrap(),
        Some(Action::Import("crossref", "10.1000/test"))
    );
    assert_eq!(action(r"C:\docs\paper.pdf").unwrap(), None);
    for invalid in [
        "search:",
        "search:pubmed:",
        "crossref:",
        "search:token=private",
    ] {
        assert!(action(invalid).is_err());
    }
    let record = |title: &str| online::Record {
        title: title.into(),
        source: "pubmed".into(),
        external_id: "23".into(),
        authors: vec![],
        abstract_text: String::new(),
        doi: None,
        pmid: None,
        journal: String::new(),
        published: String::new(),
        url: String::new(),
    };
    let display = results(vec![record("published title"), record("token=private")]);
    assert!(display.contains("published title\npubmed:23"));
    assert!(!display.contains("private"));
}
