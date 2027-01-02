//! Strict delimited input. Preserve source line numbers and empty cells until
//! a user chooses the columns to analyse. No records are inferred to be headers.
use serde_json::{Value, json};

pub(super) use super::table::{LIMIT, Table};

impl Table {
    pub fn heading(&self, col: usize) -> Option<&str> {
        self.names
            .as_ref()?
            .get(col)
            .map(String::as_str)
            .filter(|s| !s.is_empty())
    }
    pub fn name(&self, col: usize) -> String {
        let ordinal = col + 1;
        self.heading(col).map_or_else(
            || format!("第 {ordinal} 列"),
            |name| format!("第 {ordinal} 列 · {name}"),
        )
    }
    pub fn likely_header(&self) -> bool {
        self.names.is_none()
            && self.rows.len() > 1
            && self.rows[0].iter().zip(&self.rows[1]).any(|(a, b)| {
                !a.is_empty() && a.parse::<f64>().is_err() && b.parse::<f64>().is_ok()
            })
    }
    fn at(&self, row: usize, col: usize) -> String {
        format!("第 {} 行、第 {} 列", self.lines[row], col + 1)
    }
    fn numeric(&self, row: usize, col: usize, plot: bool) -> Result<f64, String> {
        let raw = &self.rows[row][col];
        if raw.is_empty() {
            return Err(format!("{}为空。请补全数据或另选一列。", self.at(row, col)));
        }
        let value = raw.parse::<f64>().map_err(|_| {
            format!(
                "{}不是数值。请核对表头、分隔符和缺失值。",
                self.at(row, col)
            )
        })?;
        let mantissa = raw.split(['e', 'E']).next().unwrap_or_default();
        if !value.is_finite()
            || value.abs() > 1e50
            || (value == 0. && mantissa.bytes().any(|b| matches!(b, b'1'..=b'9')))
            || (plot && value != 0. && value.abs() < 1e-50)
        {
            return Err(format!("{}的数值超出可计算范围。", self.at(row, col)));
        }
        if super::numeric_json::loses_large_digits(raw, value) {
            return Err(format!(
                "{}的数值无法精确表示。请核对精度或排除编号列。",
                self.at(row, col)
            ));
        }
        Ok(value)
    }
    fn numbers(&self, col: usize, plot: bool) -> Result<Vec<f64>, String> {
        (0..self.rows.len())
            .map(|i| self.numeric(i, col, plot))
            .collect()
    }
    fn binary(&self, col: usize, name: &str) -> Result<Vec<u8>, String> {
        (0..self.rows.len())
            .map(|i| {
                let value = self.numeric(i, col, false)?;
                let raw = &self.rows[i][col];
                let mut significant = raw
                    .split(['e', 'E'])
                    .next()
                    .unwrap_or_default()
                    .bytes()
                    .filter(|b| matches!(b, b'1'..=b'9'));
                // A non-binary decimal can round to 1.0 on conversion to a double.
                if value == 0. {
                    Ok(0)
                } else if value == 1.
                    && significant.next() == Some(b'1')
                    && significant.next().is_none()
                {
                    Ok(1)
                } else {
                    Err(format!("{}的{name}只可取 0 或 1。", self.at(i, col)))
                }
            })
            .collect()
    }
}

#[derive(Clone, Copy)]
pub(super) struct Method {
    pub action: &'static str,
    pub roles: &'static [&'static str],
    pub many: Option<&'static str>,
    pub hint: &'static str,
    pub example: &'static str,
}

