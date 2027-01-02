//! Explicit, cancellable inventory lookup for a native Ollama form.
//! Keep the original model input and caret untouched until confirmation.
use super::{App, Error, Focus, Form, OLLAMA_DEFAULT, Result, Screen, Step, StoredKey};
use crate::{
    research::{OllamaModel, ProviderEdit, ResearchError},
    terminal::{Key, Runtime},
};
use futures_util::FutureExt;
use ratatui::{Frame, layout::Rect, style::Stylize, text::Line, widgets::Paragraph};
use tokio::task::JoinHandle;

#[cfg(test)]
mod tests;

pub(super) struct Picker {
    request: Option<JoinHandle<std::result::Result<Vec<OllamaModel>, ResearchError>>>,
    items: Vec<OllamaModel>,
    selected: usize,
    caret: usize,
}

impl Drop for Picker {
    fn drop(&mut self) {
        if let Some(request) = &self.request {
            request.abort();
        }
    }
}

impl Form {
    pub(super) fn can_browse(&self) -> bool {
        self.step == Step::Model
            && (self.revision.is_some() || self.edit.base_url == OLLAMA_DEFAULT)
            && self.edit.api_format == "ollama"
            && matches!(self.key_status, StoredKey::Absent)
    }
}

impl Screen {
    fn picker(&self) -> Option<&Picker> {
        self.provider.as_ref()?.picker.as_ref()
    }

    pub(in crate::terminal) fn picking_model(&self) -> bool {
        self.picker().is_some()
    }

    pub(in crate::terminal) fn loading_models(&self) -> bool {
        self.picker().is_some_and(|p| p.request.is_some())
    }

    pub(in crate::terminal) fn request_models(&mut self, app: &App, rt: &Runtime) -> Result<()> {
        let Some(form) = &mut self.provider else {
            return Err(Error::Forbidden);
        };
        if !form.can_browse() || form.picker.is_some() {
            return Ok(());
        }
        let provider = form.edit.provider.clone();
        let revision = form.revision.clone();
        let research = app.research.clone();
        let request = rt.spawn(async move {
            if let Some(revision) = revision {
                let result = research.ollama_models(&provider, &revision).await?;
                if result.revision != revision {
                    return Err(ResearchError::ModelChanged);
                }
                Ok(result.models)
            } else {
                research.default_ollama_models().await
            }
        });
        form.picker = Some(Picker {
            request: Some(request),
            items: Vec::new(),
            selected: 0,
            caret: self.cursor,
        });
        self.scroll = 0;
        self.notice = "正在读取本机模型…  Esc 取消".into();
        Ok(())
    }

    pub(in crate::terminal) fn close_models(&mut self) {
        if let Some(form) = &mut self.provider
            && let Some(picker) = form.picker.take()
        {
            self.body = form.describe();
            self.focus(Focus::Editor);
            self.cursor = picker.caret;
            self.notice.clear();
            self.scroll = 0;
        }
    }

    pub(in crate::terminal) fn poll_models(&mut self) {
        let Some(form) = &mut self.provider else {
            return;
        };
        let Some(picker) = &mut form.picker else {
            return;
        };
        let Some(result) = picker
            .request
            .as_mut()
            .and_then(|handle| handle.now_or_never())
        else {
            return;
        };
        picker.request = None;
        let error = match result {
            Ok(Ok(data)) if data.is_empty() => {
                Error::Invalid("没有可选的本机模型。请先在 Ollama 中安装。")
            }
            Ok(Ok(data)) => {
                picker.selected = data
                    .iter()
                    .position(|m| m.name == form.edit.model)
                    .unwrap_or(0);
                picker.items = data;
                self.notice.clear();
                return;
            }
            Ok(Err(error)) => error.into(),
            Err(_) => Error::Internal,
        };
        self.close_models();
        self.notice = error.to_string();
    }

