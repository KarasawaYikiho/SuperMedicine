use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Evidence, ResearchError as E, Result};

// Reject a suspect prompt before any network call. Provider diagnostics are
// never echoed. Clinical or personal identifiers still need human review.
static CREDENTIAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r#"(?i)(?:api[_-]?key|access[_-]?(?:key|token)|auth(?:orization)?|refresh[_-]?token|token|secret|password|passwd|pwd|cookie|credential|signature|private[_-]?key)["']?\s*[:=]\s*\S|(?:bearer|basic)\s+[a-z0-9._~+/=-]{10,}|(?:sk-|ghp_|gho_|glpat-|xox[baprs]-|ya29\.)[a-z0-9_.-]{8,}|(?:AKIA|ASIA)[0-9A-Z]{16}|-----BEGIN (?:[A-Z]+ )?PRIVATE KEY-----|https?://[^\s/]*@"#
).expect("credential expression")
});
// Scan candidate starts, including malformed or unterminated references.
// A valid first citation must not hide an invalid second one.
static BRACKET: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\[【［]\s*[-+−]?\s*\p{Nd}").expect("citation expression"));
static DOI: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)10\.[0-9]{4,9}/[-._;()/:a-z0-9]+").expect("doi expression"));
static PMID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)PMID\s*[:：]?\s*([0-9]+)").expect("pmid expression"));

pub(super) fn sensitive(value: &str, secret: &str) -> bool {
    (!secret.is_empty() && value.contains(secret)) || CREDENTIAL.is_match(value)
}

pub(super) fn controls(value: &str) -> bool {
    value.chars().any(|c| {
        c.is_control() && !matches!(c, '\n' | '\r' | '\t')
            || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    })
}

pub(super) fn validate_size(workspace: &str, question: &str, evidence: &[Evidence]) -> Result<()> {
    if workspace.trim().is_empty()
        || workspace.len() > 256
        || controls(workspace)
        || question.trim().is_empty()
        || question.len() > 32_768
        || controls(question)
        || evidence.len() > 32
        || evidence
            .iter()
            .any(|e| e.title.len() > 4096 || e.paper_id.len() > 512 || e.text.len() > 65_536)
        || evidence.iter().map(|e| e.text.len()).sum::<usize>() > 262_144
    {
        return Err(E::Input);
    }
    Ok(())
}

pub(super) fn validate_evidence(evidence: &[Evidence]) -> Result<()> {
    if evidence.is_empty()
        || evidence.iter().any(|e| {
            e.paper_id.trim().is_empty()
                || e.title.trim().is_empty()
                || e.text.trim().is_empty()
                || e.page == 0
                || controls(&e.title)
                || controls(&e.text)
                || controls(&e.paper_id)
        })
    {
        return Err(E::NoEvidence);
    }
    Ok(())
}

pub(super) fn screen_inputs(question: &str, evidence: &[Evidence], key: &str) -> Result<()> {
    if sensitive(question, key)
        || evidence.iter().any(|e| {
            sensitive(&e.text, key) || sensitive(&e.title, key) || sensitive(&e.paper_id, key)
        })
    {
        return Err(E::Sensitive);
    }
    Ok(())
}

pub(super) fn passages(evidence: &[Evidence]) -> Vec<Value> {
    // Local paths, names, object IDs and provider settings stay on this machine.
    evidence
        .iter()
        .enumerate()
        .map(|(i, e)| json!({"source": i+1, "text": e.text}))
        .collect()
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Excerpt {
    source: usize,
    start: usize,
    end: usize,
}

impl Excerpt {
    fn text<'a>(&self, evidence: &'a [Evidence]) -> Result<&'a str> {
        self.source
            .checked_sub(1)
            .and_then(|i| evidence.get(i))
            .and_then(|e| e.text.get(self.start..self.end))
            .filter(|t| !t.trim().is_empty())
            .ok_or(E::Citation)
    }
}

pub(super) fn quotes(excerpts: &[Excerpt], evidence: &[Evidence]) -> Result<Vec<Value>> {
    if excerpts.is_empty() || excerpts.len() > 12 {
        return Err(E::Citation);
    }
    excerpts
        .iter()
        .enumerate()
        .map(|(i, e)| Ok(json!({"excerpt": i+1, "source": e.source, "text": e.text(evidence)?})))
        .collect()
}

