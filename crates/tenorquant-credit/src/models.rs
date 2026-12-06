//! Portfolio credit correlation models (`CR05`): 1-factor Gaussian copula (Andersen–Sidenius–Basu
//! 2003 exact conditional loss recursion), Base Correlation curves & sequential calibration,
//! arbitrage-free tranche-loss monotonicity verification, and Monte Carlo default-time simulation.

use tenorquant_core::{
    Currency, Date, DayCount, DayCountContext, Diagnostic, Diagnostics, Pcg64, Real, Severity,
    SobolGenerator, diagnostic_code, integrate_standard_normal, inverse_normal_cdf, parallel,
};
use tenorquant_market::{Error, Market, MarketContext, Result};

use crate::{CreditCurveKey, survival_curve};

/// Diagnostic code emitted when a calibrated or user-supplied [`BaseCorrelationCurve`] produces
/// decreasing expected tranche loss across time (`CR05`).
pub const BASE_CORR_NON_MONOTONE_DIAGNOSTIC: &str = "credit.copula.non-monotone-base-tranche-loss";

/// Differentiable inverse standard normal CDF $\Phi^{-1}(p)$ in generic `T: Real` via exact `f64`
/// primal evaluation followed by one Halley polish step (preserving exact `Dual`, `Dual2`, and
/// `Adjoint` first and second derivatives).
///
/// # Errors
///
/// Returns [`Error::InvalidSpecification`] if `p.value()` lies outside `(0, 1)`.
pub fn inv_normal_cdf_real<T: Real>(p: T) -> Result<T> {
    let pv = p.value();
    if !pv.is_finite() || pv <= 0.0 || pv >= 1.0 {
        return Err(Error::InvalidSpecification(format!(
            "inv_normal_cdf_real requires p in (0, 1), found {pv}"
        )));
    }
    let x0_f = inverse_normal_cdf(pv)?;
    let x0 = T::from_f64(x0_f);
    let delta = p - x0.clone().normal_cdf();
    let pdf = x0.clone().normal_pdf();
    let denom = pdf + x0.clone() * delta.clone() * T::from_f64(0.5);
    Ok(x0 + delta / denom)
}

/// Constituent credit metadata for copula, basket, and tranche models (`CR05` / `CR06`).
#[derive(Debug, Clone)]
pub struct CopulaConstituent {
    /// Survival-curve lookup key.
    pub credit: CreditCurveKey,
    /// Portfolio notional weight (`> 0`, weights across pool sum to `1.0`).
    pub weight: f64,
    /// Assumed recovery rate $R_i \in [0, 1)$.
    pub recovery_rate: f64,
}

/// 1-factor Gaussian copula engine evaluating exact conditional loss distributions via the
/// Andersen–Sidenius–Basu (2003) recursion and probabilist Gauss–Hermite quadrature (`CR05`).
#[derive(Debug, Clone, Copy)]
pub struct OneFactorGaussianCopula {
    /// Discretised portfolio loss unit $\Delta L \in (0, 0.05]$ (e.g. `0.002` for `0.2%` of portfolio notional).
    pub loss_unit: f64,
    /// Probabilist Gauss–Hermite quadrature order (`16..=96`, typically `32` or `48`).
    pub quadrature_order: usize,
}

impl Default for OneFactorGaussianCopula {
    fn default() -> Self {
        Self {
            loss_unit: 0.002,
            quadrature_order: 32,
        }
    }
}

impl OneFactorGaussianCopula {
    /// Creates a validated [`OneFactorGaussianCopula`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `loss_unit` or `quadrature_order` is out of range.
    pub fn new(loss_unit: f64, quadrature_order: usize) -> Result<Self> {
        if !loss_unit.is_finite()
            || loss_unit <= 1e-5
            || loss_unit > 0.10
            || !(8..=128).contains(&quadrature_order)
        {
            return Err(Error::InvalidSpecification(
                "OneFactorGaussianCopula requires loss_unit in (1e-5, 0.10] and quadrature_order in 8..=128"
                    .into(),
            ));
        }
        Ok(Self {
            loss_unit,
            quadrature_order,
        })
    }

