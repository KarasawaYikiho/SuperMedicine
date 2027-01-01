//! Matrix inputs are row-major. Retain original 1-based row numbers through
//! complete-case filtering so time gaps and cluster assignments remain visible.
use super::moments::{Moments, correlation, sum};
use super::{BAD, Deserialize, Error, Result, Value, cluster, json, umap};
use nalgebra::{DMatrix, SymmetricEigen};
use statrs::distribution::{ChiSquared, ContinuousCDF};
use std::collections::{BTreeMap, BTreeSet};

const SHAPE: Error =
    Error::Invalid("请核对列名、行宽和样本量。上限为 64 列、100000 行、250000 个单元格。");
const MISSING: Error =
    Error::Invalid("请明确缺失值处理方式。整列缺失、分类值和二元结局无法用均值填补。");
pub(super) const UNDEFINED: Error =
    Error::Invalid("统计量无法估计，请检查常数列、重复观测、分离或数值范围。");

#[derive(Deserialize, Default, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Missing {
    #[default]
    Error,
    Drop,
    Mean,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    columns: Vec<String>,
    rows: Vec<Vec<Value>>,
    #[serde(default)]
    missing: Missing,
    components: Option<usize>,
    clusters: Option<usize>,
    seed: Option<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Missing,
    Descriptive,
    Scale,
    Correlation,
    Hierarchy,
    Logistic,
    Time,
    Chi,
    Pca(usize),
    Umap(umap::Options),
    KMeans(usize, u64),
}

pub(super) struct Plan {
    input: Input,
    // Zero based in memory, one based on output.
    retained: Vec<usize>,
    counts: Vec<usize>,
    op: Operation,
}

struct Numeric {
    cols: Vec<Vec<f64>>,
    // Each absolute observation is cols[j][i] + translations[j]. Keep the
    // terms separate until reporting a location in the original units.
    translations: Vec<f64>,
}

fn text(s: &str) -> bool {
    !s.is_empty() && s.trim() == s && s.len() <= 256 && !s.chars().any(char::is_control)
}
fn number(v: &Value) -> bool {
    v.as_f64()
        .is_some_and(|x| x == 0. || (1e-50..=1e50).contains(&x.abs()))
}

