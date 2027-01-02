//! Keep the user's disclosure state across a diagnostic refresh.
#[path = "../../../shared/config_sources.rs"]
mod presentation;

use super::{Value, child, document, flag};
use web_sys::HtmlElement;

pub(super) struct Disclosure {
    open: bool,
    focused: bool,
}

impl Disclosure {
    pub(super) fn capture() -> Self {
        let details = document().get_element_by_id("config-sources");
        let open = details.is_some_and(|el| el.has_attribute("open"));
        let focused = document()
            .active_element()
            .is_some_and(|el| el.id() == "config-sources-toggle");
        Self { open, focused }
    }

    pub(super) fn render(&self, container: &HtmlElement, section: &Value) {
        let Some(report) = presentation::report(section) else {
            return;
        };
        child(container, "p", "config-current", report.current);
        let details = child(container, "details", "config-sources", "");
        details.set_id("config-sources");
        let summary = child(&details, "summary", "", &report.title);
        summary.set_id("config-sources-toggle");
        for (heading, rows) in report.groups {
            child(&details, "h4", "", heading);
            let list = child(&details, "dl", "", "");
            for (label, source) in rows {
                let pair = child(&list, "div", "", "");
                child(&pair, "dt", "", label);
                child(&pair, "dd", "", source);
            }
        }
        flag(&details, "open", self.open);
        if self.focused {
            let _ = summary.focus();
        }
    }
}
