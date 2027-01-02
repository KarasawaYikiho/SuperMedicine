//! Model-service addresses shared by the desktop service and browser preview.
//! Parse the submitted spelling before a URL library can discard dot segments,
//! reinterpret a numeric host, or silently change the route.
use std::{
    borrow::Cow,
    net::{Ipv4Addr, Ipv6Addr},
    sync::LazyLock,
};

#[path = "ollama.rs"]
pub(crate) mod ollama;

pub(crate) const INVALID: &str = "请检查 BaseURL。请勿在地址中填写密钥、登录信息、查询参数或片段。";
const OLLAMA: &str = "/api/chat";
const ROUTES: [&str; 3] = ["/chat/completions", "/messages", "/responses"];
static SECRET: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
    r#"(?i)(?:api[_-]?key|access[_-]?(?:key|token)|auth(?:orization)?|refresh[_-]?token|token|secret|password|passwd|pwd|cookie|credential|signature|private[_-]?key)["']?[ :=]+[^ ]|(?:bearer|basic) +[a-z0-9._~+/=-]{10,}|(?:sk-|ghp_|gho_|glpat-|xox[baprs]-|ya29\.)[a-z0-9_.-]{8,}|(?:AKIA|ASIA)[0-9A-Z]{16}|-----BEGIN .*PRIVATE KEY-----|\[redacted\]|https?://[^ /]*@"#
).expect("credential indicators")
});

pub(crate) fn sensitive(text: &str) -> bool {
    text.chars()
        .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        || SECRET.is_match(text)
        || (!text.is_ascii() && SECRET.is_match(&text.replace(char::is_whitespace, " ")))
}

#[derive(Debug, PartialEq)]
pub(crate) struct Endpoint {
    pub base: String,
    pub format: &'static str,
    pub route: &'static str,
    pub remote: bool,
}

impl Endpoint {
    pub(crate) fn contains_key(&self, key: &str) -> bool {
        !key.is_empty()
            && (self.base.contains(key)
                || decode(&self.base).is_none_or(|decoded| decoded.contains(key)))
    }
}

pub(crate) fn protocol(format: &str) -> Result<(&'static str, &'static str), &'static str> {
    match format.trim().to_ascii_lowercase().as_str() {
        "openai" => Ok(("openai", ROUTES[0])),
        "openrouter" => Ok(("openrouter", ROUTES[0])),
        "responses" | "openai_responses" => Ok(("responses", ROUTES[2])),
        "anthropic" => Ok(("anthropic", ROUTES[1])),
        "ollama" => Ok(("ollama", OLLAMA)),
        _ => Err("请填写 openai、openrouter、responses、anthropic 或 ollama 接口格式。"),
    }
}

pub(crate) fn format_label(format: &str) -> &str {
    match format {
        "openai" => "OpenAI",
        "openrouter" => "OpenRouter",
        "responses" => "OpenAI Responses",
        "anthropic" => "Anthropic",
        "ollama" => "Ollama",
        _ => format,
    }
}

/// A loopback daemon can still forward a cloud-tagged model to a remote host.
/// Match only known Ollama tags, never a name containing the word "cloud".
pub(crate) fn ollama_cloud(model: &str) -> bool {
    model
        .trim()
        .rsplit('/')
        .next()
        .and_then(|name| name.rsplit_once(':'))
        .is_some_and(|(_, tag)| {
            let tag = tag.to_ascii_lowercase();
            tag == "cloud" || tag.ends_with("-cloud")
        })
}

