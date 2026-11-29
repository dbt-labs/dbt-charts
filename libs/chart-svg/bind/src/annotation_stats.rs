//! Annotation statistics: production's `resolve/chart/_annotation_stats.py`, least-squares fits and their
//! intervals. A trend fits the chart's plotted rows (tens to thousands of points), so the normal equations
//! are solved directly; an x column is centered and scaled before a linear or polynomial basis is built so
//! epoch days stay well conditioned. Sums go through `py_float_sum` (CPython 3.12+'s compensated `sum()`)
//! and `fsum`, as Python's do.

use board_model::chart::annotation::{FitKind, IntervalKind};
use d3rs::py_float::{float_repr, py_float_sum, py_fsum};

/// Why a fit cannot be had. `Fit` is production's `FitError` (the annotation is invalid); `TooFewRows` its
/// subclass: the scope cannot carry the fit, so it draws nothing there and says so.
#[derive(Debug, Clone, PartialEq)]
pub enum StatsError {
    Fit(String),
    TooFewRows(String),
    /// Python's `ValueError`/`OverflowError` out of `math`: the fit cannot be evaluated at that x (`_trend`'s "cannot reach x").
    Unreachable(String),
}

/// A fitted curve: [`Fit::predict`] and its interval at `x`.
pub struct Fit {
    kind: FitKind,
    center: f64,
    scale: f64,
    degree: usize,
    coefficients: Vec<f64>,
    inverse_gram: Vec<Vec<f64>>,
    residual_variance: f64,
    degrees_of_freedom: usize,
}

impl Fit {
    /// `_basis`; `math.log` refuses a non-positive x as Python words it.
    fn basis(&self, x: f64) -> Result<Vec<f64>, StatsError> {
        match self.kind {
            FitKind::Log | FitKind::Power if x <= 0.0 => Err(StatsError::Unreachable(format!("expected a positive input, got {}", float_repr(x)))),
            FitKind::Log | FitKind::Power => Ok(vec![1.0, x.ln()]),
            _ => Ok((0..=self.degree).map(|k| ((x - self.center) / self.scale).powf(k as f64)).collect()),
        }
    }

    /// `back`: `math.exp` raises past the largest float where Rust's saturates.
    fn back(&self, y: f64) -> Result<f64, StatsError> {
        if !matches!(self.kind, FitKind::Exponential | FitKind::Power) {
            return Ok(y);
        }
        let out = y.exp();
        if out.is_infinite() && y.is_finite() { Err(StatsError::Unreachable("math range error".to_string())) } else { Ok(out) }
    }

    fn linear(&self, x: f64) -> Result<(f64, Vec<f64>), StatsError> {
        let row = self.basis(x)?;
        let terms: Vec<f64> = self.coefficients.iter().zip(&row).map(|(c, v)| c * v).collect();
        Ok((py_float_sum(&terms), row))
    }

    /// `Fit.predict`.
    pub fn predict(&self, x: f64) -> Result<f64, StatsError> {
        self.back(self.linear(x)?.0)
    }

    /// `Fit.interval`: the confidence or prediction band of `percent` at `x`, ordered `(low, high)`.
    pub fn interval(&self, x: f64, kind: IntervalKind, percent: f64) -> Result<(f64, f64), StatsError> {
        if self.degrees_of_freedom < 1 {
            return Err(StatsError::TooFewRows("an interval needs more rows than the fit has coefficients".to_string()));
        }
        let (center, row) = self.linear(x)?;
        let width = row.len();
        let terms: Vec<f64> = (0..width).flat_map(|i| (0..width).map(move |j| (i, j))).map(|(i, j)| row[i] * self.inverse_gram[i][j] * row[j]).collect();
        let leverage = py_float_sum(&terms);
        let variance = self.residual_variance * (leverage + if kind == IntervalKind::Prediction { 1.0 } else { 0.0 });
        let half = student_t_quantile(1.0 - (1.0 - percent / 100.0) / 2.0, self.degrees_of_freedom) * variance.max(0.0).sqrt();
        let (low, high) = (self.back(center - half)?, self.back(center + half)?);
        Ok((low.min(high), low.max(high)))
    }
}

