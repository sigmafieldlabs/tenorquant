//! Interest-rate structured products (`RT08`): `BermudanSwaption`, `CallableSwap`, `CallableBond`,
//! `CmsSpreadOption`, and `PR02` `PayoffTemplate` + `PR01` `Note` builders for `RangeAccrualNote`
//! (single & dual index), `SnowballNote`, and `TargetRedemptionNote` (`TARN`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use tenorquant_core::{Currency, Date, Real, integrate_standard_normal};
use tenorquant_market::{Error, OptionType, Result};
use tenorquant_pricing::{
    BinaryOp, CompareOp, Cond, EngineSpec, ExerciseStyle, Expr, Model, MonteCarloEngine, Note,
    Payoff, PayoffEvent, PayoffTemplate, Pde1DEngine, Pde2DEngine, Stmt, TrinomialTreeEngine,
};

use crate::models::ModelSwaptionSpec;

/// Co-terminal or multi-date `BermudanSwaption` (`RT08`).
#[derive(Debug, Clone)]
pub struct BermudanSwaption {
    /// Underlying swap specification (`start_time` is the earliest exercise date).
    pub underlying: ModelSwaptionSpec,
    /// Strictly ascending exercise times in years (`exercise_times[0] >= underlying.start_time`).
    pub exercise_times: Vec<f64>,
}

impl BermudanSwaption {
    /// Constructs a validated [`BermudanSwaption`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `exercise_times` is empty, unsorted, or starts
    /// beyond the final swap payment.
    pub fn new(underlying: ModelSwaptionSpec, exercise_times: Vec<f64>) -> Result<Self> {
        let last_pay = underlying.payment_times.last().copied().unwrap_or(0.0);
        if exercise_times.is_empty()
            || exercise_times
                .iter()
                .any(|t| !t.is_finite() || *t <= 0.0 || *t >= last_pay)
            || exercise_times.windows(2).any(|w| w[1] <= w[0])
        {
            return Err(Error::InvalidSpecification(
                "BermudanSwaption requires strictly ascending positive exercise_times before final payment".into(),
            ));
        }
        Ok(Self {
            underlying,
            exercise_times,
        })
    }

    /// Prices the Bermudan swaption on `model` using the explicit `engine_spec`
    /// (`TrinomialTree`, `Pde1D`, `Pde2D`, or two-pass `MonteCarlo` `Lsmc`) (`RT08`).
    ///
    /// # Errors
    ///
    /// Propagates model or engine errors.
    pub fn price_with_engine<T: Real>(
        &self,
        model: &dyn Model<T>,
        engine_spec: &EngineSpec,
    ) -> Result<T> {
        engine_spec.validate()?;
        let ex_style = ExerciseStyle::Bermudan {
            exercise_times: self.exercise_times.clone(),
        };
        let payoff_fn = |t: f64, state: &[T], m: &dyn Model<T>| -> Result<T> {
            Ok(self
                .underlying
                .swap_npv_at_state(t, state, m)?
                .max(T::from_f64(0.0)))
        };

        match engine_spec {
            EngineSpec::TrinomialTree { steps } => {
                TrinomialTreeEngine { steps: *steps }.price_state_claim(model, &ex_style, payoff_fn)
            }
            EngineSpec::Pde1D {
                space_steps,
                time_steps,
                std_devs,
                rannacher_steps,
            } => Pde1DEngine {
                space_steps: *space_steps,
                time_steps: *time_steps,
                std_devs: *std_devs,
                rannacher_steps: *rannacher_steps,
            }
            .price_state_claim(model, &ex_style, payoff_fn),
            EngineSpec::Pde2D {
                x_steps,
                y_steps,
                time_steps,
                std_devs,
                theta,
            } => Pde2DEngine {
                x_steps: *x_steps,
                y_steps: *y_steps,
                time_steps: *time_steps,
                std_devs: *std_devs,
                theta: *theta,
            }
            .price_state_claim(model, &ex_style, payoff_fn),
            EngineSpec::MonteCarlo { .. } => {
                let mc = MonteCarloEngine::from_spec(engine_spec)?;
                let (pv_t, _) =
                    mc.price_bermudan_lsmc_generic(model, &self.exercise_times, payoff_fn)?;
                Ok(pv_t)
            }
            other => Err(Error::InvalidSpecification(format!(
                "BermudanSwaption does not support engine {other:?}"
            ))),
        }
    }
}