pub(super) fn extract(raw: &str, evidence: &[Evidence]) -> Result<Vec<Excerpt>> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Finding {
        source: usize,
        quote: String,
    }
    let findings: Vec<Finding> = serde_json::from_str(raw).map_err(|_| E::Citation)?;
    if findings.is_empty() {
        return Err(E::Rejected);
    }
    if findings.len() > 12 {
        return Err(E::Citation);
    }
    let mut result = Vec::new();
    for finding in findings {
        let quote = finding.quote.trim();
        if quote.is_empty() {
            return Err(E::Citation);
        }
        let start = finding
            .source
            .checked_sub(1)
            .and_then(|i| evidence.get(i))
            .and_then(|e| e.text.find(quote))
            .ok_or(E::Citation)?;
        let item = Excerpt {
            source: finding.source,
            start,
            end: start + quote.len(),
        };
        if result.contains(&item) {
            return Err(E::Citation);
        }
        result.push(item);
    }
    Ok(result)
}

pub(super) fn select(raw: &str, excerpts: &[Excerpt]) -> Result<Vec<Excerpt>> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Review {
        approved: bool,
        selected: Vec<usize>,
    }
    let review: Review = serde_json::from_str(raw).map_err(|_| E::Citation)?;
    if !review.approved || review.selected.is_empty() {
        return Err(E::Rejected);
    }
    let mut selected = Vec::new();
    for n in review.selected {
        let item = n
            .checked_sub(1)
            .and_then(|i| excerpts.get(i))
            .ok_or(E::Citation)?;
        if selected.contains(item) {
            return Err(E::Citation);
        }
        selected.push(item.clone());
    }
    Ok(selected)
}

// Verify identifiers only. Nothing here establishes a claim's scientific truth.
pub(super) fn review(
    text: &str,
    evidence: &[Evidence],
    approved: &[Excerpt],
) -> Result<Vec<usize>> {
    let mut used = BTreeSet::new();
    for token in BRACKET.find_iter(text) {
        let (digits, after) = text[token.start()..]
            .strip_prefix('[')
            .and_then(|t| t.split_once(']'))
            .ok_or(E::Citation)?;
        let n = digits.parse::<usize>().map_err(|_| E::Citation)?;
        if n == 0
            || n > evidence.len()
            || digits != n.to_string()
            || after.starts_with('(')
            || (!approved.is_empty() && !approved.iter().any(|e| e.source == n))
        {
            return Err(E::Citation);
        }
        used.insert(n);
    }
    if used.is_empty() || text.to_ascii_lowercase().contains("://") {
        return Err(E::Citation);
    }
    let mut known = String::new();
    if approved.is_empty() {
        for i in &used {
            known.push_str(&evidence[*i - 1].text);
            known.push('\n');
        }
    } else {
        for item in approved.iter().filter(|e| used.contains(&e.source)) {
            known.push_str(item.text(evidence)?);
            known.push('\n');
        }
    }
    let dois = |s: &str| {
        DOI.find_iter(s)
            .map(|m| {
                m.as_str()
                    .trim_end_matches(['.', ',', ';'])
                    .to_ascii_lowercase()
            })
            .collect::<BTreeSet<_>>()
    };
    let pmids = |s: &str| {
        PMID.captures_iter(s)
            .map(|m| m[1].to_string())
            .collect::<BTreeSet<_>>()
    };
    if !dois(text).is_subset(&dois(&known)) || !pmids(text).is_subset(&pmids(&known)) {
        return Err(E::Citation);
    }
    Ok(used.into_iter().collect())
}

pub(super) fn linked(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

pub(super) fn yaml(path: &Path) -> Result<Value> {
    let meta = fs::symlink_metadata(path).map_err(|_| E::Config)?;
    if !meta.is_file() || linked(&meta) || meta.len() > 1_048_576 {
        return Err(E::Config);
    }
    let file = fs::File::open(path).map_err(|_| E::Config)?;
    let mut raw = Vec::new();
    file.take(1_048_577)
        .read_to_end(&mut raw)
        .map_err(|_| E::Config)?;
    if raw.len() > 1_048_576 {
        return Err(E::Config);
    }
    let value: yaml_serde::Value = yaml_serde::from_slice(&raw).map_err(|_| E::Config)?;
    serde_json::to_value(value).map_err(|_| E::Config)
}

#[derive(Deserialize)]
struct Rule {
    action: String,
    scope: String,
}

impl Rule {
    fn pattern(p: &str, value: &str) -> bool {
        p == value
            || p.strip_suffix('*')
                .is_some_and(|prefix| value.starts_with(prefix))
    }

    fn invalid_scope(&self) -> bool {
        self.scope.matches('*').count() > 1
            || (!self.scope.ends_with('*') && self.scope.contains('*'))
            || self.scope.contains(['[', ']', '?'])
    }

    fn matches(&self, action: &str, scope: &str) -> bool {
        Self::pattern(&self.action, action) && Self::pattern(&self.scope, scope)
    }
}

#[derive(Deserialize)]
#[serde(default)]
struct Limits {
    network_access: bool,
    external_api: bool,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            network_access: true,
            external_api: true,
        }
    }
}

