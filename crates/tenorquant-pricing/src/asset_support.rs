//! Asset-class engine foundations (`PR01` / `PR02` / `PR03`): physical/futures settlement types,
//! OCC & ratio-method corporate actions, ISDA disrupted-day averaging schedules, Vellekoop–Nieuwenhuis
//! recombining tree & Crank–Nicolson/Rannacher jump-condition 1D PDE engines for American/European
//! options with discrete cash/proportional dividends, and the asset-neutral [`ForwardCurveModel`] trait.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use tenorquant_core::{BusinessDayConvention, Calendar, Date, Real, solve_tridiagonal};
use tenorquant_market::{Error, OptionType, Result, intrinsic_value};

use crate::ModelId;

/// Settlement convention for equity, commodity, and hybrid contracts (`PR01`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AssetSettlementType {
    /// Cash settlement on settlement date (`DF(T_settle)` discounting).
    Cash,
    /// Physical delivery of underlying shares or physical commodity lots at `location`.
    PhysicalDelivery {
        /// Optional delivery hub / warehouse location (e.g. `"Cushing, OK"`, `"LME Approved Warehouse"`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        location: Option<String>,
        /// Notice / tender period lag in business days prior to delivery.
        #[serde(default)]
        notice_lag_days: u32,
    },
    /// Daily futures-style variation margining (`DF = 1.0` undiscounted payoff expectation under risk-neutral measure).
    FuturesStyleMargining,
}

/// Exchange rule used to adjust option strikes and contract multipliers across a [`CorporateAction`] (`PR01` / `EQ02`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum CorporateActionMethod {
    /// Ratio (`R-factor`) method (Eurex / HKEX / standard splits): `K' = K * R`, `M' = M / R`.
    RatioFactor,
    /// US OCC special-cash strike reduction: `K' = K - D_special`, multiplier unchanged.
    OccStrikeReduction,
}

/// Corporate action affecting single-stock forwards, options, and structured notes (`PR01` / `EQ02`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "action_type", rename_all = "snake_case")]
pub enum CorporateAction {
    /// Forward or reverse stock split (`numerator` new shares for every `denominator` old shares).
    StockSplit {
        /// Ex-split date.
        ex_date: Date,
        /// New shares received (`> 0`).
        numerator: u32,
        /// Old shares surrendered (`> 0`).
        denominator: u32,
    },
    /// Extraordinary / special cash dividend per share (`amount > 0`).
    SpecialCashDividend {
        /// Ex-dividend date.
        ex_date: Date,
        /// Special cash amount per share.
        amount: f64,
    },
    /// Corporate spin-off distributing subsidiary shares valued at `spun_off_value_per_share`.
    SpinOff {
        /// Ex-distribution date.
        ex_date: Date,
        /// Fair market value of spun-off entitlement per parent share.
        spun_off_value_per_share: f64,
    },
    /// Discounted rights issue (`new_shares_per_old` at `subscription_price`).
    RightsIssue {
        /// Ex-rights date.
        ex_date: Date,
        /// Subscription price per new share (`>= 0`).
        subscription_price: f64,
        /// Number of new shares offered per existing share (`> 0`).
        new_shares_per_old: f64,
    },
}

/// Output of applying a [`CorporateAction`] to a derivative position (`PR01` / `EQ02`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CorporateActionAdjustment {
    /// Multiplicative R-factor $R = S_{\mathrm{ex}} / S_{\mathrm{cum}} > 0$.
    pub r_factor: f64,
    /// Adjusted strike price $K'$.
    pub adjusted_strike: f64,
    /// Adjusted contract multiplier $M'$.
    pub adjusted_multiplier: f64,
    /// Adjusted integer/fractional contract count $N'$.
    pub adjusted_contracts: f64,
    /// Cash-in-lieu or special-cash deliverable per contract when applicable.
    pub cash_deliverable_per_contract: f64,
}

