//! Historical and parametric market-risk measures, EWMA/PCA covariance analytics, full-revaluation
//! historical simulation, stress scenario templates, and VaR backtesting (`AN03`).

use std::collections::BTreeMap;

use tenorquant_core::{Currency, Date, Dual, Matrix};
use tenorquant_data::{
    MarketHistory, MarketSnapshot, MissingHistoryPolicy, QuoteKey, ReturnTransform, SnapshotBuilder,
};
use tenorquant_market::{
    Error, MarketContext, Result, SolverProgram, SolverStage, solve, solve_chain,
};
use tenorquant_pricing::Priceable;

use crate::Portfolio;

/// A loss-distribution summary. P&L gains are positive; losses are negative P&L.
#[derive(Debug, Clone, PartialEq)]
pub struct VarResult {
    /// Confidence level, such as `0.95`.
    pub confidence: f64,
    /// Positive loss at the selected tail threshold, or a negative value for a profitable tail.
    pub value_at_risk: f64,
    /// Mean loss in the selected tail, at least `value_at_risk` up to floating-point rounding.
    pub expected_shortfall: f64,
    /// Number of historical observations, or `None` for an analytic distribution.
    pub observations: Option<usize>,
}

/// Computes empirical historical VaR and expected shortfall from P&L observations.
///
/// Losses are `-pnl`. The tail contains `max(1, ceil((1-confidence) × n))` largest losses;
/// VaR is the smallest loss in that tail and expected shortfall is its arithmetic mean. This
/// explicit empirical rule avoids interpolating between observations.
///
/// # Errors
///
/// Returns an error for empty/non-finite observations or a confidence outside `(0, 1)`.
pub fn historical_var(pnl: &[f64], confidence: f64) -> Result<VarResult> {
    validate_confidence(confidence)?;
    if pnl.is_empty() || pnl.iter().any(|value| !value.is_finite()) {
        return Err(Error::InvalidSpecification(
            "historical VaR requires finite, non-empty P&L observations".into(),
        ));
    }
    let mut losses: Vec<f64> = pnl.iter().map(|value| -value).collect();
    losses.sort_by(f64::total_cmp);
    let raw_tail_count = (1.0 - confidence) * losses.len() as f64;
    let rounded_tail_count = raw_tail_count.round();
    let tail_count =
        if (raw_tail_count - rounded_tail_count).abs() <= 1e-12 * raw_tail_count.abs().max(1.0) {
            rounded_tail_count
        } else {
            raw_tail_count.ceil()
        }
        .max(1.0) as usize;
    let tail_count = tail_count.min(losses.len());
    let start = losses.len() - tail_count;
    let value_at_risk = losses.get(start).copied().ok_or_else(|| {
        Error::InvalidSpecification("historical VaR tail index is unavailable".into())
    })?;
    let expected_shortfall = losses
        .get(start..)
        .ok_or_else(|| Error::InvalidSpecification("historical VaR tail is unavailable".into()))?
        .iter()
        .sum::<f64>()
        / tail_count as f64;
    Ok(VarResult {
        confidence,
        value_at_risk,
        expected_shortfall,
        observations: Some(losses.len()),
    })
}

/// Computes analytic normal-distribution VaR and expected shortfall for portfolio P&L.
///
/// If `X ~ N(mean_pnl, variance_pnl)`, then `VaR = -mean + zσ` and
/// `ES = -mean + σφ(z)/(1-confidence)`, where `z = Φ⁻¹(confidence)`.
///
/// # Errors
///
/// Returns an error for invalid moments or confidence.
pub fn parametric_var(mean_pnl: f64, variance_pnl: f64, confidence: f64) -> Result<VarResult> {
    validate_confidence(confidence)?;
    if !mean_pnl.is_finite() || !variance_pnl.is_finite() || variance_pnl < 0.0 {
        return Err(Error::InvalidSpecification(
            "parametric VaR requires finite mean and non-negative variance".into(),
        ));
    }
    let z = normal_quantile(confidence)?;
    let standard_deviation = variance_pnl.sqrt();
    let density = normal_pdf(z);
    Ok(VarResult {
        confidence,
        value_at_risk: -mean_pnl + z * standard_deviation,
        expected_shortfall: -mean_pnl + standard_deviation * density / (1.0 - confidence),
        observations: None,
    })
}

/// Computes parametric VaR and ES for weighted factor P&L means and a covariance matrix.
///
/// `weights` are P&L exposures, so negative weights represent short exposure. The calculation
/// forms `μ = wᵀm` and `σ² = wᵀΣw` and then delegates to [`parametric_var`].
///
/// # Errors
///
/// Returns an error for incompatible dimensions, non-finite values, or a negative portfolio
/// variance beyond numerical round-off.
pub fn covariance_var(
    means: &[f64],
    covariance: &Matrix,
    weights: &[f64],
    confidence: f64,
) -> Result<VarResult> {
    if means.is_empty()
        || means.len() != weights.len()
        || covariance.rows() != means.len()
        || covariance.columns() != means.len()
        || means.iter().chain(weights).any(|value| !value.is_finite())
    {
        return Err(Error::InvalidSpecification(
            "covariance VaR dimensions or inputs are invalid".into(),
        ));
    }
    let mean = means
        .iter()
        .zip(weights)
        .map(|(value, weight)| value * weight)
        .sum::<f64>();
    let mut variance = 0.0;
    for row in 0..means.len() {
        for column in 0..means.len() {
            variance += weights.get(row).ok_or_else(index_error)?
                * weights.get(column).ok_or_else(index_error)?
                * covariance.get(row, column)?;
        }
    }
    if variance < -1e-10 {
        return Err(Error::InvalidSpecification(
            "covariance matrix produces a negative portfolio variance".into(),
        ));
    }
    parametric_var(mean, variance.max(0.0), confidence)
}

/// How a quote is transformed by a scenario shock.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ShockType {
    /// Add the shock amount in canonical quote units.
    Absolute,
    /// Multiply by `1 + amount`; the amount must be greater than `-1` for invertibility.
    Relative,
    /// Evaluate `(quote + shift) × exp(amount) - shift`.
    ShiftedLog {
        /// Positive or negative additive shift used before the logarithmic return.
        shift: f64,
    },
}

/// One quote-keyed deterministic shock.
#[derive(Debug, Clone, PartialEq)]
pub struct QuoteShock {
    /// Quote to transform.
    pub key: QuoteKey,
    /// Transformation and its parameters.
    pub shock_type: ShockType,
    /// Absolute increment, relative return, or log return according to `shock_type`.
    pub amount: f64,
}

