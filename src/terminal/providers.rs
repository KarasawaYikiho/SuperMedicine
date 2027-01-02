//! A provider edit never goes through a chat draft, query history or log.
//! Only the credential field accepts secrets. It has its own masked input.
use super::{App, Error, Focus, Result, Screen};
use crate::research::{ProviderEdit, sensitive_input};

#[cfg(test)]
mod tests;

#[derive(PartialEq, Eq)]
enum Step {
    Model,
    Format,
    Address,
    KeyAction,
    Secret,
    Confirm,
}

pub(super) struct Form {
    edit: ProviderEdit,
    revision: Option<String>,
    step: Step,
    key_status: &'static str,
    pub(super) input: String,
}

impl Form {
    fn start(app: &App, id: &str, create: bool) -> Result<Self> {
        let existing = app.research.provider_for_edit(id)?;
        let (edit, revision, key_status) = match (existing, create) {
            (None, true) => (
                ProviderEdit {
                    provider: id.trim().to_lowercase(),
                    api_format: "openai".into(),
                    ..Default::default()
                },
                None,
                "未设置",
            ),
            (Some((old, revision)), false) => (
                ProviderEdit {
                    provider: old.provider,
                    model: old.model,
                    base_url: old.base_url,
                    api_format: old.api_format,
                    ..Default::default()
                },
                Some(revision),
                if old.key_locked {
                    "不可用，请重新输入或清除"
                } else if old.has_api_key {
                    "已设置"
                } else {
                    "未设置"
                },
            ),
            (None, false) => return Err(Error::Invalid("没有这个提供商。输入 +名称 新建。")),
            (Some(_), true) => return Err(Error::Invalid("名称已存在。输入 edit 名称 编辑配置。")),
        };
        Ok(Self {
            edit,
            revision,
            step: Step::Model,
            key_status,
            input: String::new(),
        })
    }

    pub(super) fn masked(&self) -> bool {
        self.step == Step::Secret
    }

    pub(super) fn hint(&self) -> &'static str {
        match self.step {
            Step::Model => "模型名称",
            Step::Format => "接口类型",
            Step::Address => "服务地址",
            Step::KeyAction => "set 输入新密钥 · clear 清除",
            Step::Secret => "API 密钥 · 隐藏输入",
            Step::Confirm => "输入 YES 保存并选用",
        }
    }

    fn describe(&self) -> String {
        let e = &self.edit;
        let key = if e.clear_api_key {
            "将清除"
        } else if e.api_key.is_some() {
            "将更新"
        } else {
            self.key_status
        };
        let instruction = match self.step {
            Step::Model => "输入模型名称。修改时留空保留原值。",
            Step::Format => "输入 openai、responses、openrouter 或 anthropic。留空沿用当前类型。",
            Step::Address => {
                "输入完整服务地址，远程须用 HTTPS。修改时留空保留原值。请勿在地址中填写密钥。"
            }
            Step::KeyAction => "输入 set 后再粘贴密钥。clear 清除原密钥。直接回车保留当前状态。",
            Step::Secret => "输入或粘贴密钥后回车。输入内容不会回显。",
            Step::Confirm => {
                "核对地址和密钥操作。手动输入 YES 保存并选用该配置。此操作不会向模型发送数据。"
            }
        };
        format!(
            "{instruction}\nEsc 取消本次修改。\n\n提供商    {}\n模型    {}\n接口    {}\n地址    {}\n密钥    {key}",
            e.provider, e.model, e.api_format, e.base_url
        )
    }

    fn advance(&mut self) -> Result<()> {
        let value = self.input.trim();
        let e = &mut self.edit;
        self.step = match self.step {
            Step::Model => {
                if !value.is_empty() {
                    e.model = value.to_owned();
                }
                if e.model.is_empty() || e.model.len() > 256 {
                    return Err(Error::Invalid("请填写有效的模型名称。"));
                }
                Step::Format
            }
            Step::Format => {
                if !value.is_empty() {
                    let format = value.to_ascii_lowercase();
                    if !matches!(
                        format.as_str(),
                        "openai" | "responses" | "openrouter" | "anthropic" | "openai_responses"
                    ) {
                        return Err(Error::Invalid("请按上方选项填写接口类型。"));
                    }
                    e.api_format = format;
                }
                Step::Address
            }
            Step::Address => {
                if !value.is_empty() {
                    e.base_url = value.to_owned();
                }
                if !e.base_url.starts_with("https://") && !e.base_url.starts_with("http://") {
                    return Err(Error::Invalid("请填写包含协议的完整服务地址。"));
                }
                Step::KeyAction
            }
            Step::KeyAction => match value {
                "set" => Step::Secret,
                "clear" if self.revision.is_some() => {
                    e.clear_api_key = true;
                    Step::Confirm
                }
                "" => Step::Confirm,
                _ => {
                    return Err(Error::Invalid(
                        "请先输入 set 再粘贴密钥，直接回车保持不变。",
                    ));
                }
            },
            Step::Secret if !self.input.is_empty() => {
                e.api_key = Some(std::mem::take(&mut self.input));
                Step::Confirm
            }
            Step::Secret => return Err(Error::Invalid("请填写密钥，或按 Esc 取消。")),
            Step::Confirm => return Err(Error::Forbidden),
        };
        self.input.clear();
        Ok(())
    }
}