impl CorporateAction {
    /// Computes the theoretical ex-date R-factor $R \in (0, \infty)$ given cum-action close `cum_spot`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if parameters are non-positive or special dividend/spin-off
    /// equals or exceeds `cum_spot`.
    pub fn r_factor(&self, cum_spot: f64) -> Result<f64> {
        if !cum_spot.is_finite() || cum_spot <= 0.0 {
            return Err(Error::InvalidSpecification(
                "CorporateAction cum_spot must be positive and finite".into(),
            ));
        }
        match *self {
            Self::StockSplit {
                numerator,
                denominator,
                ..
            } => {
                if numerator == 0 || denominator == 0 {
                    return Err(Error::InvalidSpecification(
                        "StockSplit numerator and denominator must be positive".into(),
                    ));
                }
                Ok(f64::from(denominator) / f64::from(numerator))
            }
            Self::SpecialCashDividend { amount, .. } => {
                if !amount.is_finite() || amount <= 0.0 || amount >= cum_spot {
                    return Err(Error::InvalidSpecification(
                        "SpecialCashDividend amount must lie in (0, cum_spot)".into(),
                    ));
                }
                Ok((cum_spot - amount) / cum_spot)
            }
            Self::SpinOff {
                spun_off_value_per_share,
                ..
            } => {
                if !spun_off_value_per_share.is_finite()
                    || spun_off_value_per_share <= 0.0
                    || spun_off_value_per_share >= cum_spot
                {
                    return Err(Error::InvalidSpecification(
                        "SpinOff spun_off_value_per_share must lie in (0, cum_spot)".into(),
                    ));
                }
                Ok((cum_spot - spun_off_value_per_share) / cum_spot)
            }
            Self::RightsIssue {
                subscription_price,
                new_shares_per_old,
                ..
            } => {
                if !subscription_price.is_finite()
                    || subscription_price < 0.0
                    || !new_shares_per_old.is_finite()
                    || new_shares_per_old <= 0.0
                {
                    return Err(Error::InvalidSpecification(
                        "RightsIssue requires subscription_price >= 0 and new_shares_per_old > 0"
                            .into(),
                    ));
                }
                let terp = (cum_spot + new_shares_per_old * subscription_price)
                    / (1.0 + new_shares_per_old);
                Ok(terp / cum_spot)
            }
        }
    }

    /// Adjusts `(strike, multiplier, contracts)` across this corporate action under `method`,
    /// preserving pre/post-event economic notional invariance.
    ///
    /// # Errors
    ///
    /// Propagates validation errors or negative post-reduction OCC strike errors.
    pub fn apply_to_contract(
        &self,
        cum_spot: f64,
        strike: f64,
        multiplier: f64,
        contracts: f64,
        method: CorporateActionMethod,
    ) -> Result<CorporateActionAdjustment> {
        if !strike.is_finite()
            || strike <= 0.0
            || !multiplier.is_finite()
            || multiplier <= 0.0
            || !contracts.is_finite()
            || contracts <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "contract strike, multiplier, and contracts must be positive".into(),
            ));
        }
        let r = self.r_factor(cum_spot)?;
        match (self, method) {
            (
                Self::SpecialCashDividend { amount, .. },
                CorporateActionMethod::OccStrikeReduction,
            ) => {
                let k_new = strike - amount;
                if k_new <= 0.0 {
                    return Err(Error::InvalidSpecification(
                        "OCC special dividend strike reduction produced non-positive strike".into(),
                    ));
                }
                Ok(CorporateActionAdjustment {
                    r_factor: r,
                    adjusted_strike: k_new,
                    adjusted_multiplier: multiplier,
                    adjusted_contracts: contracts,
                    cash_deliverable_per_contract: 0.0,
                })
            }
            (
                Self::StockSplit {
                    numerator,
                    denominator,
                    ..
                },
                _,
            ) if numerator % denominator == 0 => {
                // Whole-integer forward split (e.g. 4-for-1): OCC & HKEX multiply contracts by k,
                // divide strike by k, and keep standard 100-share multiplier intact!
                let split_mult = f64::from(numerator / denominator);
                Ok(CorporateActionAdjustment {
                    r_factor: r,
                    adjusted_strike: strike * r,
                    adjusted_multiplier: multiplier,
                    adjusted_contracts: contracts * split_mult,
                    cash_deliverable_per_contract: 0.0,
                })
            }
            _ => Ok(CorporateActionAdjustment {
                r_factor: r,
                adjusted_strike: strike * r,
                adjusted_multiplier: multiplier / r,
                adjusted_contracts: contracts,
                cash_deliverable_per_contract: 0.0,
            }),
        }
    }
}

/// Arithmetic vs geometric price averaging (`PR01` / `CM03` / `CM04`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AveragingKind {
    /// Weighted arithmetic mean $\sum_i w_i S_{t_i}$.
    #[default]
    Arithmetic,
    /// Weighted geometric mean $\prod_i S_{t_i}^{w_i}$.
    Geometric,
}

/// ISDA 2002 Equity / 2005 Commodity Definitions market-disruption adjustment rule (`PR01` / `PR02`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum DisruptedDayPolicy {
    /// Drops any disrupted observation date and re-normalises surviving weights (`Omission`).
    Omit,
    /// Rolls each disrupted date independently to the next valid undisrupted business day (`Postponement`).
    Postpone,
    /// Rolls each disrupted date to the next valid undisrupted business day *not already occupied*
    /// by another scheduled/postponed observation (`Modified Postponement`), capped at `max_postponement_days`.
    #[default]
    ModifiedPostpone,
}