/// A named collection of quote shocks.
#[derive(Debug, Clone, PartialEq)]
pub struct Scenario {
    /// Stable scenario name used in reports.
    pub name: String,
    /// Shocks in application order; each quote may occur at most once.
    pub shocks: Vec<QuoteShock>,
}

impl Scenario {
    /// Returns a scenario that reverses every shock, where mathematically invertible.
    ///
    /// # Errors
    ///
    /// Returns an error for a non-finite shock or a relative shock at or below `-1`.
    pub fn inverse(&self) -> Result<Self> {
        let mut shocks = Vec::with_capacity(self.shocks.len());
        for shock in &self.shocks {
            if !shock.amount.is_finite() {
                return Err(Error::InvalidSpecification(
                    "scenario shock amount must be finite".into(),
                ));
            }
            let amount = match shock.shock_type {
                ShockType::Absolute | ShockType::ShiftedLog { .. } => -shock.amount,
                ShockType::Relative => {
                    if shock.amount <= -1.0 {
                        return Err(Error::InvalidSpecification(
                            "relative scenario shocks must be greater than -1".into(),
                        ));
                    }
                    -shock.amount / (1.0 + shock.amount)
                }
            };
            shocks.push(QuoteShock {
                key: shock.key.clone(),
                shock_type: shock.shock_type,
                amount,
            });
        }
        Ok(Self {
            name: format!("{} inverse", self.name),
            shocks,
        })
    }
}

/// Applies a scenario to a snapshot without mutating the original or losing quote metadata.
///
/// All original quotes and fixings are retained in deterministic order. Missing shock keys,
/// duplicate shock keys, non-finite results, and invalid shifted-log domains return errors.
///
/// # Errors
///
/// Propagates snapshot validation errors and reports invalid scenario transformations.
pub fn apply_scenario(snapshot: &MarketSnapshot, scenario: &Scenario) -> Result<MarketSnapshot> {
    let mut shocks = BTreeMap::new();
    for shock in &scenario.shocks {
        if shocks.insert(&shock.key, shock).is_some() {
            return Err(Error::InvalidSpecification(format!(
                "scenario contains duplicate shock for {}",
                shock.key
            )));
        }
        if snapshot.quote(&shock.key).is_none() {
            return Err(Error::MissingData(format!("scenario quote {}", shock.key)));
        }
    }
    let mut builder = SnapshotBuilder::new(snapshot.as_of().clone());
    for (key, quote) in snapshot.quotes() {
        let value = if let Some(shock) = shocks.get(key) {
            transform_quote(quote.value, shock)?
        } else {
            quote.value
        };
        let mut changed = quote.clone();
        changed.value = value;
        builder = builder.with_canonical_quote(key.clone(), changed)?;
    }
    for (index, date, fixing) in snapshot.fixings().publications() {
        builder = builder.with_fixing(index, date, fixing)?;
    }
    Ok(builder.build(snapshot.reference_data_version())?)
}

/// Result of a deterministic full-revaluation scenario.
#[derive(Debug, Clone, PartialEq)]
pub struct ScenarioResult {
    /// Scenario that was applied.
    pub scenario: Scenario,
    /// Unshocked instrument PV.
    pub base_pv: f64,
    /// Shocked instrument PV after a complete solve.
    pub shocked_pv: f64,
    /// `shocked_pv - base_pv`.
    pub pnl: f64,
    /// Rebuilt shocked snapshot.
    pub shocked_snapshot: MarketSnapshot,
}

/// Re-solves and reprices an instrument under one deterministic quote scenario.
///
/// # Errors
///
/// Propagates scenario, calibration, and pricing errors. Failed scenarios are returned, never
/// silently dropped or replaced by a first-order approximation.
pub fn run_scenario<P: Priceable>(
    instrument: &P,
    program: &SolverProgram<Dual>,
    base_snapshot: &MarketSnapshot,
    scenario: &Scenario,
    context: &MarketContext,
) -> Result<ScenarioResult> {
    let base_solved = solve(program.clone(), base_snapshot, context)?;
    let base_pv = instrument.price(&base_solved.market, context)?.pv().value();
    let shocked_snapshot = apply_scenario(base_snapshot, scenario)?;
    let shocked_solved = solve(program.clone(), &shocked_snapshot, context)?;
    let shocked_pv = instrument
        .price(&shocked_solved.market, context)?
        .pv()
        .value();
    Ok(ScenarioResult {
        scenario: scenario.clone(),
        base_pv,
        shocked_pv,
        pnl: shocked_pv - base_pv,
        shocked_snapshot,
    })
}

/// A scenario that could not be valued, retained with its error for reporting.
#[derive(Debug, Clone, PartialEq)]
pub struct ScenarioFailure {
    /// Scenario that was rejected.
    pub scenario: Scenario,
    /// Human-readable calibration, pricing, or transformation error.
    pub error: String,
}

/// One entry in a scenario batch, preserving the input position.
#[derive(Debug, Clone, PartialEq)]
pub enum ScenarioOutcome {
    /// Full revaluation succeeded.
    Success(ScenarioResult),
    /// Full revaluation failed and the scenario is explicitly rejected.
    Rejected(ScenarioFailure),
}

/// Ordered outcomes for a scenario batch.
#[derive(Debug, Clone, PartialEq)]
pub struct ScenarioBatch {
    /// One outcome for every input scenario, in the original order.
    pub outcomes: Vec<ScenarioOutcome>,
}

impl ScenarioBatch {
    /// Returns P&L in input order, using `None` for rejected scenarios.
    ///
    /// A rejected scenario is never represented as zero P&L or silently removed from the report.
    pub fn pnl(&self) -> Vec<Option<f64>> {
        self.outcomes
            .iter()
            .map(|outcome| match outcome {
                ScenarioOutcome::Success(result) => Some(result.pnl),
                ScenarioOutcome::Rejected(_) => None,
            })
            .collect()
    }

    /// Returns true only when every scenario was valued successfully.
    pub fn is_complete(&self) -> bool {
        self.outcomes
            .iter()
            .all(|outcome| matches!(outcome, ScenarioOutcome::Success(_)))
    }
}

/// Evaluates every scenario independently and retains both successes and failures.
///
/// This reporting API is deliberately not all-or-nothing: successful scenarios remain available
/// alongside explicit rejection records. Use [`scenario_pnl`] when a complete P&L vector is
/// required and any failed scenario should abort the operation.
pub fn evaluate_scenarios<P: Priceable>(
    instrument: &P,
    program: &SolverProgram<Dual>,
    base_snapshot: &MarketSnapshot,
    scenarios: &[Scenario],
    context: &MarketContext,
) -> ScenarioBatch {
    let outcomes = scenarios
        .iter()
        .map(
            |scenario| match run_scenario(instrument, program, base_snapshot, scenario, context) {
                Ok(result) => ScenarioOutcome::Success(result),
                Err(error) => ScenarioOutcome::Rejected(ScenarioFailure {
                    scenario: scenario.clone(),
                    error: error.to_string(),
                }),
            },
        )
        .collect();
    ScenarioBatch { outcomes }
}

