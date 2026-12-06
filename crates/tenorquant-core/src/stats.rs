//! Monte Carlo summary statistics, deterministic parallel path reduction, and orthogonal basis
//! least-squares regression for Longstaff–Schwartz early exercise (`CO03`).

use crate::{Error, Matrix, Result, compensated_sum, parallel};

/// Online Welford accumulator computing sample mean, variance, and Monte Carlo standard error.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct SampleStats {
    count: usize,
    mean: f64,
    m2: f64,
}

impl SampleStats {
    /// Creates an empty accumulator.
    pub const fn new() -> Self {
        Self {
            count: 0,
            mean: 0.0,
            m2: 0.0,
        }
    }

    /// Computes summary statistics from a non-empty slice using compensated summation for the mean
    /// so order-fixed reductions stay accurate to machine precision.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] if `samples` is empty or contains non-finite values.
    pub fn from_slice(samples: &[f64]) -> Result<Self> {
        if samples.is_empty() || samples.iter().any(|x| !x.is_finite()) {
            return Err(Error::InvalidInput(
                "SampleStats::from_slice requires non-empty finite samples".into(),
            ));
        }
        let n = samples.len();
        let mean = compensated_sum(samples.iter().copied()) / (n as f64);
        let sq_diffs: Vec<f64> = samples
            .iter()
            .map(|&x| {
                let d = x - mean;
                d * d
            })
            .collect();
        let m2 = compensated_sum(sq_diffs);
        Ok(Self { count: n, mean, m2 })
    }

    /// Incorporates one finite observation via Welford's recurrence.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] if `x` is non-finite.
    pub fn push(&mut self, x: f64) -> Result<()> {
        if !x.is_finite() {
            return Err(Error::InvalidInput(
                "SampleStats::push received non-finite observation".into(),
            ));
        }
        self.count += 1;
        let delta = x - self.mean;
        self.mean += delta / (self.count as f64);
        let delta2 = x - self.mean;
        self.m2 += delta * delta2;
        Ok(())
    }

    /// Number of observations accumulated.
    pub const fn count(&self) -> usize {
        self.count
    }

    /// Sample mean (`0.0` if empty).
    pub const fn mean(&self) -> f64 {
        self.mean
    }

    /// Unbiased sample variance (`0.0` when `count < 2`).
    pub fn variance(&self) -> f64 {
        if self.count < 2 {
            0.0
        } else {
            self.m2 / ((self.count - 1) as f64)
        }
    }

    /// Sample standard deviation.
    pub fn std_dev(&self) -> f64 {
        self.variance().sqrt()
    }

    /// Standard error of the mean `std_dev / sqrt(count)` (`0.0` when `count < 2`).
    pub fn standard_error(&self) -> f64 {
        if self.count < 2 {
            0.0
        } else {
            (self.variance() / (self.count as f64)).sqrt()
        }
    }
}

/// Evaluates `count` Monte Carlo paths in parallel natively (or sequentially in WebAssembly) and
/// reduces them in strictly fixed index order `0..count` via [`SampleStats::from_slice`] so the
/// Monte Carlo estimate and standard error are **bit-identical** regardless of thread count.
///
/// # Errors
///
/// Propagates any path error or empty-count error.
pub fn simulate_deterministic_mc<F>(count: usize, evaluate_path: F) -> Result<SampleStats>
where
    F: Fn(usize) -> Result<f64> + Sync + Send,
{
    if count == 0 {
        return Err(Error::InvalidInput(
            "simulate_deterministic_mc requires count >= 1".into(),
        ));
    }
    let indices: Vec<usize> = (0..count).collect();
    let values = parallel::try_map(&indices, |&idx| evaluate_path(idx))?;
    SampleStats::from_slice(&values)
}

