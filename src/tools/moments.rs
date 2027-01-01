//! Stable moments for validated, finite observations. Center tightly grouped
//! measurements around a recorded observation before computing the mean so a
//! fractional offset is not lost when the absolute mean rounds to a large f64.

#[derive(Clone, Copy)]
pub(crate) struct Moments {
    pub mean: f64,
    pub ss: f64,
    pub n: usize,
    origin: f64,
    offset: f64,
}

/// Neumaier compensated sum for mixed-sign terms and inner products.
pub(crate) fn sum(terms: impl IntoIterator<Item = f64>) -> f64 {
    let mut total = 0_f64;
    let mut correction = 0_f64;
    for v in terms {
        let next = total + v;
        correction += if total.abs() >= v.abs() {
            (total - next) + v
        } else {
            (v - next) + total
        };
        total = next;
    }
    total + correction
}

impl Moments {
    /// Input is a non-empty slice checked by the calling analysis.
    pub fn new(values: &[f64]) -> Self {
        let n = values.len();
        let origin = values
            .iter()
            .copied()
            .max_by(|a, b| a.abs().total_cmp(&b.abs()))
            .unwrap_or(0.);
        // Shift only within a factor of two. In this range, subtraction from
        // the anchor is exact (Sterbenz). Mixed signs need compensated summing
        // on the original scale, especially when the mean is close to zero.
        let origin = if values
            .iter()
            .all(|&x| (x - origin).abs() <= origin.abs() * 0.5)
        {
            origin
        } else {
            0.
        };
        let offset = sum(values.iter().map(|&x| x - origin)) / n as f64;
        let mut result = Self {
            mean: origin + offset,
            ss: 0.,
            n,
            origin,
            offset,
        };
        result.ss = sum(values.iter().map(|&x| result.center(x).powi(2)));
        result
    }

    pub fn center(&self, value: f64) -> f64 {
        (value - self.origin) - self.offset
    }

    pub fn mean_difference(&self, other: &Self) -> f64 {
        sum([self.origin, -other.origin, self.offset, -other.offset])
    }

    /// Impute in translated coordinates. A mean between adjacent large
    /// observations may round to either endpoint in the original units.
    pub(super) fn translated_mean(&self) -> (f64, f64) {
        (self.origin, self.offset)
    }

    /// A consumer can reconstruct a centered observation as
    /// (x - reported_center) - correction, even for sub-ULP offsets.
    pub(super) fn location(&self, translation: f64) -> (f64, f64) {
        let center = sum([translation, self.origin, self.offset]);
        (
            center,
            sum([translation, self.origin, self.offset, -center]),
        )
    }

    pub fn sd(&self) -> f64 {
        if self.n < 2 {
            return f64::NAN;
        }
        (self.ss / (self.n - 1) as f64).sqrt()
    }
}

pub(crate) fn correlation(x: &[f64], y: &[f64]) -> Option<f64> {
    if x.len() < 2 || y.len() != x.len() {
        return None;
    }
    let (a, b) = (Moments::new(x), Moments::new(y));
    let cross = sum(x.iter().zip(y).map(|(&x, &y)| a.center(x) * b.center(y)));
    let r = cross / a.ss.sqrt() / b.ss.sqrt();
    r.is_finite().then(|| r.clamp(-1., 1.))
}

#[test]
fn shifted_means_retain_sub_ulp_offsets_and_mixed_sign_residuals() {
    let a = Moments::new(&[1e16, 1e16 + 2.]);
    let b = Moments::new(&[1e16, 1e16]);
    assert_eq!(a.ss, 2.);
    assert_eq!(a.center(1e16), -1.);
    assert_eq!(a.mean_difference(&b), 1.);
    assert_eq!(Moments::new(&[1e50, 1., -1e50]).mean, 1. / 3.);
    assert_eq!(Moments::new(&[0.1; 50]).ss, 0.);
}
