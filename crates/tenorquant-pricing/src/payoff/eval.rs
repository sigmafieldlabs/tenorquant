//! Generic `Real` evaluator and Savine–Andreasen linear-ramp indicator smoothing for [`Payoff`]
//! programs (`PR02`).

use std::collections::BTreeMap;

use tenorquant_core::{Currency, Date, Real};
use tenorquant_market::{Error, Result};

use crate::ProductState;
use crate::payoff::{BinaryOp, CompareOp, Cond, Expr, Payoff, Stmt, UnaryOp};

/// Savine–Andreasen linear-ramp indicator smoothing configuration (`PR02`).
///
/// Replaces discontinuous Heaviside steps $\mathbb{I}(x > 0)$ with the continuous piecewise-linear
/// ramp $\mathrm{clamp}\!\left(\frac{x + \varepsilon}{2\varepsilon}, 0, 1\right)$ of half-width
/// $\varepsilon = \text{half\_width} > 0$, enabling low-variance pathwise `Dual` / `Adjoint` Greeks
/// across digital barriers, range accruals, and TARN/TARF caps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SmoothingConfig {
    /// Positive ramp half-width $\varepsilon > 0$ in the scale of the compared expressions.
    pub half_width: f64,
}

impl SmoothingConfig {
    /// Creates a validated [`SmoothingConfig`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `half_width` is non-finite or `<= 0.0`.
    pub fn new(half_width: f64) -> Result<Self> {
        if !half_width.is_finite() || half_width <= 0.0 {
            return Err(Error::InvalidSpecification(format!(
                "SmoothingConfig half_width must be finite and positive, found {half_width}"
            )));
        }
        Ok(Self { half_width })
    }
}

/// Evaluates the sharp (`smoothing = None`) or linear-ramp smoothed (`Some(cfg)`) indicator of
/// `diff > 0` (`strict = true`) or `diff >= 0` (`strict = false`) in generic `T: Real`.
pub fn smooth_heaviside<T: Real>(diff: T, strict: bool, smoothing: Option<SmoothingConfig>) -> T {
    match smoothing {
        None => {
            let active = if strict {
                diff.value() > 0.0
            } else {
                diff.value() >= 0.0
            };
            T::from_f64(if active { 1.0 } else { 0.0 })
        }
        Some(cfg) => {
            let eps = cfg.half_width;
            let raw = (diff + T::from_f64(eps)) / T::from_f64(2.0 * eps);
            raw.max(T::from_f64(0.0)).min(T::from_f64(1.0))
        }
    }
}

/// Supplies pathwise or historical market observables and discount factors during [`evaluate_payoff`] (`PR02`).
pub trait PayoffPathProvider<T: Real> {
    /// Valuation cutoff date: cashflows with `payment_date <= valuation_date()` are treated as
    /// already settled (`PV = 0`), while historical events (`decision_date <= valuation_date()`)
    /// can still evolve state if replaying from inception.
    fn valuation_date(&self) -> Date;

    /// Evaluates `observable` on `date`.
    ///
    /// # Errors
    ///
    /// Returns an error when a required fixing or simulated observable is unavailable.
    fn observe(&self, observable: &str, date: Date) -> Result<T>;

    /// Discount factor (times FX spot/numeraire conversion into `reporting_currency`) for a unit
    /// cashflow in `currency` paid on `payment_date > valuation_date()`.
    ///
    /// # Errors
    ///
    /// Returns an error if discount or FX conversion fails.
    fn discount_to_reporting(
        &self,
        currency: Currency,
        reporting_currency: Currency,
        payment_date: Date,
    ) -> Result<T>;
}

/// Result of evaluating a [`Payoff`] along one path or deterministic scenario (`PR02`).
#[derive(Debug, Clone)]
pub struct PayoffEvaluation<T: Real> {
    /// Discounted present value in `payoff.reporting_currency` of all future cashflows (`payment_date > valuation`).
    pub present_value: T,
    /// Survival / alive weight in `[0, 1]` after the final event (`0.0` if knocked out / terminated).
    pub terminal_alive_weight: T,
    /// Updated [`ProductState`] projected to primal `f64` values (suitable for EOD lifecycle updates).
    pub updated_state: ProductState,
}