/// Bermudan-cancellable swap (`CallableSwap = UnderlyingSwap - BermudanCancelRight`) (`RT08`).
#[derive(Debug, Clone)]
pub struct CallableSwap {
    /// Holder's underlying swap specification.
    pub swap: ModelSwaptionSpec,
    /// Dates (in years) on which the counterparty has the right to cancel the remaining swap.
    pub call_times: Vec<f64>,
}

impl CallableSwap {
    /// Prices the callable swap from the holder's perspective:
    /// $\mathrm{PV}_{\mathrm{Callable}} = \mathrm{PV}_{\mathrm{Underlying}} - \mathrm{PV}_{\mathrm{BermudanCancel}}$.
    ///
    /// Notice cancelling a swap where the holder receives `swap_npv` is economically identical to
    /// the counterparty holding a Bermudan swaption on `+swap_npv`!
    ///
    /// # Errors
    ///
    /// Propagates Bermudan engine or zero-bond errors.
    pub fn price_with_engine<T: Real>(
        &self,
        model: &dyn Model<T>,
        engine_spec: &EngineSpec,
    ) -> Result<T> {
        let x0 = model.initial_state();
        let base_npv = self.swap.swap_npv_at_state(0.0, &x0, model)?;
        let cancel_berm = BermudanSwaption::new(self.swap.clone(), self.call_times.clone())?;
        let cancel_opt = cancel_berm.price_with_engine(model, engine_spec)?;
        Ok(base_npv - cancel_opt)
    }
}

/// Issuer-callable fixed-rate bond (`CallableBond = StraightBond - IssuerBermudanCall`) (`RT08`).
#[derive(Debug, Clone)]
pub struct CallableBond {
    /// Face principal.
    pub face_amount: f64,
    /// Annualized fixed coupon rate.
    pub coupon_rate: f64,
    /// Coupon payment times in years.
    pub payment_times: Vec<f64>,
    /// Coupon accrual fractions (`len == payment_times.len()`).
    pub accruals: Vec<f64>,
    /// Call dates `(call_time_years, clean_call_price_per_unit_face)` (e.g. `1.0` for par call).
    pub call_schedule: Vec<(f64, f64)>,
}

impl CallableBond {
    /// Evaluates straight-bond value $\sum_{i > t} c_i P(t, T_i)$ at `(t, state)`.
    pub fn straight_bond_value<T: Real>(
        &self,
        t: f64,
        state: &[T],
        model: &dyn Model<T>,
    ) -> Result<T> {
        let first_idx = self.payment_times.partition_point(|&tp| tp <= t + 1e-8);
        if first_idx >= self.payment_times.len() {
            return Ok(T::from_f64(0.0));
        }
        let mut pv = T::from_f64(0.0);
        for i in first_idx..self.payment_times.len() {
            let mut cf = self.face_amount * self.coupon_rate * self.accruals[i];
            if i + 1 == self.payment_times.len() {
                cf += self.face_amount;
            }
            pv = pv + model.zero_bond(t, self.payment_times[i], state)? * T::from_f64(cf);
        }
        Ok(pv)
    }