    /// Computes expected portfolio tranche loss $\mathbb{E}[\min(\max(L - K_1, 0), K_2 - K_1)]$ as a
    /// fraction of total portfolio notional on `[attach, detach]` (`0 <= attach < detach <= 1`).
    ///
    /// Fully generic in `T: Real` so both hazard/survival sensitivities (`CS01`) and correlation
    /// sensitivities ($\partial \mathrm{PV} / \partial \rho$) differentiate cleanly through `Dual` and `Adjoint`.
    ///
    /// # Errors
    ///
    /// Returns an error if input slices mismatch or correlation `rho` lies outside `[0, 0.9995]`.
    pub fn expected_tranche_loss<T: Real>(
        &self,
        default_probs: &[T],
        lgds: &[f64],
        weights: &[f64],
        rho: T,
        attach: f64,
        detach: f64,
    ) -> Result<T> {
        let n = default_probs.len();
        if n == 0
            || lgds.len() != n
            || weights.len() != n
            || !attach.is_finite()
            || !detach.is_finite()
            || attach < 0.0
            || detach <= attach
            || detach > 1.0 + 1e-12
            || !rho.value().is_finite()
            || rho.value() < 0.0
            || rho.value() > 0.9995
        {
            return Err(Error::InvalidSpecification(
                "expected_tranche_loss requires matching slices, 0 <= attach < detach <= 1, and rho in [0, 0.9995]"
                    .into(),
            ));
        }
        // Full [0, 1] portfolio expected loss is independent of correlation!
        if attach <= 1e-15 && (detach - 1.0).abs() <= 1e-12 {
            let mut total = T::from_f64(0.0);
            for i in 0..n {
                total = total + default_probs[i].clone() * T::from_f64(weights[i] * lgds[i]);
            }
            return Ok(total);
        }

        let unit_losses: Vec<usize> = (0..n)
            .map(|i| ((weights[i] * lgds[i] / self.loss_unit).round() as usize).max(1))
            .collect();
        let max_units: usize = unit_losses.iter().sum();
        let width = detach - attach;

        let thresholds: Vec<Option<T>> = default_probs
            .iter()
            .map(|p| {
                let pv = p.value();
                if pv <= 1e-15 {
                    Ok(None)
                } else if pv >= 1.0 - 1e-15 {
                    Ok(Some(T::from_f64(12.0)))
                } else {
                    Ok(Some(inv_normal_cdf_real(p.clone())?))
                }
            })
            .collect::<Result<Vec<_>>>()?;

        if rho.value() <= 1e-12 {
            // Independent defaults: single recursion pass without quadrature
            return Ok(eval_conditional_tranche_el(
                default_probs,
                &unit_losses,
                max_units,
                self.loss_unit,
                attach,
                width,
            ));
        }

        let beta = rho.clone().sqrt()?;
        let denom = (T::from_f64(1.0) - rho).sqrt()?;

        integrate_standard_normal(self.quadrature_order, |z| {
            let mut cond_probs = Vec::with_capacity(n);
            for (i, th_opt) in thresholds.iter().enumerate() {
                let pi_z = match th_opt {
                    None => T::from_f64(0.0),
                    Some(_) if default_probs[i].value() >= 1.0 - 1e-15 => T::from_f64(1.0),
                    Some(th) => {
                        ((th.clone() - beta.clone() * T::from_f64(z)) / denom.clone()).normal_cdf()
                    }
                };
                cond_probs.push(pi_z);
            }
            Ok(eval_conditional_tranche_el(
                &cond_probs,
                &unit_losses,
                max_units,
                self.loss_unit,
                attach,
                width,
            ))
        })
        .map_err(Error::from)
    }