/// `fit`: the least-squares `kind` fit of `ys` on `xs`; `order` is a polynomial's degree.
pub fn fit(kind: FitKind, order: Option<i64>, xs: &[f64], ys: &[f64]) -> Result<Fit, StatsError> {
    let kind_name = kind.as_str();
    let logged = matches!(kind, FitKind::Exponential | FitKind::Power);
    if logged && ys.iter().any(|y| *y <= 0.0) {
        return Err(StatsError::Fit(format!("a {kind_name} fit needs every y above zero")));
    }
    if matches!(kind, FitKind::Log | FitKind::Power) && xs.iter().any(|x| *x <= 0.0) {
        return Err(StatsError::Fit(format!("a {kind_name} fit needs every x above zero")));
    }
    let target: Vec<f64> = if logged { ys.iter().map(|y| y.ln()).collect() } else { ys.to_vec() };
    let degree = match kind {
        FitKind::Polynomial => order.and_then(|order| usize::try_from(order).ok()).ok_or_else(|| StatsError::Fit("the parser requires polynomial's order".to_string()))?,
        _ => 1,
    };
    let center = py_fsum(xs) / xs.len() as f64;
    // Equal xs leave a singular system, which the solve rejects.
    let spread = xs.iter().map(|x| (x - center).abs()).fold(0.0_f64, f64::max);
    let scale = if spread == 0.0 { 1.0 } else { spread };
    let mut fit = Fit { kind, center, scale, degree, coefficients: Vec::new(), inverse_gram: Vec::new(), residual_variance: 0.0, degrees_of_freedom: 0 };
    let rows = xs.iter().map(|x| fit.basis(*x)).collect::<Result<Vec<_>, _>>()?;
    let width = rows.first().map_or(0, Vec::len);
    if rows.len() < width {
        return Err(StatsError::TooFewRows(format!("a {kind_name} fit needs at least {width} plotted points")));
    }
    let gram: Vec<Vec<f64>> = (0..width).map(|i| (0..width).map(|j| py_float_sum(&rows.iter().map(|r| r[i] * r[j]).collect::<Vec<_>>())).collect()).collect();
    let inverse = invert(&gram)?;
    let moment: Vec<f64> = (0..width).map(|i| py_float_sum(&rows.iter().zip(&target).map(|(r, t)| r[i] * t).collect::<Vec<_>>())).collect();
    let coefficients: Vec<f64> = (0..width).map(|i| py_float_sum(&(0..width).map(|j| inverse[i][j] * moment[j]).collect::<Vec<_>>())).collect();
    let squares: Vec<f64> = rows
        .iter()
        .zip(&target)
        .map(|(r, t)| {
            let predicted = py_float_sum(&coefficients.iter().zip(r).map(|(c, v)| c * v).collect::<Vec<_>>());
            (t - predicted).powi(2)
        })
        .collect();
    let residual = py_float_sum(&squares);
    let degrees_of_freedom = rows.len() - width;
    fit.coefficients = coefficients;
    fit.inverse_gram = inverse;
    fit.residual_variance = if degrees_of_freedom > 0 { residual / degrees_of_freedom as f64 } else { 0.0 };
    fit.degrees_of_freedom = degrees_of_freedom;
    Ok(fit)
}

/// `_invert`: Gauss-Jordan inverse with partial pivoting.
fn invert(matrix: &[Vec<f64>]) -> Result<Vec<Vec<f64>>, StatsError> {
    let n = matrix.len();
    let mut work: Vec<Vec<f64>> = matrix.iter().enumerate().map(|(i, row)| row.iter().copied().chain((0..n).map(|j| if i == j { 1.0 } else { 0.0 })).collect()).collect();
    for col in 0..n {
        let mut pivot = col;
        for r in col + 1..n {
            if work[r][col].abs() > work[pivot][col].abs() {
                pivot = r;
            }
        }
        if work[pivot][col].abs() < 1e-12 * matrix[col][col].abs().max(1.0) {
            return Err(StatsError::TooFewRows("the plotted x values are too few or all the same".to_string()));
        }
        work.swap(col, pivot);
        let lead = work[col][col];
        work[col].iter_mut().for_each(|v| *v /= lead);
        for r in 0..n {
            if r != col && work[r][col] != 0.0 {
                let factor = work[r][col];
                let lead_row = work[col].clone();
                work[r].iter_mut().zip(&lead_row).for_each(|(a, b)| *a -= factor * b);
            }
        }
    }
    Ok(work.into_iter().map(|row| row[n..].to_vec()).collect())
}

/// `student_t_quantile`: the `p` quantile of Student's t with `df` degrees of freedom, by bisection.
pub fn student_t_quantile(p: f64, df: usize) -> f64 {
    let (mut low, mut high) = (0.0_f64, 1.0_f64);
    while student_t_cdf(high, df) < p {
        high *= 2.0;
    }
    for _ in 0..200 {
        let mid = (low + high) / 2.0;
        if student_t_cdf(mid, df) < p {
            low = mid;
        } else {
            high = mid;
        }
    }
    (low + high) / 2.0
}

fn student_t_cdf(t: f64, df: usize) -> f64 {
    let df = df as f64;
    1.0 - 0.5 * incomplete_beta(df / 2.0, 0.5, df / (df + t * t))
}

/// Regularized incomplete beta `I_x(a, b)`, by Lentz's continued fraction.
fn incomplete_beta(a: f64, b: f64, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let front = (libm::lgamma(a + b) - libm::lgamma(a) - libm::lgamma(b) + a * x.ln() + b * (-x).ln_1p()).exp();
    if x > (a + 1.0) / (a + b + 2.0) {
        return 1.0 - incomplete_beta(b, a, 1.0 - x);
    }
    const TINY: f64 = 1e-300;
    let guard = |v: f64| if v.abs() > TINY { v } else { TINY };
    let (mut c, mut d) = (1.0_f64, 1.0 - (a + b) * x / (a + 1.0));
    d = 1.0 / guard(d);
    let mut result = d;
    for m in 1..300 {
        let m = f64::from(m);
        for numerator in [m * (b - m) * x / ((a + 2.0 * m - 1.0) * (a + 2.0 * m)), -(a + m) * (a + b + m) * x / ((a + 2.0 * m) * (a + 2.0 * m + 1.0))] {
            d = 1.0 + numerator * d;
            d = 1.0 / guard(d);
            c = 1.0 + numerator / c;
            c = guard(c);
            result *= c * d;
        }
        if (c * d - 1.0).abs() < 1e-15 {
            break;
        }
    }
    front * result / a
}