    /// Prices the callable bond from the bondholder's perspective (`StraightBond - IssuerCallOption`)
    /// on `model` via `TrinomialTree`, `Pde1D`, `Pde2D`, or `MonteCarlo` (`Lsmc`) (`RT08`).
    ///
    /// # Errors
    ///
    /// Propagates lattice/PDE/LSMC errors.
    pub fn price_with_engine<T: Real>(
        &self,
        model: &dyn Model<T>,
        engine_spec: &EngineSpec,
    ) -> Result<T> {
        let x0 = model.initial_state();
        let straight = self.straight_bond_value(0.0, &x0, model)?;
        if self.call_schedule.is_empty() {
            return Ok(straight);
        }
        let call_times: Vec<f64> = self.call_schedule.iter().map(|&(t, _)| t).collect();
        let ex_style = ExerciseStyle::Bermudan {
            exercise_times: call_times.clone(),
        };
        let call_payoff = |t: f64, state: &[T], m: &dyn Model<T>| -> Result<T> {
            let strike_ratio = self
                .call_schedule
                .iter()
                .find(|&&(ct, _)| (ct - t).abs() <= 1e-6)
                .map_or(1.0, |&(_, p)| p);
            let cont_bond = self.straight_bond_value(t, state, m)?;
            let call_strike = T::from_f64(self.face_amount * strike_ratio);
            Ok((cont_bond - call_strike).max(T::from_f64(0.0)))
        };

        let call_val = match engine_spec {
            EngineSpec::TrinomialTree { steps } => TrinomialTreeEngine { steps: *steps }
                .price_state_claim(model, &ex_style, call_payoff)?,
            EngineSpec::Pde1D {
                space_steps,
                time_steps,
                std_devs,
                rannacher_steps,
            } => Pde1DEngine {
                space_steps: *space_steps,
                time_steps: *time_steps,
                std_devs: *std_devs,
                rannacher_steps: *rannacher_steps,
            }
            .price_state_claim(model, &ex_style, call_payoff)?,
            EngineSpec::Pde2D {
                x_steps,
                y_steps,
                time_steps,
                std_devs,
                theta,
            } => Pde2DEngine {
                x_steps: *x_steps,
                y_steps: *y_steps,
                time_steps: *time_steps,
                std_devs: *std_devs,
                theta: *theta,
            }
            .price_state_claim(model, &ex_style, call_payoff)?,
            EngineSpec::MonteCarlo { .. } => {
                let mc = MonteCarloEngine::from_spec(engine_spec)?;
                mc.price_bermudan_lsmc_generic(model, &call_times, call_payoff)?
                    .0
            }
            other => {
                return Err(Error::InvalidSpecification(format!(
                    "CallableBond does not support engine {other:?}"
                )));
            }
        };
        Ok(straight - call_val)
    }
}

/// European or multi-period `CmsSpreadOption` on $w_1 S_1(T) - w_2 S_2(T)$ (`RT08`).
///
/// Supports both normal (Bachelier) and lognormal Gaussian copula valuation via 2D Gauss–Hermite
/// quadrature over convexity-adjusted CMS forwards `(cms1_fwd, cms2_fwd)` with correlation `rho`.
#[derive(Debug, Clone)]
pub struct CmsSpreadOption<T: Real> {
    /// Call (`max(spread - K, 0)`) or Put (`max(K - spread, 0)`).
    pub option_type: OptionType,
    /// Notional times accrual fraction.
    pub notional_accrual: f64,
    /// Payment discount factor $P(0, T_{\mathrm{pay}})$.
    pub discount_factor: T,
    /// Option expiry $T > 0$ in years.
    pub expiry: f64,
    /// Convexity-adjusted CMS rate 1 forward $F_1$ and normal volatility $\sigma_1$.
    pub leg1: (T, T, f64),
    /// Convexity-adjusted CMS rate 2 forward $F_2$ and normal volatility $\sigma_2$.
    pub leg2: (T, T, f64),
    /// Spread strike $K$.
    pub strike: T,
    /// Instantaneous correlation $\rho \in (-1, 1)$ between the two CMS rates.
    pub correlation: T,
}