impl Method {
    pub fn get(action: &str) -> Self {
        let figure = "选择横轴和至少一个数值系列。数值系列中的空单元格、NA 和 null 表示缺失。柱状图和热图可用文字作分类标签。";
        let points = "1,8,4\n2,11,7\n3,9,8\n4,14,11\n5,15,9";
        let (action, roles, many, hint, example): (_, &'static [&'static str], _, _, _) =
            match action {
                "stats.ttest" => (
                    "stats.ttest",
                    &["第一组", "第二组"],
                    None,
                    "选择两个独立样本组，每组至少两个数。按行输入时每行一组。",
                    "8, 11, 12, 15, 16\n10, 14, 17, 19",
                ),
                "stats.anova" => (
                    "stats.anova",
                    &[],
                    Some("独立样本组"),
                    "至少两组，每组至少两个数。按行输入时每行一组。",
                    "9, 12, 11\n14, 11, 15\n16, 18, 15",
                ),
                "stats.regression" => (
                    "stats.regression",
                    &["自变量 X", "因变量 Y"],
                    None,
                    "每行一个观测，选择自变量 X 和因变量 Y。",
                    "1, 2\n2, 4\n3, 7\n4, 8\n5, 11",
                ),
                "r.survival.km" => (
                    "r.survival.km",
                    &["时间", "事件"],
                    None,
                    "每行输入时间和事件。1 代表事件发生，0 代表删失。",
                    "1, 0\n2, 0\n2, 1\n3, 1\n4, 1",
                ),
                "r.survival.logrank" => (
                    "r.survival.logrank",
                    &["时间", "事件", "组别"],
                    None,
                    "每行输入时间、事件和组别。事件与组别都只可取 0 或 1。",
                    "1, 1, 0\n2, 1, 1\n3, 0, 0\n4, 1, 1",
                ),
                "r.survival.cox" => (
                    "r.survival.cox",
                    &["时间", "事件"],
                    Some("协变量"),
                    "每行输入时间、事件和一个或多个协变量。事件只可取 0 或 1。",
                    "1,1,1,0\n1,1,4,1\n2,0,2,0\n3,1,3,1\n3,1,5,1\n5,1,2,0\n6,1,1,1\n7,0,0,1\n8,1,6,0\n9,0,3,0",
                ),
                "line" => ("line", &["横轴 X"], Some("数值系列"), figure, points),
                "scatter" => ("scatter", &["横轴 X"], Some("数值系列"), figure, points),
                "bar" => ("bar", &["分类标签"], Some("数值系列"), figure, points),
                "heatmap" => ("heatmap", &["分类标签"], Some("数值系列"), figure, points),
                _ => (
                    "stats.descriptive",
                    &["观测值"],
                    None,
                    "按列选择一项指标，或合并计算全部观测值。",
                    "19, 21, 22, 22, 23, 25, 29",
                ),
            };
        Self {
            action,
            roles,
            many,
            hint,
            example,
        }
    }
    pub fn grouped(self) -> bool {
        matches!(
            self.action,
            "stats.descriptive" | "stats.ttest" | "stats.anova"
        )
    }
    pub fn plot(self) -> bool {
        matches!(self.action, "line" | "scatter" | "bar" | "heatmap")
    }
    pub fn suggest(self, table: &Table, n: usize) -> Option<usize> {
        let aliases: &[&str] = match self.roles[n] {
            "时间" => &["时间", "生存时间", "time", "times"],
            "事件" => &["事件", "event", "events"],
            "组别" => &["组别", "分组", "group"],
            "自变量 X" => &["x", "自变量"],
            "因变量 Y" => &["y", "因变量"],
            "横轴 X" => &["x", "横轴"],
            "分类标签" => &["标签", "分类", "label", "category"],
            _ => &[],
        };
        if let Some(names) = &table.names
            && !aliases.is_empty()
        {
            let mut found = names
                .iter()
                .enumerate()
                .filter(|(_, name)| aliases.iter().any(|a| a.eq_ignore_ascii_case(name)))
                .map(|(i, _)| i);
            let first = found.next()?;
            return found.next().is_none().then_some(first);
        }
        ((self.roles.len() == table.width || self.many.is_some()) && n < table.width).then_some(n)
    }
}

impl Table {
    pub fn request(
        &self,
        method: Method,
        selection: Option<&[usize]>,
        figure: Value,
    ) -> Result<Value, String> {
        if self.rows.is_empty() {
            return Err("列名下方还没有观测数据。".into());
        }
        if selection.is_some() || self.names.is_some() {
            let expected = self.names.as_ref().unwrap_or(&self.rows[0]).len();
            if let Some(i) = self.rows.iter().position(|r| r.len() != expected) {
                return Err(format!(
                    "第 {} 行的列数不一致，请检查分隔符和空单元格。",
                    self.lines[i]
                ));
            }
        }
        let cols = selection.unwrap_or_default();
        if selection.is_some() {
            let k = method.roles.len();
            if cols.iter().any(|&j| j >= self.width)
                || (if method.many.is_some() {
                    cols.len() <= k
                } else {
                    cols.len() != k
                })
            {
                return Err("请为每个分析变量选择数据列。".into());
            }
            if cols.iter().enumerate().any(|(n, j)| cols[..n].contains(j)) {
                return Err("不同分析变量不能选用同一列。".into());
            }
        } else if !method.grouped() {
            return Err("请按当前方法要求选择数据列。".into());
        }
        let action = method.action;
        if method.grouped() {
            return self.grouped(action, selection);
        }
        if method.plot() {
            return self.figure(action, cols, figure);
        }
        if self.rows.len() > 100_000 && action != "r.survival.logrank" {
            return Err("最多接受 10 万行观测数据。".into());
        }
        if action == "stats.regression" {
            if self.rows.len() < 2 {
                return Err("一元线性回归至少需要两行观测。".into());
            }
            return Ok(
                json!({"action":action,"x":self.numbers(cols[0],false)?,"y":self.numbers(cols[1],false)?}),
            );
        }
        self.survival(action, cols)
    }

