//! A provider edit never goes through a chat draft, query history or log.
//! Only the credential field accepts secrets. It has its own masked input.
use super::{App, Error, Focus, Result, Screen};
use crate::research::{
    OLLAMA_DEFAULT, ProviderEdit, ProviderInfo, ResearchError, format_label, ollama_cloud,
    protocol, sensitive_input, validated_base,
};

mod installed;
#[cfg(test)]
mod tests;

#[derive(PartialEq, Eq)]
enum Step {
    Model,
    Format,
    Address,
    KeyAction,
    ClearKey,
    Secret,
    Confirm,
    Switch { remote: bool },
}

#[derive(Clone, Copy)]
enum StoredKey {
    Absent,
    Locked,
    Available,
}

impl StoredKey {
    fn of(info: &ProviderInfo) -> Self {
        if info.key_locked {
            Self::Locked
        } else if info.has_api_key {
            Self::Available
        } else {
            Self::Absent
        }
    }
}

pub(super) struct Form {
    edit: ProviderEdit,
    revision: Option<String>,
    step: Step,
    key_status: StoredKey,
    can_save_key: bool,
    picker: Option<installed::Picker>,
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
                StoredKey::Absent,
            ),
            (Some((old, revision)), false) => {
                let status = StoredKey::of(&old);
                (
                    ProviderEdit {
                        provider: old.provider,
                        model: old.model,
                        base_url: old.base_url,
                        api_format: if old.invalid_config {
                            "openai".into()
                        } else {
                            old.api_format
                        },
                        ..Default::default()
                    },
                    Some(revision),
                    status,
                )
            }
            (None, false) => return Err(Error::Invalid("没有这个提供商。输入 +名称 新建。")),
            (Some(_), true) => return Err(Error::Invalid("名称已存在。输入 edit 名称 编辑配置。")),
        };
        Ok(Self {
            edit,
            revision,
            step: Step::Model,
            key_status,
            can_save_key: app.research.can_save_model_key(),
            picker: None,
            input: String::new(),
        })
    }

    pub(super) fn masked(&self) -> bool {
        self.step == Step::Secret
    }

    fn switching(app: &App, command: &str) -> Result<Self> {
        let id = command.trim().to_lowercase();
        let info = app
            .research
            .providers()?
            .into_iter()
            .find(|p| p.provider == id)
            .ok_or(ResearchError::Unconfigured)?;
        if info.invalid_config {
            return Err(ResearchError::Config.into());
        }
        Ok(Self {
            key_status: StoredKey::of(&info),
            can_save_key: app.research.can_save_model_key(),
            edit: ProviderEdit {
                provider: info.provider,
                model: info.model,
                api_format: info.api_format,
                base_url: info.base_url,
                ..Default::default()
            },
            revision: Some(info.revision),
            step: Step::Switch {
                remote: info.remote,
            },
            picker: None,
            input: String::new(),
        })
    }

    pub(super) fn hint(&self) -> &'static str {
        match self.step {
            Step::Model if self.can_browse() => "模型名称 · F3 已安装模型",
            Step::Model => "模型名称",
            Step::Format => "接口类型",
            Step::Address => "服务地址",
            Step::KeyAction if !self.can_save_key => "密钥存储不可用 · 留空继续",
            Step::KeyAction => "set 输入新密钥 · clear 清除",
            Step::ClearKey => "输入 clear 确认清除旧密钥",
            Step::Secret => "API 密钥 · 隐藏输入",
            Step::Confirm => "输入 YES 保存并选用",
            Step::Switch { .. } => "输入 YES 确认切换",
        }
    }

    fn describe(&self) -> String {
        let e = &self.edit;
        let key = if e.clear_api_key {
            "将清除"
        } else if e.api_key.is_some() {
            "将更新"
        } else {
            match self.key_status {
                StoredKey::Absent => "未设置",
                StoredKey::Locked => "不可用，请重新输入或清除",
                StoredKey::Available => "已设置",
            }
        };
        let instruction = match self.step {
            Step::Model if self.can_browse() && self.revision.is_none() => {
                "输入模型名称，或按 F3 读取默认本机 Ollama 服务的已安装模型。"
            }
            Step::Model if self.can_browse() => {
                "输入名称或按 F3 读取本机已安装模型。留空保留原值。"
            }
            Step::Model => "输入模型名称。修改时留空保留原值。",
            Step::Format => {
                "输入 openai、responses、openrouter、anthropic 或 ollama。留空沿用当前类型。"
            }
            Step::Address if e.api_format == "ollama" => {
                "Ollama 本机地址，如 http://127.0.0.1:11434。可含代理前缀，原生接口无需密钥。"
            }
            Step::Address => {
                "输入完整服务地址，远程须用 HTTPS。修改时留空保留原值。请勿在地址中填写密钥。"
            }
            Step::KeyAction if !self.can_save_key => {
                "保存密钥前请设置 SM_MODEL_KEY_FILE 并重启。无密钥的本机服务可留空继续，输入 clear 可清除旧密钥。"
            }
            Step::KeyAction => "输入 set 后再粘贴密钥。clear 清除原密钥。留空保留当前状态。",
            Step::ClearKey => "切换至本机 Ollama 需清除旧密钥。输入 clear 后再确认保存，Esc 取消。",
            Step::Secret => "输入或粘贴单行密钥后按底栏提示继续。输入内容不会回显。",
            Step::Switch { remote: true } => {
                "切换至远程模型？请核对服务地址，输入 YES 确认。切换时不会发送内容。"
            }
            Step::Switch { remote: false } => "切换至本机模型？请核对服务地址，输入 YES 确认。",
            Step::Confirm => {
                "核对地址和密钥操作。手动输入 YES 保存并选用该配置。此操作不会向模型发送数据。"
            }
        };
        format!(
            "{instruction}\nEsc 取消本次修改。\n\n提供商    {}\n模型    {}\n接口    {}\n地址    {}\n密钥    {key}",
            e.provider,
            e.model,
            format_label(&e.api_format),
            e.base_url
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
                let raw = if value.is_empty() {
                    &e.api_format
                } else {
                    value
                };
                let (format, _) = protocol(raw).map_err(Error::Invalid)?;
                if format == "ollama" && ollama_cloud(&e.model) {
                    return Err(Error::Invalid(
                        "请按 Esc 返回，使用已下载的 Ollama 本机模型。",
                    ));
                }
                e.api_format = format.into();
                Step::Address
            }
            Step::Address => {
                let raw = if value.is_empty() { &e.base_url } else { value };
                e.base_url = validated_base(raw, &e.api_format)?;
                match (e.api_format.as_str(), self.key_status) {
                    ("ollama", StoredKey::Absent) => Step::Confirm,
                    ("ollama", _) => Step::ClearKey,
                    _ => Step::KeyAction,
                }
            }
            Step::ClearKey => {
                if value != "clear" {
                    return Err(Error::Invalid("请输入 clear 清除旧密钥，或按 Esc 取消。"));
                }
                e.clear_api_key = true;
                Step::Confirm
            }
            Step::KeyAction => match value {
                "set" if !self.can_save_key => return Err(ResearchError::KeyFile.into()),
                "set" => Step::Secret,
                "clear" if self.revision.is_some() => {
                    e.clear_api_key = true;
                    Step::Confirm
                }
                "" => Step::Confirm,
                _ => {
                    return Err(Error::Invalid("请先输入 set 再粘贴密钥，留空保持不变。"));
                }
            },
            Step::Secret if !self.input.is_empty() => {
                e.api_key = Some(std::mem::take(&mut self.input));
                Step::Confirm
            }
            Step::Secret => return Err(Error::Invalid("请填写密钥，或按 Esc 取消。")),
            Step::Confirm | Step::Switch { .. } => return Err(Error::Forbidden),
        };
        self.input.clear();
        Ok(())
    }
}

