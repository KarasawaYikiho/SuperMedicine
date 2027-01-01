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
                let p = FisherSnedecor::new(k - 1., n - k)
                    .map_err(|_| UNDEFINED)?
                    .sf(f);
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
                prob *= (n - d) / n;
                if n > d {
                    greenwood += d / (n * (n - d));
                }
                if prob <= 0.5 + 1e-14 && median.is_none() {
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
