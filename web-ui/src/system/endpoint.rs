//! Local preview only. The service independently normalises the submitted URL
//! and binds stored credentials to a provider, protocol and destination.
use std::{
    net::{Ipv4Addr, Ipv6Addr},
    sync::LazyLock,
};

const INVALID: &str = "请检查 BaseURL。请勿在地址中填写密钥、登录信息、查询参数或片段。";
const ROUTES: [&str; 3] = ["/chat/completions", "/messages", "/responses"];
static SECRET: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
    r"(?i)(?:api[_-]?key|access[_-]?(?:key|token)|auth(?:orization)?|refresh[_-]?token|token|secret|password|passwd|pwd|cookie|credential|signature|private[_-]?key)[ :=]+[^ ]|(?:bearer|basic) +[a-z0-9._~+/=-]{10,}|(?:sk-|ghp_|gho_|glpat-|xox[baprs]-|ya29\.)[a-z0-9_.-]{8,}|(?:AKIA|ASIA)[0-9A-Z]{16}|-----BEGIN .*PRIVATE KEY-----|\[redacted\]"
).expect("credential indicators")
});

pub(super) fn sensitive(text: &str) -> bool {
    SECRET.is_match(text)
        || text
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
}

#[derive(Debug, PartialEq)]
pub(super) struct Endpoint {
    pub base: String,
    pub format: &'static str,
    pub route: &'static str,
    pub remote: bool,
}

fn authority(value: &str, scheme: &str) -> Result<(String, bool), &'static str> {
    if value.is_empty() || value.contains(['@', '%']) {
        return Err(INVALID);
    }
    let (host, port, local) = if let Some(address) = value.strip_prefix('[') {
        let (raw, tail) = address.split_once(']').ok_or(INVALID)?;
        let ip = raw.parse::<Ipv6Addr>().map_err(|_| INVALID)?;
        (format!("[{ip}]"), tail, ip.is_loopback())
    } else {
        let end = value.find(':').unwrap_or(value.len());
        let host = value[..end].to_ascii_lowercase();
        let port = &value[end..];
        if host == "localhost" {
            ("127.0.0.1".to_string(), port, true)
        } else if let Ok(ip) = host.parse::<Ipv4Addr>() {
            (ip.to_string(), port, ip.is_loopback())
        } else {
            // Browsers accept abbreviated, octal and integer IPv4 forms. They
            // must not be classified as a separate trusted host in the preview.
            let last = host.trim_end_matches('.').rsplit('.').next().unwrap_or("");
            if !host
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
                || last.bytes().all(|b| b.is_ascii_digit())
                || last
                    .strip_prefix("0x")
                    .is_some_and(|s| s.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                return Err(INVALID);
            }
            (host, port, false)
        }
    };
    let mut result = host;
    if !port.is_empty() {
        let digits = port.strip_prefix(':').ok_or(INVALID)?;
        if !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(INVALID);
        }
        let n = digits.parse::<u16>().map_err(|_| INVALID)?;
        if n == 0 {
            return Err(INVALID);
        }
        if !matches!((scheme, n), ("https", 443) | ("http", 80)) {
            result.push_str(&format!(":{n}"));
        }
    }
    Ok((result, !local))
}

fn validate_path(path: &str) -> Result<(), &'static str> {
    if path.starts_with('/')
        || path.contains("//")
        || path.split('/').any(|s| matches!(s, "." | ".."))
    {
        return Err(INVALID);
    }
    let mut bytes = path.bytes();
    let mut decoded = Vec::new();
    while let Some(b) = bytes.next() {
        if b != b'%' {
            decoded.push(b);
            continue;
        }
        let mut digit = || {
            bytes
                .next()
                .and_then(|b| (b as char).to_digit(16))
                .ok_or(INVALID)
        };
        let byte = ((digit()? << 4) | digit()?) as u8;
        if byte.is_ascii_control() || b"./\\?#%".contains(&byte) {
            return Err(INVALID);
        }
        decoded.push(byte);
    }
    if sensitive(std::str::from_utf8(&decoded).map_err(|_| INVALID)?) {
        return Err(INVALID);
    }
    Ok(())
}

