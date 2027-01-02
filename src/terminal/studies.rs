use super::{Error, Library, Result};
use crate::studies::{Action, Changes, Config, Phase, Session, Start};

const HELP: &str = concat!(
    "实验会话 · 在当前工作区管理表单与复核\n",
    "list [偏移量]    列出命名配置与会话，每页 40 项\n",
    "context 配置或模板编号    查看配置\n",
    "add-config 编号 模板编号 标题    为模板命名\n",
    "start 会话编号 配置或模板编号 [记录编号 记录修订号]\n",
    "show 会话编号 [修订号]    查看快照和关联文献\n",
    "draft 会话编号 修订号 结果摘要    保存草稿\n",
    "link 会话编号 修订号 文献ID列表    用空格分隔，- 清空\n",
    "review 会话编号 修订号    送审\n",
    "return 或 archive 会话编号 修订号 复核人 | 意见\n",
    "归档会生成一份普通记录。可在工作台中打开表单或导出 JSON。"
);
const INVALID: Error = Error::Invalid("请核对命令、编号和修订号。输入 help 查看用法。");
fn number(s: &str) -> Result<i64> {
    s.parse::<i64>().ok().filter(|n| *n > 0).ok_or(INVALID)
}
fn phase(p: &Phase) -> &'static str {
    match p {
        Phase::Draft => "草稿",
        Phase::Review => "待复核",
        Phase::Archived => "已归档",
    }
}
fn describe(s: Session) -> String {
    let snap = s.snapshot;
    let mut rows = vec![format!(
        "{} · {} · 修订 {}\n{}\n{}  ·  配置 {} v{}\n",
        s.session_file,
        phase(&snap.phase),
        s.revision,
        snap.data.title,
        s.updated_at,
        snap.config.config.id,
        snap.config.version
    )];
    for (key, value) in snap.data.fields {
        if value.trim().is_empty() {
            continue;
        }
        let name = match key.as_str() {
            "results" => "结果摘要",
            "review" => "复核意见",
            "reviewer" => "复核人",
            "operator" => "记录人",
            "date" => "日期",
            "files" => "文件",
            "instrument" => "平台",
            "sample" => "编号",
            _ => key.as_str(),
        };
        rows.push(format!("{name}    {value}"))
    }
    for item in snap.papers {
        rows.push(format!("关联文献    {} · {}", item.title, item.id))
    }
    if let Some(id) = snap.archive_id {
        rows.push(format!("归档记录    {id}"))
    }
    rows.push("\n输入 help 查看操作说明。".into());
    rows.join("\n")
}
pub(super) fn dispatch(lib: &Library, ws: &str, text: &str) -> Result<String> {
    let words = text.split_whitespace().collect::<Vec<_>>();
    let result = match words.as_slice() {
        ["help"] => return Ok(HELP.into()),
        ["list", rest @ ..] if rest.len() <= 1 => {
            let offset = rest
                .first()
                .map(|v| v.parse::<u32>().map_err(|_| INVALID))
                .transpose()?
                .unwrap_or_default();
            let page = lib.study_sessions(ws, offset)?;
            let mut rows = vec!["实验会话 · 输入 help 查看操作说明\n".to_owned()];
            for v in page.configs {
                rows.push(format!(
                    "配置    {} · {} · v{}",
                    v.config.id, v.config.title, v.version
                ))
            }
            for item in page.sessions {
                rows.push(format!(
                    "{} · {} · 修订 {}    {}",
                    item.session_file,
                    phase(&item.phase),
                    item.revision,
                    item.title
                ))
            }
            if rows.len() == 1 {
                rows.push("暂无会话。可从工作台的实验记录创建草稿。".into())
            }
            if page.more {
                rows.push(format!("下一页    list {}", offset.saturating_add(40)))
            }
            return Ok(rows.join("\n"));
        }
        ["context", key] => {
            let info = lib.study_context(ws, key)?;
            return Ok(format!(
                "{} · v{}\n{}\n模板    {}",
                info.config.id, info.version, info.config.title, info.config.template
            ));
        }
        ["add-config", key, template, title @ ..] if !title.is_empty() => {
            let item = lib.study_config(
                ws,
                Config {
                    id: key.to_string(),
                    title: title.join(" "),
                    template: template.to_string(),
                },
                None,
            )?;
            return Ok(format!(
                "已保存配置 {} · {}",
                item.config.id, item.config.title
            ));
        }
        ["start", id, protocol, source @ ..] => {
            let mut input = Start {
                protocol: protocol.to_string(),
                session_id: Some(id.to_string()),
                ..Start::default()
            };
            match source {
                [] => (),
                [record, revision] => {
                    input.record_id = Some(record.to_string());
                    input.record_revision = Some(number(revision)?)
                }
                _ => return Err(INVALID),
            }
            lib.study_start(ws, input)?
        }
        ["show", id] => lib.study_session(ws, id, None)?,
        ["show", id, revision] => lib.study_session(ws, id, Some(number(revision)?))?,
        [cmd, id, revision, fields @ ..] => {
            let mut change = Changes::default();
            let action = match *cmd {
                "draft" if !fields.is_empty() => {
                    change.fields.insert("results".into(), fields.join(" "));
                    Action::Draft
                }
                "link" if !fields.is_empty() => {
                    change.paper_ids = Some(if fields == ["-"] {
                        vec![]
                    } else {
                        fields.iter().map(|x| x.to_string()).collect()
                    });
                    Action::Draft
                }
                "review" if fields.is_empty() => Action::Review,
                "return" | "archive" => {
                    let info = fields.join(" ");
                    let (reviewer, comment) = info.split_once('|').ok_or(INVALID)?;
                    change.reviewer = Some(reviewer.into());
                    change.review = Some(comment.into());
                    Action::parse(cmd)?
                }
                _ => return Err(INVALID),
            };
            lib.study_submit(ws, id, number(revision)?, action, change)?
        }
        _ => return Err(INVALID),
    };
    Ok(describe(result))
}
#[test]
fn terminal_session_actions_are_versioned_and_workspace_bound() {
    let dir = tempfile::tempdir().unwrap();
    let db = Library::open(dir.path()).unwrap();
    let ws = db.create_workspace("local", None).unwrap();
    let lib = db.for_workspace("local", &ws.instance_id);
    let run = |cmd| dispatch(&lib, "local", cmd);
    run("add-config note flow-cytometry Review").unwrap();
    run("start s note").unwrap();
    run("draft s 1 placeholder").unwrap();
    assert!(run("review s 1").is_err());
    assert!(run("review s 2").unwrap().contains("待复核"));
    assert!(run("archive s 3 R | Done").unwrap().contains("已归档"));
    assert!(run("show s 1").unwrap().contains("草稿"));
}
