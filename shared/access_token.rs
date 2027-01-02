//! RFC 6750 b64token syntax shared by the HTTP service and the Rust renderer.
pub const MIN_TOKEN: usize = 32;
pub const MAX_TOKEN: usize = 512;

pub fn valid(token: &[u8]) -> bool {
    if !(MIN_TOKEN..=MAX_TOKEN).contains(&token.len()) {
        return false;
    }
    let n = token.iter().position(|&b| b == b'=').unwrap_or(token.len());
    n >= MIN_TOKEN
        && token[..n]
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || b"-._~+/".contains(&b))
        && token[n..].iter().all(|&b| b == b'=')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padding_counts_against_the_limit_but_not_the_minimum() {
        assert!(valid(&[b'a'; MIN_TOKEN]));
        assert!(valid(&[b'z'; MAX_TOKEN]));
        assert!(valid(format!("{}-._~+/==", "0".repeat(26)).as_bytes()));
        assert!(!valid(format!("{}=", "0".repeat(31)).as_bytes()));
        assert!(!valid(format!("{}=", "0".repeat(MAX_TOKEN)).as_bytes()));
        for part in [" ", "\r", "\n", "\t", "=", "汉", ":"] {
            assert!(!valid(format!("{}{part}b", "a".repeat(32)).as_bytes()));
        }
    }
}
