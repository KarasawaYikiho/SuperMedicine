//! Historical feature IDs are stable inventory keys, never files to execute.
use crate::{Result, read, repository::Paths};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

fn string<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    let s = v
        .as_str()
        .ok_or_else(|| format!("missing or invalid {key}"))?;
    if s.trim().is_empty() {
        return Err(format!("empty {key}").into());
    }
    Ok(s)
}

fn review(id: &str, item: &Value, evidence: &Value) -> Result<bool> {
    let report = &item["rust"];
    let pending = match report["status"].as_str() {
        Some("implemented" | "replacement") => false,
        Some("partial" | "missing") => true,
        _ => return Err(format!("{id}: unknown Rust coverage status").into()),
    };
    if pending {
        string(&report["gap"], "gap").map_err(|e| format!("{id}: {e}"))?;
    } else if report.get("gap").is_some() {
        return Err(format!("{id}: unresolved gap on a completed capability").into());
    }
    let groups = report["evidence"]
        .as_array()
        .filter(|groups| !groups.is_empty())
        .ok_or_else(|| format!("{id}: no evidence groups"))?;
    let mut seen = BTreeSet::new();
    for value in groups {
        let name = string(value, "evidence group")?;
        if !seen.insert(name) {
            return Err(format!("{id}: repeated evidence group {name}").into());
        }
        if evidence.get(name).is_none() {
            return Err(format!("{id}: unknown evidence group {name}").into());
        }
    }
    Ok(pending)
}

fn checks(evidence: &Value, inventory: &Paths) -> Result<()> {
    let groups = evidence.as_object().ok_or("missing verification groups")?;
    for (name, group) in groups {
        if name.is_empty() || name.trim() != name {
            return Err("empty or padded verification group".into());
        }
        string(&group["verify"], "verification steps").map_err(|e| format!("{name}: {e}"))?;
        if ["test_files", "related_tests", "contract_test"]
            .iter()
            .any(|key| group.get(key).is_some())
        {
            return Err(
                format!("{name}: describe observable outcomes instead of private tests").into(),
            );
        }
        let files = group["files"]
            .as_array()
            .filter(|items| !items.is_empty())
            .ok_or_else(|| format!("{name}: missing source references"))?;
        let mut seen = BTreeSet::new();
        for path in files {
            let file = string(path, "source")?;
            if !inventory.contains(file) {
                return Err(format!("{name}: missing or mis-cased source {file}").into());
            }
            if !seen.insert(file) {
                return Err(format!("{name}: repeated source {file}").into());
            }
        }
    }
    Ok(())
}

fn validate(manifest: &Value, original: &str, inventory: &Paths) -> Result<usize> {
    if manifest["schema_version"] != 2 {
        return Err("expected schema_version 2".into());
    }
    let mut baseline = BTreeSet::new();
    for v in manifest["baseline_feature_ids"]
        .as_array()
        .ok_or("missing baseline_feature_ids")?
    {
        let id = string(v, "baseline_feature_ids[]")?;
        if id.trim() != id || !baseline.insert(id) {
            return Err(format!("duplicate or padded baseline id {id}").into());
        }
    }
    for id in original.lines() {
        if !baseline.contains(id) {
            return Err(format!("historical baseline id removed: {id}").into());
        }
    }
    let mut features = BTreeMap::new();
    for item in manifest["features"].as_array().ok_or("missing features")? {
        let id = string(&item["feature_id"], "feature_id")?;
        if id.trim() != id || features.insert(id, item).is_some() {
            return Err(format!("duplicate or padded feature id {id}").into());
        }
        for key in ["category", "entrypoint", "expected_result"] {
            string(&item[key], key).map_err(|e| format!("{id}: {e}"))?;
        }
        if item.get("contract_test").is_some() {
            return Err(
                format!("{id}: use a behavioral description instead of contract_test").into(),
            );
        }
        review(id, item, &manifest["rust_audit"]["evidence"])?;
        if item["category"] == "plugin"
            && item["required"] == true
            && !matches!(id, "plugin:rag-interface" | "plugin:harness-core")
        {
            return Err(format!("unreviewed required plugin {id}").into());
        }
    }
    for id in &baseline {
        if !features.contains_key(id) {
            return Err(format!("missing baseline feature: {id}").into());
        }
    }
    checks(&manifest["rust_audit"]["evidence"], inventory)?;
    for (id, contract) in [
        ("plugin:rag-interface", "rag_local_query"),
        ("plugin:harness-core", "harness_checkpoint"),
    ] {
        if features.get(id).is_none_or(|p| {
            p["required"] != true || p["category"] != "plugin" || p["runtime_contract"] != contract
        }) {
            return Err(format!("{id}: missing required runtime contract {contract}").into());
        }
    }
    for id in ["agent:alpha", "agent:beta", "agent:gamma", "agent:delta"] {
        if features
            .get(id)
            .is_none_or(|p| p["optional_enabled"] != true)
        {
            return Err(format!("missing optional agent {id}").into());
        }
    }
    Ok(features.len())
}