    /// Computes the basket order-statistic survival probability $\mathbb{P}(N_{\mathrm{def}}(t) < k)$
    /// (`k >= 1`, e.g. `k = 1` for 1st-to-default, `k = 2` for 2nd-to-default) across a general
    /// heterogeneous or homogeneous pool (`CR05` / `CR06`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `k == 0`, `default_probs` is empty, or `rho` is invalid.
    pub fn fewer_than_k_defaults_prob<T: Real>(
        &self,
        default_probs: &[T],
        rho: T,
        k: usize,
    ) -> Result<T> {
        let m = default_probs.len();
        if k == 0 || m == 0 || !rho.value().is_finite() || rho.value() < 0.0 || rho.value() > 0.9995
        {
            return Err(Error::InvalidSpecification(
                "fewer_than_k_defaults_prob requires k >= 1, non-empty pool, and rho in [0, 0.9995]"
                    .into(),
            ));
        }
        if k > m {
            return Ok(T::from_f64(1.0));
        }
        if rho.value() <= 1e-12 {
            return Ok(eval_conditional_fewer_than_k(default_probs, k));
        }

        let thresholds: Vec<Option<T>> = default_probs
            .iter()
            .map(|p| {
                let pv = p.value();
                if pv <= 1e-15 {
                    Ok(None)
                } else if pv >= 1.0 - 1e-15 {
                    Ok(Some(T::from_f64(12.0)))
                } else {
                    Ok(Some(inv_normal_cdf_real(p.clone())?))
                }
            })
            .collect::<Result<Vec<_>>>()?;

        let beta = rho.clone().sqrt()?;
        let denom = (T::from_f64(1.0) - rho).sqrt()?;

        integrate_standard_normal(self.quadrature_order, |z| {
            let mut cond_probs = Vec::with_capacity(m);
            for (i, th_opt) in thresholds.iter().enumerate() {
                let pi_z = match th_opt {
                    None => T::from_f64(0.0),
                    Some(_) if default_probs[i].value() >= 1.0 - 1e-15 => T::from_f64(1.0),
                    Some(th) => {
                        ((th.clone() - beta.clone() * T::from_f64(z)) / denom.clone()).normal_cdf()
                    }
                };
                cond_probs.push(pi_z);
            }
            Ok(eval_conditional_fewer_than_k(&cond_probs, k))
        })
        .map_err(Error::from)
    }
}

fn eval_conditional_tranche_el<T: Real>(
    cond_probs: &[T],
    unit_losses: &[usize],
    max_units: usize,
    loss_unit: f64,
    attach: f64,
    width: f64,
) -> T {
    let mut dist = vec![T::from_f64(0.0); max_units + 1];
    dist[0] = T::from_f64(1.0);
    let mut cur_max = 0_usize;
    for (pi_z, &u_i) in cond_probs.iter().zip(unit_losses) {
        let one_minus_p = T::from_f64(1.0) - pi_z.clone();
        for u in (0..=cur_max).rev() {
            let prev = dist[u].clone();
            if prev.value() > 0.0 || u == 0 {
                dist[u] = prev.clone() * one_minus_p.clone();
                dist[u + u_i] = dist[u + u_i].clone() + prev * pi_z.clone();
            }
        }
        cur_max += u_i;
    }

    let mut cond_el = T::from_f64(0.0);
    for (u, prob_u) in dist.iter().enumerate().take(cur_max + 1) {
        let port_loss = (u as f64) * loss_unit;
        let tr_loss = (port_loss - attach).max(0.0).min(width);
        if tr_loss > 0.0 {
            cond_el = cond_el + prob_u.clone() * T::from_f64(tr_loss);
        }
    }
    cond_el
}

fn eval_conditional_fewer_than_k<T: Real>(cond_probs: &[T], k: usize) -> T {
    let mut counts = vec![T::from_f64(0.0); k];
    counts[0] = T::from_f64(1.0);
    for pi_z in cond_probs {
        let one_minus_p = T::from_f64(1.0) - pi_z.clone();
        for j in (1..k).rev() {
            counts[j] =
                counts[j].clone() * one_minus_p.clone() + counts[j - 1].clone() * pi_z.clone();
        }
        counts[0] = counts[0].clone() * one_minus_p;
    }
    let mut sum = T::from_f64(0.0);
    for c in counts {
        sum = sum + c;
    }
    sum
}

/// Base-correlation curve mapping equity detachment points $K \in (0, 1]$ to compound equity
/// correlation $\rho_{\mathrm{base}}(K) \in (0, 0.999)$ (`CR05`).
#[derive(Debug, Clone)]
pub struct BaseCorrelationCurve<T: Real> {
    detachments: Vec<f64>,
    correlations: Vec<T>,
}