/// Returns full-revaluation P&L for scenarios in caller-supplied order.
///
/// # Errors
///
/// Stops at the first failed scenario and returns its error; no observations are discarded.
pub fn scenario_pnl<P: Priceable>(
    instrument: &P,
    program: &SolverProgram<Dual>,
    base_snapshot: &MarketSnapshot,
    scenarios: &[Scenario],
    context: &MarketContext,
) -> Result<Vec<f64>> {
    scenarios
        .iter()
        .map(|scenario| {
            run_scenario(instrument, program, base_snapshot, scenario, context)
                .map(|result| result.pnl)
        })
        .collect()
}

fn transform_quote(value: f64, shock: &QuoteShock) -> Result<f64> {
    if !value.is_finite() || !shock.amount.is_finite() {
        return Err(Error::InvalidSpecification(
            "scenario quotes and shock amounts must be finite".into(),
        ));
    }
    let result = match shock.shock_type {
        ShockType::Absolute => value + shock.amount,
        ShockType::Relative => {
            if shock.amount <= -1.0 {
                return Err(Error::InvalidSpecification(
                    "relative scenario shocks must be greater than -1".into(),
                ));
            }
            value * (1.0 + shock.amount)
        }
        ShockType::ShiftedLog { shift } => {
            if !shift.is_finite() || value + shift <= 0.0 {
                return Err(Error::InvalidSpecification(
                    "shifted-log scenario requires quote + shift > 0".into(),
                ));
            }
            (value + shift) * shock.amount.exp() - shift
        }
    };
    if !result.is_finite() {
        return Err(Error::InvalidSpecification(
            "scenario transformation produced a non-finite quote".into(),
        ));
    }
    Ok(result)
}

fn validate_confidence(confidence: f64) -> Result<()> {
    if !confidence.is_finite() || !(0.0..1.0).contains(&confidence) {
        return Err(Error::InvalidSpecification(
            "VaR confidence must lie strictly between zero and one".into(),
        ));
    }
    Ok(())
}

fn normal_pdf(value: f64) -> f64 {
    (-0.5 * value * value).exp() / (2.0 * std::f64::consts::PI).sqrt()
}

fn normal_cdf(value: f64) -> f64 {
    0.5 * (1.0 + libm::erf(value / std::f64::consts::SQRT_2))
}

// Acklam's inverse-normal approximation followed by one Halley correction. The correction uses
// the same libm error function as the rest of the numerical stack and does not require a dependency.
fn normal_quantile(probability: f64) -> Result<f64> {
    if !probability.is_finite() || !(0.0..1.0).contains(&probability) {
        return Err(Error::InvalidSpecification(
            "normal quantile probability must lie strictly between zero and one".into(),
        ));
    }
    let a = [
        -3.969683028665376e1,
        2.209460984245205e2,
        -2.759285104469687e2,
        1.383_577_518_672_69e2,
        -3.066479806614716e1,
        2.506628277459239,
    ];
    let b = [
        -5.447609879822406e1,
        1.615858368580409e2,
        -1.556989798598866e2,
        6.680131188771972e1,
        -1.328068155288572e1,
    ];
    let c = [
        -7.784894002430293e-3,
        -3.223964580411365e-1,
        -2.400758277161838,
        -2.549732539343734,
        4.374664141464968,
        2.938163982698783,
    ];
    let d = [
        7.784695709041462e-3,
        3.224671290700398e-1,
        2.445134137142996,
        3.754408661907416,
    ];
    let mut value = if probability < 0.02425 {
        let q = (-2.0 * probability.ln()).sqrt();
        poly(&c, q) / (poly(&d, q) * q + 1.0)
    } else if probability > 0.97575 {
        let q = (-2.0 * (1.0 - probability).ln()).sqrt();
        -poly(&c, q) / (poly(&d, q) * q + 1.0)
    } else {
        let q = probability - 0.5;
        let r = q * q;
        poly(&a, r) * q / (poly(&b, r) * r + 1.0)
    };
    let error = normal_cdf(value) - probability;
    let step = error / normal_pdf(value);
    value -= step / (1.0 + 0.5 * value * step);
    if value.is_finite() {
        Ok(value)
    } else {
        Err(Error::NotConverged(
            "normal quantile failed to converge".into(),
        ))
    }
}

fn poly(coefficients: &[f64], value: f64) -> f64 {
    coefficients.iter().fold(0.0, |accumulator, coefficient| {
        accumulator * value + coefficient
    })
}

fn index_error() -> Error {
    Error::InvalidSpecification("market-risk vector index is unavailable".into())
}

/// Computes sample means and the unbiased `1 / (N - 1)` sample covariance matrix over `N >= 2`
/// chronological `D`-dimensional observation rows.
///
/// # Errors
///
/// Returns an error if `observations.len() < 2`, dimension `D == 0`, row lengths differ, or any
/// entry is non-finite.
pub fn sample_covariance(observations: &[Vec<f64>]) -> Result<(Vec<f64>, Matrix)> {
    let n = observations.len();
    let Some(first) = observations.first() else {
        return Err(Error::InvalidSpecification(
            "sample_covariance requires at least two observations".into(),
        ));
    };
    let dim = first.len();
    if n < 2 || dim == 0 {
        return Err(Error::InvalidSpecification(
            "sample_covariance requires at least two non-empty observations".into(),
        ));
    }
    for row in observations {
        if row.len() != dim || row.iter().any(|v| !v.is_finite()) {
            return Err(Error::InvalidSpecification(
                "sample_covariance rows must share identical dimension and finite values".into(),
            ));
        }
    }
    let inv_n = 1.0 / (n as f64);
    let mut means = vec![0.0; dim];
    for row in observations {
        for (j, &val) in row.iter().enumerate() {
            *means.get_mut(j).ok_or_else(index_error)? += val * inv_n;
        }
    }
    let scale = 1.0 / ((n - 1) as f64);
    let mut cov = vec![0.0; dim * dim];
    for row in observations {
        for i in 0..dim {
            let di = row.get(i).ok_or_else(index_error)? - means.get(i).ok_or_else(index_error)?;
            for j in i..dim {
                let dj =
                    row.get(j).ok_or_else(index_error)? - means.get(j).ok_or_else(index_error)?;
                *cov.get_mut(i * dim + j).ok_or_else(index_error)? += di * dj * scale;
            }
        }
    }
    for i in 0..dim {
        for j in 0..i {
            let sym = *cov.get(j * dim + i).ok_or_else(index_error)?;
            *cov.get_mut(i * dim + j).ok_or_else(index_error)? = sym;
        }
    }
    Ok((means, Matrix::new(dim, dim, cov)?))
}