/// Polynomial basis family used for Longstaff–Schwartz (2001) conditional expectation regression.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BasisKind {
    /// Standard monomials `1, x, x^2, ..., x^degree` (plus pairwise cross-terms in multi-D).
    Monomial {
        /// Maximum polynomial total degree (`>= 0`).
        degree: usize,
    },
    /// Probabilist/Laguerre polynomials `L_0(x), ..., L_degree(x)` (`L_0=1, L_1=1-x, ...`).
    Laguerre {
        /// Maximum Laguerre polynomial order (`>= 0`).
        degree: usize,
    },
    /// Exponentially damped Laguerre basis `[1, exp(-x/2)*L_0(x), ..., exp(-x/2)*L_degree(x)]`
    /// from Longstaff & Schwartz (2001) Eq. (3).
    WeightedLaguerre {
        /// Maximum damped Laguerre order (`>= 1`).
        degree: usize,
    },
}

///Evaluates the 1D basis vector for `x` under `kind`.
pub fn evaluate_1d_basis(kind: BasisKind, x: f64) -> Vec<f64> {
    match kind {
        BasisKind::Monomial { degree } => {
            let mut out = Vec::with_capacity(degree + 1);
            let mut p = 1.0_f64;
            for _ in 0..=degree {
                out.push(p);
                p *= x;
            }
            out
        }
        BasisKind::Laguerre { degree } => laguerre_values(degree, x),
        BasisKind::WeightedLaguerre { degree } => {
            let lags = laguerre_values(degree, x);
            let damp = libm::exp(-0.5 * x.clamp(-40.0, 40.0));
            let mut out = Vec::with_capacity(degree + 2);
            out.push(1.0);
            for l in lags {
                out.push(damp * l);
            }
            out
        }
    }
}

/// Evaluates a multi-dimensional total-degree basis vector at `state` (`1`, univariate basis terms
/// up to `degree`, and pairwise products `x_i * x_j` when `degree >= 2`).
pub fn evaluate_nd_basis(kind: BasisKind, state: &[f64]) -> Vec<f64> {
    if state.len() == 1 {
        return evaluate_1d_basis(kind, state[0]);
    }
    let degree = match kind {
        BasisKind::Monomial { degree }
        | BasisKind::Laguerre { degree }
        | BasisKind::WeightedLaguerre { degree } => degree,
    };
    let mut out = vec![1.0];
    for &x in state {
        let uni = evaluate_1d_basis(kind, x);
        // Skip constant `1.0` term on each univariate coordinate to avoid collinear constant columns
        out.extend(uni.into_iter().skip(1));
    }
    if degree >= 2 {
        for i in 0..state.len() {
            for j in (i + 1)..state.len() {
                out.push(state[i] * state[j]);
            }
        }
    }
    out
}

fn laguerre_values(degree: usize, x: f64) -> Vec<f64> {
    let mut out = Vec::with_capacity(degree + 1);
    out.push(1.0);
    if degree >= 1 {
        out.push(1.0 - x);
    }
    for k in 1..degree {
        let kf = k as f64;
        let next = ((2.0 * kf + 1.0 - x) * out[k] - kf * out[k - 1]) / (kf + 1.0);
        out.push(next);
    }
    out
}

/// Fitted least-squares polynomial continuation surface $\hat{C}(x) = \sum_j \beta_j \phi_j(x)$.
#[derive(Debug, Clone)]
pub struct BasisRegression {
    kind: BasisKind,
    dimension: usize,
    means: Vec<f64>,
    scales: Vec<f64>,
    coefficients: Vec<f64>,
}