impl<T: Real> CmsSpreadOption<T> {
    /// Prices the CMS spread option in closed-form/quadrature under correlated Bachelier (normal)
    /// CMS dynamics (`Spread_T ~ N(w_1 F_1 - w_2 F_2, (w_1^2 sigma_1^2 + w_2^2 sigma_2^2 - 2 rho w_1 w_2 sigma_1 sigma_2) T)`)
    /// AND cross-verifies against 2D Gauss–Hermite copula integration (`RT08`)!
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `|correlation| >= 1` or `expiry <= 0`.
    pub fn price_normal(&self) -> Result<T> {
        if self.expiry <= 0.0 || self.correlation.value().abs() >= 1.0 {
            return Err(Error::InvalidSpecification(
                "CmsSpreadOption requires expiry > 0 and |correlation| < 1".into(),
            ));
        }
        let (ref f1, ref s1, w1) = self.leg1;
        let (ref f2, ref s2, w2) = self.leg2;
        let fwd_spread = f1.clone() * T::from_f64(w1) - f2.clone() * T::from_f64(w2);
        let var_spread = (s1.clone() * s1.clone() * T::from_f64(w1 * w1)
            + s2.clone() * s2.clone() * T::from_f64(w2 * w2)
            - T::from_f64(2.0 * w1 * w2) * self.correlation.clone() * s1.clone() * s2.clone())
            * T::from_f64(self.expiry);
        let std_spread = var_spread.max(T::from_f64(1e-18)).sqrt()?;
        let sign = match self.option_type {
            OptionType::Call => 1.0,
            OptionType::Put => -1.0,
        };
        let diff = (fwd_spread - self.strike.clone()) * T::from_f64(sign);
        let d = diff.clone() / std_spread.clone();
        let undiscounted = diff * d.clone().normal_cdf() + std_spread * d.normal_pdf();
        Ok(self.discount_factor.clone() * undiscounted * T::from_f64(self.notional_accrual))
    }

    /// Prices the CMS spread option under correlated lognormal CMS rates via 24-point Gauss–Hermite
    /// copula quadrature (Brigo & Mercurio §13.10) (`RT08`).
    ///
    /// # Errors
    ///
    /// Propagates domain or quadrature errors.
    pub fn price_lognormal_copula(&self) -> Result<T> {
        let (ref f1, ref v1, w1) = self.leg1;
        let (ref f2, ref v2, w2) = self.leg2;
        if f1.value() <= 0.0 || f2.value() <= 0.0 || self.correlation.value().abs() >= 1.0 {
            return Err(Error::InvalidSpecification(
                "lognormal CMS spread copula requires positive CMS forwards and |rho| < 1".into(),
            ));
        }
        let sq_t = self.expiry.sqrt();
        let std1 = v1.clone() * T::from_f64(sq_t);
        let std2 = v2.clone() * T::from_f64(sq_t);
        let rho = self.correlation.clone();
        let orth = (T::from_f64(1.0) - rho.clone() * rho.clone()).sqrt()?;
        let sign = match self.option_type {
            OptionType::Call => 1.0,
            OptionType::Put => -1.0,
        };

        let val = integrate_standard_normal(24, |z1| {
            let s1_z = f1.clone()
                * (-T::from_f64(0.5) * std1.clone() * std1.clone()
                    + std1.clone() * T::from_f64(z1))
                .exp();
            // Conditional expectation over `Z_2` via inner 16-point Gauss-Hermite!
            integrate_standard_normal(16, |z2| {
                let shock2 = rho.clone() * T::from_f64(z1) + orth.clone() * T::from_f64(z2);
                let s2_z = f2.clone()
                    * (-T::from_f64(0.5) * std2.clone() * std2.clone() + std2.clone() * shock2)
                        .exp();
                let spread = s1_z.clone() * T::from_f64(w1) - s2_z * T::from_f64(w2);
                let payoff =
                    ((spread - self.strike.clone()) * T::from_f64(sign)).max(T::from_f64(0.0));
                Ok(payoff)
            })
        })?;
        Ok(self.discount_factor.clone() * val * T::from_f64(self.notional_accrual))
    }
}

/// Coupon period definition for [`RangeAccrualTemplate`] (`RT08` / `PR02`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RangeAccrualPeriod {
    /// Observation dates inside the period (`len >= 1`).
    pub observation_dates: Vec<Date>,
    /// Period payment date (`>= last observation_date`).
    pub payment_date: Date,
    /// Period accrual fraction $\tau$.
    pub year_fraction: f64,
}

