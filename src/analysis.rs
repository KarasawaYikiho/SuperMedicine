//! Exploratory estimates. All entry points use the same validated, column-major
//! data. We never silently remove observations or round before inference.
use crate::app::{Error, Result};
use crate::tools::moments::{Moments, sum};
use serde::Deserialize;
use serde_json::{Value, json};
use statrs::distribution::{ChiSquared, ContinuousCDF, FisherSnedecor, StudentsT};
mod cox;

#[derive(Deserialize)]
#[serde(tag = "action", deny_unknown_fields)]
pub enum Analysis {
    #[serde(rename = "stats.descriptive")]
    Descriptive { data: Vec<f64> },
    #[serde(rename = "stats.ttest")]
    Welch { group1: Vec<f64>, group2: Vec<f64> },
    #[serde(rename = "stats.anova")]
    Anova { groups: Vec<Vec<f64>> },
    #[serde(rename = "stats.regression")]
    Regression { x: Vec<f64>, y: Vec<f64> },
    #[serde(rename = "r.survival.km")]
    Km { times: Vec<f64>, events: Vec<u8> },
    #[serde(rename = "r.survival.logrank")]
    LogRank {
        times1: Vec<f64>,
        events1: Vec<u8>,
        times2: Vec<f64>,
        events2: Vec<u8>,
    },
    #[serde(rename = "r.survival.cox")]
    Cox {
        times: Vec<f64>,
        events: Vec<u8>,
        covariates: Vec<Vec<f64>>,
    },
}
const BAD: Error = Error::Invalid("样本量、列长度或数值范围无效。请检查缺失值、时间和事件列。");
const UNDEFINED: Error = Error::Invalid("统计量无法估计，请检查零方差、共线性、分离或事件不足。");
fn check(values: &[f64], min: usize) -> Result<()> {
    if values.len() < min
        || values.len() > 100_000
        || values.iter().any(|x| !x.is_finite() || x.abs() > 1e50)
    {
        Err(BAD)
    } else {
        Ok(())
    }
}
fn finite(v: &[f64]) -> Result<()> {
    if v.iter().all(|n| n.is_finite()) {
        Ok(())
    } else {
        Err(UNDEFINED)
    }
}
impl Analysis {
    /// Shared preflight. Estimability and numerical convergence are decided
    /// during fitting, never inferred from the existence of input columns.
    pub(crate) fn validate(&self) -> Result<()> {
        match self {
            Self::Descriptive { data } => check(data, 1),
            Self::Welch { group1, group2 } => {
                check(group1, 2)?;
                check(group2, 2)
            }
            Self::Anova { groups } => {
                if !(2..=256).contains(&groups.len()) {
                    return Err(BAD);
                }
                groups.iter().try_for_each(|g| check(g, 2))
            }
            Self::Regression { x, y } => {
                if x.len() != y.len() {
                    return Err(BAD);
                }
                check(x, 2)?;
                check(y, 2)
            }
            Self::Km { times, events } => validate(times, events),
            Self::LogRank {
                times1,
                events1,
                times2,
                events2,
            } => {
                validate(times1, events1)?;
                validate(times2, events2)
            }
            Self::Cox {
                times,
                events,
                covariates,
            } => cox::validate_input(times, events, covariates),
        }
    }
    pub fn run(self) -> Result<Value> {
        self.validate()?;
        let output = match self {
            Self::Descriptive { mut data } => {
                let s = Moments::new(&data);
                data.sort_by(f64::total_cmp);
                let n = data.len();
                let median = (data[(n - 1) / 2] + data[n / 2]) / 2.;
                let sd = (n > 1).then(|| s.sd());
                json!({"count":n,"mean":s.mean,"std":sd,"min":data[0],"max":data[n-1],"median":median})
            }
            Self::Welch { group1, group2 } => {
                let a = Moments::new(&group1);
                let b = Moments::new(&group2);
                let (na, nb) = (a.n as f64, b.n as f64);
                let (v, w) = (a.ss / (na - 1.) / na, b.ss / (nb - 1.) / nb);
                let se = (v + w).sqrt();
                let df =
                    1. / ((v / (v + w)).powi(2) / (na - 1.) + (w / (v + w)).powi(2) / (nb - 1.));
                let diff = a.mean_difference(&b);
                let t = diff / se;
                let d = diff / ((a.ss + b.ss) / (na + nb - 2.)).sqrt();
                finite(&[t, df, d])?;
                let p = 2.
                    * StudentsT::new(0., 1., df)
                        .map_err(|_| UNDEFINED)?
                        .sf(t.abs());
                finite(&[p])?;
                json!({"statistic":t,"p_value":p,"degrees_of_freedom":df,"effect_size":d})
            }
            Self::Anova { groups } => {
                let samples = groups.iter().map(|g| Moments::new(g)).collect::<Vec<_>>();
                let k = samples.len() as f64;
                let n = samples.iter().map(|s| s.n).sum::<usize>() as f64;
                // Use a common origin so differences smaller than one ULP
                // of a group mean survive calculation of the grand mean.
                let delta = |s: &Moments| s.mean_difference(&samples[0]);
                let center = sum(samples.iter().map(|s| delta(s) * s.n as f64)) / n;
                let between = sum(samples
                    .iter()
                    .map(|s| s.n as f64 * (delta(s) - center).powi(2)));
                let within = sum(samples.iter().map(|s| s.ss));
                let f = (between / (k - 1.)) / (within / (n - k));
                finite(&[f])?;
                // 1/F has its degrees of freedom exchanged. Evaluate the
                // upper tail directly for large F, where 1 - d1*F/(d1*F+d2)
                // can round to zero before the beta integral is evaluated.
                let p = if f > 1. {
                    FisherSnedecor::new(n - k, k - 1.)
                        .map_err(|_| UNDEFINED)?
                        .cdf(f.recip())
                } else {
                    1. - FisherSnedecor::new(k - 1., n - k)
                        .map_err(|_| UNDEFINED)?
                        .cdf(f)
                };
                finite(&[p])?;
                json!({"f_statistic":f,"p_value":p,"df_between":k-1.,"df_within":n-k})
            }
            Self::Regression { x, y } => {
                let a = Moments::new(&x);
                let b = Moments::new(&y);
                let cross = sum(x.iter().zip(&y).map(|(&x, &y)| a.center(x) * b.center(y)));
                let slope = cross / a.ss;
                let intercept =
                    sum(x.iter().zip(&y).map(|(&x, &y)| (-slope).mul_add(x, y))) / x.len() as f64;
                let r = cross / a.ss.sqrt() / b.ss.sqrt();
                finite(&[slope, intercept, r])?;
                json!({"slope":slope,"intercept":intercept,"r_squared":r.powi(2).min(1.),"n":x.len()})
            }
            Self::Km { times, events } => survival(&times, &events, None)?,
            Self::LogRank {
                times1,
                events1,
                times2,
                events2,
            } => survival(&times1, &events1, Some((&times2, &events2)))?,
            Self::Cox {
                times,
                events,
                covariates,
            } => cox::fit(times, events, covariates)?,
        };
        Ok(json!({"output":output,"backend":"rust","requires_human_review":true}))
    }
}
fn validate(t: &[f64], e: &[u8]) -> Result<()> {
    check(t, 1)?;
    if t.len() != e.len() || t.iter().any(|x| *x < 0.) || e.iter().any(|x| *x > 1) {
        return Err(BAD);
    }
    Ok(())
}