/// Observation and averaging schedule across an exchange pricing calendar (`PR01` / `PR02`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AveragingSchedule {
    /// Scheduled unadjusted or pre-generated observation dates.
    pub scheduled_dates: Vec<Date>,
    /// Optional positive weights (`None` => equal weights `1 / N`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weights: Option<Vec<f64>>,
    /// Arithmetic or geometric averaging.
    #[serde(default)]
    pub kind: AveragingKind,
    /// Disrupted-day adjustment rule.
    #[serde(default)]
    pub disrupted_policy: DisruptedDayPolicy,
    /// Maximum business-day postponement cap (`8` ISDA standard default).
    #[serde(default = "default_max_postponement")]
    pub max_postponement_days: u32,
}

fn default_max_postponement() -> u32 {
    8
}

impl AveragingSchedule {
    /// Builds an equal-weighted business-day observation schedule over `[start, end]` inclusive on `calendar`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `end < start`, calendar coverage fails, or `[start, end]`
    /// contains zero business days.
    pub fn all_business_days(
        start: Date,
        end: Date,
        calendar: &Calendar,
        kind: AveragingKind,
    ) -> Result<Self> {
        if end < start {
            return Err(Error::InvalidSpecification(
                "AveragingSchedule end precedes start".into(),
            ));
        }
        calendar.validate_coverage(start)?;
        calendar.validate_coverage(end)?;
        let mut dates = Vec::new();
        let mut cur = start;
        while cur <= end {
            if calendar.is_business_day(cur)? {
                dates.push(cur);
            }
            cur = cur.add_days(1)?;
        }
        if dates.is_empty() {
            return Err(Error::InvalidSpecification(format!(
                "AveragingSchedule [{start}, {end}] contains no business days on {}",
                calendar.id()
            )));
        }
        Ok(Self {
            scheduled_dates: dates,
            weights: None,
            kind,
            disrupted_policy: DisruptedDayPolicy::ModifiedPostpone,
            max_postponement_days: 8,
        })
    }

    /// Resolves scheduled dates onto `calendar` and applies `disrupted_policy` against `disrupted_dates`,
    /// returning chronologically aggregated `(date, normalized_weight)` pairs summing to `1.0`.
    ///
    /// # Errors
    ///
    /// Returns an error if `scheduled_dates` is empty, weights are invalid, or all observations are omitted.
    pub fn resolve_observations(
        &self,
        calendar: &Calendar,
        disrupted_dates: &[Date],
    ) -> Result<Vec<(Date, f64)>> {
        let n = self.scheduled_dates.len();
        if n == 0 {
            return Err(Error::InvalidSpecification(
                "AveragingSchedule scheduled_dates cannot be empty".into(),
            ));
        }
        let raw_weights: Vec<f64> = match &self.weights {
            None => vec![1.0 / (n as f64); n],
            Some(w) => {
                if w.len() != n || w.iter().any(|x| !x.is_finite() || *x <= 0.0) {
                    return Err(Error::InvalidSpecification(
                        "AveragingSchedule weights must be positive and match scheduled_dates length"
                            .into(),
                    ));
                }
                w.clone()
            }
        };
        let disrupted: BTreeSet<Date> = disrupted_dates.iter().copied().collect();
        let is_good = |d: Date| -> Result<bool> {
            calendar.validate_coverage(d)?;
            Ok(calendar.is_business_day(d)? && !disrupted.contains(&d))
        };

        let mut occupied: BTreeSet<Date> = BTreeSet::new();
        // Pre-populate undisrupted scheduled business days for ModifiedPostpone collision checks
        if self.disrupted_policy == DisruptedDayPolicy::ModifiedPostpone {
            for &sd in &self.scheduled_dates {
                let adj = calendar.adjust(sd, BusinessDayConvention::Following)?;
                if !disrupted.contains(&adj) {
                    occupied.insert(adj);
                }
            }
        }

        let mut resolved: Vec<(Date, f64)> = Vec::with_capacity(n);
        for (&sd, &w) in self.scheduled_dates.iter().zip(&raw_weights) {
            let adj = calendar.adjust(sd, BusinessDayConvention::Following)?;
            if !disrupted.contains(&adj) {
                resolved.push((adj, w));
                continue;
            }
            match self.disrupted_policy {
                DisruptedDayPolicy::Omit => {}
                DisruptedDayPolicy::Postpone => {
                    let mut cur = adj;
                    let mut bdays = 0_u32;
                    while !is_good(cur)? && bdays < self.max_postponement_days {
                        cur = cur.add_days(1)?;
                        if calendar.is_business_day(cur)? {
                            bdays += 1;
                        }
                    }
                    resolved.push((cur, w));
                }
                DisruptedDayPolicy::ModifiedPostpone => {
                    let mut cur = adj;
                    let mut bdays = 0_u32;
                    while (!is_good(cur)? || occupied.contains(&cur))
                        && bdays < self.max_postponement_days
                    {
                        cur = cur.add_days(1)?;
                        if calendar.is_business_day(cur)? {
                            bdays += 1;
                        }
                    }
                    occupied.insert(cur);
                    resolved.push((cur, w));
                }
            }
        }

        if resolved.is_empty() {
            return Err(Error::InvalidSpecification(
                "all AveragingSchedule observations were omitted under DisruptedDayPolicy::Omit"
                    .into(),
            ));
        }

        // Aggregate identical dates (e.g. under Postpone) and normalize weights to 1.0
        resolved.sort_by_key(|(d, _)| *d);
        let total_w: f64 = resolved.iter().map(|(_, w)| *w).sum();
        let mut merged: Vec<(Date, f64)> = Vec::with_capacity(resolved.len());
        for (d, w) in resolved {
            let nw = w / total_w;
            if let Some(last) = merged.last_mut()
                && last.0 == d
            {
                last.1 += nw;
            } else {
                merged.push((d, nw));
            }
        }
        Ok(merged)
    }
}