fn authority(value: &str, scheme: &str) -> Result<(String, bool), &'static str> {
    if value.is_empty() || value.contains(['@', '%']) {
        return Err(INVALID);
    }
    let (host, port, local) = if let Some(address) = value.strip_prefix('[') {
        let (raw, tail) = address.split_once(']').ok_or(INVALID)?;
        let ip = raw.parse::<Ipv6Addr>().map_err(|_| INVALID)?;
        // WHATWG serializes mapped addresses as hexadecimal, while Display
        // uses dotted decimal. A mapped IPv4 address is never ::1.
        let host = if ip.to_ipv4_mapped().is_some() {
            let parts = ip.segments();
            format!("[::ffff:{:x}:{:x}]", parts[6], parts[7])
        } else {
            format!("[{ip}]")
        };
        (host, tail, ip.is_loopback())
    } else {
        let end = value.find(':').unwrap_or(value.len());
        let host = value[..end].to_ascii_lowercase();
        let port = &value[end..];
        if host == "localhost" {
            ("127.0.0.1".to_string(), port, true)
        } else if let Ok(ip) = host.parse::<Ipv4Addr>() {
            (ip.to_string(), port, ip.is_loopback())
        } else {
            // Reject abbreviated, octal, hexadecimal and integer IPv4 spellings.
            let domain = host.strip_suffix('.').unwrap_or(&host);
            let last = domain.rsplit('.').next().unwrap_or("");
            if domain.split('.').any(str::is_empty)
                || !host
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

// Decode once for inspection only. Keep the original escapes and path case in
// the destination: upstream proxies can distinguish different byte spellings.
fn decode(path: &str) -> Option<Cow<'_, str>> {
    if !path.contains('%') {
        return Some(Cow::Borrowed(path));
    }
    let mut bytes = path.bytes();
    let mut decoded = Vec::with_capacity(path.len());
    while let Some(b) = bytes.next() {
        if b != b'%' {
            decoded.push(b);
            continue;
        }
        let mut digit = || char::from(bytes.next()?).to_digit(16);
        let byte = ((digit()? << 4) | digit()?) as u8;
        if byte.is_ascii_control() || b"./\\?#%".contains(&byte) {
            return None;
        }
        decoded.push(byte);
    }
    Some(Cow::Owned(String::from_utf8(decoded).ok()?))
}

fn proxy_path(path: &str, route: &str) -> Result<String, &'static str> {
    if path.starts_with('/')
        || path.contains("//")
        || path.split('/').any(|s| matches!(s, "." | ".."))
    {
        return Err(INVALID);
    }
    let mut base = String::with_capacity(path.len() + 1);
    if !path.is_empty() {
        base.push('/');
    }
    for byte in path.trim_end_matches('/').bytes() {
        // Match the URL path percent-encode set without rewriting escapes.
        if b"\"<>^`{}".contains(&byte) {
            base.push_str(&format!("%{byte:02X}"));
        } else {
            base.push(char::from(byte));
        }
    }
    let decoded = decode(&base).ok_or(INVALID)?;
    if sensitive(&decoded) || decoded.contains("***") {
        return Err(INVALID);
    }
    // For other protocols /api/chat can be part of an existing proxy prefix.
    // Never reinterpret that stored URL or change where a bound key is sent.
    let native = route == OLLAMA;
    let api = native && decoded.ends_with("/api");
    let suffix = if api {
        Some("/api")
    } else if native && decoded.ends_with(OLLAMA) {
        Some(OLLAMA)
    } else {
        ROUTES.iter().copied().find(|&s| decoded.ends_with(s))
    };
    if let Some(suffix) = suffix {
        let prefix = &decoded[..decoded.len() - suffix.len()];
        if (!api && suffix != route)
            || !base.ends_with(suffix)
            || ROUTES.iter().any(|s| prefix.ends_with(s))
            || (native && (prefix.ends_with("/api") || prefix.ends_with(OLLAMA)))
        {
            return Err("地址与接口格式不一致，请核对路径或填写基础地址。");
        }
        base.truncate(base.len() - suffix.len());
    }
    Ok(base)
}

