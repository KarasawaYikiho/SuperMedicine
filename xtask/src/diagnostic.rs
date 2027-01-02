//! Only xtask's own diagnostics pass through here. Keep command results,
//! child process output and machine-readable protocols unchanged.
use regex::Regex;
use std::{fmt::Display, io::Write, sync::LazyLock};

pub(crate) fn error(event: &'static str, detail: impl Display) {
    let _ = write_error(&mut std::io::stderr().lock(), event, &detail.to_string());
}

fn write_error(out: &mut impl Write, event: &'static str, detail: &str) -> std::io::Result<()> {
    // Keep repository-relative locations. Omit an entire affected line so a
    // path containing spaces or an escaped JSON value cannot be cut in half.
    static PRIVATE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?ix)
            [a-z]:[\\/]|\\\\[^\s\\]+\\|(?:^|[\s"'=:(])(?:/[^/\s]|~[/\\])
            |(?:https?|file|ftp)://
            |(?:authorization|api[_\x20-]?key|password|token|secret|cookie)["']?\s*[:=]
            |(?:sk-|github_pat_|ghp_|glpat-)[a-z0-9_-]{8,}
        "#,
        )
        .expect("constant diagnostic pattern")
    });
    let mut wrote = false;
    for raw in detail
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        let text = if PRIVATE.is_match(raw) {
            "Private diagnostic details omitted."
        } else if raw.chars().any(|c| {
            (c.is_control() && c != '\t')
                || matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        }) {
            "Invalid control characters in diagnostic."
        } else {
            raw
        };
        writeln!(out, "[ERROR]{event}: {text}")?;
        wrote = true;
    }
    if !wrote {
        writeln!(out, "[ERROR]{event}: No diagnostic details available.")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(detail: &str) -> String {
        let mut out = Vec::new();
        write_error(&mut out, "XTASK_FAILED", detail).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn each_issue_keeps_the_real_level_and_event() {
        let text = render("docs/index.md: missing link\r\n\n[INFO]FAKE: ok\n中文诊断\n");
        assert_eq!(
            text,
            concat!(
                "[ERROR]XTASK_FAILED: docs/index.md: missing link\n",
                "[ERROR]XTASK_FAILED: [INFO]FAKE: ok\n",
                "[ERROR]XTASK_FAILED: 中文诊断\n",
            )
        );
        for separator in ['\r', '\u{1b}', '\u{85}', '\u{2028}', '\u{2029}', '\u{202e}'] {
            let unsafe_text = format!("one{separator}[INFO]FAKE: ok");
            let text = render(&unsafe_text);
            assert!(!text.contains("FAKE"));
            assert_eq!(text.lines().count(), 1);
        }
        assert_eq!(render(" \n").lines().count(), 1);
    }

    #[test]
    fn private_data_is_not_replayed_in_error_records() {
        for private in [
            r"C:\Users\private name\repo",
            r"\\server\private name\repo",
            r#"{"error":"C:\\private name\\repo"}"#,
            "inspect '/home/private name/demo'",
            "https://example.invalid/?key=private",
            "Authorization: Bearer private",
        ] {
            let output = render(&format!("{private}\nREADME.md: missing heading"));
            assert!(!output.contains("private"));
            assert!(output.contains("README.md: missing heading"));
        }
        let dir = tempfile::tempdir().unwrap();
        let err = crate::dispatch(
            dir.path(),
            &[
                "browser".into(),
                "--bin".into(),
                "private-folder/missing.exe".into(),
            ],
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("--bin"));
        assert!(!err.contains("private-folder"));
        assert!(!err.contains(&dir.path().display().to_string()));
    }
}