pub(super) fn parse(raw: &str, format: &str) -> Result<Endpoint, &'static str> {
    let (format, route) = match format.trim().to_ascii_lowercase().as_str() {
        "openai" => ("openai", ROUTES[0]),
        "openrouter" => ("openrouter", ROUTES[0]),
        "responses" | "openai_responses" => ("responses", ROUTES[2]),
        "anthropic" => ("anthropic", ROUTES[1]),
        _ => return Err("请填写 openai、openrouter、responses 或 anthropic 接口格式。"),
    };
    if raw.len() > 2048
        || !raw.is_ascii()
        || raw.contains(['\\', '?', '#', '*'])
        || raw.chars().any(char::is_whitespace)
        || sensitive(raw)
    {
        return Err(INVALID);
    }
    let (scheme, rest) = raw.split_once("://").ok_or(INVALID)?;
    let scheme = scheme.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "http" | "https") {
        return Err(INVALID);
    }
    let (authority_text, path) = rest.split_once('/').unwrap_or((rest, ""));
    let (host, remote) = authority(authority_text, &scheme)?;
    if remote && scheme != "https" {
        return Err("远程服务请使用 HTTPS。本机服务可填写 localhost、127.0.0.1 或 [::1]。");
    }
    validate_path(path)?;
    let mut base_path = if path.is_empty() {
        String::new()
    } else {
        format!("/{}", path.trim_end_matches('/'))
    };
    if let Some(suffix) = ROUTES.iter().find(|&&suffix| base_path.ends_with(suffix)) {
        let prefix = &base_path[..base_path.len() - suffix.len()];
        if route != *suffix || ROUTES.iter().any(|s| prefix.ends_with(s)) {
            return Err("地址与接口格式不一致，请核对路径或填写基础地址。");
        }
        base_path.truncate(prefix.len());
    }
    Ok(Endpoint {
        base: format!("{scheme}://{host}{base_path}"),
        format,
        route,
        remote,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_aliases_format_and_custom_proxy_paths_match_native_service() {
        for (s, format, base, route) in [
            (
                "http://LOCALHOST:11434/v1",
                "openai",
                "http://127.0.0.1:11434/v1",
                "/chat/completions",
            ),
            (
                "http://[::1]:1234/proxy/messages/",
                "anthropic",
                "http://[::1]:1234/proxy",
                "/messages",
            ),
            (
                "http://127.8.9.10:80/v1/responses",
                "openai_responses",
                "http://127.8.9.10/v1",
                "/responses",
            ),
        ] {
            let p = parse(s, format).unwrap();
            assert!(!p.remote);
            assert_eq!(p.base, base);
            assert_eq!(p.route, route);
        }
        let remote = parse("https://EXAMPLE.invalid:443/model/v1/", "openrouter").unwrap();
        assert!(remote.remote);
        assert_eq!(remote.base, "https://example.invalid/model/v1");
        assert_eq!(
            parse("https://responses", "openai").unwrap().base,
            "https://responses"
        );
    }
    #[test]
    fn no_credential_or_ambiguous_route_is_repeated_in_endpoint_preview() {
        for raw in [
            "https://u@service.invalid",
            "https://example.invalid/private?token=test",
            "https://example.invalid/token%3Dtest",
            "https://example.invalid/sk-synthetic123",
            "https://example.invalid/%5Bredacted%5D",
            "http://127.1/v1",
            "http://2130706433",
            "http://0x7f000001",
            "http://localhost:0/v1",
            "http://localhost.invalid",
            "https://example.invalid/%2e%2e/x",
            "https://example.invalid/v1//chat/completions",
            "https://example.invalid/responses",
            "https://example.invalid/messages/chat/completions",
            "https://example.invalid/../api",
            "https://example.invalid/%2Fhidden",
        ] {
            assert!(parse(raw, "openai").is_err(), "{raw}")
        }
    }
}