fn survival(t: &[f64], e: &[u8], other: Option<(&[f64], &[u8])>) -> Result<Value> {
    validate(t, e)?;
    let mut rows: Vec<_> = t.iter().zip(e).map(|(&x, &y)| (x, y, 0usize)).collect();
    let mut risk = [t.len(), 0];
    if let Some((t2, e2)) = other {
        validate(t2, e2)?;
        risk[1] = t2.len();
        rows.extend(t2.iter().zip(e2).map(|(&x, &y)| (x, y, 1)));
    }
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut prob, mut greenwood, mut median) = (1_f64, 0_f64, None);
    let mut carry = 0.;
    let (mut observed, mut expected, mut var) = (0., 0., 0.);
    let mut points = Vec::new();
    for group in rows.chunk_by(|a, b| a.0 == b.0) {
        let time = group[0].0;
        let mut deaths = [0_usize; 2];
        let mut left = [0_usize; 2];
        for &(_, event, g) in group {
            deaths[g] += event as usize;
            left[g] += 1;
        }
        let n = (risk[0] + risk[1]) as f64;
        let d = (deaths[0] + deaths[1]) as f64;
        if d > 0. {
            let fraction = risk[0] as f64 / n;
            observed += deaths[0] as f64;
            expected += d * fraction;
            if n > 1. {
                var += fraction * (1. - fraction) * d * (n - d) / (n - 1.);
            }
            if other.is_none() {
                // Retain rounding residuals from both operations in
                // S <- S * (n - d) / n. Rounding each conditional ratio
                // first can move an exact half to either side of the median.
                let remaining = n - d;
                let product = prob * remaining;
                let residual = prob.mul_add(remaining, -product) + carry * remaining;
                let quotient = product / n;
                let correction = ((-quotient).mul_add(n, product) + residual) / n;
                prob = quotient + correction;
                carry = (quotient - prob) + correction;
                if n > d {
                    greenwood += d / (n * (n - d));
                }
                if prob <= 0.5 && median.is_none() {
                    median = Some(time)
                }
                let half = 1.959963984540054 * prob * greenwood.sqrt();
                points.push(json!({"time":time,"at_risk":risk[0],"events":deaths[0],
                    "censored":left[0]-deaths[0],"survival_prob":prob,
                    "confidence_lower":(prob-half).max(0.),"confidence_upper":(prob+half).min(1.)}));
            }
        }
        // Remove each subject exactly once, after evaluating simultaneous events.
        risk[0] -= left[0];
        risk[1] -= left[1];
    }
    if other.is_some() {
        if var <= 0. {
            return Err(UNDEFINED);
        }
        let chi = (observed - expected).powi(2) / var;
        let p = ChiSquared::new(1.).map_err(|_| UNDEFINED)?.sf(chi);
        finite(&[chi, p])?;
        return Ok(
            json!({"statistic":chi,"p_value":p,"observed":observed,"expected":expected,"variance":var}),
        );
    }
    Ok(
        json!({"time_points":points,"median_survival":median,"total_subjects":t.len(),"total_events":observed as usize}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(request: Value) -> Value {
        serde_json::from_value::<Analysis>(request)
            .unwrap()
            .run()
            .unwrap()["output"]
            .clone()
    }
    #[test]
    fn numerical_anova_keeps_small_but_representable_f_tails() {
        // For (df1, df2) = (1, 2), CDF(F) = sqrt(F / (F + 2)).
        // Rationalize 1 - CDF in the upper tail to keep the tiny difference.
        for delta in [1e9, 1., 2_f64.powi(-30), 0.] {
            let result = run(json!({"action":"stats.anova","groups":[[0.,1.],[delta,delta+1.]]}));
            let f = 2. * delta * delta;
            assert_eq!(result["f_statistic"], f);
            let expected = 2. / (f + 2.) / (1. + (f / (f + 2.)).sqrt());
            let p = result["p_value"].as_f64().unwrap();
            assert!(
                (p / expected - 1.).abs() < 1e-12,
                "F={f} p={p} expected={expected}"
            );
        }
    }

    #[test]
    fn numerical_km_reaches_half_exactly_before_the_last_censoring() {
        // No censoring before t = 2000, so S(t) must equal (4000 - t)/4000.
        let t: Vec<_> = (1..=4000).map(f64::from).collect();
        let e: Vec<_> = (1..=4000).map(|i| u8::from(i <= 2000)).collect();
        let km = survival(&t, &e, None).unwrap();
        assert_eq!(km["median_survival"], 2000.);
        assert_eq!(km["time_points"][1999]["survival_prob"], 0.5);
    }

    #[test]
    fn numerical_km_tied_censors_do_not_pull_a_curve_above_half_down() {
        // Each pair gives the risk set before events and the survivors before
        // simultaneous censoring. The exact final fraction is just above 1/2.
        let groups = [
            (75280, 64512),
            (32263, 27648),
            (27642, 23040),
            (22565, 18432),
        ];
        let numerator: u128 = groups.iter().map(|&(_, m)| m as u128).product();
        let denominator: u128 = groups.iter().map(|&(n, _)| n as u128).product();
        assert!(2 * numerator > denominator);
        let mut t = Vec::new();
        let mut e = Vec::new();
        for (i, &(n, remaining)) in groups.iter().enumerate() {
            let next = groups.get(i + 1).map_or(0, |&(n, _)| n);
            t.extend(std::iter::repeat_n((i + 1) as f64, n - next));
            e.extend(std::iter::repeat_n(1, n - remaining));
            e.extend(std::iter::repeat_n(0, remaining - next));
        }
        let km = survival(&t, &e, None).unwrap();
        assert!(km["median_survival"].is_null(), "{km}");
        assert_eq!(km["time_points"][2]["censored"], 475);
        assert!(km["time_points"][3]["survival_prob"].as_f64().unwrap() > 0.5);
    }

    #[test]
    fn numerical_km_counts_tied_events_before_censoring_at_half() {
        // 6 at risk, two failures and one censor, then three at risk and
        // all fail. Reordering a tie must not change the risk denominator.
        let t = [1., 1., 1., 2., 2., 2.];
        let a = survival(&t, &[1, 1, 0, 1, 1, 1], None).unwrap();
        let b = survival(&t, &[0, 1, 1, 1, 1, 1], None).unwrap();
        assert_eq!(a, b);
        assert_eq!(a["time_points"][0]["survival_prob"], 2. / 3.);
        assert_eq!(a["time_points"][1]["at_risk"], 3);
        assert_eq!(a["time_points"][1]["survival_prob"], 0.);
        assert_eq!(a["median_survival"], 2.);
        let half = survival(&[1., 1., 1., 2.], &[1, 0, 1, 0], None).unwrap();
        assert_eq!(half["median_survival"], 1.);
        assert_eq!(half["time_points"][0]["censored"], 1);
        assert_eq!(half["time_points"][0]["survival_prob"], 0.5);
    }

    #[test]
    fn reference_values() {
        let km = run(json!({"action":"r.survival.km","times":[1,2,2,3,4],"events":[0,0,1,1,1]}));
        assert_eq!(km["time_points"][0]["at_risk"], 4);
        assert_eq!(km["time_points"][1]["survival_prob"], 0.375);
        assert_eq!(km["median_survival"], 3.0);
        let lr = run(
            json!({"action":"r.survival.logrank","times1":[1],"events1":[1],"times2":[2],"events2":[1]}),
        );
        assert!((lr["p_value"].as_f64().unwrap() - 0.31731050786291415).abs() < 1e-11);
        let t = run(json!({"action":"stats.ttest","group1":[1,2,3],"group2":[4,5,6]}));
        assert!((t["p_value"].as_f64().unwrap() - 0.0213116411287567).abs() < 1e-10);
        assert_eq!(
            run(json!({"action":"stats.regression","x":[1,2,3],"y":[2,4,6]}))["slope"],
            2.
        );
    }
    #[test]
    fn small_differences_survive_a_large_common_offset() {
        let base = 1e16;
        let a = [base, base + 2.];
        let b = [base + 2., base + 4.];
        let sample = run(json!({"action":"stats.descriptive","data":a}));
        assert_eq!(sample["std"], 2_f64.sqrt());
        let t = run(json!({"action":"stats.ttest","group1":a,"group2":b}));
        assert!((t["statistic"].as_f64().unwrap() + 2_f64.sqrt()).abs() < 1e-12);
        let f = run(json!({"action":"stats.anova","groups":[a,b]}));
        assert_eq!(f["f_statistic"], 2.);
        let fit = run(json!({"action":"stats.regression","x":a,"y":b}));
        assert_eq!(fit["slope"], 1.);
        assert_eq!(fit["intercept"], 2.);
    }
    #[test]
    fn rejects_boolean_data_extra_groups_and_missing_observations() {
        assert!(
            serde_json::from_value::<Analysis>(json!({"action":"stats.descriptive","data":[true]}))
                .is_err()
        );
        assert!(
            serde_json::from_value::<Analysis>(
                json!({"action":"stats.ttest","group1":[],"group2":[],"group3":[]})
            )
            .is_err()
        );
        assert!(
            Analysis::Km {
                times: vec![0.],
                events: vec![]
            }
            .run()
            .is_err()
        );
    }
}