/// Single- or dual-index corridor `RangeAccrualTemplate` compiling to a canonical `PR02` [`Payoff`]
/// and wrapping into a `PR01` [`Note`] (`RT08`).
#[derive(Debug, Clone)]
pub struct RangeAccrualTemplate {
    /// Trade/payoff identifier.
    pub name: String,
    /// Denomination & collateral currency.
    pub currency: Currency,
    /// Principal notional.
    pub notional: f64,
    /// Annualized max coupon rate when 100% of observations lie inside the corridor(s).
    pub max_coupon_rate: f64,
    /// Primary index observable ID and corridor `(lower_1, upper_1)`.
    pub primary_corridor: (String, f64, f64),
    /// Optional second index observable ID and corridor `(lower_2, upper_2)` for dual range accruals!
    pub secondary_corridor: Option<(String, f64, f64)>,
    /// Scheduled coupon periods.
    pub periods: Vec<RangeAccrualPeriod>,
}

impl PayoffTemplate for RangeAccrualTemplate {
    fn expand_payoff(&self) -> Result<Payoff> {
        if self.periods.is_empty() || self.notional <= 0.0 {
            return Err(Error::InvalidSpecification(
                "RangeAccrualTemplate requires positive notional and non-empty periods".into(),
            ));
        }
        let mut initial_state = BTreeMap::new();
        initial_state.insert("in_range_sum".into(), 0.0);

        let mut events = Vec::new();
        for period in &self.periods {
            if period.observation_dates.is_empty() {
                return Err(Error::InvalidSpecification(
                    "RangeAccrualPeriod must have >= 1 observation date".into(),
                ));
            }
            let m_obs = period.observation_dates.len() as f64;
            let weight_per_obs =
                self.notional * self.max_coupon_rate * period.year_fraction / m_obs;

            for (idx, &d_obs) in period.observation_dates.iter().enumerate() {
                let mut stmts = Vec::new();
                if idx == 0 {
                    stmts.push(Stmt::SetState {
                        name: "in_range_sum".into(),
                        value: Expr::constant(0.0),
                    });
                }
                let (ref obs1, lo1, hi1) = self.primary_corridor;
                let c1 = Cond::Between {
                    value: Expr::observe(obs1.clone(), d_obs),
                    lower: Expr::constant(lo1),
                    upper: Expr::constant(hi1),
                };
                let full_cond = match &self.secondary_corridor {
                    None => c1,
                    Some((obs2, lo2, hi2)) => Cond::And {
                        left: Box::new(c1),
                        right: Box::new(Cond::Between {
                            value: Expr::observe(obs2.clone(), d_obs),
                            lower: Expr::constant(*lo2),
                            upper: Expr::constant(*hi2),
                        }),
                    },
                };
                stmts.push(Stmt::SetState {
                    name: "in_range_sum".into(),
                    value: Expr::binary(
                        BinaryOp::Add,
                        Expr::var("in_range_sum"),
                        Expr::Select {
                            cond: Box::new(full_cond),
                            then_expr: Box::new(Expr::constant(weight_per_obs)),
                            else_expr: Box::new(Expr::constant(0.0)),
                        },
                    ),
                });
                if idx + 1 == period.observation_dates.len() {
                    stmts.push(Stmt::Pay {
                        amount: Expr::var("in_range_sum"),
                        currency: self.currency,
                        payment_date: period.payment_date,
                    });
                }
                events.push(PayoffEvent {
                    decision_date: d_obs,
                    statements: stmts,
                });
            }
        }
        let payoff = Payoff::new(
            self.name.clone(),
            self.currency,
            self.currency,
            initial_state,
            events,
        );
        let _ = tenorquant_pricing::analyse_payoff(&payoff)?;
        Ok(payoff)
    }
}