impl<T: Real> BaseCorrelationCurve<T> {
    /// Creates a validated [`BaseCorrelationCurve`] from strictly ascending detachment points in `(0, 1]`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] on empty/mismatched slices, non-ascending detachments,
    /// or correlations outside `(0, 0.9995]`.
    pub fn new(detachments: Vec<f64>, correlations: Vec<T>) -> Result<Self> {
        if detachments.is_empty()
            || detachments.len() != correlations.len()
            || detachments
                .iter()
                .any(|d| !d.is_finite() || *d <= 0.0 || *d > 1.0)
            || detachments.windows(2).any(|w| w[0] >= w[1])
            || correlations
                .iter()
                .any(|r| !r.value().is_finite() || r.value() <= 0.0 || r.value() > 0.9995)
        {
            return Err(Error::InvalidSpecification(
                "BaseCorrelationCurve requires ascending detachments in (0, 1] and correlations in (0, 0.9995]"
                    .into(),
            ));
        }
        Ok(Self {
            detachments,
            correlations,
        })
    }

    /// Detachment knots $K_j$.
    pub fn detachments(&self) -> &[f64] {
        &self.detachments
    }

    /// Base correlation values $\rho_{\mathrm{base}}(K_j)$.
    pub fn correlations(&self) -> &[T] {
        &self.correlations
    }

    /// Interpolates $\rho_{\mathrm{base}}(K)$ linearly in detachment $K$ with flat boundary clamping.
    pub fn correlation_at(&self, detachment: f64) -> T {
        let n = self.detachments.len();
        if n == 1 || detachment <= self.detachments[0] {
            return self.correlations[0].clone();
        }
        if detachment >= self.detachments[n - 1] {
            return self.correlations[n - 1].clone();
        }
        let right = self
            .detachments
            .partition_point(|d| *d < detachment)
            .clamp(1, n - 1);
        let left = right - 1;
        let w = (detachment - self.detachments[left])
            / (self.detachments[right] - self.detachments[left]);
        self.correlations[left].clone() * T::from_f64(1.0 - w)
            + self.correlations[right].clone() * T::from_f64(w)
    }

    /// Evaluates expected tranche loss on `[attach, detach]` via base-correlation decomposition
    /// $\mathrm{EL}_{[0, K_2]}(\rho(K_2)) - \mathrm{EL}_{[0, K_1]}(\rho(K_1))$.
    ///
    /// # Errors
    ///
    /// Propagates copula validation errors.
    pub fn expected_tranche_loss(
        &self,
        copula: &OneFactorGaussianCopula,
        default_probs: &[T],
        lgds: &[f64],
        weights: &[f64],
        attach: f64,
        detach: f64,
    ) -> Result<T> {
        let el_hi = if (detach - 1.0).abs() <= 1e-12 {
            let mut tot = T::from_f64(0.0);
            for i in 0..default_probs.len() {
                tot = tot + default_probs[i].clone() * T::from_f64(weights[i] * lgds[i]);
            }
            tot
        } else {
            let rho_hi = self.correlation_at(detach);
            copula.expected_tranche_loss(default_probs, lgds, weights, rho_hi, 0.0, detach)?
        };
        let el_lo = if attach <= 1e-12 {
            T::from_f64(0.0)
        } else {
            let rho_lo = self.correlation_at(attach);
            copula.expected_tranche_loss(default_probs, lgds, weights, rho_lo, 0.0, attach)?
        };
        Ok(el_hi - el_lo)
    }
}

/// Arbitrage check report verifying expected-tranche-loss monotonicity across time (`CR05`).
#[derive(Debug, Clone)]
pub struct BaseCorrelationArbitrageReport {
    /// Whether expected tranche loss was non-decreasing across every step (up to `1e-10` numerical tolerance).
    pub is_monotone: bool,
    /// Minimum forward increment $\min_q (\mathrm{EL}(t_q) - \mathrm{EL}(t_{q-1}))$.
    pub min_time_increment: f64,
    /// Diagnostics emitted if non-monotonicity was detected.
    pub diagnostics: Diagnostics,
}

