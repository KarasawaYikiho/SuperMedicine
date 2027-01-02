//! Read-only identity of one installation, including a disable/enable cycle
//! that keeps the same manifest, script and content digest.
use serde_json::Value;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ToolState {
    pub digest: String,
    pub revision: String,
    pub enabled: bool,
}

impl ToolState {
    pub(crate) fn new(digest: &str, revision: &str, enabled: bool) -> Option<Self> {
        let valid = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
        (valid(digest) && valid(revision)).then(|| Self {
            digest: digest.into(),
            revision: revision.into(),
            enabled,
        })
    }

    pub(crate) fn read(value: &Value) -> Option<Self> {
        Self::new(
            value["digest"].as_str()?,
            value["revision"].as_str()?,
            value["enabled"].as_bool()?,
        )
    }

    pub(crate) fn label(&self) -> &'static str {
        if self.enabled {
            "已启用"
        } else {
            "已停用"
        }
    }

    pub(crate) fn matches_plan(&self, plan: &Value, ws: &str, lang: &str, id: &str) -> bool {
        self.enabled
            && Self::read(plan).as_ref() == Some(self)
            && plan["workspace_id"] == ws
            && plan["language"] == lang
            && plan["tool_id"] == id
            && plan["status"] == "prepared"
            && plan["dry_run"] == true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn approval_display_needs_the_current_enabled_snapshot() {
        let mut plan = json!({"digest":"a".repeat(64), "revision":"b".repeat(64), "enabled":true,
            "tool_id":"chart","language":"r","workspace_id":"study","status":"prepared","dry_run":true});
        let state = ToolState::read(&plan).unwrap();
        assert!(state.matches_plan(&plan, "study", "r", "chart"));
        for (key, value) in [
            ("digest", json!("c".repeat(64))),
            ("revision", json!("f".repeat(64))),
            ("enabled", json!(false)),
            ("workspace_id", json!("next")),
            ("language", json!("python")),
            ("tool_id", json!("other")),
            ("dry_run", json!(false)),
            ("status", json!("completed")),
        ] {
            let mut changed = plan.clone();
            changed[key] = value;
            assert!(!state.matches_plan(&changed, "study", "r", "chart"));
        }
        plan["revision"] = json!("invalid");
        assert!(ToolState::read(&plan).is_none());
        assert!(ToolState::read(&json!({})).is_none());
    }
}
