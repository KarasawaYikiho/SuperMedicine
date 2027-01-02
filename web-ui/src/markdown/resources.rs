//! No destination from the answer is ever assigned to href. Only a bounded
//! raster data URI with a matching signature can reach an image's src.
pub(super) fn web_address(value: &str) -> bool {
    let Some((scheme, rest)) = value.split_once("://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
        && value.len() <= 4096
        && !host.is_empty()
        && !host.contains('@')
        && !value.chars().any(|c| {
            c.is_control()
                || c.is_whitespace()
                || matches!(c,'<'|'>'|'"'|'\\'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
}

pub(super) fn raster(value: &str) -> bool {
    let Some((header, data)) = value.split_once(',') else {
        return false;
    };
    if header.len() > 24 || data.len() > 350_000 || !data.len().is_multiple_of(4) {
        return false;
    }
    let magic = match header.to_ascii_lowercase().as_str() {
        "data:image/png;base64" => "iVBORw0KGgo",
        "data:image/jpeg;base64" => "/9j/",
        "data:image/gif;base64" => "R0lGOD",
        "data:image/webp;base64" => "UklGR",
        _ => return false,
    };
    let body = data.trim_end_matches('=');
    data.starts_with(magic)
        && data.len() - body.len() <= 2
        && body
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/'))
}
fn attribute<'a>(s: &'a str, name: &str) -> Option<(&'a str, &'a str)> {
    let prefix = s.get(..name.len())?;
    if !prefix.eq_ignore_ascii_case(name) {
        return None;
    }
    let rest = s[name.len()..].strip_prefix('=')?;
    let quote = rest.chars().next()?;
    if !matches!(quote, '\'' | '"') {
        return None;
    }
    rest[1..].split_once(quote)
}
pub(super) fn inline_image(raw: &str) -> Option<(&str, &str)> {
    let text = raw.trim();
    if !text.get(..4)?.eq_ignore_ascii_case("<img") || !text[4..].starts_with(char::is_whitespace) {
        return None;
    }
    let (src, tail) = attribute(text[4..].trim_start(), "src")?;
    let (alt, tail) =
        if tail.starts_with(char::is_whitespace) && !tail.trim_start().starts_with(['/', '>']) {
            attribute(tail.trim_start(), "alt")?
        } else {
            ("", tail)
        };
    if !matches!(tail.trim(), ">" | "/>") || alt.chars().count() > 300 || !raster(src) {
        return None;
    }
    Some((src, alt))
}