/// Paired sharp (`smoothing = None`) and smoothed (`Some(smoothing)`) present values (`PR02`).
#[derive(Debug, Clone)]
pub struct SharpAndSmoothedPv<T: Real> {
    /// Unsmoothed discontinuous payoff evaluation.
    pub sharp: PayoffEvaluation<T>,
    /// Linear-ramp smoothed payoff evaluation carrying continuous pathwise AD sensitivities.
    pub smoothed: PayoffEvaluation<T>,
}

struct ExecEnv<T: Real> {
    state_regs: BTreeMap<String, T>,
    locals: BTreeMap<String, T>,
    alive_weight: T,
    pv: T,
}

/// Evaluates `payoff` against `provider`, optionally resuming from a mid-life `initial_product_state`
/// (in which case events strictly on or before `provider.valuation_date()` are skipped because their
/// effect is already captured in `initial_product_state`, whereas passing `None` replays all events
/// from `payoff.initial_state`).
///
/// # Errors
///
/// Propagates observable, domain, or discount errors.
pub fn evaluate_payoff<T, P>(
    payoff: &Payoff,
    provider: &P,
    initial_product_state: Option<&ProductState>,
    smoothing: Option<SmoothingConfig>,
) -> Result<PayoffEvaluation<T>>
where
    T: Real,
    P: PayoffPathProvider<T> + ?Sized,
{
    let valuation = provider.valuation_date();
    let mut state_regs: BTreeMap<String, T> = payoff
        .initial_state
        .iter()
        .map(|(k, &v)| (k.clone(), T::from_f64(v)))
        .collect();

    let (mut alive_flag, resume_cutoff) = match initial_product_state {
        Some(ps) => {
            if !ps.alive || ps.exercised {
                return Ok(PayoffEvaluation {
                    present_value: T::from_f64(0.0),
                    terminal_alive_weight: T::from_f64(0.0),
                    updated_state: ps.clone(),
                });
            }
            for (k, &v) in &ps.registers {
                state_regs.insert(k.clone(), T::from_f64(v));
            }
            if state_regs.contains_key("paid")
                && ps.paid_to_date != 0.0
                && !ps.registers.contains_key("paid")
            {
                state_regs.insert("paid".into(), T::from_f64(ps.paid_to_date));
            }
            if state_regs.contains_key("units")
                && ps.accumulated_units != 0.0
                && !ps.registers.contains_key("units")
            {
                state_regs.insert("units".into(), T::from_f64(ps.accumulated_units));
            }
            (true, Some(valuation))
        }
        None => (true, None),
    };

    let mut env = ExecEnv {
        state_regs,
        locals: BTreeMap::new(),
        alive_weight: T::from_f64(1.0),
        pv: T::from_f64(0.0),
    };
    let mut terminated_date: Option<Date> = None;

    for event in &payoff.events {
        if let Some(cutoff) = resume_cutoff
            && event.decision_date <= cutoff
        {
            continue;
        }
        if smoothing.is_none() && env.alive_weight.value() <= 0.0 {
            break;
        }
        env.locals.clear();
        let alive_before = env.alive_weight.value();
        eval_stmts(
            &event.statements,
            payoff.reporting_currency,
            provider,
            smoothing,
            T::from_f64(1.0),
            &mut env,
        )?;
        if alive_before > 0.5 && env.alive_weight.value() <= 0.5 && terminated_date.is_none() {
            alive_flag = false;
            terminated_date = Some(event.decision_date);
        }
    }

    let mut out_state = initial_product_state.cloned().unwrap_or_default();
    out_state.alive = alive_flag && env.alive_weight.value() > 0.5;
    if let Some(td) = terminated_date {
        out_state.exercise_date = Some(td);
    }
    for (k, v) in &env.state_regs {
        out_state.registers.insert(k.clone(), v.value());
    }
    if let Some(paid) = env.state_regs.get("paid") {
        out_state.paid_to_date = paid.value();
    }
    if let Some(units) = env.state_regs.get("units") {
        out_state.accumulated_units = units.value();
    }

    Ok(PayoffEvaluation {
        present_value: env.pv,
        terminal_alive_weight: env.alive_weight,
        updated_state: out_state,
    })
}