pub(crate) fn parse(raw: &str, format: &str) -> Result<Endpoint, &'static str> {
    let (format, route) = protocol(format)?;
    if raw.len() > 2048
        || !raw.is_ascii()
        || raw.contains(['\\', '?', '#'])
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
    if format == "ollama" && remote {
        return Err("Ollama 原生接口仅支持本机回环地址。远程服务请使用可确认授权的兼容接口。");
    }
    if remote && scheme != "https" {
        return Err("远程服务请使用 HTTPS。本机服务可填写 localhost、127.0.0.1 或 [::1]。");
    }
    let path = proxy_path(path, route)?;
    let base = format!("{scheme}://{host}{path}");
    if base.len() > 2048 || sensitive(&base) {
        return Err(INVALID);
    }
    Ok(Endpoint {
        base,
        format,
        route,
        remote,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ollama_requires_a_local_host_and_preserves_proxy_prefixes() {
        for host in [
            "http://127.0.0.1:11434",
            "http://[::1]:8123",
            "https://127.10.1.2",
        ] {
            for prefix in ["", "/proxy/a%20b"] {
                let base = format!("{host}{prefix}");
                for suffix in ["", "/", "/api", "/api/", "/api/chat", "/api/chat/"] {
                    let endpoint = parse(&format!("{base}{suffix}"), "Ollama").unwrap();
                    assert_eq!(endpoint.base, base);
                    assert_eq!(endpoint.route, "/api/chat");
                    assert!(!endpoint.remote);
                }
            }
        }
        for raw in [
            "https://example.invalid/api/chat",
            "https://localhost.invalid",
            "https://[::ffff:127.0.0.1]",
            "http://192.168.1.20",
            "http://localhost/api/chat/api",
            "http://localhost/api/api/chat",
            "http://localhost/%61pi",
            "http://localhost/api/%63hat",
            "http://localhost/messages/api",
            "http://localhost/chat/completions",
        ] {
            assert!(parse(raw, "ollama").is_err(), "{raw}");
        }
        for model in ["local:cloud", "namespace/model:7b-cloud", "m:120B-CLOUD"] {
            assert!(ollama_cloud(model));
        }
        for model in [
            "cloud",
            "local-cloud",
            "cloud-team/model:latest",
            "registry:5000/test-cloud:q4",
            "m:cloud-local",
            "m:cloudy",
        ] {
            assert!(!ollama_cloud(model));
        }
        let compatible = parse("http://localhost:11434/v1", "openai").unwrap();
        assert_eq!(compatible.base, "http://127.0.0.1:11434/v1");
        assert_eq!(compatible.route, "/chat/completions");
        for format in ["openai", "openrouter", "responses", "anthropic"] {
            let base = "http://127.0.0.1:11434/api/chat";
            let prior = parse(base, format).unwrap();
            assert_eq!(prior.base, base);
            assert_eq!(
                parse(&format!("{base}{}", prior.route), format).unwrap(),
                prior
            );
        }
    }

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

    #[test]
    fn proxy_identity_is_stable_across_preview_storage_and_transport() {
        for (raw, format, expected, remote) in [
            (
                "https://gateway.invalid/models/*/v1/",
                "openai",
                "https://gateway.invalid/models/*/v1",
                true,
            ),
            (
                "HTTP://LOCALHOST:00080/",
                "OPENAI",
                "http://127.0.0.1",
                false,
            ),
            (
                "http://127.255.0.17:8080/reverse/a%20b/API/",
                "openrouter",
                "http://127.255.0.17:8080/reverse/a%20b/API",
                false,
            ),
            (
                "http://[0:0:0:0:0:0:0:1]:9999/api/messages",
                "anthropic",
                "http://[::1]:9999/api",
                false,
            ),
            (
                "https://[2001:0db8::1]:443/tenant/%E4%B8%AD/v1",
                "responses",
                "https://[2001:db8::1]/tenant/%E4%B8%AD/v1",
                true,
            ),
            (
                "https://[::ffff:127.0.0.1]:9000/api",
                "openai",
                "https://[::ffff:7f00:1]:9000/api",
                true,
            ),
            (
                "https://api.EXAMPLE.invalid:443/a%2Bb/tenant@id/oid=a;b/v1/",
                "openai",
                "https://api.example.invalid/a%2Bb/tenant@id/oid=a;b/v1",
                true,
            ),
            (
                "https://example.invalid/{item}/chat/completions",
                "openai",
                "https://example.invalid/%7Bitem%7D",
                true,
            ),
            (
                "https://gateway.invalid/tenant:%41/service+v1/responses/",
                "openai_responses",
                "https://gateway.invalid/tenant:%41/service+v1",
                true,
            ),
        ] {
            let parsed = parse(raw, format).unwrap();
            assert_eq!(parsed.base, expected);
            assert_eq!(parsed.remote, remote);
            assert_eq!(parse(&parsed.base, parsed.format).unwrap(), parsed);
            assert_eq!(
                parse(&format!("{}{}", parsed.base, parsed.route), parsed.format).unwrap(),
                parsed
            );
        }
    }

    #[test]
    fn rejects_non_loopback_http_and_unstable_authorities() {
        for authority in [
            "localhost.",
            "localhost.invalid",
            "localhost:0",
            "localhost:",
            "0.0.0.0",
            "192.168.0.1",
            "128.0.0.1",
            "[::]",
            "[::2]",
            "[::ffff:127.0.0.1]",
            "[::ffff:7f00:1]",
        ] {
            assert!(parse(&format!("http://{authority}/v1"), "openai").is_err());
        }
        for authority in [
            "",
            ":80",
            "[::1]x",
            "127.00.0.1",
            "127.1",
            "127.0.0.1.",
            "2130706433",
            "0x7f000001",
            "0177.0.0.1",
            "127%2e0%2e0%2e1",
            "bad..invalid",
            "user@host",
            "[::1]:+80",
            "example.invalid:65536",
            "example.invalid:",
        ] {
            assert!(parse(&format!("https://{authority}/v1"), "openai").is_err());
        }
    }

    #[test]
    fn decoded_secrets_controls_and_hidden_routes_are_not_destinations() {
        for path in [
            "../v1",
            "v1//api",
            "v1/%",
            "v1/%gg",
            "v1/%FF",
            "%0a",
            "a%2fb",
            "a%5cb",
            "%2A%2A%2A",
            "%252F",
            "%23",
            "%3f",
            "%2E",
            "%E2%80%AE",
            "%E2%81%A9",
            "token%22%3A%22dummy",
            "api_key%3Ddummy",
            "%5Bredacted%5D",
            "%72esponses",
            "chat/%63ompletions",
            "%6dessages/chat/completions",
            "messages/chat/completions",
        ] {
            let raw = format!("https://example.invalid/{path}");
            assert!(parse(&raw, "openai").is_err(), "{path}");
        }
        assert!(parse(" https://example.invalid/", "openai").is_err());
        assert!(parse("https://example.invalid/\t", "openai").is_err());
        let dest = parse("https://example.invalid/synth%65tic/v1", "openai").unwrap();
        assert!(dest.contains_key("synthetic"));
        assert!(!dest.contains_key(""));
        assert!(!dest.contains_key("different"));
        assert!(parse("https://*.example.invalid", "openai").is_err());
        assert!(parse("https://example.invalid/****************", "openai").is_err());
    }
}
