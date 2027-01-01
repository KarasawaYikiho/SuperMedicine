//! Deterministic initial centers and stable tie breaking. The seed controls
//! only the exploratory sample partition, never security-sensitive state.
use super::{
    Error, Result, Value, json,
    matrix::UNDEFINED,
    moments::{Moments, sum},
};

pub(super) struct Generator(pub(super) u64);
impl Generator {
    // SplitMix64. Draw the top 53 bits for a reproducible [0,1) uniform.
    pub(super) fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut n = self.0;
        n = (n ^ (n >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        n = (n ^ (n >> 27)).wrapping_mul(0x94d049bb133111eb);
        ((n ^ (n >> 31)) >> 11) as f64 / 9_007_199_254_740_992.
    }
}
fn distance(row: &[f64], center: &[f64]) -> f64 {
    row.iter().zip(center).map(|(a, b)| (a - b).powi(2)).sum()
}

fn initialize(rows: &[Vec<f64>], k: usize, seed: u64) -> Result<Vec<Vec<f64>>> {
    let mut rng = Generator(seed);
    let first = (rng.unit() * rows.len() as f64) as usize;
    let mut centers = vec![rows[first].clone()];
    let mut distances = vec![f64::INFINITY; rows.len()];
    while centers.len() < k {
        let last = centers.last().ok_or(UNDEFINED)?;
        for (weight, row) in distances.iter_mut().zip(rows) {
            *weight = weight.min(distance(row, last));
        }
        let sum = distances.iter().sum::<f64>();
        if sum <= 0. || !sum.is_finite() {
            return Err(Error::Invalid("不同观测值的数量不足，请减少簇数。"));
        }
        let mut target = rng.unit() * sum;
        let mut selected = None;
        for (i, &weight) in distances.iter().enumerate() {
            if weight > 0. {
                // If cumulative subtraction rounds down by a few ulps, fall
                // back to the last positive weight, never to a duplicate.
                selected = Some(i);
                if target < weight {
                    break;
                }
                target -= weight;
            }
        }
        centers.push(rows[selected.ok_or(UNDEFINED)?].clone());
    }
    Ok(centers)
}

fn squared_distance(row: &[f64], center: &[Moments]) -> f64 {
    sum(row.iter().zip(center).map(|(&x, s)| s.center(x).powi(2)))
}

pub(super) fn kmeans(
    cols: &[Vec<f64>],
    translations: &[f64],
    k: usize,
    seed: u64,
) -> Result<Value> {
    let rows: Vec<Vec<_>> = (0..cols[0].len())
        .map(|i| cols.iter().map(|x| x[i]).collect())
        .collect();
    // Retain the two parts of each centroid. Rounding a mean back to a large
    // measurement can change both the nearest cluster and the final inertia.
    let mut centers: Vec<Vec<_>> = initialize(&rows, k, seed)?
        .into_iter()
        .map(|row| row.into_iter().map(|x| Moments::new(&[x])).collect())
        .collect();
    let mut labels = vec![usize::MAX; rows.len()];
    let mut values = Vec::new();
    let mut losses = vec![0.; rows.len()];
    for iteration in 1..=100 {
        let mut changed = false;
        let mut members = vec![Vec::new(); k];
        for (i, (row, label)) in rows.iter().zip(&mut labels).enumerate() {
            let mut best = 0;
            let mut nearest = squared_distance(row, &centers[0]);
            for (j, center) in centers.iter().enumerate().skip(1) {
                let d = squared_distance(row, center);
                if d < nearest {
                    nearest = d;
                    best = j;
                }
            }
            changed |= *label != best;
            *label = best;
            members[best].push(i);
            losses[i] = nearest;
        }
        if members.iter().any(Vec::is_empty) {
            return Err(UNDEFINED);
        }
        if !changed {
            let inertia = sum(losses.iter().copied());
            if !inertia.is_finite() {
                return Err(UNDEFINED);
            }
            let counts: Vec<_> = members.iter().map(Vec::len).collect();
            let (centers, corrections): (Vec<Vec<f64>>, Vec<Vec<f64>>) = centers
                .iter()
                .map(|row| {
                    row.iter()
                        .zip(translations)
                        .map(|(s, &t)| s.location(t))
                        .unzip()
                })
                .unzip();
            return Ok(
                json!({"k":k,"seed":seed,"init":"kmeans++","iterations":iteration,
                "converged":true,"centers":centers,"center_corrections":corrections,"labels":labels,"counts":counts,"inertia":inertia}),
            );
        }
        for (center, group) in centers.iter_mut().zip(&members) {
            for (estimate, column) in center.iter_mut().zip(cols) {
                values.clear();
                values.extend(group.iter().map(|&i| column[i]));
                *estimate = Moments::new(&values);
            }
        }
    }
    Err(Error::Invalid(
        "K 均值聚类在 100 次迭代内未收敛，请检查数据、簇数和种子。",
    ))
}

/// Average-linkage agglomeration on the columns. Leaves are numbered 0..p;
/// each merge appends a new node with the next integer ID.
pub(super) fn hierarchy(mut distances: Vec<Vec<f64>>) -> Result<Value> {
    let p = distances.len();
    let mut sizes = vec![1usize; p];
    let mut nodes: Vec<_> = (0..p).collect();
    let mut merges = Vec::with_capacity(p - 1);
    while merges.len() + 1 < p {
        let mut best = f64::INFINITY;
        let mut pair = None;
        for i in 0..p {
            if sizes[i] == 0 {
                continue;
            }
            for (j, &n) in sizes.iter().enumerate().skip(i + 1) {
                if n > 0 && distances[i][j] < best {
                    best = distances[i][j];
                    pair = Some((i, j));
                }
            }
        }
        let (a, b) = pair.ok_or(UNDEFINED)?;
        let total = sizes[a] + sizes[b];
        let node = p + merges.len();
        merges
            .push(json!({"id":node,"left":nodes[a],"right":nodes[b],"distance":best,"size":total}));
        for (j, &n) in sizes.iter().enumerate() {
            if n > 0 && j != a && j != b {
                let d = (distances[a][j] * sizes[a] as f64 + distances[b][j] * sizes[b] as f64)
                    / total as f64;
                distances[a][j] = d;
                distances[j][a] = d;
            }
        }
        sizes[a] = total;
        nodes[a] = node;
        sizes[b] = 0;
    }
    Ok(json!({"metric":"1-abs(pearson)","linkage":"average","leaf_index_base":0,"merges":merges}))
}