impl Plan {
    pub fn parse(id: &str, mut params: Value) -> Result<Self> {
        let projection = if id == "data.umap" {
            Some(umap::Options::take(&mut params)?)
        } else {
            None
        };
        for key in ["components", "clusters", "seed"] {
            if let Some(arg) = params.get(key)
                && (arg.is_null()
                    || (key == "components" && id != "data.pca")
                    || (key != "components" && id != "data.kmeans"))
            {
                return Err(BAD);
            }
        }
        let input: Input = serde_json::from_value(params).map_err(|_| BAD)?;
        let (n, p) = (input.rows.len(), input.columns.len());
        if !(1..=64).contains(&p)
            || !(1..=100_000).contains(&n)
            || n * p > 250_000
            || input.columns.iter().any(|s| !text(s))
            || input.columns.iter().collect::<BTreeSet<_>>().len() != p
        {
            return Err(SHAPE);
        }
        let op = match id {
            "data.missing" if input.missing == Missing::Error => Operation::Missing,
            "data.descriptive" => Operation::Descriptive,
            "data.scale" => Operation::Scale,
            "data.correlation" if p >= 2 => Operation::Correlation,
            "data.hierarchical-clustering" if p >= 2 => Operation::Hierarchy,
            "data.logistic-regression" if p == 2 => Operation::Logistic,
            "data.time-series" if p == 1 => Operation::Time,
            "data.chi-square" if p == 2 && input.missing != Missing::Mean => Operation::Chi,
            "data.pca" if p >= 2 => Operation::Pca(input.components.unwrap_or(p)),
            "data.umap" => Operation::Umap(projection.ok_or(BAD)?),
            "data.kmeans" if p >= 2 => {
                Operation::KMeans(input.clusters.unwrap_or(2), input.seed.unwrap_or(42))
            }
            _ => return Err(SHAPE),
        };
        let mut counts = vec![0usize; p];
        let mut retained = Vec::with_capacity(n);
        let mut labels = [BTreeSet::new(), BTreeSet::new()];
        let mut binary = [false; 2];
        for (index, row) in input.rows.iter().enumerate() {
            if row.len() != p {
                return Err(SHAPE);
            }
            let mut incomplete = false;
            for (j, v) in row.iter().enumerate() {
                if v.is_null() {
                    incomplete = true;
                    counts[j] += 1;
                    if op == Operation::Logistic && j == 1 && input.missing == Missing::Mean {
                        return Err(MISSING);
                    }
                    continue;
                }
                if !number(v)
                    && !(matches!(op, Operation::Missing | Operation::Chi)
                        && v.as_str().is_some_and(text))
                {
                    return Err(BAD);
                }
                if op == Operation::Logistic && j == 1 && !matches!(v.as_f64(), Some(0.0 | 1.0)) {
                    return Err(Error::Invalid("逻辑回归的第二列须为二元结局 0 或 1。"));
                }
            }
            if incomplete && op != Operation::Missing {
                match input.missing {
                    Missing::Error => return Err(MISSING),
                    Missing::Drop => continue,
                    Missing::Mean => (),
                }
            }
            if op == Operation::Chi {
                for j in 0..2 {
                    labels[j].insert(category(&row[j])?);
                    if labels[j].len() > 256 {
                        return Err(Error::Invalid("卡方检验每列最多支持 256 个类别。"));
                    }
                }
            }
            if op == Operation::Logistic {
                binary[usize::from(row[1].as_f64() == Some(1.))] = true;
            }
            retained.push(index);
        }
        let size = retained.len();
        if op != Operation::Missing && (size == 0 || counts.contains(&n)) {
            return Err(MISSING);
        }
        match op {
            Operation::Umap(options) => {
                options.validate(size, p)?;
                // Mean imputation cannot introduce variation into a constant
                // column. This input check does not construct a neighbour graph.
                let varied = (0..p).any(|j| {
                    let mut values = retained.iter().filter_map(|&i| input.rows[i][j].as_f64());
                    let Some(first) = values.next() else {
                        return false;
                    };
                    values.any(|v| v != first)
                });
                if !varied {
                    return Err(UNDEFINED);
                }
            }
            Operation::Pca(c) if c == 0 || c > p || size < 2 => return Err(SHAPE),
            Operation::KMeans(k, seed)
                if !(2..=size.min(256)).contains(&k)
                    || seed > 9_007_199_254_740_991
                    || (size * p) as u64 * k as u64 > 2_000_000 =>
            {
                return Err(Error::Invalid(
                    "请核对簇数和种子。簇数上限 256，行数、列数与簇数的乘积不得超过 200 万。",
                ));
            }
            Operation::Logistic if !binary.iter().all(|&x| x) => return Err(UNDEFINED),
            Operation::Correlation | Operation::Hierarchy if size < 2 => return Err(SHAPE),
            Operation::Chi if labels.iter().any(|s| s.len() < 2) => return Err(UNDEFINED),
            _ => (),
        }
        Ok(Self {
            input,
            retained,
            counts,
            op,
        })
    }