pub(super) fn list(app: &App) -> Result<String> {
    let mut lines = vec![
        "输入 +名称 新建，edit 名称 编辑。直接输入名称即可切换。\n只在隐藏输入框粘贴密钥。\n"
            .to_owned(),
    ];
    for p in app.research.providers()? {
        lines.push(format!(
            "{} {}   ·   {}   ·   {}{}   ·   {}\n   {}   {}",
            if p.selected { "●" } else { "○" },
            p.provider,
            p.model,
            if p.remote { "远程" } else { "本机" },
            if p.read_only { " · 只读" } else { "" },
            if p.key_locked {
                "密钥不可用"
            } else if p.has_api_key {
                "已设密钥"
            } else {
                "未设密钥"
            },
            p.api_format,
            p.base_url
        ));
    }
    Ok(lines.join("\n"))
}

impl Screen {
    pub(super) fn masked_input(&self) -> bool {
        self.provider.as_ref().is_some_and(Form::masked)
    }

    pub(super) fn accept_provider_input(&mut self, value: &str) -> bool {
        if self.masked_input() {
            if value.bytes().all(|b| b.is_ascii_graphic())
                && self.text().len() + value.len() <= 4096
            {
                return true;
            }
            self.notice = "密钥仅接受不含空格的可见 ASCII 字符，最多 4096 字节。".into();
            return false;
        }
        let mut candidate = self.text().to_owned();
        candidate.insert_str(self.cursor, value);
        if sensitive_input(&candidate)
            || self.provider.as_ref().is_some_and(|p| {
                (p.step == Step::Address && candidate.contains(['?', '#', '@']))
                    || (p.step == Step::KeyAction
                        && !["set", "clear"]
                            .iter()
                            .any(|cmd| cmd.starts_with(&candidate)))
            })
        {
            self.notice = "此处不接受密钥。请按提示进入隐藏输入框。".into();
            return false;
        }
        true
    }

    pub(super) fn provider_command(&mut self, app: &App, command: &str) -> Result<()> {
        let add = command
            .strip_prefix('+')
            .or_else(|| command.strip_prefix("add "));
        if let Some(id) = add.or_else(|| command.strip_prefix("edit ")) {
            let form = Form::start(app, id, add.is_some())?;
            self.body = form.describe();
            self.drafts[7].clear();
            self.provider = Some(form);
            self.focus(Focus::Editor);
        } else {
            app.research.select_provider(command)?;
            self.refresh_after_write(app);
        }
        Ok(())
    }

    pub(super) fn submit_provider(&mut self, app: &App) -> Result<()> {
        if self.focus == Focus::Consent {
            if self.query != "YES" {
                return Err(Error::Invalid("请输入 YES 确认保存，或按 Esc 取消。"));
            }
            let form = self.provider.take().ok_or(Error::Forbidden)?;
            self.focus(Focus::Editor);
            if form.step != Step::Confirm {
                return Err(Error::Forbidden);
            }
            let result = app
                .research
                .save_provider_checked(form.edit, form.revision.as_deref());
            self.refresh_page(app, result.is_ok());
            result?;
            self.notice = "已保存并选用该提供商。".into();
        } else {
            let form = self.provider.as_mut().ok_or(Error::Forbidden)?;
            form.advance()?;
            self.body = form.describe();
            self.cursor = 0;
            if form.step == Step::Confirm {
                self.focus(Focus::Consent);
            }
        }
        Ok(())
    }
}