/// Computes exponentially weighted moving-average (EWMA) means and covariance matrix with decay
/// factor `lambda` in `(0, 1)` (e.g. `0.94` for daily RiskMetrics).
///
/// Normalized weights `w_t proportional to lambda^(N - 1 - t)` sum to `1.0`, giving highest weight
/// to the most recent observation `observations[N - 1]`.
///
/// # Errors
///
/// Returns an error if `lambda` is outside `(0, 1)`, `observations.len() < 2`, or rows are invalid.
pub fn ewma_covariance(observations: &[Vec<f64>], lambda: f64) -> Result<(Vec<f64>, Matrix)> {
    if !lambda.is_finite() || !(0.0..1.0).contains(&lambda) {
        return Err(Error::InvalidSpecification(
            "EWMA decay lambda must lie strictly in (0, 1)".into(),
        ));
    }
    let n = observations.len();
    let Some(first) = observations.first() else {
        return Err(Error::InvalidSpecification(
            "ewma_covariance requires at least two observations".into(),
        ));
    };
    let dim = first.len();
    if n < 2 || dim == 0 {
        return Err(Error::InvalidSpecification(
            "ewma_covariance requires at least two non-empty observations".into(),
        ));
    }
    for row in observations {
        if row.len() != dim || row.iter().any(|v| !v.is_finite()) {
            return Err(Error::InvalidSpecification(
                "ewma_covariance rows must share identical dimension and finite values".into(),
            ));
        }
    }
    let mut raw_weights = vec![0.0; n];
    let mut power = 1.0_f64;
    let mut weight_sum = 0.0_f64;
    for idx in (0..n).rev() {
        *raw_weights.get_mut(idx).ok_or_else(index_error)? = power;
        weight_sum += power;
        power *= lambda;
    }
    let mut weights = Vec::with_capacity(n);
    for w in raw_weights {
        weights.push(w / weight_sum);
    }

    let mut means = vec![0.0; dim];
    for (row, &w) in observations.iter().zip(&weights) {
        for (j, &val) in row.iter().enumerate() {
            *means.get_mut(j).ok_or_else(index_error)? += w * val;
        }
    }
    let mut cov = vec![0.0; dim * dim];
    for (row, &w) in observations.iter().zip(&weights) {
        for i in 0..dim {
            let di = row.get(i).ok_or_else(index_error)? - means.get(i).ok_or_else(index_error)?;
            for j in i..dim {
                let dj =
                    row.get(j).ok_or_else(index_error)? - means.get(j).ok_or_else(index_error)?;
                *cov.get_mut(i * dim + j).ok_or_else(index_error)? += w * di * dj;
            }
        }
    }
    for i in 0..dim {
        for j in 0..i {
            let sym = *cov.get(j * dim + i).ok_or_else(index_error)?;
            *cov.get_mut(i * dim + j).ok_or_else(index_error)? = sym;
        }
    }
    Ok((means, Matrix::new(dim, dim, cov)?))
}

/// Deterministic Principal Component Analysis (PCA) eigendecomposition of a symmetric PSD
/// covariance matrix.
#[derive(Debug, Clone, PartialEq)]
pub struct PcaDecomposition {
    /// Non-negative eigenvalues sorted in descending order `lambda_1 >= lambda_2 >= ...`.
    pub eigenvalues: Vec<f64>,
    /// Share of total variance explained by each component (`lambda_k / trace(Sigma)`).
    pub explained_variance_ratio: Vec<f64>,
    /// Cumulative variance ratio through component `k`.
    pub cumulative_variance_ratio: Vec<f64>,
    /// Orthonormal eigenvector matrix whose column `k` is principal component `k`, oriented so its
    /// largest-magnitude coordinate is strictly positive.
    pub loadings: Matrix,
}

/// Projection of a first-order sensitivity vector onto principal components (`PC1`, `PC2`, `PC3`...).
#[derive(Debug, Clone, PartialEq)]
pub struct PcaRiskProjection {
    /// Directional loading `g_k = v_k^T * sensitivities` on each principal component.
    pub pc_exposures: Vec<f64>,
    /// 1-sigma P&L standard deviation `|g_k| * sqrt(lambda_k)` per component.
    pub pc_std_devs: Vec<f64>,
    /// Fraction of total factor variance contributed by each component.
    pub variance_shares: Vec<f64>,
    /// Total 1-sigma portfolio standard deviation `sqrt(sum_k g_k^2 * lambda_k)`.
    pub total_std_dev: f64,
}