    fn columns(&self) -> Result<Numeric> {
        let mut translations = vec![0.; self.input.columns.len()];
        let cols = (0..self.input.columns.len())
            .map(|j| {
                let mut mean = 0.;
                if self.counts[j] > 0 && self.input.missing == Missing::Mean {
                    let observed: Vec<_> = self
                        .input
                        .rows
                        .iter()
                        .filter_map(|r| r[j].as_f64())
                        .collect();
                    (translations[j], mean) = Moments::new(&observed).translated_mean();
                }
                self.retained
                    .iter()
                    .map(|&i| match self.input.rows[i][j].as_f64() {
                        Some(x) => Ok(x - translations[j]),
                        None if self.input.missing == Missing::Mean => Ok(mean),
                        _ => Err(MISSING),
                    })
                    .collect()
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Numeric { cols, translations })
    }

    pub fn execute(self) -> Result<Value> {
        let n = self.input.rows.len();
        let missing:Vec<_>=self.counts.iter().enumerate().map(|(j,&count)|json!({
            "column":self.input.columns[j],"missing":count,"missing_rate":count as f64/n as f64
        })).collect();
        let mut out = match self.op {
            Operation::Missing => json!({}),
            Operation::Chi => chi_square(&self.input.rows, &self.retained)?,
            _ => self.analyze(&self.columns()?)?,
        };
        let policy = match (self.op, self.input.missing) {
            (Operation::Missing, _) => "audit",
            (_, Missing::Error) => "error",
            (_, Missing::Drop) => "drop",
            (_, Missing::Mean) => "mean",
        };
        out["n_original"] = json!(n);
        out["n"] = json!(self.retained.len());
        out["source_rows"] = json!(self.retained.iter().map(|i| i + 1).collect::<Vec<_>>());
        out["columns"] = json!(self.input.columns);
        out["missing_policy"] = json!(policy);
        out["missing"] = json!(missing);
        Ok(json!({"output":out,"backend":"rust","requires_human_review":true}))
    }

    fn analyze(&self, Numeric { cols, translations }: &Numeric) -> Result<Value> {
        let stats: Vec<_> = cols.iter().map(|x| Moments::new(x)).collect();
        match self.op {
            Operation::Descriptive | Operation::Scale => {
                let mut series = Vec::new();
                for (j, (x, s)) in cols.iter().zip(&stats).enumerate() {
                    let name = &self.input.columns[j];
                    let mut sorted = x.clone();
                    sorted.sort_by(f64::total_cmp);
                    let n = x.len();
                    let (lo, hi) = (sorted[0], sorted[n - 1]);
                    if self.op == Operation::Descriptive {
                        let t = translations[j];
                        let (mean, correction) = s.location(t);
                        let median = (sorted[(n - 1) / 2] + sorted[n / 2]) / 2. + t;
                        series.push(
                            json!({"column":name,"count":n,"min":lo+t,"max":hi+t,"mean":mean,
                            "mean_correction":correction,"std":(n>1).then(|| s.sd()),"median":median}),
                        );
                    } else {
                        let constant = lo == hi;
                        let z: Vec<_> = x
                            .iter()
                            .map(|v| if constant { 0. } else { s.center(*v) / s.sd() })
                            .collect();
                        let scaled: Vec<_> = x
                            .iter()
                            .map(|v| if constant { 0. } else { (v - lo) / (hi - lo) })
                            .collect();
                        if z.iter().any(|v| !v.is_finite()) {
                            return Err(UNDEFINED);
                        }
                        series.push(
                            json!({"column":name,"constant":constant,"z_score":z,"min_max":scaled}),
                        );
                    }
                }
                Ok(json!({"series":series}))
            }
            Operation::Correlation | Operation::Hierarchy => {
                let p = cols.len();
                let mut distances = vec![vec![0.; p]; p];
                let mut pairs = Vec::new();
                let ranks: Vec<_> = cols.iter().map(|x| rank(x)).collect();
                for i in 0..p {
                    for j in (i + 1)..p {
                        let r = correlation(&cols[i], &cols[j]).ok_or(UNDEFINED)?;
                        let rho = correlation(&ranks[i], &ranks[j]).ok_or(UNDEFINED)?;
                        distances[i][j] = 1. - r.abs();
                        distances[j][i] = distances[i][j];
                        pairs.push(json!({"left":self.input.columns[i],"right":self.input.columns[j],"pearson":r,"spearman":rho}));
                    }
                }
                if self.op == Operation::Hierarchy {
                    return cluster::hierarchy(distances);
                }
                Ok(json!({"pairs":pairs}))
            }
            Operation::Pca(c) => pca(cols, &stats, translations, c),
            Operation::Umap(options) => options.project(cols),
            Operation::KMeans(k, seed) => cluster::kmeans(cols, translations, k, seed),
            Operation::Time => {
                let mut left = Vec::new();
                let mut right = Vec::new();
                for (i, w) in self.retained.windows(2).enumerate() {
                    if w[1] == w[0] + 1 {
                        left.push(cols[0][i]);
                        right.push(cols[0][i + 1]);
                    }
                }
                let difference = (!left.is_empty())
                    .then(|| sum(left.iter().zip(&right).map(|(a, b)| b - a)) / left.len() as f64);
                let (mean, correction) = stats[0].location(translations[0]);
                Ok(
                    json!({"mean":mean,"mean_correction":correction,"adjacent_pairs":left.len(),"first_difference_mean":difference,
                    "lag1_autocorrelation":correlation(&left,&right)}),
                )
            }
            Operation::Logistic => logistic(&cols[0], &cols[1], &stats[0], translations[0]),
            _ => Err(Error::Internal),
        }
    }
}

fn rank(x: &[f64]) -> Vec<f64> {
    let mut order: Vec<_> = (0..x.len()).collect();
    order.sort_by(|&a, &b| x[a].total_cmp(&x[b]));
    let mut result = vec![0.; x.len()];
    let mut start = 0;
    for tied in order.chunk_by(|&a, &b| x[a] == x[b]) {
        let rank = (2 * start + tied.len() + 1) as f64 / 2.;
        for &i in tied {
            result[i] = rank;
        }
        start += tied.len();
    }
    result
}
fn pca(cols: &[Vec<f64>], stats: &[Moments], translations: &[f64], count: usize) -> Result<Value> {
    let (n, p) = (cols[0].len(), cols.len());
    let centered = DMatrix::from_fn(n, p, |i, j| stats[j].center(cols[j][i]));
    let covariance = centered.transpose() * &centered / (n - 1) as f64;
    let total = covariance.trace();
    if !total.is_finite() || total <= 0. {
        return Err(UNDEFINED);
    }
    let eigen = SymmetricEigen::try_new(covariance, f64::EPSILON, 10_000).ok_or(UNDEFINED)?;
    if eigen
        .eigenvalues
        .iter()
        .any(|v| !v.is_finite() || *v < -1e-10 * total)
        || eigen.eigenvectors.iter().any(|v| !v.is_finite())
    {
        return Err(UNDEFINED);
    }
    let mut order: Vec<_> = (0..p).collect();
    order.sort_by(|&a, &b| eigen.eigenvalues[b].total_cmp(&eigen.eigenvalues[a]));
    let mut values = Vec::new();
    let mut loadings = Vec::new();
    let mut scores = vec![Vec::with_capacity(count); n];
    for &j in order.iter().take(count) {
        let mut direction = eigen.eigenvectors.column(j).into_owned();
        let pivot = direction.iamax();
        if direction[pivot] < 0. {
            direction *= -1.;
        }
        let component = &centered * &direction;
        if component.iter().any(|v| !v.is_finite()) {
            return Err(UNDEFINED);
        }
        for (row, &value) in scores.iter_mut().zip(component.iter()) {
            row.push(value);
        }
        loadings.push(direction.as_slice().to_vec());
        values.push(eigen.eigenvalues[j].max(0.));
    }
    let ratios: Vec<_> = values.iter().map(|x| x / total).collect();
    let (centers, corrections): (Vec<_>, Vec<_>) = stats
        .iter()
        .zip(translations)
        .map(|(s, &t)| s.location(t))
        .unzip();
    Ok(
        json!({"centers":centers,"center_corrections":corrections,"components":count,
        "method":"sample_covariance","loadings":loadings,"scores":scores,
        "explained_variance":values,"explained_variance_ratio":ratios}),
    )
}

fn logistic(x: &[f64], y: &[f64], s: &Moments, translation: f64) -> Result<Value> {
    if s.ss <= 0. {
        return Err(UNDEFINED);
    }
    let mut ranges = [(f64::INFINITY, f64::NEG_INFINITY); 2];
    for (&xi, &yi) in x.iter().zip(y) {
        let t = &mut ranges[yi as usize];
        t.0 = t.0.min(xi);
        t.1 = t.1.max(xi);
    }
    if ranges[0].1 <= ranges[1].0 || ranges[1].1 <= ranges[0].0 {
        return Err(UNDEFINED);
    }
    let z: Vec<_> = x.iter().map(|v| s.center(*v) / s.sd()).collect();
    let (mut a, mut b) = (0_f64, 0_f64);
    for iteration in 1..=50 {
        let (mut g0, mut g1, mut h00, mut h01, mut h11) = (0., 0., 0., 0., 0.);
        for (&v, &target) in z.iter().zip(y) {
            let score = a + b * v;
            let e = (-score.abs()).exp();
            let prob = if score >= 0. { 1. } else { e } / (1. + e);
            let weight = e / (1. + e).powi(2);
            g0 += target - prob;
            g1 += (target - prob) * v;
            h00 += weight;
            h01 += weight * v;
            h11 += weight * v * v;
        }
        let det = h00 * h11 - h01 * h01;
        if det <= 1e-14 || !det.is_finite() {
            break;
        }
        let da = (h11 * g0 - h01 * g1) / det;
        let db = (h00 * g1 - h01 * g0) / det;
        a += da;
        b += db;
        if da.abs().max(db.abs()) < 1e-8 {
            let coefficient = b / s.sd();
            let (center, correction) = s.location(translation);
            let intercept = (-coefficient).mul_add(center, a - coefficient * correction);
            if !coefficient.is_finite() || !intercept.is_finite() {
                break;
            }
            return Ok(
                json!({"intercept":intercept,"coefficient":coefficient,"converged":true,"iterations":iteration,
                    "predictor_center":center,"center_correction":correction,"centered_intercept":a}),
            );
        }
    }
    Err(UNDEFINED)
}

fn category(v: &Value) -> Result<String> {
    if let Some(s) = v.as_str() {
        return Ok(format!("s:{s}"));
    }
    let x = v
        .as_f64()
        .filter(|n| n.abs() <= 9_007_199_254_740_991.)
        .ok_or(BAD)?;
    Ok(if x == 0. {
        "n:0".into()
    } else {
        format!("n:{x}")
    })
}

fn chi_square(rows: &[Vec<Value>], indices: &[usize]) -> Result<Value> {
    let mut levels: [BTreeMap<String, usize>; 2] = Default::default();
    let mut labels: [Vec<&Value>; 2] = Default::default();
    let mut observed = BTreeMap::new();
    for &i in indices {
        let mut pair = [0usize; 2];
        for j in 0..2 {
            let cell = &rows[i][j];
            let key = category(cell)?;
            pair[j] = *levels[j].entry(key).or_insert_with(|| {
                labels[j].push(cell);
                labels[j].len() - 1
            });
        }
        *observed.entry(pair).or_insert(0usize) += 1;
    }
    let (r, c) = (levels[0].len(), levels[1].len());
    let mut row_counts = vec![0usize; r];
    let mut col_counts = vec![0usize; c];
    let mut table = vec![vec![0usize; c]; r];
    for ([i, j], count) in observed {
        table[i][j] = count;
        row_counts[i] += count;
        col_counts[j] += count;
    }
    let mut statistic = 0.;
    let mut low = 0;
    for (i, &a) in row_counts.iter().enumerate() {
        for (j, &b) in col_counts.iter().enumerate() {
            let expected = a as f64 * b as f64 / indices.len() as f64;
            if expected < 5. {
                low += 1;
            }
            statistic += (table[i][j] as f64 - expected).powi(2) / expected;
        }
    }
    let df = (r - 1) * (c - 1);
    let p = ChiSquared::new(df as f64)
        .map_err(|_| UNDEFINED)?
        .sf(statistic);
    if !p.is_finite() {
        return Err(UNDEFINED);
    }
    Ok(
        json!({"test":"Pearson chi-square","statistic":statistic,"df":df,"p_value":p,
        "levels":labels,"observed":table,"expected_below_5":low,"asymptotic_warning":low>0}),
    )
}
