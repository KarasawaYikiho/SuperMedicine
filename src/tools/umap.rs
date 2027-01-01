//! Small-matrix, single-threaded UMAP following McInnes, Healy & Melville,
//! arXiv:1802.03426. Exact Euclidean neighbours, local connectivity one,
//! fuzzy union, random initialization and negative-sampling SGD. Random
//! streams and optimizer order are specific to this implementation.
use super::{BAD, Error, Result, Value, cluster::Generator, figure, json};
use std::collections::BTreeMap;

const LIMIT: Error = Error::Invalid(
    "UMAP 支持 3–1536 个有效样本、2–128 个邻居及 1–10 维输出。邻居数须小于样本量，输出维数须小于样本量减一。请缩小超限的数据或参数。",
);
const DEGENERATE: Error =
    Error::Invalid("UMAP 无法从这些观测构建有效的邻域，请检查常数、重复值及数据尺度。");
const EPOCHS: usize = 300;
const NEGATIVES: usize = 5;
// Parameters for q(d) = 1 / (1 + a d^(2 b)), approximating the usual
// min_dist = 0.1, spread = 1.0 curve. These options are fixed together.
const A: f64 = 1.5769434603113077;
const B: f64 = 0.8950608781227859;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Options {
    neighbors: usize,
    dims: usize,
    seed: u64,
    plot: Option<&'static str>,
}

impl Options {
    pub fn take(params: &mut Value) -> Result<Self> {
        let map = params.as_object_mut().ok_or(BAD)?;
        let mut integer = |key: &str, default: u64| match map.remove(key) {
            Some(v) => v.as_u64().ok_or(BAD),
            None => Ok(default),
        };
        let neighbors = usize::try_from(integer("n_neighbors", 15)?).map_err(|_| LIMIT)?;
        let dims = usize::try_from(integer("n_components", 2)?).map_err(|_| LIMIT)?;
        let seed = integer("seed", 42)?;
        let plot = match map.remove("plot") {
            None => None,
            Some(v) => Some(match v.as_str() {
                Some("svg") => "svg",
                Some("png") => "png",
                _ => return Err(Error::Invalid("UMAP 散点图格式仅支持 svg 或 png。")),
            }),
        };
        Ok(Self {
            neighbors,
            dims,
            seed,
            plot,
        })
    }

    pub fn validate(self, rows: usize, features: usize) -> Result<()> {
        if !(3..=1536).contains(&rows)
            || !(2..=128).contains(&self.neighbors)
            || self.neighbors >= rows
            || !(1..=10).contains(&self.dims)
            || self.dims >= rows - 1
            || rows * rows * features > 50_000_000
            || rows * self.neighbors * self.dims > 90_000
        {
            return Err(LIMIT);
        }
        if self.seed > 2_147_483_647 {
            return Err(Error::Invalid("UMAP 种子须为 0 到 2147483647 之间的整数。"));
        }
        if self.plot.is_some() && self.dims < 2 {
            return Err(Error::Invalid(
                "一维 UMAP 仅支持坐标输出，请移除 plot 参数。",
            ));
        }
        Ok(())
    }

