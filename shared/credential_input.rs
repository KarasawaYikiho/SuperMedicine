//! Check the original input before a single-line widget can join pasted lines.
/// Accept one optional line terminator from a pipe or password manager.
pub fn single_line(raw: &str, max: usize) -> Option<&str> {
    let line = raw
        .strip_suffix("\r\n")
        .or_else(|| raw.strip_suffix('\n'))
        .unwrap_or(raw);
    (!line.is_empty() && line.len() <= max && line.bytes().all(|b| b.is_ascii_graphic()))
        .then_some(line)
}

#[cfg(test)]
mod tests {
    use super::single_line;

    #[test]
    fn permits_a_single_line_ending_without_joining_or_trimming_credentials() {
        for value in ["1234", "1234\n", "1234\r\n"] {
            assert_eq!(single_line(value, 4), Some("1234"));
        }
        for value in [
            "",
            "\r\n",
            "\t",
            " 1",
            "1 ",
            "1\n2",
            "1\n\n",
            "12345",
            "1\r",
            "1\u{2028}2",
        ] {
            assert_eq!(single_line(value, 4), None);
        }
    }
}