/// Evaluates both the sharp (`smoothing = None`) and smoothed (`Some(smoothing)`) PVs on `provider`
/// so callers can inspect smoothing bias alongside continuous AD Greeks (`PR02`).
///
/// # Errors
///
/// Propagates errors from [`evaluate_payoff`].
pub fn evaluate_payoff_sharp_and_smoothed<T, P>(
    payoff: &Payoff,
    provider: &P,
    initial_product_state: Option<&ProductState>,
    smoothing: SmoothingConfig,
) -> Result<SharpAndSmoothedPv<T>>
where
    T: Real,
    P: PayoffPathProvider<T> + ?Sized,
{
    let sharp = evaluate_payoff(payoff, provider, initial_product_state, None)?;
    let smoothed = evaluate_payoff(payoff, provider, initial_product_state, Some(smoothing))?;
    Ok(SharpAndSmoothedPv { sharp, smoothed })
}

fn eval_stmts<T, P>(
    stmts: &[Stmt],
    reporting_currency: Currency,
    provider: &P,
    smoothing: Option<SmoothingConfig>,
    branch_weight: T,
    env: &mut ExecEnv<T>,
) -> Result<()>
where
    T: Real,
    P: PayoffPathProvider<T> + ?Sized,
{
    if smoothing.is_none() && (branch_weight.value() <= 0.0 || env.alive_weight.value() <= 0.0) {
        return Ok(());
    }
    for stmt in stmts {
        if smoothing.is_none() && env.alive_weight.value() <= 0.0 {
            break;
        }
        match stmt {
            Stmt::Let { name, value } => {
                let v = eval_expr(value, provider, smoothing, env)?;
                env.locals.insert(name.clone(), v);
            }
            Stmt::SetState { name, value } => {
                let new_val = eval_expr(value, provider, smoothing, env)?;
                let eff_w = branch_weight.clone() * env.alive_weight.clone();
                let old_val = env
                    .state_regs
                    .get(name)
                    .cloned()
                    .unwrap_or_else(|| T::from_f64(0.0));
                let blended = old_val.clone() + eff_w * (new_val - old_val);
                env.state_regs.insert(name.clone(), blended);
            }
            Stmt::Pay {
                amount,
                currency,
                payment_date,
            } => {
                let amt = eval_expr(amount, provider, smoothing, env)?;
                if *payment_date > provider.valuation_date() {
                    let df = provider.discount_to_reporting(
                        *currency,
                        reporting_currency,
                        *payment_date,
                    )?;
                    let eff_w = branch_weight.clone() * env.alive_weight.clone();
                    env.pv = env.pv.clone() + eff_w * amt * df;
                }
            }
            Stmt::If {
                cond,
                then_body,
                else_body,
            } => {
                let w_cond = eval_cond(cond, provider, smoothing, env)?;
                if smoothing.is_none() {
                    if w_cond.value() >= 0.5 {
                        eval_stmts(
                            then_body,
                            reporting_currency,
                            provider,
                            smoothing,
                            branch_weight.clone(),
                            env,
                        )?;
                    } else if !else_body.is_empty() {
                        eval_stmts(
                            else_body,
                            reporting_currency,
                            provider,
                            smoothing,
                            branch_weight.clone(),
                            env,
                        )?;
                    }
                } else {
                    let w_then = branch_weight.clone() * w_cond.clone();
                    let w_else = branch_weight.clone() * (T::from_f64(1.0) - w_cond);
                    let saved_locals = env.locals.clone();
                    if !then_body.is_empty() {
                        eval_stmts(
                            then_body,
                            reporting_currency,
                            provider,
                            smoothing,
                            w_then,
                            env,
                        )?;
                    }
                    env.locals = saved_locals.clone();
                    if !else_body.is_empty() {
                        eval_stmts(
                            else_body,
                            reporting_currency,
                            provider,
                            smoothing,
                            w_else,
                            env,
                        )?;
                    }
                    env.locals = saved_locals;
                }
            }
            Stmt::Terminate => {
                // Reduce remaining alive weight by `1 - branch_weight`: if `branch_weight == 1`, `alive_weight -> 0`!
                env.alive_weight =
                    env.alive_weight.clone() * (T::from_f64(1.0) - branch_weight.clone());
            }
        }
    }
    Ok(())
}