pub(super) fn list(app: &App) -> Result<String> {
    let mut lines = vec![
        "输入 +名称 新建，edit 名称 编辑。输入名称后核对模型和地址，再输入 YES 确认切换。\n输入 ollama 名称 新建本机配置。新增或编辑本机 Ollama 时按 F3 选模型。\n只在隐藏输入框粘贴密钥。\n"
            .to_owned(),
    ];
    for p in app.research.providers()? {
        if p.invalid_config {
            lines.push(format!(
                "{} {}   ·   需重新配置\n   edit {}",
                if p.selected { "●" } else { "○" },
                p.provider,
                p.provider
            ));
            continue;
        }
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
            format_label(&p.api_format),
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
                    || (p.step == Step::ClearKey && !"clear".starts_with(&candidate))
                    || (p.step == Step::KeyAction
                        && !["set", "clear"]
                            .iter()
                            .any(|cmd| cmd.starts_with(&candidate)))
            })
        {
            self.notice = if self
                .provider
                .as_ref()
                .is_some_and(|p| p.step == Step::ClearKey)
            {
                "请输入 clear，或按 Esc 取消。"
            } else {
                "此处不接受密钥。请按提示进入隐藏输入框。"
            }
            .into();
            return false;
        }
        true
    }

    pub(super) fn provider_command(&mut self, app: &App, command: &str) -> Result<()> {
        let local = command.strip_prefix("ollama ");
        let add = local
            .or_else(|| command.strip_prefix('+'))
            .or_else(|| command.strip_prefix("add "));
        if let Some(id) = add.or_else(|| command.strip_prefix("edit ")) {
            let mut form = Form::start(app, id, add.is_some())?;
            if local.is_some() {
                form.edit.api_format = "ollama".into();
                form.edit.base_url = OLLAMA_DEFAULT.into();
            }
            self.body = form.describe();
            self.drafts[7].clear();
            self.provider = Some(form);
            self.focus(Focus::Editor);
        } else {
            let form = Form::switching(app, command)?;
            self.body = form.describe();
            self.drafts[7].clear();
            self.provider = Some(form);
            self.focus(Focus::Consent);
        }
        Ok(())
    }

    pub(super) fn submit_provider(&mut self, app: &App) -> Result<()> {
        if self.picking_model() {
            return self.confirm_model(app);
        }
        if self.focus == Focus::Consent {
            if self.query != "YES" {
                return Err(Error::Invalid("请输入 YES 确认，或按 Esc 取消。"));
            }
            let form = self.provider.take().ok_or(Error::Forbidden)?;
            self.focus(Focus::Editor);
            if matches!(form.step, Step::Switch { .. }) {
                let revision = form.revision.as_deref().ok_or(Error::Forbidden)?;
                let result = app
                    .research
                    .select_provider_checked(&form.edit.provider, Some(revision));
                self.refresh_page(app, result.is_ok());
                result?;
                self.notice = "已切换提供商。".into();
                return Ok(());
            }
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
