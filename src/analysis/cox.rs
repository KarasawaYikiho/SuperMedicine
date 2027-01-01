//! Breslow partial likelihood with dynamic log-sum-exp and full covariance.
use super::{BAD, UNDEFINED, check, finite, validate};
use crate::app::Result;
use nalgebra::{DMatrix, DVector};
use serde_json::{Value, json};
use statrs::function::erf::erfc;

type Vector = DVector<f64>;
type Matrix = DMatrix<f64>;
type Row = (f64, u8, Vector);

fn evaluate(rows: &[Row], beta: &Vector) -> (f64, Vector, Matrix) {
    let k = beta.len();
    let (mut first, mut second) = (Vector::zeros(k), Matrix::zeros(k, k));
    let (mut gradient, mut information) = (Vector::zeros(k), Matrix::zeros(k, k));
    let (mut offset, mut total, mut ll) = (f64::NEG_INFINITY, 0., 0.);
    for tied in rows.chunk_by(|a, b| a.0 == b.0) {
        let mut failures = 0.;
        for (_, event, x) in tied {
            let score = beta.dot(x);
            if score > offset {
                let scale = (offset - score).exp();
                first *= scale;
                second *= scale;
                total *= scale;
                offset = score;
            }
            let w = (score - offset).exp();
            total += w;
            first.axpy(w, x, 1.);
            second.ger(w, x, x, 1.);
            if *event == 1 {
                gradient += x;
                ll += score;
                failures += 1.;
            }
        }
        if failures > 0. {
            ll -= failures * (offset + total.ln());
            let mean = &first / total;
            gradient.axpy(-failures, &mean, 1.);
            information += &second * (failures / total);
            information.ger(-failures, &mean, &mean, 1.);
        }
    }
    (ll, gradient, information)
}

pub(super) fn validate_input(t: &[f64], e: &[u8], cols: &[Vec<f64>]) -> Result<()> {
    validate(t, e)?;
    let k = cols.len();
    if k == 0 || k > 24 || t.len() * k * k > 2_000_000 || !e.contains(&1) {
        return Err(BAD);
    }
    for x in cols {
        check(x, 2)?;
        if x.len() != t.len() {
            return Err(BAD);
        }
        if x.iter().all(|v| *v == x[0]) {
            return Err(UNDEFINED);
        }
    }
    Ok(())
}

pub(super) fn fit(t: Vec<f64>, e: Vec<u8>, mut cols: Vec<Vec<f64>>) -> Result<Value> {
    validate_input(&t, &e, &cols)?;
    let k = cols.len();
    let mut scales = Vec::new();
    for x in &mut cols {
        let min = x.iter().copied().fold(f64::INFINITY, f64::min);
        let range = x.iter().copied().fold(f64::NEG_INFINITY, f64::max) - min;
        if range <= 0. {
            return Err(UNDEFINED);
        }
        scales.push(range);
        for v in x {
            *v = (*v - min) / range;
        }
    }
    let mut rows: Vec<_> = (0..t.len())
        .map(|i| {
            (
                t[i],
                e[i],
                Vector::from_iterator(k, cols.iter().map(|x| x[i])),
            )
        })
        .collect();
    rows.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut beta = Vector::zeros(k);
    for _ in 0..40 {
        let (ll, gradient, info) = evaluate(&rows, &beta);
        let factor = info.cholesky().ok_or(UNDEFINED)?;
        if factor.l().diagonal().iter().any(|x| *x < 1e-6) {
            return Err(UNDEFINED);
        }
        let delta = factor.solve(&gradient);
        finite(delta.as_slice())?;
        if delta.amax() < 1e-8 {
            let variance = factor.inverse();
            let mut coefficients = vec![];
            let mut errors = vec![];
            let mut ratios = vec![];
            let mut intervals = vec![];
            let mut p_values = vec![];
            for i in 0..k {
                let b = beta[i] / scales[i];
                let se = variance[(i, i)].sqrt() / scales[i];
                let half = 1.959963984540054 * se;
                let ci = [(b - half).exp(), (b + half).exp()];
                let p = erfc((b / se).abs() / std::f64::consts::SQRT_2);
                finite(&[ll, b, se, b.exp(), ci[0], ci[1], p])?;
                if se <= 0. || ci[0] <= 0. {
                    return Err(UNDEFINED);
                }
                coefficients.push(b);
                errors.push(se);
                ratios.push(b.exp());
                intervals.push(ci);
                p_values.push(p);
            }
            return Ok(json!({"coefficients":coefficients,"standard_errors":errors,
                "hazard_ratios":ratios,"confidence_intervals":intervals,"p_values":p_values,
                "log_likelihood":ll,"n_subjects":t.len(),"n_events":e.iter().filter(|&&x|x==1).count(),
                "converged":true,"ties":"breslow"}));
        }
        let mut step = (4. / delta.amax()).min(1.);
        let mut accepted = false;
        for _ in 0..20 {
            let candidate = &beta + &delta * step;
            if evaluate(&rows, &candidate).0 >= ll - 1e-12 {
                beta = candidate;
                accepted = true;
                break;
            }
            step *= 0.5;
        }
        if !accepted {
            break;
        }
    }
    Err(UNDEFINED)
}

#[test]
fn tied_correlated_predictors_match_phreg() {
    let output = fit(
        vec![1., 1., 2., 3., 3., 5., 6., 7., 8., 9.],
        vec![1, 1, 0, 1, 1, 1, 1, 0, 1, 0],
        vec![
            vec![1., 4., 2., 3., 5., 2., 1., 0., 6., 3.],
            vec![0., 1., 0., 1., 1., 0., 1., 1., 0., 0.],
        ],
    )
    .unwrap();
    // Independently evaluated with statsmodels PHReg(t, X.T, status=e,
    // ties="breslow").fit(), where X contains the two columns above.
    assert!((output["log_likelihood"].as_f64().unwrap() + 11.636519718929469).abs() < 1e-8);
    for (field, expected) in [
        ("coefficients", [0.14651841751371958, 0.9455744303019085]),
        ("standard_errors", [0.2135606308219881, 0.9755625110067456]),
        ("p_values", [0.49266638261931206, 0.3324151179530602]),
    ] {
        for (i, value) in expected.iter().enumerate() {
            assert!((output[field][i].as_f64().unwrap() - value).abs() < 1e-8);
        }
    }
    assert!(fit(vec![1., 2., 3.], vec![1, 1, 0], vec![vec![1.; 3]]).is_err());
}