    fn grouped(&self, action: &str, selection: Option<&[usize]>) -> Result<Value, String> {
        let groups: Vec<Vec<f64>> = if let Some(cols) = selection {
            cols.iter()
                .map(|&j| self.numbers(j, false))
                .collect::<Result<_, _>>()?
        } else {
            self.rows
                .iter()
                .enumerate()
                .map(|(i, row)| (0..row.len()).map(|j| self.numeric(i, j, false)).collect())
                .collect::<Result<_, _>>()?
        };
        if action == "stats.descriptive" {
            if groups.iter().map(Vec::len).sum::<usize>() > 100_000 {
                return Err("描述性统计最多接受 10 万个观测值。".into());
            }
            return Ok(
                json!({"action":action,"data":groups.into_iter().flatten().collect::<Vec<_>>()}),
            );
        }
        if groups.iter().any(|g| !(2..=100_000).contains(&g.len())) {
            return Err("每组须有 2 至 10 万个观测值。".into());
        }
        if action == "stats.ttest" {
            if groups.len() != 2 {
                return Err("Welch 检验需要两组独立观测。".into());
            }
            return Ok(json!({"action":action,"group1":groups[0],"group2":groups[1]}));
        }
        if !(2..=256).contains(&groups.len()) {
            return Err("方差分析需要 2 至 256 组独立观测。".into());
        }
        Ok(json!({"action":action,"groups":groups}))
    }

    fn survival(&self, action: &str, cols: &[usize]) -> Result<Value, String> {
        let times = self.numbers(cols[0], false)?;
        if let Some(i) = times.iter().position(|&x| x < 0.) {
            return Err(format!("{}的时间不能为负数。", self.at(i, cols[0])));
        }
        let events = self.binary(cols[1], "事件")?;
        if action == "r.survival.logrank" {
            let groups = self.binary(cols[2], "组别")?;
            let mut time = [Vec::new(), Vec::new()];
            let mut event = [Vec::new(), Vec::new()];
            for (i, &group) in groups.iter().enumerate() {
                time[group as usize].push(times[i]);
                event[group as usize].push(events[i]);
            }
            if time.iter().any(|x| x.is_empty() || x.len() > 100_000) {
                return Err("请同时提供组别 0 和 1，每组最多 10 万行。".into());
            }
            return Ok(
                json!({"action":action,"times1":time[0],"events1":event[0],"times2":time[1],"events2":event[1]}),
            );
        }
        if action == "r.survival.cox" {
            let k = cols.len() - 2;
            if times.len() < 2 || !events.contains(&1) {
                return Err("Cox 回归至少需要两行观测，且须有事件发生。".into());
            }
            if k > 24 || k * k * times.len() > 2_000_000 {
                return Err("数据量过大，请减少协变量或观测行数。".into());
            }
            let covariates = cols[2..]
                .iter()
                .map(|&col| self.numbers(col, false))
                .collect::<Result<Vec<_>, _>>()?;
            return Ok(
                json!({"action":action,"times":times,"events":events,"covariates":covariates}),
            );
        }
        Ok(json!({"action":action,"times":times,"events":events}))
    }

    fn figure(&self, action: &str, cols: &[usize], mut params: Value) -> Result<Value, String> {
        let count = cols.len() - 1;
        if self.rows.len() > 10_000
            || count > if action == "heatmap" { 64 } else { 8 }
            || self.rows.len() * count > 20_000
        {
            return Err(
                "图表最多 1 万行、2 万个数据点。热图最多 64 个系列，其他图表最多 8 个。".into(),
            );
        }
        let mut series = Vec::new();
        let mut observed = false;
        for (i, &col) in cols[1..].iter().enumerate() {
            let name = self
                .heading(col)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("系列 {}", i + 1));
            if series.iter().any(|s: &Value| s["name"] == name) {
                return Err("所选系列的列名重复，请先为每个系列设置不同的列名。".into());
            }
            let values = self
                .rows
                .iter()
                .enumerate()
                .map(|(i, row)| {
                    if Self::chart_gap(&row[col]) {
                        Ok(None)
                    } else {
                        self.numeric(i, col, true).map(Some)
                    }
                })
                .collect::<Result<Vec<_>, _>>()?;
            observed |= values.iter().any(Option::is_some);
            series.push(json!({"name":name,"values":values}));
        }
        if !observed {
            return Err("所选系列全部缺失，请至少提供一个观测值。".into());
        }
        params["kind"] = json!(action);
        params["series"] = Value::Array(series);
        if matches!(action, "heatmap" | "bar") {
            let labels = self
                .rows
                .iter()
                .map(|row| &row[cols[0]])
                .collect::<Vec<_>>();
            if let Some(i) = labels.iter().position(|s| s.is_empty()) {
                return Err(format!("{}的分类标签为空。", self.at(i, cols[0])));
            }
            params["labels"] = json!(labels);
        } else {
            let x = self.numbers(cols[0], true)?;
            if action == "line" && x.windows(2).any(|w| w[0] >= w[1]) {
                return Err("折线图的横坐标须严格递增。无序数据可用散点图。".into());
            }
            params["x"] = json!(x);
        }
        Ok(json!({"action":"figure.workflow","params":params}))
    }
}