#[derive(Deserialize)]
struct Permissions {
    #[serde(default)]
    allowed: Vec<Rule>,
    #[serde(default)]
    denied: Vec<Rule>,
    #[serde(default)]
    hard_limits: Limits,
}

#[derive(Deserialize)]
struct Policy {
    agent_id: String,
    permissions: Permissions,
}

/// When an external policy directory exists, a missing role or broken policy
/// cannot silently restore access. Reload before every new or resumed dispatch.
fn read_policies(path: &Path) -> Result<Vec<Policy>> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() && !linked(&meta) => (),
        _ => return Err(E::Policy),
    }
    let mut policies = Vec::new();
    let mut files = 0;
    for entry in fs::read_dir(path).map_err(|_| E::Policy)? {
        let file = entry.map_err(|_| E::Policy)?.path();
        if !file
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("yaml") || s.eq_ignore_ascii_case("yml"))
        {
            continue;
        }
        files += 1;
        if files > 64 {
            return Err(E::Policy);
        }
        let data = yaml(&file).map_err(|_| E::Policy)?;
        let records = match data {
            Value::Array(items) => items,
            one => vec![one],
        };
        for record in records {
            let policy = serde_json::from_value::<Policy>(record).map_err(|_| E::Policy)?;
            if policies.len() >= 256
                || policy.agent_id.trim().is_empty()
                || policy
                    .permissions
                    .allowed
                    .iter()
                    .chain(&policy.permissions.denied)
                    .any(|r| {
                        r.action.is_empty()
                            || r.scope.is_empty()
                            || (!r.action.ends_with('*') && r.action.contains('*'))
                            || r.action.matches('*').count() > 1
                            || r.action.contains(['[', ']', '?'])
                            || (matches!(
                                r.action.as_str(),
                                "execute" | "plan" | "llm.chat" | "rag.query" | "*"
                            ) && r.invalid_scope())
                    })
            {
                return Err(E::Policy);
            }
            policies.push(policy);
        }
    }
    Ok(policies)
}

pub(super) fn tool_permissions(path: &Path, scope: &str) -> Result<()> {
    let policies = read_policies(path)?;
    let mut roles = policies.iter().filter(|p| p.agent_id == "delta");
    let rules = &roles.next().ok_or(E::Policy)?.permissions;
    // Imported code runs with user privileges. Do not promise to enforce a
    // network restriction that an unsandboxed interpreter could circumvent.
    if roles.next().is_some()
        || !rules.hard_limits.network_access
        || !rules.hard_limits.external_api
        || rules.allowed.iter().chain(&rules.denied).any(|r| {
            (Rule::pattern(&r.action, "tool.run") || Rule::pattern(&r.action, "execute"))
                && r.invalid_scope()
        })
        || !rules.allowed.iter().any(|r| r.matches("tool.run", scope))
        || rules
            .denied
            .iter()
            .any(|r| r.matches("tool.run", scope) || r.matches("execute", "tool.run"))
    {
        return Err(E::Policy);
    }
    Ok(())
}

pub(super) fn permissions(path: &Path, multi: bool, remote: bool, online: bool) -> Result<()> {
    let policies = read_policies(path)?;
    let roles: &[&str] = if multi {
        &["delta", "alpha", "beta", "gamma"]
    } else {
        &["delta"]
    };
    for &role in roles {
        let mut matches = policies.iter().filter(|p| p.agent_id == role);
        let rules = &matches.next().ok_or(E::Policy)?.permissions;
        let permits = |action: &str, scope: &str| {
            rules.allowed.iter().any(|r| r.matches(action, scope))
                && !rules.denied.iter().any(|r| r.matches(action, scope))
        };
        let allowed = if online {
            permits("execute", "paper.search")
                && permits("execute", "paper.import")
                && permits("execute", "paper.enrich")
                && !rules.denied.iter().any(|r| {
                    r.matches("rag.external.query", "*") || r.action == "rag.external.query"
                })
        } else {
            permits("plan", "agent.pipeline")
                && permits("execute", "rag.query")
                && permits("execute", "llm.chat")
                && !rules.denied.iter().any(|r| {
                    r.matches("execute", "llm.chat")
                        || r.matches("llm.chat", "*")
                        || r.matches("rag.query", "*")
                })
        };
        if !allowed
            || matches.next().is_some()
            || (remote && (!rules.hard_limits.network_access || !rules.hard_limits.external_api))
        {
            return Err(E::Policy);
        }
    }
    Ok(())
}