// ---------------------------------------------------------------------------
// Discrete-Dividend American & European Option Engines (`PR03` / `EQ04`)
// ---------------------------------------------------------------------------

/// Single ex-dividend jump at year fraction `time` (`0 < time <= maturity`) in `PR03` lattice/PDE engines.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DiscreteDividendJump<T: Real> {
    /// Ex-dividend time $t_i > 0$ in years from valuation.
    pub time: f64,
    /// Fixed cash dividend $d_i \ge 0$ dropped from spot at $t_i$.
    pub cash_amount: T,
    /// Proportional dividend fraction $\alpha_i \in [0, 1)$ dropped from spot at $t_i$.
    pub proportional_yield: f64,
}

/// Parameters for pricing an American or European single-asset option with discrete cash and
/// proportional dividends (`PR03` / `EQ04`).
#[derive(Debug, Clone)]
pub struct DiscreteDividendOptionInput<T: Real> {
    /// Current spot price $S_0 > 0$.
    pub spot: T,
    /// Option strike $K > 0$.
    pub strike: T,
    /// Expiry time $T > 0$ in years.
    pub maturity: f64,
    /// Continuously compounded risk-free rate $r$.
    pub risk_free_rate: T,
    /// Continuously compounded continuous dividend + borrow cost $q + b$.
    pub dividend_plus_borrow_rate: T,
    /// Annualised diffusive volatility $\sigma > 0$.
    pub volatility: T,
    /// Call or Put.
    pub option_type: OptionType,
    /// `true` for American early exercise (`t in [0, T]`), `false` for European.
    pub is_american: bool,
    /// Chronological or unsorted discrete ex-dividend jumps in `(0, T)`.
    pub dividends: Vec<DiscreteDividendJump<T>>,
}

fn validate_div_input<T: Real>(
    inp: &DiscreteDividendOptionInput<T>,
) -> Result<Vec<DiscreteDividendJump<T>>> {
    if !inp.spot.value().is_finite()
        || inp.spot.value() <= 0.0
        || !inp.strike.value().is_finite()
        || inp.strike.value() <= 0.0
        || !inp.maturity.is_finite()
        || inp.maturity <= 0.0
        || !inp.volatility.value().is_finite()
        || inp.volatility.value() <= 0.0
    {
        return Err(Error::InvalidSpecification(
            "DiscreteDividendOptionInput requires positive spot, strike, maturity, and volatility"
                .into(),
        ));
    }
    let mut divs: Vec<DiscreteDividendJump<T>> = inp
        .dividends
        .iter()
        .filter(|d| d.time > 1e-10 && d.time <= inp.maturity - 1e-10)
        .cloned()
        .collect();
    for d in &divs {
        if !d.cash_amount.value().is_finite()
            || d.cash_amount.value() < 0.0
            || !d.proportional_yield.is_finite()
            || !(0.0..1.0).contains(&d.proportional_yield)
        {
            return Err(Error::InvalidSpecification(
                "invalid discrete dividend jump parameters".into(),
            ));
        }
    }
    divs.sort_by(|a, b| a.time.total_cmp(&b.time));
    Ok(divs)
}