/// Checks that `base_curve` produces non-decreasing expected tranche loss across `dates` on `[attach, detach]`.
///
/// # Errors
///
/// Propagates survival-curve or copula errors.
pub fn check_base_correlation_monotonicity(
    base_curve: &BaseCorrelationCurve<f64>,
    copula: &OneFactorGaussianCopula,
    constituents: &[CopulaConstituent],
    market: &Market<f64>,
    dates: &[Date],
    attach: f64,
    detach: f64,
) -> Result<BaseCorrelationArbitrageReport> {
    let curves: Vec<_> = constituents
        .iter()
        .map(|c| survival_curve(market, &c.credit))
        .collect::<Result<Vec<_>>>()?;
    let lgds: Vec<f64> = constituents.iter().map(|c| 1.0 - c.recovery_rate).collect();
    let weights: Vec<f64> = constituents.iter().map(|c| c.weight).collect();

    let mut prev_el = 0.0_f64;
    let mut min_inc = 0.0_f64;
    for &d in dates {
        let mut probs = Vec::with_capacity(constituents.len());
        for sc in &curves {
            probs.push(1.0 - sc.value(d)?);
        }
        let el =
            base_curve.expected_tranche_loss(copula, &probs, &lgds, &weights, attach, detach)?;
        let inc = el - prev_el;
        if inc < min_inc {
            min_inc = inc;
        }
        prev_el = el;
    }

    let is_monotone = min_inc >= -1e-10;
    let mut diagnostics = Diagnostics::new();
    if !is_monotone {
        diagnostics.add(Diagnostic::new(
            Severity::Warning,
            diagnostic_code(BASE_CORR_NON_MONOTONE_DIAGNOSTIC)?,
            format!(
                "base correlation curve produced negative expected tranche-loss increment {min_inc:.3e} on [{attach:.2}, {detach:.2}]"
            ),
            None,
        ));
    }
    Ok(BaseCorrelationArbitrageReport {
        is_monotone,
        min_time_increment: min_inc,
        diagnostics,
    })
}

/// Market tranche quote used to bootstrap [`BaseCorrelationCurve`] (`CR05`).
#[derive(Debug, Clone, Copy)]
pub struct TrancheCalibrationTarget {
    /// Attachment point $K_1 \in [0, 1)$.
    pub attach: f64,
    /// Detachment point $K_2 \in (K_1, 1)$.
    pub detach: f64,
    /// Contractual running coupon in decimal annual units (e.g. `0.0500` or `0.0100`).
    pub running_coupon: f64,
    /// Market upfront fee as a fraction of tranche notional (`(ProtPV - PremPV) / N_tranche`).
    pub target_upfront_fraction: f64,
}

/// Inputs for sequential base-correlation bootstrapping (`CR05`).
pub struct BaseCorrelationCalibrationSpec<'a> {
    /// Copula engine.
    pub copula: &'a OneFactorGaussianCopula,
    /// Underlying index constituents.
    pub constituents: &'a [CopulaConstituent],
    /// Discount and credit market.
    pub market: &'a Market<f64>,
    /// Market context.
    pub context: &'a MarketContext,
    /// Currency for discounting tranche flows.
    pub currency: Currency,
    /// Strictly ascending accrual/payment boundary dates starting at `effective_date >= valuation`.
    pub schedule_dates: &'a [Date],
    /// Accrual day-count convention.
    pub day_count: DayCount,
}