/// Computes deterministic symmetric Jacobi PCA of a symmetric positive-semidefinite covariance matrix.
///
/// # Errors
///
/// Returns an error if `covariance` is empty, non-square, asymmetric beyond `1e-10`, or has a
/// negative eigenvalue below `-1e-10`.
pub fn pca_covariance(covariance: &Matrix) -> Result<PcaDecomposition> {
    let n = covariance.rows();
    if n == 0 || covariance.columns() != n {
        return Err(Error::InvalidSpecification(
            "pca_covariance requires a non-empty square matrix".into(),
        ));
    }
    let mut a = vec![0.0; n * n];
    for i in 0..n {
        for j in 0..n {
            let vij = covariance.get(i, j)?;
            let vji = covariance.get(j, i)?;
            if !vij.is_finite() || (vij - vji).abs() > 1e-10 * vij.abs().max(1.0) {
                return Err(Error::InvalidSpecification(
                    "pca_covariance requires a finite symmetric matrix".into(),
                ));
            }
            *a.get_mut(i * n + j).ok_or_else(index_error)? = 0.5 * (vij + vji);
        }
    }
    let mut v = vec![0.0; n * n];
    for i in 0..n {
        *v.get_mut(i * n + i).ok_or_else(index_error)? = 1.0;
    }

    for _sweep in 0..80 {
        let mut max_off = 0.0_f64;
        for p in 0..n {
            for q in (p + 1)..n {
                let apq = a.get(p * n + q).copied().unwrap_or(0.0);
                max_off = max_off.max(apq.abs());
            }
        }
        if max_off <= 1e-15 {
            break;
        }
        for p in 0..n {
            for q in (p + 1)..n {
                let apq = *a.get(p * n + q).ok_or_else(index_error)?;
                if apq.abs() <= 1e-16 {
                    continue;
                }
                let app = *a.get(p * n + p).ok_or_else(index_error)?;
                let aqq = *a.get(q * n + q).ok_or_else(index_error)?;
                let tau = (aqq - app) / (2.0 * apq);
                let t = if tau >= 0.0 {
                    1.0 / (tau + (1.0 + tau * tau).sqrt())
                } else {
                    -1.0 / (-tau + (1.0 + tau * tau).sqrt())
                };
                let c = 1.0 / (1.0 + t * t).sqrt();
                let s = t * c;
                *a.get_mut(p * n + p).ok_or_else(index_error)? = app - t * apq;
                *a.get_mut(q * n + q).ok_or_else(index_error)? = aqq + t * apq;
                *a.get_mut(p * n + q).ok_or_else(index_error)? = 0.0;
                *a.get_mut(q * n + p).ok_or_else(index_error)? = 0.0;
                for r in 0..n {
                    if r != p && r != q {
                        let arp = *a.get(r * n + p).ok_or_else(index_error)?;
                        let arq = *a.get(r * n + q).ok_or_else(index_error)?;
                        let new_rp = c * arp - s * arq;
                        let new_rq = s * arp + c * arq;
                        *a.get_mut(r * n + p).ok_or_else(index_error)? = new_rp;
                        *a.get_mut(p * n + r).ok_or_else(index_error)? = new_rp;
                        *a.get_mut(r * n + q).ok_or_else(index_error)? = new_rq;
                        *a.get_mut(q * n + r).ok_or_else(index_error)? = new_rq;
                    }
                }
                for r in 0..n {
                    let vrp = *v.get(r * n + p).ok_or_else(index_error)?;
                    let vrq = *v.get(r * n + q).ok_or_else(index_error)?;
                    *v.get_mut(r * n + p).ok_or_else(index_error)? = c * vrp - s * vrq;
                    *v.get_mut(r * n + q).ok_or_else(index_error)? = s * vrp + c * vrq;
                }
            }
        }
    }

    let mut pairs: Vec<(f64, Vec<f64>)> = Vec::with_capacity(n);
    for col in 0..n {
        let raw_ev = *a.get(col * n + col).ok_or_else(index_error)?;
        if raw_ev < -1e-10 {
            return Err(Error::InvalidSpecification(format!(
                "pca_covariance matrix is not positive semidefinite (min eigenvalue {raw_ev:.3e})"
            )));
        }
        let ev = raw_ev.max(0.0);
        let mut vec_col = Vec::with_capacity(n);
        for row in 0..n {
            vec_col.push(*v.get(row * n + col).ok_or_else(index_error)?);
        }
        // Deterministic orientation: largest-magnitude coordinate (ties broken by lowest row) > 0
        let mut max_idx = 0_usize;
        let mut max_abs = -1.0_f64;
        for (idx, &val) in vec_col.iter().enumerate() {
            if val.abs() > max_abs + 1e-14 {
                max_abs = val.abs();
                max_idx = idx;
            }
        }
        if vec_col.get(max_idx).copied().unwrap_or(1.0) < 0.0 {
            for val in &mut vec_col {
                *val = -*val;
            }
        }
        pairs.push((ev, vec_col));
    }
    pairs.sort_by(|left, right| right.0.total_cmp(&left.0));

    let total_var: f64 = pairs.iter().map(|(ev, _)| *ev).sum();
    let mut eigenvalues = Vec::with_capacity(n);
    let mut explained = Vec::with_capacity(n);
    let mut cumulative = Vec::with_capacity(n);
    let mut loadings_flat = vec![0.0; n * n];
    let mut running = 0.0_f64;
    for (col, (ev, vec_col)) in pairs.into_iter().enumerate() {
        eigenvalues.push(ev);
        let ratio = if total_var > 0.0 { ev / total_var } else { 0.0 };
        running += ratio;
        explained.push(ratio);
        cumulative.push(running.min(1.0));
        for (row, val) in vec_col.into_iter().enumerate() {
            *loadings_flat
                .get_mut(row * n + col)
                .ok_or_else(index_error)? = val;
        }
    }
    Ok(PcaDecomposition {
        eigenvalues,
        explained_variance_ratio: explained,
        cumulative_variance_ratio: cumulative,
        loadings: Matrix::new(n, n, loadings_flat)?,
    })
}

/// Computes sample covariance and deterministic PCA directly from chronological observation rows.
///
/// # Errors
///
/// Propagates [`sample_covariance`] and [`pca_covariance`] errors.
pub fn pca_history(observations: &[Vec<f64>]) -> Result<PcaDecomposition> {
    let (_, cov) = sample_covariance(observations)?;
    pca_covariance(&cov)
}

/// Projects a first-order sensitivity vector (in P&L per unit factor move) onto principal components.
///
/// # Errors
///
/// Returns an error if `sensitivities.len() != pca.eigenvalues.len()` or contains non-finite entries.
pub fn project_risk_onto_pca(
    sensitivities: &[f64],
    pca: &PcaDecomposition,
) -> Result<PcaRiskProjection> {
    let n = pca.eigenvalues.len();
    if sensitivities.len() != n || sensitivities.iter().any(|v| !v.is_finite()) {
        return Err(Error::InvalidSpecification(
            "project_risk_onto_pca sensitivity dimension mismatch or non-finite input".into(),
        ));
    }
    let mut pc_exposures = Vec::with_capacity(n);
    let mut pc_variances = Vec::with_capacity(n);
    let mut pc_std_devs = Vec::with_capacity(n);
    for (col, &ev) in pca.eigenvalues.iter().enumerate() {
        let mut g = 0.0_f64;
        for (row, &sens) in sensitivities.iter().enumerate() {
            g += pca.loadings.get(row, col)? * sens;
        }
        let var_k = g * g * ev.max(0.0);
        pc_exposures.push(g);
        pc_variances.push(var_k);
        pc_std_devs.push(var_k.sqrt());
    }
    let total_var: f64 = pc_variances.iter().sum();
    let variance_shares = pc_variances
        .into_iter()
        .map(|v| if total_var > 0.0 { v / total_var } else { 0.0 })
        .collect();
    Ok(PcaRiskProjection {
        pc_exposures,
        pc_std_devs,
        variance_shares,
        total_std_dev: total_var.sqrt(),
    })
}

/// Euler-additive component and incremental parametric VaR decomposition (`AN03`).
#[derive(Debug, Clone, PartialEq)]
pub struct ComponentVarReport {
    /// Portfolio parametric VaR and ES.
    pub total: VarResult,
    /// Marginal VaR `dVaR / dw_i` for each factor/position.
    pub marginal_var: Vec<f64>,
    /// Euler component VaR `w_i * marginal_var_i` summing identically to `total.value_at_risk`.
    pub component_var: Vec<f64>,
    /// Standalone VaR of each individual position `i` held in isolation.
    pub standalone_var: Vec<f64>,
    /// Incremental VaR `VaR(w) - VaR(w without i)` for each position `i`.
    pub incremental_var: Vec<f64>,
}