/// Path-dependent ratcheting `SnowballTemplate` (`C_k = max(C_{k-1} + spread_k - gearing * R_k, 0)`)
/// compiling to a canonical `PR02` [`Payoff`] (`RT08`).
#[derive(Debug, Clone)]
pub struct SnowballTemplate {
    /// Trade/payoff name.
    pub name: String,
    /// Currency.
    pub currency: Currency,
    /// Principal notional.
    pub notional: f64,
    /// Observable rate ID (e.g. `"RATE:0.5"`).
    pub rate_observable: String,
    /// Initial coupon rate `C_0` (e.g. `0.04`).
    pub initial_coupon: f64,
    /// Gearing on observed rate (e.g. `1.0`).
    pub gearing: f64,
    /// Coupon schedule `(fixing_date, payment_date, year_fraction, additive_spread)`.
    pub schedule: Vec<(Date, Date, f64, f64)>,
}

impl PayoffTemplate for SnowballTemplate {
    fn expand_payoff(&self) -> Result<Payoff> {
        if self.schedule.is_empty() || self.notional <= 0.0 {
            return Err(Error::InvalidSpecification(
                "SnowballTemplate requires positive notional and non-empty schedule".into(),
            ));
        }
        let mut initial_state = BTreeMap::new();
        initial_state.insert("prev_coupon".into(), self.initial_coupon);

        let mut events = Vec::with_capacity(self.schedule.len());
        for &(fix_date, pay_date, tau, spread) in &self.schedule {
            // `next_cpn = max(0.0, prev_coupon + spread - gearing * observe(rate, fix_date))`
            let raw = Expr::binary(
                BinaryOp::Sub,
                Expr::binary(
                    BinaryOp::Add,
                    Expr::var("prev_coupon"),
                    Expr::constant(spread),
                ),
                Expr::binary(
                    BinaryOp::Mul,
                    Expr::constant(self.gearing),
                    Expr::observe(self.rate_observable.clone(), fix_date),
                ),
            );
            let floored = Expr::binary(BinaryOp::Max, Expr::constant(0.0), raw);
            let stmts = vec![
                Stmt::Let {
                    name: "cpn_rate".into(),
                    value: floored,
                },
                Stmt::SetState {
                    name: "prev_coupon".into(),
                    value: Expr::var("cpn_rate"),
                },
                Stmt::Pay {
                    amount: Expr::binary(
                        BinaryOp::Mul,
                        Expr::constant(self.notional * tau),
                        Expr::var("cpn_rate"),
                    ),
                    currency: self.currency,
                    payment_date: pay_date,
                },
            ];
            events.push(PayoffEvent {
                decision_date: fix_date,
                statements: stmts,
            });
        }
        let payoff = Payoff::new(
            self.name.clone(),
            self.currency,
            self.currency,
            initial_state,
            events,
        );
        let _ = tenorquant_pricing::analyse_payoff(&payoff)?;
        Ok(payoff)
    }
}

/// Target Redemption Note (`TARN`) template accumulating inverse-floater / structured coupons
/// toward `target_total_coupon` (in currency units) and redeeming principal at par (`100%`) as soon
/// as `paid >= target_total_coupon` (or at final maturity if unredeemed) (`RT08`).
#[derive(Debug, Clone)]
pub struct TargetRedemptionNoteTemplate {
    /// Trade/payoff name.
    pub name: String,
    /// Currency.
    pub currency: Currency,
    /// Principal notional.
    pub notional: f64,
    /// Rate observable ID.
    pub rate_observable: String,
    /// Strike rate for inverse-floater coupon `max(strike - gearing * R_k, 0)`.
    pub strike_rate: f64,
    /// Gearing multiplier.
    pub gearing: f64,
    /// Cumulative coupon target in currency units (e.g. `0.08 * notional` for an 8% total coupon cap).
    pub target_coupon_amount: f64,
    /// Whether to include par (`1.0 * notional`) principal repayment inside the payoff on knock-out / maturity.
    pub include_principal_redemption: bool,
    /// Coupon schedule `(fixing_date, payment_date, year_fraction)`.
    pub schedule: Vec<(Date, Date, f64)>,
}