fn eval_cond<T, P>(
    cond: &Cond,
    provider: &P,
    smoothing: Option<SmoothingConfig>,
    env: &ExecEnv<T>,
) -> Result<T>
where
    T: Real,
    P: PayoffPathProvider<T> + ?Sized,
{
    match cond {
        Cond::Compare {
            cmp_op,
            left,
            right,
        } => {
            let l = eval_expr(left, provider, smoothing, env)?;
            let r = eval_expr(right, provider, smoothing, env)?;
            Ok(match cmp_op {
                CompareOp::Gt => smooth_heaviside(l - r, true, smoothing),
                CompareOp::Ge => smooth_heaviside(l - r, false, smoothing),
                CompareOp::Lt => smooth_heaviside(r - l, true, smoothing),
                CompareOp::Le => smooth_heaviside(r - l, false, smoothing),
            })
        }
        Cond::Between {
            value,
            lower,
            upper,
        } => {
            let v = eval_expr(value, provider, smoothing, env)?;
            let lo = eval_expr(lower, provider, smoothing, env)?;
            let hi = eval_expr(upper, provider, smoothing, env)?;
            let w_lo = smooth_heaviside(v.clone() - lo, false, smoothing);
            let w_hi = smooth_heaviside(hi - v, false, smoothing);
            Ok(w_lo * w_hi)
        }
        Cond::And { left, right } => {
            let wl = eval_cond(left, provider, smoothing, env)?;
            let wr = eval_cond(right, provider, smoothing, env)?;
            Ok(wl * wr)
        }
        Cond::Or { left, right } => {
            let wl = eval_cond(left, provider, smoothing, env)?;
            let wr = eval_cond(right, provider, smoothing, env)?;
            Ok(wl.clone() + wr.clone() - wl * wr)
        }
        Cond::Not { arg } => {
            let w = eval_cond(arg, provider, smoothing, env)?;
            Ok(T::from_f64(1.0) - w)
        }
    }
}

fn eval_expr<T, P>(
    expr: &Expr,
    provider: &P,
    smoothing: Option<SmoothingConfig>,
    env: &ExecEnv<T>,
) -> Result<T>
where
    T: Real,
    P: PayoffPathProvider<T> + ?Sized,
{
    match expr {
        Expr::Const { value } => Ok(T::from_f64(*value)),
        Expr::Var { name } => env
            .locals
            .get(name)
            .or_else(|| env.state_regs.get(name))
            .cloned()
            .ok_or_else(|| Error::MissingData(format!("undefined payoff variable {name:?}"))),
        Expr::Observe { observable, date } => provider.observe(observable, *date),
        Expr::Unary { unary_op, arg } => {
            let x = eval_expr(arg, provider, smoothing, env)?;
            Ok(match unary_op {
                UnaryOp::Neg => -x,
                UnaryOp::Abs => x.abs(),
                UnaryOp::Exp => x.exp(),
                UnaryOp::Ln => x.ln()?,
                UnaryOp::Sqrt => x.sqrt()?,
            })
        }
        Expr::Binary {
            binary_op,
            left,
            right,
        } => {
            let l = eval_expr(left, provider, smoothing, env)?;
            let r = eval_expr(right, provider, smoothing, env)?;
            Ok(match binary_op {
                BinaryOp::Add => l + r,
                BinaryOp::Sub => l - r,
                BinaryOp::Mul => l * r,
                BinaryOp::Div => {
                    if r.value().abs() <= 1e-30 {
                        return Err(Error::InvalidSpecification(
                            "division by zero in Payoff expression".into(),
                        ));
                    }
                    l / r
                }
                BinaryOp::Min => l.min(r),
                BinaryOp::Max => l.max(r),
                BinaryOp::Pow => l.powf(r.value())?,
            })
        }
        Expr::Select {
            cond,
            then_expr,
            else_expr,
        } => {
            let w = eval_cond(cond, provider, smoothing, env)?;
            let t_val = eval_expr(then_expr, provider, smoothing, env)?;
            let e_val = eval_expr(else_expr, provider, smoothing, env)?;
            Ok(e_val.clone() + w * (t_val - e_val))
        }
    }
}