/// Computes portfolio parametric VaR together with Euler-additive component VaR and exact
/// leave-one-out incremental VaR.
///
/// # Errors
///
/// Propagates [`covariance_var`] validation errors.
pub fn component_covariance_var(
    means: &[f64],
    covariance: &Matrix,
    weights: &[f64],
    confidence: f64,
) -> Result<ComponentVarReport> {
    let total = covariance_var(means, covariance, weights, confidence)?;
    let n = means.len();
    let z = normal_quantile(confidence)?;
    let mut sigma_w = vec![0.0; n];
    let mut variance = 0.0_f64;
    for i in 0..n {
        let mut s = 0.0_f64;
        for j in 0..n {
            s += covariance.get(i, j)? * weights.get(j).copied().ok_or_else(index_error)?;
        }
        *sigma_w.get_mut(i).ok_or_else(index_error)? = s;
        variance += weights.get(i).copied().ok_or_else(index_error)? * s;
    }
    let std_dev = variance.max(0.0).sqrt();
    let mut marginal_var = Vec::with_capacity(n);
    let mut component_var = Vec::with_capacity(n);
    let mut standalone_var = Vec::with_capacity(n);
    let mut incremental_var = Vec::with_capacity(n);

    for i in 0..n {
        let mi = means.get(i).copied().ok_or_else(index_error)?;
        let wi = weights.get(i).copied().ok_or_else(index_error)?;
        let swi = sigma_w.get(i).copied().ok_or_else(index_error)?;
        let mvar = if std_dev > 1e-15 {
            -mi + z * swi / std_dev
        } else {
            -mi
        };
        marginal_var.push(mvar);
        component_var.push(wi * mvar);

        let cii = covariance.get(i, i)?.max(0.0);
        let stand = parametric_var(wi * mi, wi * wi * cii, confidence)?.value_at_risk;
        standalone_var.push(stand);

        if n == 1 {
            incremental_var.push(total.value_at_risk);
        } else {
            let mut reduced = weights.to_vec();
            *reduced.get_mut(i).ok_or_else(index_error)? = 0.0;
            let without_i = covariance_var(means, covariance, &reduced, confidence)?.value_at_risk;
            incremental_var.push(total.value_at_risk - without_i);
        }
    }
    Ok(ComponentVarReport {
        total,
        marginal_var,
        component_var,
        standalone_var,
        incremental_var,
    })
}

/// Configuration for multi-date historical full-revaluation VaR/ES over a [`MarketHistory`].
#[derive(Debug, Clone, PartialEq)]
pub struct HistoricalSimConfig {
    /// Quotekeys whose historical transitions are shocked onto `base_snapshot`.
    pub keys: Vec<QuoteKey>,
    /// Historical return convention (`Absolute`, `Relative`, `Log`, `ShiftedLog`).
    pub transform: ReturnTransform,
    /// Missing-observation policy when extracting historical changes.
    pub missing_policy: MissingHistoryPolicy,
    /// Primary VaR/ES confidence level (e.g. `0.95` or `0.99`).
    pub confidence: f64,
    /// Reporting currency for multi-trade [`Portfolio`] evaluation.
    pub reporting_currency: Currency,
    /// When `true` (default), returns an error if any historical scenario fails calibration/pricing.
    pub require_complete: bool,
}

/// Output of a 1-year (or arbitrary-window) full-revaluation historical VaR/ES simulation (`AN03`).
#[derive(Debug, Clone, PartialEq)]
pub struct HistoricalSimReport {
    /// Chronological transition dates `(prev_date, curr_date)` corresponding to each scenario.
    pub dates: Vec<Date>,
    /// Full scenario batch preserving explicit `Success` and `Rejected` outcomes (`D19`).
    pub batch: ScenarioBatch,
    /// Empirical VaR and Expected Shortfall over the realised full-revaluation P&L vector.
    pub var: VarResult,
}

fn historical_scenarios_from_history(
    history: &MarketHistory,
    keys: &[QuoteKey],
    transform: ReturnTransform,
    missing_policy: MissingHistoryPolicy,
) -> Result<(Vec<Date>, Vec<Scenario>)> {
    let shock_type = match transform {
        ReturnTransform::Absolute => ShockType::Absolute,
        ReturnTransform::Relative => ShockType::Relative,
        ReturnTransform::Log => ShockType::ShiftedLog { shift: 0.0 },
        ReturnTransform::ShiftedLog { shift } => ShockType::ShiftedLog { shift },
    };
    let transforms: BTreeMap<QuoteKey, ReturnTransform> =
        keys.iter().map(|k| (k.clone(), transform)).collect();
    let series = history.extract_changes(keys, &transforms, missing_policy)?;
    let mut scenarios = Vec::with_capacity(series.dates.len());
    for (row_idx, &date) in series.dates.iter().enumerate() {
        let row = series.row(row_idx)?;
        let mut shocks = Vec::with_capacity(keys.len());
        for (key, &amount) in keys.iter().zip(row) {
            shocks.push(QuoteShock {
                key: key.clone(),
                shock_type,
                amount,
            });
        }
        scenarios.push(Scenario {
            name: format!("HIST:{date}"),
            shocks,
        });
    }
    Ok((series.dates, scenarios))
}

/// Runs deterministic full-revaluation historical VaR/ES for a [`Portfolio`] across a single-stage
/// [`SolverProgram`] and [`MarketHistory`] (such as a 1-year 252-day window).
///
/// # Errors
///
/// Propagates history extraction, base calibration/valuation, or VaR errors, and returns an error
/// if `config.require_complete` is `true` and any historical scenario fails to calibrate.
pub fn historical_full_revaluation(
    portfolio: &Portfolio,
    program: &SolverProgram<Dual>,
    base_snapshot: &MarketSnapshot,
    history: &MarketHistory,
    config: &HistoricalSimConfig,
    context: &MarketContext,
) -> Result<HistoricalSimReport> {
    validate_confidence(config.confidence)?;
    let (dates, scenarios) = historical_scenarios_from_history(
        history,
        &config.keys,
        config.transform,
        config.missing_policy,
    )?;
    let base_solved = solve(program.clone(), base_snapshot, context)?;
    let base_pv = portfolio
        .pv(&base_solved.market, context, config.reporting_currency)?
        .total
        .value();
    let warm = program.clone().warm_start(&base_solved.parameters)?;

    let mut outcomes = Vec::with_capacity(scenarios.len());
    let mut valid_pnl = Vec::with_capacity(scenarios.len());
    for scenario in &scenarios {
        let step = (|| -> Result<ScenarioResult> {
            let shocked_snapshot = apply_scenario(base_snapshot, scenario)?;
            let shocked_solved = solve(warm.clone(), &shocked_snapshot, context)?;
            let shocked_pv = portfolio
                .pv(&shocked_solved.market, context, config.reporting_currency)?
                .total
                .value();
            Ok(ScenarioResult {
                scenario: scenario.clone(),
                base_pv,
                shocked_pv,
                pnl: shocked_pv - base_pv,
                shocked_snapshot,
            })
        })();
        match step {
            Ok(res) => {
                valid_pnl.push(res.pnl);
                outcomes.push(ScenarioOutcome::Success(res));
            }
            Err(err) => {
                if config.require_complete {
                    return Err(err);
                }
                outcomes.push(ScenarioOutcome::Rejected(ScenarioFailure {
                    scenario: scenario.clone(),
                    error: err.to_string(),
                }));
            }
        }
    }
    let var = historical_var(&valid_pnl, config.confidence)?;
    Ok(HistoricalSimReport {
        dates,
        batch: ScenarioBatch { outcomes },
        var,
    })
}