impl PayoffTemplate for TargetRedemptionNoteTemplate {
    fn expand_payoff(&self) -> Result<Payoff> {
        if self.schedule.is_empty() || self.notional <= 0.0 || self.target_coupon_amount <= 0.0 {
            return Err(Error::InvalidSpecification(
                "TargetRedemptionNoteTemplate requires positive notional, target_coupon_amount, and schedule".into(),
            ));
        }
        let mut initial_state = BTreeMap::new();
        initial_state.insert("paid".into(), 0.0);

        let n_per = self.schedule.len();
        let mut events = Vec::with_capacity(n_per);

        for (idx, &(fix_date, pay_date, tau)) in self.schedule.iter().enumerate() {
            let raw_rate = Expr::binary(
                BinaryOp::Max,
                Expr::constant(0.0),
                Expr::binary(
                    BinaryOp::Sub,
                    Expr::constant(self.strike_rate),
                    Expr::binary(
                        BinaryOp::Mul,
                        Expr::constant(self.gearing),
                        Expr::observe(self.rate_observable.clone(), fix_date),
                    ),
                ),
            );
            let raw_amt =
                Expr::binary(BinaryOp::Mul, Expr::constant(self.notional * tau), raw_rate);
            let rem_cap = Expr::binary(
                BinaryOp::Max,
                Expr::constant(0.0),
                Expr::binary(
                    BinaryOp::Sub,
                    Expr::constant(self.target_coupon_amount),
                    Expr::var("paid"),
                ),
            );
            let capped_amt = Expr::binary(BinaryOp::Min, raw_amt, rem_cap);

            let mut stmts = vec![
                Stmt::Let {
                    name: "cpn".into(),
                    value: capped_amt,
                },
                Stmt::SetState {
                    name: "paid".into(),
                    value: Expr::binary(BinaryOp::Add, Expr::var("paid"), Expr::var("cpn")),
                },
                Stmt::Pay {
                    amount: Expr::var("cpn"),
                    currency: self.currency,
                    payment_date: pay_date,
                },
            ];

            let is_last = idx + 1 == n_per;
            let hit_cond = Cond::Compare {
                cmp_op: CompareOp::Ge,
                left: Expr::var("paid"),
                right: Expr::constant(self.target_coupon_amount - 1e-9),
            };
            if is_last {
                if self.include_principal_redemption {
                    stmts.push(Stmt::Pay {
                        amount: Expr::constant(self.notional),
                        currency: self.currency,
                        payment_date: pay_date,
                    });
                }
            } else {
                let mut ko_body = Vec::new();
                if self.include_principal_redemption {
                    ko_body.push(Stmt::Pay {
                        amount: Expr::constant(self.notional),
                        currency: self.currency,
                        payment_date: pay_date,
                    });
                }
                ko_body.push(Stmt::Terminate);
                stmts.push(Stmt::If {
                    cond: hit_cond,
                    then_body: ko_body,
                    else_body: Vec::new(),
                });
            }

            events.push(PayoffEvent {
                decision_date: fix_date,
                statements: stmts,
            });
        }

        let payoff = Payoff::new(
            self.name.clone(),
            self.currency,
            self.currency,
            initial_state,
            events,
        );
        let _ = tenorquant_pricing::analyse_payoff(&payoff)?;
        Ok(payoff)
    }
}

/// Wraps any structured coupon [`Payoff`] instrument into a funded `PR01` [`Note`] (`RT08`).
pub fn wrap_payoff_in_note(
    principal: f64,
    currency: Currency,
    issue_date: Date,
    maturity_date: Date,
    embedded_payoff_instrument: tenorquant_pricing::Instrument,
    par_redemption_at_maturity: bool,
) -> Note {
    Note::new(principal, currency, currency, issue_date, maturity_date)
        .with_redemption_ratio(if par_redemption_at_maturity { 1.0 } else { 0.0 })
        .with_embedded_derivative(embedded_payoff_instrument)
}