/// Sequentially bootstraps a [`BaseCorrelationCurve`] from contiguous market tranche quotes
/// (`0-K_1`, `K_1-K_2`, ...) using safeguarded root-finding (`CR05`).
///
/// # Errors
///
/// Returns an error if tranches are non-contiguous, `schedule_dates.len() < 2`, or a quote lies
/// outside the attainable Gaussian-copula range `[0.001, 0.990]`.
pub fn calibrate_base_correlation(
    spec: &BaseCorrelationCalibrationSpec<'_>,
    targets: &[TrancheCalibrationTarget],
) -> Result<BaseCorrelationCurve<f64>> {
    if targets.is_empty() || spec.schedule_dates.len() < 2 {
        return Err(Error::InvalidSpecification(
            "calibrate_base_correlation requires non-empty targets and >= 2 schedule dates".into(),
        ));
    }
    if targets[0].attach.abs() > 1e-12 {
        return Err(Error::InvalidSpecification(
            "first base-correlation target must be an equity tranche (attach == 0)".into(),
        ));
    }
    for w in targets.windows(2) {
        if (w[0].detach - w[1].attach).abs() > 1e-12 {
            return Err(Error::InvalidSpecification(
                "base-correlation targets must form a contiguous tranche stack".into(),
            ));
        }
    }

    let surv_curves: Vec<_> = spec
        .constituents
        .iter()
        .map(|c| survival_curve(spec.market, &c.credit))
        .collect::<Result<Vec<_>>>()?;
    let disc = spec.market.discount(spec.currency, spec.currency)?;
    let lgds: Vec<f64> = spec
        .constituents
        .iter()
        .map(|c| 1.0 - c.recovery_rate)
        .collect();
    let weights: Vec<f64> = spec.constituents.iter().map(|c| c.weight).collect();

    let n_dates = spec.schedule_dates.len();
    let mut probs_by_step = Vec::with_capacity(n_dates);
    for &d in spec.schedule_dates {
        let mut p_row = Vec::with_capacity(surv_curves.len());
        for sc in &surv_curves {
            p_row.push(1.0 - sc.value(d)?);
        }
        probs_by_step.push(p_row);
    }

    let mut prev_equity_el = vec![0.0_f64; n_dates];
    let mut detachments = Vec::with_capacity(targets.len());
    let mut base_rhos = Vec::with_capacity(targets.len());

    for target in targets {
        let width = target.detach - target.attach;
        let eval_upfront = |rho: f64| -> Result<(f64, Vec<f64>)> {
            let mut eq_el = vec![0.0_f64; n_dates];
            for q in 1..n_dates {
                eq_el[q] = spec.copula.expected_tranche_loss(
                    &probs_by_step[q],
                    &lgds,
                    &weights,
                    rho,
                    0.0,
                    target.detach,
                )?;
            }
            let mut prot = 0.0_f64;
            let mut ann = 0.0_f64;
            for q in 1..n_dates {
                let d0 = spec.schedule_dates[q - 1];
                let d1 = spec.schedule_dates[q];
                let dm = d0.add_days(d0.days_until(d1) / 2)?;
                let dt = spec
                    .day_count
                    .year_fraction(d0, d1, DayCountContext::default())?;
                let df_end = disc.value(d1)?;
                let df_mid = disc.value(dm)?;

                let tr_prev = (eq_el[q - 1] - prev_equity_el[q - 1]) / width;
                let tr_curr = (eq_el[q] - prev_equity_el[q]) / width;
                let d_loss = tr_curr - tr_prev;
                let surv_prev = 1.0 - tr_prev;
                let surv_curr = 1.0 - tr_curr;

                prot += d_loss * df_mid;
                ann += dt * (surv_curr * df_end + 0.5 * (surv_prev - surv_curr) * df_mid);
            }
            let upfront = prot - target.running_coupon * ann;
            Ok((upfront, eq_el))
        };

        let mut lo = 0.002_f64;
        let mut hi = 0.985_f64;
        let (mut f_lo, _) = eval_upfront(lo)?;
        let (mut f_hi, _) = eval_upfront(hi)?;
        f_lo -= target.target_upfront_fraction;
        f_hi -= target.target_upfront_fraction;

        if f_lo * f_hi > 0.0 {
            return Err(Error::InvalidSpecification(format!(
                "base correlation target [{:.2}, {:.2}] upfront {:.6} not bracketed in [0.002, 0.985] (f_lo={f_lo:.3e}, f_hi={f_hi:.3e})",
                target.attach, target.detach, target.target_upfront_fraction
            )));
        }

        let mut solved_rho = 0.5 * (lo + hi);
        let mut solved_eq_el = prev_equity_el.clone();
        for _ in 0..55 {
            let mid = 0.5 * (lo + hi);
            let (upf, eq_el) = eval_upfront(mid)?;
            let f_mid = upf - target.target_upfront_fraction;
            solved_rho = mid;
            solved_eq_el = eq_el;
            if f_mid.abs() < 1e-10 || (hi - lo) < 1e-10 {
                break;
            }
            if f_lo * f_mid <= 0.0 {
                hi = mid;
            } else {
                lo = mid;
                f_lo = f_mid;
            }
        }

        prev_equity_el = solved_eq_el;
        detachments.push(target.detach);
        base_rhos.push(solved_rho);
    }

    BaseCorrelationCurve::new(detachments, base_rhos)
}