/// Runs deterministic full-revaluation historical VaR/ES for a [`Portfolio`] across a multi-stage
/// [`SolverStage`] chain and [`MarketHistory`].
///
/// # Errors
///
/// Propagates history extraction, chain solve, portfolio valuation, or VaR errors.
pub fn historical_chain_full_revaluation(
    portfolio: &Portfolio,
    stages: &[SolverStage<Dual>],
    base_snapshot: &MarketSnapshot,
    history: &MarketHistory,
    config: &HistoricalSimConfig,
    context: &MarketContext,
) -> Result<HistoricalSimReport> {
    validate_confidence(config.confidence)?;
    let (dates, scenarios) = historical_scenarios_from_history(
        history,
        &config.keys,
        config.transform,
        config.missing_policy,
    )?;
    let base_solved = solve_chain(stages, context)?;
    let base_pv = portfolio
        .pv(&base_solved.market, context, config.reporting_currency)?
        .total
        .value();

    let mut warm_stages = stages.to_vec();
    for (stage, solved_stage) in warm_stages.iter_mut().zip(&base_solved.stages) {
        stage.program = stage.program.clone().warm_start(&solved_stage.parameters)?;
    }

    let mut outcomes = Vec::with_capacity(scenarios.len());
    let mut valid_pnl = Vec::with_capacity(scenarios.len());
    for scenario in &scenarios {
        let step = (|| -> Result<ScenarioResult> {
            let shocked_full = apply_scenario(base_snapshot, scenario)?;
            let mut shocked_stages = warm_stages.clone();
            for st in &mut shocked_stages {
                let mut sb = SnapshotBuilder::new(shocked_full.as_of().clone());
                for req_key in st.program.required_quotes() {
                    let q = shocked_full.quote(&req_key).ok_or_else(|| {
                        Error::MissingData(format!("missing stage quote {req_key}"))
                    })?;
                    sb = sb.with_canonical_quote(req_key, q.clone())?;
                }
                for (idx, dt, fx) in shocked_full.fixings().publications() {
                    sb = sb.with_fixing(idx, dt, fx)?;
                }
                st.snapshot = sb.build(shocked_full.reference_data_version())?;
            }
            let solved = solve_chain(&shocked_stages, context)?;
            let shocked_pv = portfolio
                .pv(&solved.market, context, config.reporting_currency)?
                .total
                .value();
            Ok(ScenarioResult {
                scenario: scenario.clone(),
                base_pv,
                shocked_pv,
                pnl: shocked_pv - base_pv,
                shocked_snapshot: shocked_full,
            })
        })();
        match step {
            Ok(res) => {
                valid_pnl.push(res.pnl);
                outcomes.push(ScenarioOutcome::Success(res));
            }
            Err(err) => {
                if config.require_complete {
                    return Err(err);
                }
                outcomes.push(ScenarioOutcome::Rejected(ScenarioFailure {
                    scenario: scenario.clone(),
                    error: err.to_string(),
                }));
            }
        }
    }
    let var = historical_var(&valid_pnl, config.confidence)?;
    Ok(HistoricalSimReport {
        dates,
        batch: ScenarioBatch { outcomes },
        var,
    })
}

/// Builds a parallel absolute-shift stress [`Scenario`] (`amount_bp * 1e-4`) across `keys`.
pub fn parallel_curve_stress(
    name: impl Into<String>,
    keys: &[QuoteKey],
    amount_bp: f64,
) -> Scenario {
    let shift = amount_bp * 1e-4;
    Scenario {
        name: name.into(),
        shocks: keys
            .iter()
            .map(|k| QuoteShock {
                key: k.clone(),
                shock_type: ShockType::Absolute,
                amount: shift,
            })
            .collect(),
    }
}

/// Builds a linear curve steepener (`spread_amount_bp > 0`) or flattener (`spread_amount_bp < 0`)
/// around `pivot_years` across `(QuoteKey, maturity_years)` pillars, scaled so `long - short`
/// shifts by `spread_amount_bp` basis points.
///
/// # Errors
///
/// Returns an error if fewer than two pillars are provided or `max_tenor <= min_tenor`.
pub fn steepener_flattener_stress(
    name: impl Into<String>,
    pillars: &[(QuoteKey, f64)],
    pivot_years: f64,
    spread_amount_bp: f64,
) -> Result<Scenario> {
    if pillars.len() < 2
        || !pivot_years.is_finite()
        || !spread_amount_bp.is_finite()
        || pillars.iter().any(|(_, t)| !t.is_finite() || *t < 0.0)
    {
        return Err(Error::InvalidSpecification(
            "steepener_flattener_stress requires >= 2 finite non-negative pillars".into(),
        ));
    }
    let min_t = pillars
        .iter()
        .map(|(_, t)| *t)
        .fold(f64::INFINITY, f64::min);
    let max_t = pillars
        .iter()
        .map(|(_, t)| *t)
        .fold(f64::NEG_INFINITY, f64::max);
    let span = max_t - min_t;
    if span <= 1e-12 {
        return Err(Error::InvalidSpecification(
            "steepener_flattener_stress requires distinct short and long tenors".into(),
        ));
    }
    let spread = spread_amount_bp * 1e-4;
    let shocks = pillars
        .iter()
        .map(|(k, t)| QuoteShock {
            key: k.clone(),
            shock_type: ShockType::Absolute,
            amount: spread * (*t - pivot_years) / span,
        })
        .collect();
    Ok(Scenario {
        name: name.into(),
        shocks,
    })
}