/// Linear / Catmull-Rom monotone-clamped interpolation of `values` defined on uniform log-spot grid
/// `x_min + j * dx` evaluated at post-dividend spot `s_post` in generic `T: Real`.
fn interp_uniform_log_grid<T: Real>(
    x_min: T,
    dx: T,
    values: &[T],
    s_post: T,
    lower_asymptote: T,
) -> Result<T> {
    let n = values.len();
    if s_post.value() <= x_min.value().exp() {
        return Ok(lower_asymptote);
    }
    let x = s_post.ln()?;
    let pos = (x - x_min) / dx;
    let pos_val = pos.value();
    if pos_val <= 0.0 {
        return Ok(values[0].clone());
    }
    if pos_val >= (n - 1) as f64 {
        return Ok(values[n - 1].clone());
    }
    let idx = (pos_val.floor() as usize).min(n - 2);
    let w = pos - T::from_f64(idx as f64);
    if idx >= 1 && idx + 2 < n {
        // Monotone-guarded cubic Hermite interpolation to suppress jump-kink dissipation!
        let y0 = &values[idx - 1];
        let y1 = &values[idx];
        let y2 = &values[idx + 1];
        let y3 = &values[idx + 2];
        let d1 = y2.clone() - y1.clone();
        let mut m1 = (y2.clone() - y0.clone()) * T::from_f64(0.5);
        let mut m2 = (y3.clone() - y1.clone()) * T::from_f64(0.5);
        if d1.value().abs() < 1e-14 {
            m1 = T::from_f64(0.0);
            m2 = T::from_f64(0.0);
        } else {
            if m1.value() * d1.value() < 0.0 {
                m1 = T::from_f64(0.0);
            }
            if m2.value() * d1.value() < 0.0 {
                m2 = T::from_f64(0.0);
            }
        }
        let w2 = w.clone() * w.clone();
        let w3 = w2.clone() * w.clone();
        let h00 = T::from_f64(2.0) * w3.clone() - T::from_f64(3.0) * w2.clone() + T::from_f64(1.0);
        let h10 = w3.clone() - T::from_f64(2.0) * w2.clone() + w.clone();
        let h01 = T::from_f64(-2.0) * w3.clone() + T::from_f64(3.0) * w2.clone();
        let h11 = w3 - w2;
        return Ok(h00 * y1.clone() + h10 * m1 + h01 * y2.clone() + h11 * m2);
    }
    Ok(values[idx].clone() * (T::from_f64(1.0) - w.clone()) + values[idx + 1].clone() * w)
}