impl BasisRegression {
    /// Fits a truncated-SVD least-squares basis regression of `targets` ($Y_i$) onto `states`
    /// ($X_i \in \mathbb{R}^d$), standardizing state coordinates so high-order bases remain
    /// well-conditioned and gracefully truncating collinear singular values (`< 1e-10 * sigma_max`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] if `states` and `targets` are empty or mismatched.
    pub fn fit(kind: BasisKind, states: &[Vec<f64>], targets: &[f64]) -> Result<Self> {
        let n = targets.len();
        if n == 0 || states.len() != n {
            return Err(Error::InvalidInput(
                "BasisRegression::fit requires matching non-empty states and targets".into(),
            ));
        }
        let dim = states[0].len();
        if dim == 0 || states.iter().any(|s| s.len() != dim) {
            return Err(Error::InvalidInput(
                "BasisRegression::fit requires consistent positive state dimension".into(),
            ));
        }

        let mut means = vec![0.0; dim];
        let mut scales = vec![1.0; dim];
        if !matches!(kind, BasisKind::WeightedLaguerre { .. }) {
            for j in 0..dim {
                let m = states.iter().map(|s| s[j]).sum::<f64>() / (n as f64);
                let var = states
                    .iter()
                    .map(|s| {
                        let d = s[j] - m;
                        d * d
                    })
                    .sum::<f64>()
                    / (n.max(1) as f64);
                means[j] = m;
                scales[j] = var.sqrt().max(1e-8);
            }
        } else {
            for j in 0..dim {
                let scale = (states.iter().map(|s| s[j].abs()).sum::<f64>() / (n as f64)).max(1e-8);
                scales[j] = scale;
            }
        }

        let sample0: Vec<f64> = (0..dim)
            .map(|j| (states[0][j] - means[j]) / scales[j])
            .collect();
        let cols = evaluate_nd_basis(kind, &sample0).len();
        let mut flat = Vec::with_capacity(n * cols);
        let mut norm_buf = vec![0.0; dim];
        for s in states {
            for j in 0..dim {
                norm_buf[j] = (s[j] - means[j]) / scales[j];
            }
            flat.extend(evaluate_nd_basis(kind, &norm_buf));
        }

        let design = Matrix::new(n, cols, flat)?;
        let svd = design.svd()?;
        let sigma_max = svd.singular_values.first().copied().unwrap_or(0.0);
        if sigma_max <= 1e-14 {
            let avg = targets.iter().sum::<f64>() / (n as f64);
            let mut coeffs = vec![0.0; cols];
            coeffs[0] = avg;
            return Ok(Self {
                kind,
                dimension: dim,
                means,
                scales,
                coefficients: coeffs,
            });
        }
        let cutoff = sigma_max * 1e-10;
        // Compute truncated pseudoinverse `V * Sigma^+ * U^T * targets`
        let u = &svd.u;
        let v = &svd.v;
        let k_rank = svd.singular_values.len();
        let mut coeffs = vec![0.0; cols];
        for r in 0..k_rank {
            let s_val = svd.singular_values[r];
            if s_val <= cutoff {
                continue;
            }
            let mut ut_y = 0.0_f64;
            for (i, &target_val) in targets.iter().enumerate().take(n) {
                ut_y += u.get(i, r)? * target_val;
            }
            let weight = ut_y / s_val;
            for (c, coeff) in coeffs.iter_mut().enumerate().take(cols) {
                *coeff += v.get(c, r)? * weight;
            }
        }

        Ok(Self {
            kind,
            dimension: dim,
            means,
            scales,
            coefficients: coeffs,
        })
    }

    /// Evaluates the fitted continuation value at `state`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidInput`] if `state.len() != self.dimension`.
    pub fn predict(&self, state: &[f64]) -> Result<f64> {
        if state.len() != self.dimension {
            return Err(Error::InvalidInput(
                "BasisRegression::predict state dimension mismatch".into(),
            ));
        }
        let norm: Vec<f64> = (0..self.dimension)
            .map(|j| (state[j] - self.means[j]) / self.scales[j])
            .collect();
        let basis = evaluate_nd_basis(self.kind, &norm);
        Ok(basis
            .iter()
            .zip(&self.coefficients)
            .map(|(b, c)| b * c)
            .sum())
    }

    /// Regression basis coefficients.
    pub fn coefficients(&self) -> &[f64] {
        &self.coefficients
    }
}