/// Builds a 3-pillar curve butterfly stress (`+wing_bp` on short/long wings, `belly_bp` on belly).
pub fn butterfly_curve_stress(
    name: impl Into<String>,
    short_key: QuoteKey,
    belly_key: QuoteKey,
    long_key: QuoteKey,
    wing_bp: f64,
    belly_bp: f64,
) -> Scenario {
    Scenario {
        name: name.into(),
        shocks: vec![
            QuoteShock {
                key: short_key,
                shock_type: ShockType::Absolute,
                amount: wing_bp * 1e-4,
            },
            QuoteShock {
                key: belly_key,
                shock_type: ShockType::Absolute,
                amount: belly_bp * 1e-4,
            },
            QuoteShock {
                key: long_key,
                shock_type: ShockType::Absolute,
                amount: wing_bp * 1e-4,
            },
        ],
    }
}

/// Kupiec (1995) Proportion-of-Failures (POF) unconditional VaR coverage backtest result.
#[derive(Debug, Clone, PartialEq)]
pub struct KupiecBacktestResult {
    /// Total out-of-sample backtest days `N`.
    pub observations: usize,
    /// Number of VaR exceptions `X = #{t : -pnl_t > var_t}`.
    pub exceptions: usize,
    /// Expected exception probability `p = 1 - confidence`.
    pub expected_exception_rate: f64,
    /// Realised exception rate `X / N`.
    pub observed_exception_rate: f64,
    /// Likelihood-ratio test statistic `LR_POF` (asymptotically chi-squared with 1 degree of freedom).
    pub lr_pof: f64,
    /// Exact `chi^2_1` tail p-value `P(Chi2_1 >= LR_POF)`.
    pub p_value: f64,
}

/// Evaluates Kupiec (1995) unconditional Proportion-of-Failures (POF) VaR backtest.
///
/// An exception occurs on day `t` when `-realised_pnl[t] > var_forecasts[t]`.
///
/// # Errors
///
/// Returns an error if `realised_pnl` is empty, lengths differ, values are non-finite, or
/// `confidence` lies outside `(0, 1)`.
pub fn kupiec_pof_backtest(
    realised_pnl: &[f64],
    var_forecasts: &[f64],
    confidence: f64,
) -> Result<KupiecBacktestResult> {
    validate_confidence(confidence)?;
    let n = realised_pnl.len();
    if n == 0
        || var_forecasts.len() != n
        || realised_pnl
            .iter()
            .chain(var_forecasts)
            .any(|v| !v.is_finite())
    {
        return Err(Error::InvalidSpecification(
            "kupiec_pof_backtest requires matching non-empty finite P&L and VaR slices".into(),
        ));
    }
    let x = realised_pnl
        .iter()
        .zip(var_forecasts)
        .filter(|(pnl, var)| -**pnl > **var)
        .count();
    let p = 1.0 - confidence;
    let nf = n as f64;
    let xf = x as f64;
    let p_hat = xf / nf;

    let log_null = (nf - xf) * (1.0 - p).ln() + xf * p.ln();
    let log_alt = if x == 0 || x == n {
        0.0
    } else {
        (nf - xf) * (1.0 - p_hat).ln() + xf * p_hat.ln()
    };
    let lr_pof = (-2.0 * (log_null - log_alt)).max(0.0);
    let p_value = libm::erfc((0.5 * lr_pof).sqrt());

    Ok(KupiecBacktestResult {
        observations: n,
        exceptions: x,
        expected_exception_rate: p,
        observed_exception_rate: p_hat,
        lr_pof,
        p_value,
    })
}

/// Christoffersen (1998) Markov independence and conditional-coverage VaR backtest result.
#[derive(Debug, Clone, PartialEq)]
pub struct ChristoffersenBacktestResult {
    /// Unconditional Kupiec POF result.
    pub kupiec: KupiecBacktestResult,
    /// Transition counts `(n_00, n_01, n_10, n_11)`.
    pub transitions: (usize, usize, usize, usize),
    /// First-order Markov independence likelihood-ratio statistic (`chi^2_1`).
    pub lr_ind: f64,
    /// Conditional-coverage likelihood-ratio statistic `LR_CC = LR_POF + LR_IND` (`chi^2_2`).
    pub lr_cc: f64,
    /// Exact `chi^2_2` tail p-value `exp(-0.5 * LR_CC)`.
    pub p_value_cc: f64,
}

/// Evaluates Christoffersen (1998) conditional-coverage (`LR_POF + LR_IND`) VaR backtest.
///
/// # Errors
///
/// Returns an error if fewer than 2 observations are supplied or inputs are invalid.
pub fn christoffersen_backtest(
    realised_pnl: &[f64],
    var_forecasts: &[f64],
    confidence: f64,
) -> Result<ChristoffersenBacktestResult> {
    if realised_pnl.len() < 2 {
        return Err(Error::InvalidSpecification(
            "christoffersen_backtest requires at least two observations".into(),
        ));
    }
    let kupiec = kupiec_pof_backtest(realised_pnl, var_forecasts, confidence)?;
    let hits: Vec<bool> = realised_pnl
        .iter()
        .zip(var_forecasts)
        .map(|(pnl, var)| -*pnl > *var)
        .collect();
    let mut n00 = 0_usize;
    let mut n01 = 0_usize;
    let mut n10 = 0_usize;
    let mut n11 = 0_usize;
    for pair in hits.windows(2) {
        match (pair[0], pair[1]) {
            (false, false) => n00 += 1,
            (false, true) => n01 += 1,
            (true, false) => n10 += 1,
            (true, true) => n11 += 1,
        }
    }
    let safe_term = |k: usize, p: f64| -> f64 { if k == 0 { 0.0 } else { (k as f64) * p.ln() } };
    let total_trans = (n00 + n01 + n10 + n11) as f64;
    let ones = (n01 + n11) as f64;
    let lr_ind = if ones == 0.0 || ones == total_trans || (n00 + n01) == 0 || (n10 + n11) == 0 {
        0.0
    } else {
        let pi = ones / total_trans;
        let pi0 = (n01 as f64) / ((n00 + n01) as f64);
        let pi1 = (n11 as f64) / ((n10 + n11) as f64);
        let log_l0 = safe_term(n00 + n10, 1.0 - pi) + safe_term(n01 + n11, pi);
        let log_l1 = safe_term(n00, 1.0 - pi0)
            + safe_term(n01, pi0)
            + safe_term(n10, 1.0 - pi1)
            + safe_term(n11, pi1);
        (-2.0 * (log_l0 - log_l1)).max(0.0)
    };
    let lr_cc = kupiec.lr_pof + lr_ind;
    let p_value_cc = (-0.5 * lr_cc).exp();
    Ok(ChristoffersenBacktestResult {
        kupiec,
        transitions: (n00, n01, n10, n11),
        lr_ind,
        lr_cc,
        p_value_cc,
    })
}