/// Prices an American or European option with discrete cash & proportional dividends using a 1D
/// Crank–Nicolson + Rannacher finite-difference PDE with exact ex-dividend jump interpolation (`PR03` / `EQ04`).
///
/// Generic over `T: Real` so `f64`, `Dual`, `Dual2`, `DenseDual`, and `Adjoint` propagate exact
/// sensitivities to spot, strike, rate, borrow/dividend yield, volatility, and cash dividend amounts.
///
/// # Errors
///
/// Returns an error if input parameters are invalid or grid dimensions are `< 32`.
pub fn price_discrete_dividend_pde1d<T: Real>(
    input: &DiscreteDividendOptionInput<T>,
    space_steps: usize,
    time_steps: usize,
) -> Result<T> {
    if space_steps < 32 || time_steps < 16 {
        return Err(Error::InvalidSpecification(
            "price_discrete_dividend_pde1d requires space_steps >= 32 and time_steps >= 16".into(),
        ));
    }
    let divs = validate_div_input(input)?;
    let s0_val = input.spot.value();
    let k_val = input.strike.value();
    let vol_val = input.volatility.value();
    let t_mat = input.maturity;
    let width = (6.0 * vol_val * t_mat.sqrt()).max(1.25);
    let x_center = (s0_val.ln() + k_val.ln()) * 0.5;
    let x_min = x_center - width;
    let x_max = x_center + width;
    let m = space_steps;
    let dx = (x_max - x_min) / (m as f64);

    let spots: Vec<T> = (0..=m)
        .map(|j| T::from_f64((x_min + (j as f64) * dx).exp()))
        .collect();

    let mut v: Vec<T> = spots
        .iter()
        .map(|s| intrinsic_value(s.clone(), input.strike.clone(), input.option_type))
        .collect();

    // Partition [0, T] at exact ex-dividend times `0 = tau_0 < tau_1 < ... < tau_k = T`
    let mut knots = Vec::with_capacity(divs.len() + 2);
    knots.push(0.0);
    for d in &divs {
        knots.push(d.time);
    }
    knots.push(t_mat);

    let r = &input.risk_free_rate;
    let q = &input.dividend_plus_borrow_rate;
    let half = T::from_f64(0.5);
    let sigma2 = input.volatility.clone() * input.volatility.clone();
    let mu = r.clone() - q.clone() - half.clone() * sigma2.clone();
    let inv_dx = T::from_f64(1.0 / dx);
    let inv_dx2 = T::from_f64(1.0 / (dx * dx));

    // Spatial operator coefficients L V_j = a V_{j-1} + b V_j + c V_{j+1} where V_t + L V = 0
    // L V_j = 0.5 * sigma^2 * (V_{j+1} - 2 V_j + V_{j-1}) / dx^2 + mu * (V_{j+1} - V_{j-1}) / (2 dx) - r V_j
    let l_lower = half.clone() * sigma2.clone() * inv_dx2.clone()
        - half.clone() * mu.clone() * inv_dx.clone();
    let l_diag = -sigma2.clone() * inv_dx2.clone() - r.clone();
    let l_upper = half.clone() * sigma2 * inv_dx2 + half * mu * inv_dx;

    let n_interior = m - 1;

    // Step backward across intervals `(knots[seg], knots[seg + 1]]`
    for seg in (0..knots.len() - 1).rev() {
        let t_start = knots[seg];
        let t_end = knots[seg + 1];
        let seg_len = t_end - t_start;
        if seg_len > 1e-12 {
            let n_sub = (((time_steps as f64) * (seg_len / t_mat)).ceil() as usize).max(4);
            // Replace first step after maturity or jump with two half-dt Rannacher implicit steps
            let dt_full = seg_len / (n_sub as f64);
            let mut sub_dts = Vec::with_capacity(n_sub + 1);
            sub_dts.push((0.5 * dt_full, 1.0_f64));
            sub_dts.push((0.5 * dt_full, 1.0_f64));
            for _ in 1..n_sub {
                sub_dts.push((dt_full, 0.5_f64));
            }

            let mut t_cur = t_end;
            for (dt, theta) in sub_dts {
                let t_next = (t_cur - dt).max(t_start);
                let dt_t = T::from_f64(dt);
                let th = T::from_f64(theta);
                let one_m_th = T::from_f64(1.0 - theta);

                // Dirichlet boundary values at `t_next`
                let rem = T::from_f64(t_mat - t_next);
                let df_r = (-r.clone() * rem.clone()).exp();
                let df_q = (-q.clone() * rem).exp();
                // Remaining future cash dividends discounted to `t_next` for upper Call asymptote
                let mut rem_cash_pv = T::from_f64(0.0);
                let mut rem_prop = 1.0_f64;
                for d in &divs {
                    if d.time > t_next + 1e-12 {
                        rem_prop *= 1.0 - d.proportional_yield;
                        rem_cash_pv = rem_cash_pv
                            + d.cash_amount.clone()
                                * (-r.clone() * T::from_f64(d.time - t_next)).exp();
                    }
                }
                let (bc_low, bc_high) = match input.option_type {
                    OptionType::Call => {
                        let s_adj = spots[m].clone() * T::from_f64(rem_prop) * df_q - rem_cash_pv;
                        let hi = (s_adj - input.strike.clone() * df_r).max(T::from_f64(0.0));
                        let hi = if input.is_american {
                            hi.max(spots[m].clone() - input.strike.clone())
                        } else {
                            hi
                        };
                        (T::from_f64(0.0), hi)
                    }
                    OptionType::Put => {
                        let lo = if input.is_american {
                            input.strike.clone() - spots[0].clone()
                        } else {
                            (input.strike.clone() * df_r - spots[0].clone()).max(T::from_f64(0.0))
                        };
                        (lo, T::from_f64(0.0))
                    }
                };

                // Solve (I - theta * dt * L) V^{n} = (I + (1 - theta) * dt * L) V^{n+1} + bc
                let a_sub = vec![-th.clone() * dt_t.clone() * l_lower.clone(); n_interior - 1];
                let b_diag =
                    vec![T::from_f64(1.0) - th.clone() * dt_t.clone() * l_diag.clone(); n_interior];
                let c_sup = vec![-th.clone() * dt_t.clone() * l_upper.clone(); n_interior - 1];

                let mut rhs = Vec::with_capacity(n_interior);
                for j in 1..m {
                    let mut r_j =
                        one_m_th.clone() * dt_t.clone() * l_lower.clone() * v[j - 1].clone()
                            + (T::from_f64(1.0) + one_m_th.clone() * dt_t.clone() * l_diag.clone())
                                * v[j].clone()
                            + one_m_th.clone() * dt_t.clone() * l_upper.clone() * v[j + 1].clone();
                    if j == 1 {
                        r_j = r_j + th.clone() * dt_t.clone() * l_lower.clone() * bc_low.clone();
                    }
                    if j == m - 1 {
                        r_j = r_j + th.clone() * dt_t.clone() * l_upper.clone() * bc_high.clone();
                    }
                    rhs.push(r_j);
                }

                let sol = solve_tridiagonal(&a_sub, &b_diag, &c_sup, &rhs)?;
                v[0] = bc_low;
                v[m] = bc_high;
                for (j, val) in sol.into_iter().enumerate() {
                    let grid_idx = j + 1;
                    v[grid_idx] = if input.is_american {
                        let intr = intrinsic_value(
                            spots[grid_idx].clone(),
                            input.strike.clone(),
                            input.option_type,
                        );
                        val.max(intr)
                    } else {
                        val
                    };
                }
                t_cur = t_next;
            }
        }

        // If `seg > 0`, `knots[seg]` is ex-dividend `divs[seg - 1]`! Apply jump condition `t_i^+ -> t_i^-`
        if seg > 0 {
            let div = &divs[seg - 1];
            let post_v = v.clone();
            let low_asym = match input.option_type {
                OptionType::Call => T::from_f64(0.0),
                OptionType::Put => {
                    if input.is_american {
                        input.strike.clone()
                    } else {
                        input.strike.clone() * (-r.clone() * T::from_f64(t_mat - div.time)).exp()
                    }
                }
            };
            for j in 0..=m {
                let s_cum = spots[j].clone();
                let s_ex = s_cum.clone() * T::from_f64(1.0 - div.proportional_yield)
                    - div.cash_amount.clone();
                let cont = interp_uniform_log_grid(
                    T::from_f64(x_min),
                    T::from_f64(dx),
                    &post_v,
                    s_ex,
                    low_asym.clone(),
                )?;
                v[j] = if input.is_american {
                    let intr_cum = intrinsic_value(s_cum, input.strike.clone(), input.option_type);
                    cont.max(intr_cum)
                } else {
                    cont
                };
            }
        }
    }

    // Interpolate `v` at exact `input.spot` (`x = ln(spot)`)
    let low_0 = match input.option_type {
        OptionType::Call => T::from_f64(0.0),
        OptionType::Put => input.strike.clone(),
    };
    interp_uniform_log_grid(
        T::from_f64(x_min),
        T::from_f64(dx),
        &v,
        input.spot.clone(),
        low_0,
    )
}