    pub(in crate::terminal) fn model_key(&mut self, key: Key, app: &App) -> Result<()> {
        let page = usize::from(self.body_area.height.saturating_sub(1).max(1));
        let form = self.provider.as_mut().ok_or(Error::Forbidden)?;
        let picker = form.picker.as_mut().ok_or(Error::Forbidden)?;
        if picker.request.is_some() {
            return Ok(());
        }
        let last = picker.items.len().saturating_sub(1);
        let at = picker.selected;
        picker.selected = match key {
            Key::Up => at.saturating_sub(1),
            Key::Down => (at + 1).min(last),
            Key::PageUp => at.saturating_sub(page),
            Key::PageDown => (at + page).min(last),
            Key::Home => 0,
            Key::End => last,
            Key::Enter => {
                let selected = picker.items.get(at).ok_or(Error::Missing)?;
                if let Some(revision) = &form.revision {
                    let current = app.research.ollama_provider(&form.edit.provider);
                    if !current.is_ok_and(|p| p.revision == *revision) {
                        self.close_models();
                        return Err(ResearchError::ModelChanged.into());
                    }
                }
                self.body = format!(
                    "保存并选用此本机模型？\n\n提供商    {}\n模型    {}\n地址    {}\n\n手动输入 YES 确认，Esc 返回原输入。",
                    form.edit.provider,
                    selected.label(),
                    form.edit.base_url
                );
                self.notice.clear();
                self.scroll = 0;
                self.focus(Focus::Consent);
                return Ok(());
            }
            _ => return Ok(()),
        };
        self.notice.clear();
        Ok(())
    }

    pub(super) fn confirm_model(&mut self, app: &App) -> Result<()> {
        if self.focus != Focus::Consent || self.query != "YES" {
            return Err(Error::Invalid("请输入 YES 确认保存并选用，或按 Esc 返回。"));
        }
        let form = self.provider.as_ref().ok_or(Error::Forbidden)?;
        let picker = form.picker.as_ref().ok_or(Error::Forbidden)?;
        let selected = picker.items.get(picker.selected).ok_or(Error::Missing)?;
        let result = match form.revision.as_deref() {
            Some(revision) => {
                app.research
                    .select_ollama_model(&form.edit.provider, &selected.name, revision)
            }
            None if form.can_browse() => app.research.save_provider_checked(
                ProviderEdit {
                    provider: form.edit.provider.clone(),
                    model: selected.name.clone(),
                    api_format: "ollama".into(),
                    base_url: OLLAMA_DEFAULT.into(),
                    ..Default::default()
                },
                None,
            ),
            None => return Err(Error::Forbidden),
        };
        self.close_models();
        result?;
        self.provider = None;
        self.focus(Focus::Editor);
        self.refresh_page(app, true);
        self.notice = "已保存并选用本机 Ollama 模型。".into();
        Ok(())
    }

    pub(in crate::terminal) fn draw_models(&self, frame: &mut Frame, area: Rect) -> bool {
        let Some(picker) = self.picker().filter(|_| self.focus == Focus::Editor) else {
            return false;
        };
        if picker.request.is_some() {
            frame.render_widget(Paragraph::new("正在读取 Ollama 本机模型…"), area);
            return true;
        }
        let colors = self.theme.palette();
        let count = usize::from(area.height.saturating_sub(1).max(1));
        let first = picker.selected / count * count;
        let mut lines = vec![
            Line::raw(format!(
                "Ollama 已安装模型  {}/{}",
                picker.selected + 1,
                picker.items.len()
            ))
            .fg(colors.accent)
            .bold(),
        ];
        for (index, model) in picker.items.iter().enumerate().skip(first).take(count) {
            let name = model.label();
            lines.push(if index == picker.selected {
                Line::raw(format!("› {name}"))
                    .bold()
                    .fg(colors.accent)
                    .bg(colors.panel)
            } else {
                Line::raw(format!("  {name}")).fg(colors.ink)
            });
        }
        frame.render_widget(Paragraph::new(lines), area);
        true
    }
}