/// Monte Carlo default-time valuation summary with explicit standard error (`CR05` / `CR06`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct McDefaultValuation {
    /// Discounted buyer protection leg PV.
    pub protection_pv: f64,
    /// Discounted unit risky annuity PV (`per 1.0` annual spread, scaled by notional).
    pub risky_annuity_pv: f64,
    /// Fair annual spread `protection_pv / risky_annuity_pv`.
    pub fair_spread: f64,
    /// Net present value in contract protection direction.
    pub npv: f64,
    /// Monte Carlo standard error of `npv`.
    pub standard_error: f64,
}

/// Correlated Gaussian-copula default-time Monte Carlo engine (`CR05`).
///
/// Maps correlated latent Gaussian factors $Z_i = \sqrt{\rho_i} M + \sqrt{1 - \rho_i} \varepsilon_i$
/// to exact survival quantiles $U_i = \Phi(-Z_i) \sim \mathrm{Uniform}(0, 1)$ (so high systemic
/// factor $M$ triggers clustered early defaults!) and inverts each constituent's
/// [`crate::SurvivalCurve`] analytically via piecewise-constant hazard inversion.
#[derive(Debug, Clone)]
pub struct GaussianCopulaDefaultModel {
    /// Pairwise uniform correlation $\rho \in [0, 0.9995]$.
    pub correlation: f64,
    /// Number of Monte Carlo paths (`>= 64`).
    pub paths: usize,
    /// Deterministic RNG seed.
    pub seed: u64,
    /// Whether to use scrambled `SobolGenerator` (`true` when `n_names + 1 <= 64`) or `Pcg64` (`false`).
    pub quasi_random: bool,
    /// Whether to apply antithetic variates `-Z`.
    pub antithetic: bool,
}

impl GaussianCopulaDefaultModel {
    /// Creates a validated [`GaussianCopulaDefaultModel`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `correlation` or `paths` is out of bounds.
    pub fn new(correlation: f64, paths: usize, seed: u64) -> Result<Self> {
        if !correlation.is_finite() || !(0.0..=0.9995).contains(&correlation) || paths < 64 {
            return Err(Error::InvalidSpecification(
                "GaussianCopulaDefaultModel requires correlation in [0, 0.9995] and paths >= 64"
                    .into(),
            ));
        }
        Ok(Self {
            correlation,
            paths,
            seed,
            quasi_random: true,
            antithetic: true,
        })
    }