/// Prices an American or European option with discrete cash & proportional dividends using the
/// Vellekoop–Nieuwenhuis (2006) interpolated recombining trinomial lattice (`PR03` / `EQ04`).
///
/// Agrees closely with [`price_discrete_dividend_pde1d`] across arbitrary multi-dividend schedules
/// while preserving generic `T: Real` automatic differentiation.
///
/// # Errors
///
/// Returns an error if input parameters are invalid or `steps < 16`.
pub fn price_discrete_dividend_tree<T: Real>(
    input: &DiscreteDividendOptionInput<T>,
    steps: usize,
) -> Result<T> {
    if steps < 16 {
        return Err(Error::InvalidSpecification(
            "price_discrete_dividend_tree requires steps >= 16".into(),
        ));
    }
    let divs = validate_div_input(input)?;
    let t_mat = input.maturity;
    let dt = t_mat / (steps as f64);
    let dx_t = input.volatility.clone() * T::from_f64((3.0 * dt).sqrt());

    let r = &input.risk_free_rate;
    let q = &input.dividend_plus_borrow_rate;
    let sigma2 = input.volatility.clone() * input.volatility.clone();
    let nu = r.clone() - q.clone() - T::from_f64(0.5) * sigma2.clone();

    // Kamrad-Ritchen / standard recombining trinomial probabilities on uniform log-spacing `dx`
    // Match E[dx] = nu * dt and E[dx^2] = sigma^2 * dt + nu^2 * dt^2
    let m1 = nu.clone() * T::from_f64(dt) / dx_t.clone();
    let m2 = (sigma2 * T::from_f64(dt) + nu.clone() * nu * T::from_f64(dt * dt))
        / (dx_t.clone() * dx_t.clone());
    let pu = T::from_f64(0.5) * (m2.clone() + m1.clone());
    let pd = T::from_f64(0.5) * (m2 - m1);
    let pm = T::from_f64(1.0) - pu.clone() - pd.clone();
    let df_step = (-r.clone() * T::from_f64(dt)).exp();

    let x0 = input.spot.clone().ln()?;
    // Terminal slice has `2 * steps + 1` nodes `j in -steps..=steps`
    let mut v: Vec<T> = (-(steps as isize)..=(steps as isize))
        .map(|j| {
            let s = (x0.clone() + T::from_f64(j as f64) * dx_t.clone()).exp();
            intrinsic_value(s, input.strike.clone(), input.option_type)
        })
        .collect();

    for step in (0..steps).rev() {
        let t_prev = (step as f64) * dt;
        let t_curr = ((step + 1) as f64) * dt;
        let width = step as isize;
        let n_nodes = 2 * step + 1;
        let mut next_v = Vec::with_capacity(n_nodes);

        for idx in 0..n_nodes {
            let cont = df_step.clone()
                * (pd.clone() * v[idx].clone()
                    + pm.clone() * v[idx + 1].clone()
                    + pu.clone() * v[idx + 2].clone());
            let j = (idx as isize) - width;
            let s_node = (x0.clone() + T::from_f64(j as f64) * dx_t.clone()).exp();
            let val = if input.is_american {
                cont.max(intrinsic_value(
                    s_node,
                    input.strike.clone(),
                    input.option_type,
                ))
            } else {
                cont
            };
            next_v.push(val);
        }
        v = next_v;

        // Apply any discrete dividends falling inside `(t_prev, t_curr]` in reverse order
        if step > 0 {
            for div in divs.iter().rev() {
                if div.time > t_prev + 1e-12 && div.time <= t_curr + 1e-12 {
                    let post_slice = v.clone();
                    let slice_xmin = x0.clone() - T::from_f64(step as f64) * dx_t.clone();
                    let low_asym = match input.option_type {
                        OptionType::Call => T::from_f64(0.0),
                        OptionType::Put => {
                            if input.is_american {
                                input.strike.clone()
                            } else {
                                input.strike.clone()
                                    * (-r.clone() * T::from_f64(t_mat - div.time)).exp()
                            }
                        }
                    };
                    for (idx, slot) in v.iter_mut().enumerate() {
                        let j = (idx as isize) - width;
                        let s_cum = (x0.clone() + T::from_f64(j as f64) * dx_t.clone()).exp();
                        let s_ex = s_cum.clone() * T::from_f64(1.0 - div.proportional_yield)
                            - div.cash_amount.clone();
                        let cont = interp_uniform_log_grid(
                            slice_xmin.clone(),
                            dx_t.clone(),
                            &post_slice,
                            s_ex,
                            low_asym.clone(),
                        )?;
                        *slot = if input.is_american {
                            cont.max(intrinsic_value(
                                s_cum,
                                input.strike.clone(),
                                input.option_type,
                            ))
                        } else {
                            cont
                        };
                    }
                }
            }
        }
    }

    Ok(v.into_iter().next().unwrap_or_else(|| T::from_f64(0.0)))
}