pub(super) fn check(root: &Path, inventory: &Paths) -> Result<()> {
    let data: Value = serde_json::from_str(&read(root, "feature_manifest.json")?)?;
    let size = validate(&data, include_str!("../features-baseline.txt"), inventory)
        .map_err(|e| format!("feature_manifest.json: {e}"))?;
    let count = |status: &str| {
        data["features"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|item| item["rust"]["status"] == status)
            .count()
    };
    println!(
        "[INFO]FEATURES_VERIFIED: {size} records, {} implemented, {} replacements, {} partial, {} missing",
        count("implemented"),
        count("replacement"),
        count("partial"),
        count("missing")
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn verification_steps_describe_behavior_without_linking_private_tests() {
        let mut evidence = json!({"scope":{"files":["src/lib.rs"],"verify":"Reopen a project and compare its saved notes."}});
        let inventory = Paths::from(["src/lib.rs".to_owned()]);
        assert!(checks(&evidence, &inventory).is_ok());
        for (field, value) in [
            ("verify", json!(" ")),
            ("files", json!([])),
            ("files", json!(["src/lib.rs", "src/lib.rs"])),
            ("files", json!(["src/Lib.rs"])),
            ("files", json!(["src/deleted.rs"])),
            ("files", json!(["../src/lib.rs"])),
            ("files", json!(["src/lib.rs", "Temp/local.rs"])),
            ("related_tests", json!(["private_test"])),
            ("test_files", json!(["test.rs"])),
        ] {
            let saved = evidence.clone();
            evidence["scope"][field] = value;
            assert!(checks(&evidence, &inventory).is_err());
            evidence = saved;
        }
    }
    #[test]
    fn coverage_reports_keep_unresolved_work_visible() {
        let evidence = json!({"local":{"files":["src/lib.rs"]}});
        let mut item = json!({"rust":{"status":"partial","evidence":["local"]}});
        assert!(review("example", &item, &evidence).is_err());
        item["rust"]["gap"] = json!("No filtered export");
        assert!(review("example", &item, &evidence).unwrap());
        item["rust"]["status"] = json!("implemented");
        assert!(review("example", &item, &evidence).is_err());
        item["rust"].as_object_mut().unwrap().remove("gap");
        assert!(!review("example", &item, &evidence).unwrap());
        for groups in [json!([]), json!(["unknown"]), json!(["local", "local"])] {
            item["rust"]["evidence"] = groups;
            assert!(review("example", &item, &evidence).is_err());
        }
    }
    #[test]
    fn deleting_both_the_baseline_and_its_record_is_detected() {
        let fixture = json!({"schema_version":2,"features":[],"baseline_feature_ids":[]});
        assert!(
            validate(&fixture, "a\n", &Paths::new())
                .unwrap_err()
                .to_string()
                .contains("historical")
        );
        let mut bad = fixture;
        bad["baseline_feature_ids"] = json!(["a", "a"]);
        assert!(
            validate(&bad, "a\n", &Paths::new())
                .unwrap_err()
                .to_string()
                .contains("duplicate")
        );
        bad["baseline_feature_ids"] = json!(["a"]);
        bad["features"] =
            json!([{"feature_id":"a","entrypoint":"x","category":"cli","expected_result":" "}]);
        assert!(
            validate(&bad, "a\n", &Paths::new())
                .unwrap_err()
                .to_string()
                .contains("expected_result")
        );
    }
}