    pub fn project(self, columns: &[Vec<f64>]) -> Result<Value> {
        let n = columns[0].len();
        self.validate(n, columns.len())?;
        let rows: Vec<Vec<_>> = (0..n)
            .map(|i| columns.iter().map(|v| v[i]).collect())
            .collect();
        let mut edges = fuzzy_graph(&rows, self.neighbors)?;
        let components = components(n, &edges);
        let edge_count = edges.len();
        let embedding = layout(n, &mut edges, self.dims, self.seed)?;
        let axes: Vec<_> = (1..=self.dims).map(|i| format!("UMAP{i}")).collect();
        let mut output = json!({
            "method":"UMAP","implementation":"rust-exact-v1","metric":"euclidean",
            "initialization":"random","n_neighbors":self.neighbors,"neighbors_exclude_self":true,
            "n_components":self.dims,"seed":self.seed,"min_dist":0.1,"spread":1.0,
            "epochs":EPOCHS,"negative_sample_rate":NEGATIVES,"shape":[n,self.dims],
            "axes":axes,"graph_edges":edge_count,"connected_components":components,
            "embedding":embedding,"interpretation":"用邻近关系观察样本分组。坐标轴方向和组间距离不表示效应量或统计显著性。"
        });
        if components > 1 {
            output["warning"] = json!("邻域图含多个互不连通的分量，分量间的位置和距离不可解释。");
        }
        if let Some(format) = self.plot {
            let x: Vec<_> = embedding.iter().map(|r| r[0]).collect();
            let y: Vec<_> = embedding.iter().map(|r| r[1]).collect();
            let mut chart = figure::execute(
                "figure-export.export",
                json!({
                    "kind":"scatter","x":x,"series":[{"name":"UMAP","values":y}],"x_label":"UMAP1",
                    "y_label":"UMAP2","title":"UMAP","formats":format,"dpi":150
                }),
            )?;
            if chart["status"] != "success" {
                return Err(Error::Invalid(
                    "UMAP 散点图未通过图表复核。请移除 plot 参数以获取原始坐标。",
                ));
            }
            output["plot"] = chart["output"].take();
        }
        Ok(output)
    }
}

struct Edge {
    a: usize,
    b: usize,
    interval: f64,
    next: f64,
}

/// Estimate a smooth local radius by solving sum_j p(j|i) = log2(k).
/// The closest positive distance is rho. Tied neighbours at or below rho
/// remain connected with weight 1 even when their count exceeds the target.
fn memberships(near: &[(usize, f64)]) -> Vec<f64> {
    let rho = near
        .iter()
        .find_map(|&(_, d)| (d > 0.).then_some(d))
        .unwrap_or(0.);
    let target = (near.len() as f64).log2();
    let residuals: Vec<_> = near.iter().map(|&(_, d)| (d - rho).max(0.)).collect();
    let max = residuals.last().copied().unwrap_or(0.);
    if max <= 0. {
        return vec![1.; near.len()];
    }
    let minimum = near.iter().map(|&(_, d)| d).sum::<f64>() / near.len() as f64 * 0.001;
    let (mut low, mut high) = (0., max * near.len() as f64);
    for _ in 0..64 {
        let sigma = (low + high) * 0.5;
        let mass = residuals.iter().map(|&d| (-d / sigma).exp()).sum::<f64>();
        if mass < target {
            low = sigma;
        } else {
            high = sigma;
        }
    }
    let sigma = high.max(minimum);
    residuals.into_iter().map(|d| (-d / sigma).exp()).collect()
}

fn fuzzy_graph(rows: &[Vec<f64>], k: usize) -> Result<Vec<Edge>> {
    let mut union = BTreeMap::new();
    let mut neighbors = Vec::with_capacity(rows.len() - 1);
    let mut varied = false;
    for (i, row) in rows.iter().enumerate() {
        neighbors.clear();
        for (j, other) in rows.iter().enumerate() {
            if i == j {
                continue;
            }
            let distance = row
                .iter()
                .zip(other)
                .map(|(a, b)| (a - b).powi(2))
                .sum::<f64>()
                .sqrt();
            if !distance.is_finite() {
                return Err(DEGENERATE);
            }
            varied |= distance > 0.;
            neighbors.push((j, distance));
        }
        let order = |a: &(usize, f64), b: &(usize, f64)| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0));
        if k < neighbors.len() {
            neighbors.select_nth_unstable_by(k, order);
        }
        let near = &mut neighbors[..k];
        near.sort_unstable_by(order);
        for (&(j, _), p) in near.iter().zip(memberships(near)) {
            let prev = union.entry((i.min(j), i.max(j))).or_insert(0_f64);
            *prev += p * (1. - *prev);
        }
    }
    if !varied {
        return Err(DEGENERATE);
    }
    let mut edges = Vec::new();
    for ((a, b), weight) in union {
        // Edges scheduled less than once over the full run cannot contribute.
        if weight * EPOCHS as f64 >= 1. {
            let interval = weight.recip();
            edges.push(Edge {
                a,
                b,
                interval,
                next: interval,
            });
        }
    }
    if edges.is_empty() {
        return Err(DEGENERATE);
    }
    Ok(edges)
}