// ---------------------------------------------------------------------------
// Asset-Neutral Forward-Curve Stochastic Model Trait (`PR03` / `CM05`)
// ---------------------------------------------------------------------------

/// Asset-neutral stochastic forward/futures curve model (`PR03` / `CM05`, e.g. Schwartz–Smith,
/// Gabillon, or multi-factor Clewlow–Strickland HJM futures models).
pub trait ForwardCurveModel<T: Real>: Send + Sync {
    /// Model identifier.
    fn id(&self) -> &ModelId;

    /// State-vector dimension (`>= 1`).
    fn state_dim(&self) -> usize;

    /// Initial state vector at $t = 0$.
    fn initial_state(&self) -> Vec<T>;

    /// Evaluates the conditional futures/forward price $F(t, T; x_t)$ at `t <= delivery_time`.
    ///
    /// # Errors
    ///
    /// Returns an error if `delivery_time < t` or `state` has wrong dimension.
    fn forward_price(&self, t: f64, delivery_time: f64, state: &[T]) -> Result<T>;

    /// Integrated variance $\int_{t_0}^{t_1} \|\sigma_F(u, T)\|^2\,\mathrm{d}u$ of $\ln F(u, T)$ over `[t0, t1]`.
    ///
    /// # Errors
    ///
    /// Returns an error if `t1 < t0` or `delivery_time < t1`.
    fn integrated_log_variance(&self, t0: f64, t1: f64, delivery_time: f64) -> Result<T>;

    /// Integrated covariance $\int_{t_0}^{t_1} \sigma_F(u, T_1) \cdot \sigma_F(u, T_2)\,\mathrm{d}u$
    /// between two contract maturities `delivery_1` and `delivery_2` over `[t0, t1]`.
    ///
    /// # Errors
    ///
    /// Returns an error if `t1 < t0` or `min(delivery_1, delivery_2) < t1`.
    fn integrated_log_covariance(
        &self,
        t0: f64,
        t1: f64,
        delivery_1: f64,
        delivery_2: f64,
    ) -> Result<T>;

    /// Evolves the risk-neutral state vector from `t` to `t + dt` given independent standard normal
    /// shocks `dw` (`len == state_dim()`).
    ///
    /// # Errors
    ///
    /// Returns an error if slice lengths mismatch `state_dim()`.
    fn evolve_forward_state(
        &self,
        t: f64,
        dt: f64,
        state: &[T],
        dw: &[f64],
        out: &mut [T],
    ) -> Result<()>;
}
