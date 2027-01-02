//! Only terminal displays need escaping. Files and pipes keep their exact bytes.
use std::io::{self, IsTerminal, Write};
use supermedicine::terminal::printable;

pub(super) fn stdout() -> impl Write {
    let out = io::stdout().lock();
    Console {
        interactive: out.is_terminal(),
        out,
    }
}

// This sink receives complete UTF-8 fragments from serde_json and from our
// text formatters. JSON escapes keep every displayed JSON document parseable.
struct Console<W> {
    out: W,
    interactive: bool,
}

impl<W: Write> Write for Console<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if !self.interactive {
            return self.out.write(bytes);
        }
        let text =
            std::str::from_utf8(bytes).map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
        let mut start = 0;
        for (at, c) in text.char_indices() {
            if printable(c)
                || matches!(c, '\n' | '\t')
                || (c == '\r' && text[at..].starts_with("\r\n"))
            {
                continue;
            }
            self.out.write_all(&bytes[start..at])?;
            write!(self.out, "\\u{:04x}", c as u32)?;
            start = at + c.len_utf8();
        }
        self.out.write_all(&bytes[start..])?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn terminal_json_and_streamed_rows_round_trip_without_raw_controls() {
        let value = json!({"a\u{2066}": ["甲\u{202e}乙", "a\u{85}b\u{200f}c", "👩‍🔬\u{1b}\n"]});
        for interactive in [false, true] {
            let mut sink = Console {
                out: Vec::new(),
                interactive,
            };
            serde_json::to_writer_pretty(&mut sink, &value).unwrap();
            let text = String::from_utf8(std::mem::take(&mut sink.out)).unwrap();
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&text).unwrap(),
                value
            );
            if interactive {
                assert!(text.chars().all(|c| printable(c) || c == '\n'));
                assert!(text.contains("甲\\u202e乙"));
                assert!(text.contains("👩‍🔬"));
            } else {
                assert_eq!(text, serde_json::to_string_pretty(&value).unwrap());
            }
            writeln!(sink, "{value}").unwrap();
            let row = String::from_utf8(sink.out).unwrap();
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&row).unwrap(),
                value
            );
            assert_eq!(row.contains('\u{2066}'), !interactive);
        }
    }

    #[test]
    fn plain_text_keeps_intentional_layout_without_replaying_cursor_controls() {
        let text = "标题\r\n内容\t甲\u{1b}\r乙\u{061c}\n";
        let mut sink = Console {
            out: Vec::new(),
            interactive: true,
        };
        sink.write_all(text.as_bytes()).unwrap();
        assert_eq!(
            String::from_utf8(sink.out).unwrap(),
            "标题\r\n内容\t甲\\u001b\\u000d乙\\u061c\n"
        );
        let mut pipe = Console {
            out: Vec::new(),
            interactive: false,
        };
        pipe.write_all(text.as_bytes()).unwrap();
        assert_eq!(pipe.out, text.as_bytes());
    }
}
