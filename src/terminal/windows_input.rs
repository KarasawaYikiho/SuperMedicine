//! ConPTY decodes bracketed paste into ordinary key events before crossterm
//! sees it. A CR looks exactly like Enter, and an LF arrives as Ctrl+Enter.
//! Keep input normalization at the native boundary, before command dispatch.
use super::{Event, Focus, Key, KeyEventKind, Mod, Screen};
use std::{collections::HashSet, mem};

#[cfg(test)]
mod tests;

#[derive(Default, PartialEq)]
enum Field {
    #[default]
    Editing,
    Ended,
    Rejected,
}

#[derive(Default)]
pub(super) struct Input {
    down: HashSet<char>,
    cr: bool,
    f4_down: bool,
    bookmark: bool,
    model_field: Field,
}

impl Input {
    pub(super) fn normalize(&mut self, event: Event, screen: &mut Screen) -> Option<Event> {
        let model = screen.page == 7 && screen.focus == Focus::Editor && !screen.picking_model();
        if !model {
            self.model_field = Field::Editing;
        } else if matches!(&event, Event::Key(k) if k.code == Key::Enter && k.kind == KeyEventKind::Press)
            && self.model_field == Field::Editing
        {
            self.model_field = Field::Ended;
        }
        let event = self.decode(event, screen)?;
        if !model {
            return Some(event);
        }
        // Never paste the rest of a multi-field configuration (which can
        // include a credential) into a visible name or address. A trailing
        // newline alone is fine. Reject a split value as a whole.
        let invalid = match &event {
            Event::Key(k) if k.code == Key::Enter => {
                // Only an explicit F4 reaches this path.
                if mem::take(&mut self.model_field) == Field::Rejected {
                    screen.notice = "请重新输入单行内容。".into();
                    return None;
                }
                false
            }
            Event::Key(super::KeyEvent {
                code: Key::Char(ch),
                modifiers,
                ..
            }) if !modifiers.contains(Mod::CONTROL) => {
                self.model_field != Field::Editing
                    || (screen.masked_input()
                        && (!ch.is_ascii_graphic() || screen.text().len() >= 4096))
            }
            Event::Paste(s) => self.model_field != Field::Editing || s.contains(['\r', '\n']),
            _ => false,
        };
        if invalid {
            self.model_field = Field::Rejected;
            screen.input().clear();
            screen.cursor = 0;
            screen.notice = "输入含多行或无效字符，已清空。按 F4 后重新输入，Esc 取消。".into();
            return None;
        }
        Some(event)
    }

    fn decode(&mut self, event: Event, screen: &mut Screen) -> Option<Event> {
        let Event::Key(mut key) = event else {
            if self.bookmark && !matches!(event, Event::Resize(_, _)) {
                self.bookmark = false;
                screen.notice.clear();
            }
            if matches!(event, Event::FocusLost) {
                self.down.clear();
                self.cr = false;
                self.f4_down = false;
            }
            return Some(event);
        };
        let released = key.kind == KeyEventKind::Release;
        // Only an immediate, separate F4 can commit the displayed page.
        // A paste may first close the bookmark list with CR and then type B.
        let armed = !released && mem::take(&mut self.bookmark);
        if armed {
            screen.notice.clear();
            if key.code == Key::Esc {
                return None;
            }
        }
        let reader = screen
            .reader
            .as_ref()
            .filter(|r| screen.focus == Focus::Nav && !r.menu_open());
        if key.code == Key::F(4) {
            let held = mem::replace(&mut self.f4_down, !released);
            if held || key.kind != KeyEventKind::Press || key.modifiers != Mod::NONE {
                return None;
            }
            self.cr = false;
            if armed && reader.is_some() {
                key.code = Key::Char('b');
            } else if matches!(screen.focus, Focus::Editor | Focus::Consent) {
                key.code = Key::Enter;
            }
            return Some(Event::Key(key));
        }
        // Some BMP characters (including combining marks and the ZWJ) arrive
        // as Alt-code releases only. A normal down/up pair must insert once.
        if let Key::Char(ch) = key.code
            && !ch.is_ascii()
            && ch.len_utf16() == 1
        {
            if released {
                if !self.down.remove(&ch)
                    && !key.modifiers.intersects(Mod::CONTROL | Mod::ALT)
                    && super::view::printable(ch)
                {
                    self.cr = false;
                    return Some(Event::Paste(ch.to_string()));
                }
                return None;
            }
            self.down.insert(ch);
        }
        if released {
            return None;
        }
        if let Some(reader) = reader
            && matches!(key.code, Key::Char('b' | 'B'))
            && !key.modifiers.intersects(Mod::CONTROL | Mod::ALT)
        {
            self.bookmark = true;
            screen.notice = reader.confirm_bookmark().into();
            return None;
        }
        let after_cr = mem::take(&mut self.cr);
        if key.code == Key::Enter
            && let Some(hint) = screen.submit_hint()
        {
            if key.kind != KeyEventKind::Press {
                return None;
            }
            if screen.page == 4 && screen.focus == Focus::Editor {
                if after_cr && key.modifiers == Mod::CONTROL {
                    return None;
                }
                self.cr = key.modifiers == Mod::NONE;
                key.modifiers = Mod::SHIFT;
            } else {
                screen.notice = hint.trim().into();
                return None;
            }
        }
        Some(Event::Key(key))
    }
}
