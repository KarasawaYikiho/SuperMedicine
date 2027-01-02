//! UTF-8 delimited table reader shared with the Web statistics workbench.
pub(super) const LIMIT: usize = 1_500_000;

#[derive(Debug)]
pub(super) struct Table {
    pub names: Option<Vec<String>>,
    pub rows: Vec<Vec<String>>,
    pub lines: Vec<usize>,
    pub width: usize,
    pub separator: &'static str,
}

fn detect(text: &str) -> &'static str {
    let mut quoted = false;
    let mut comma = false;
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            '\n' if !quoted => break,
            ',' if !quoted => comma = true,
            '\t' if !quoted => return "tab",
            _ => {}
        }
    }
    if comma || text.contains('"') {
        ","
    } else {
        "space"
    }
}

impl Table {
    /// Only chart measurements support gaps. Keep axes and statistical
    /// samples on their own required-value validation paths.
    pub(super) fn chart_gap(text: &str) -> bool {
        text.is_empty() || text.eq_ignore_ascii_case("NA") || text.eq_ignore_ascii_case("null")
    }

    pub fn read(source: &str, delimiter: &str, header: bool) -> Result<Self, String> {
        if source.len() > LIMIT {
            return Err("数据超过 1.5 MB，请分批处理。".into());
        }
        let normalized = source
            .trim_start_matches('\u{feff}')
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        let text = normalized.strip_suffix('\n').unwrap_or(&normalized);
        if text.trim().is_empty() {
            return Err("请先输入数据。".into());
        }
        if text.contains('\0') {
            return Err("文件包含无效字符，请另存为 UTF-8 文本。".into());
        }
        let sep = if delimiter == "auto" {
            detect(text)
        } else {
            delimiter
        };
        let mut table = Self {
            rows: Vec::new(),
            lines: Vec::new(),
            names: None,
            width: 0,
            separator: match sep {
                "tab" => "制表符",
                "," => "逗号",
                "space" => "空格",
                _ => return Err("请选择分隔符。".into()),
            },
        };
        if sep == "space" {
            if text.contains('\t') {
                return Err("数据含有制表符，请检查分隔符。".into());
            }
            for (i, line) in text.split('\n').enumerate() {
                let row = if line.trim().is_empty() {
                    vec![String::new()]
                } else {
                    line.split_whitespace().map(str::to_owned).collect()
                };
                table.record(row, i + 1)?;
            }
        } else {
            table.delimited(text, if sep == "tab" { '\t' } else { ',' })?;
        }
        if header {
            table.names = Some(table.rows.remove(0));
            table.lines.remove(0);
        }
        Ok(table)
    }

    fn record(&mut self, row: Vec<String>, line: usize) -> Result<(), String> {
        if self.rows.len() >= 200_001 || row.len() > 100_000 {
            return Err("表格过大，请减少行数或列数。".into());
        }
        self.width = self.width.max(row.len());
        self.rows.push(row);
        self.lines.push(line);
        Ok(())
    }

    fn delimited(&mut self, text: &str, sep: char) -> Result<(), String> {
        let mut chars = text.chars().peekable();
        let mut line = 1;
        let mut start = 1;
        let mut row = Vec::new();
        loop {
            let mut field = String::new();
            while chars.next_if_eq(&' ').is_some() {}
            if chars.next_if_eq(&'"').is_some() {
                loop {
                    match chars.next() {
                        Some('"') if chars.next_if_eq(&'"').is_some() => field.push('"'),
                        Some('"') => break,
                        Some(c) => {
                            if c == '\n' {
                                line += 1;
                            }
                            field.push(c);
                        }
                        None => return Err(format!("第 {start} 行有未闭合的引号，请核对原表。")),
                    }
                }
                while chars.next_if_eq(&' ').is_some() {}
            } else {
                while let Some(c) =
                    chars.next_if(|&ch| ch != sep && !matches!(ch, '\n' | '"' | '\t'))
                {
                    field.push(c);
                }
            }
            row.push(field.trim().to_owned());
            if row.len() > 100_000 {
                return Err("数据列数超过上限。".into());
            }
            match chars.next() {
                Some(c) if c == sep => {}
                Some('\n') => {
                    self.record(std::mem::take(&mut row), start)?;
                    line += 1;
                    start = line;
                }
                None => return self.record(row, start),
                _ => {
                    return Err(format!(
                        "第 {line} 行的引号或分隔符有误。字段中的双引号请写成两个双引号。"
                    ));
                }
            }
        }
    }
}