    /// Simulates correlated default times (in `Act365F` years from `valuation_date`) for `constituents`.
    ///
    /// Deterministic and bit-identical across native Rayon threads and single-threaded WASM.
    ///
    /// # Errors
    ///
    /// Propagates survival-curve lookup or Sobol initialization errors.
    pub fn simulate_default_times(
        &self,
        constituents: &[CopulaConstituent],
        market: &Market<f64>,
        valuation_date: Date,
    ) -> Result<Vec<Vec<f64>>> {
        let m = constituents.len();
        if m == 0 {
            return Err(Error::InvalidSpecification(
                "simulate_default_times requires at least one constituent".into(),
            ));
        }
        // Build knot grids (time_years, -ln S(t)) for exact O(log K) survival quantile inversion!
        let dc = DayCount::Act365F;
        let mut knot_tables: Vec<Vec<(f64, f64)>> = Vec::with_capacity(m);
        for c in constituents {
            let sc = survival_curve(market, &c.credit)?;
            let nodes = sc.node_dates().unwrap_or_else(|| {
                vec![
                    valuation_date,
                    valuation_date.add_days(365).unwrap_or(valuation_date),
                    valuation_date.add_days(365 * 5).unwrap_or(valuation_date),
                    valuation_date.add_days(365 * 10).unwrap_or(valuation_date),
                ]
            });
            let mut tbl = Vec::with_capacity(nodes.len());
            for &nd in &nodes {
                let t = dc.year_fraction(valuation_date, nd, DayCountContext::default())?;
                let q = sc.value(nd)?.clamp(1e-15, 1.0);
                tbl.push((t, -q.ln()));
            }
            if tbl.len() < 2 {
                let d5 = valuation_date.add_days(365 * 5)?;
                let q5 = sc.value(d5)?.clamp(1e-15, 1.0);
                tbl.push((5.0, -q5.ln()));
            }
            knot_tables.push(tbl);
        }

        let dim = m + 1;
        let sobol_opt = if self.quasi_random && dim <= 64 {
            Some(SobolGenerator::with_scramble(dim, Some(self.seed))?)
        } else {
            None
        };
        let beta = self.correlation.sqrt();
        let comp = (1.0 - self.correlation).sqrt();
        let indices: Vec<usize> = (0..self.paths).collect();

        let paths_out =
            parallel::try_map(&indices, |&p_idx| -> tenorquant_core::Result<Vec<f64>> {
                let base_idx = if self.antithetic { p_idx / 2 } else { p_idx };
                let sign = if self.antithetic && p_idx % 2 == 1 {
                    -1.0
                } else {
                    1.0
                };
                let mut z = vec![0.0_f64; dim];
                if let Some(sob) = &sobol_opt {
                    sob.normal_point_at(base_idx as u64, &mut z)?;
                } else {
                    let mut rng = Pcg64::for_path(self.seed, base_idx as u64, dim);
                    for slot in &mut z {
                        *slot = rng.next_standard_normal();
                    }
                }
                if sign < 0.0 {
                    for slot in &mut z {
                        *slot = -*slot;
                    }
                }
                let sys = z[0];
                let mut taus = Vec::with_capacity(m);
                for i in 0..m {
                    let zi = beta * sys + comp * z[i + 1];
                    let u_surv = (-zi).normal_cdf().clamp(1e-15, 1.0 - 1e-15);
                    let target_cum_h = -u_surv.ln();
                    taus.push(invert_cum_hazard(&knot_tables[i], target_cum_h));
                }
                Ok(taus)
            })?;
        Ok(paths_out)
    }

    /// Empirical single-name survival recovery check (`max_i |Q_MC(T) - Q_exact(T)|`) at `horizon_date`.
    ///
    /// # Errors
    ///
    /// Propagates simulation or curve errors.
    pub fn max_survival_recovery_error(
        &self,
        constituents: &[CopulaConstituent],
        market: &Market<f64>,
        valuation_date: Date,
        horizon_date: Date,
    ) -> Result<f64> {
        let sim = self.simulate_default_times(constituents, market, valuation_date)?;
        let t_hor = DayCount::Act365F.year_fraction(
            valuation_date,
            horizon_date,
            DayCountContext::default(),
        )?;
        let inv_n = 1.0 / (self.paths as f64);
        let mut max_err = 0.0_f64;
        for (i, c) in constituents.iter().enumerate() {
            let exact_q = survival_curve(market, &c.credit)?.value(horizon_date)?;
            let surv_cnt = sim.iter().filter(|row| row[i] > t_hor).count() as f64;
            let emp_q = surv_cnt * inv_n;
            let err = (emp_q - exact_q).abs();
            if err > max_err {
                max_err = err;
            }
        }
        Ok(max_err)
    }
}

fn invert_cum_hazard(knots: &[(f64, f64)], target_cum_h: f64) -> f64 {
    if target_cum_h <= 0.0 {
        return 0.0;
    }
    for w in knots.windows(2) {
        let (t0, ch0) = w[0];
        let (t1, ch1) = w[1];
        if target_cum_h <= ch1 {
            let dch = ch1 - ch0;
            if dch <= 1e-16 {
                return t1;
            }
            return t0 + (target_cum_h - ch0) * (t1 - t0) / dch;
        }
    }
    let n = knots.len();
    let (t_last, ch_last) = knots[n - 1];
    let (t_prev, ch_prev) = knots[n - 2];
    let tail_h = ((ch_last - ch_prev) / (t_last - t_prev).max(1e-12)).max(1e-8);
    t_last + (target_cum_h - ch_last) / tail_h
}