fn components(n: usize, edges: &[Edge]) -> usize {
    let mut adjacency = vec![Vec::new(); n];
    for edge in edges {
        adjacency[edge.a].push(edge.b);
        adjacency[edge.b].push(edge.a);
    }
    let mut count = 0;
    let mut seen = vec![false; n];
    for start in 0..n {
        if seen[start] {
            continue;
        }
        let mut stack = vec![start];
        seen[start] = true;
        count += 1;
        while let Some(i) = stack.pop() {
            for &j in &adjacency[i] {
                if !seen[j] {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
    }
    count
}

#[test]
fn local_radius_and_union_match_small_reference_graph() {
    let weights = memberships(&[(1, 1.), (2, 2.), (3, 3.), (4, 4.)]);
    assert_eq!(weights[0], 1.);
    assert!((weights.iter().sum::<f64>() - 2.).abs() < 1e-12);
    assert!(weights.windows(2).all(|p| p[0] > p[1] && p[1] > 0.));
    assert_eq!(memberships(&[(1, 0.), (2, 0.), (3, 0.)]), vec![1.; 3]);
    let rows: Vec<Vec<_>> = [0., 1., 2., 100., 101., 102.]
        .into_iter()
        .map(|x| vec![x])
        .collect();
    let graph = fuzzy_graph(&rows, 2).unwrap();
    assert_eq!(components(6, &graph), 2);
    assert_eq!(
        graph.iter().map(|e| (e.a, e.b)).collect::<Vec<_>>(),
        vec![(0, 1), (1, 2), (3, 4), (4, 5)]
    );
    assert!(graph.iter().all(|edge| edge.interval == 1.));
}

fn update(points: &mut [Vec<f64>], a: usize, b: usize, rate: f64, attract: bool) {
    let dist2 = points[a]
        .iter()
        .zip(&points[b])
        .map(|(x, y)| (x - y).powi(2))
        .sum::<f64>();
    if dist2 == 0. {
        return;
    }
    let power = A * dist2.powf(B);
    let gradient = if attract {
        -2. * B * power / (dist2 * (1. + power))
    } else {
        2. * B / ((0.001 + dist2) * (1. + power))
    };
    for dim in 0..points[a].len() {
        let change = (gradient * (points[a][dim] - points[b][dim])).clamp(-4., 4.) * rate;
        points[a][dim] += change;
        if attract {
            points[b][dim] -= change;
        }
    }
}

fn layout(n: usize, edges: &mut [Edge], dims: usize, seed: u64) -> Result<Vec<Vec<f64>>> {
    let mut rng = Generator(seed);
    let mut points: Vec<Vec<f64>> = (0..n)
        .map(|_| (0..dims).map(|_| 20. * rng.unit() - 10.).collect())
        .collect();
    for epoch in 1..=EPOCHS {
        let rate = 1. - (epoch - 1) as f64 / EPOCHS as f64;
        for i in (1..edges.len()).rev() {
            let j = (rng.unit() * (i + 1) as f64) as usize;
            edges.swap(i, j);
        }
        for edge in edges.iter_mut() {
            if edge.next > epoch as f64 {
                continue;
            }
            edge.next += edge.interval;
            update(&mut points, edge.a, edge.b, rate, true);
            // Random direction keeps the lower-numbered end of an unordered
            // fuzzy edge from receiving all the repulsion.
            let head = if rng.unit() < 0.5 { edge.a } else { edge.b };
            for _ in 0..NEGATIVES {
                let negative = (rng.unit() * n as f64) as usize;
                if negative != head {
                    update(&mut points, head, negative, rate, false);
                }
            }
        }
    }
    for d in 0..dims {
        let center = points.iter().map(|r| r[d]).sum::<f64>() / n as f64;
        for row in &mut points {
            row[d] -= center;
        }
    }
    if points.iter().flatten().any(|v| !v.is_finite()) || points.iter().flatten().all(|&v| v == 0.)
    {
        return Err(DEGENERATE);
    }
    Ok(points)
}
