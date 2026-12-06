//! Commodity futures roll-yield decomposition, S&P GSCI / BCOM multi-day roll schedules, and
//! stack-and-roll corporate hedge liquidity/basis simulation (`CM07`).

use serde::{Deserialize, Serialize};
use tenorquant_core::{ContractMonth, Date, DayCount, DayCountContext};
use tenorquant_data::IndexId;
use tenorquant_market::{Error, Market, MarketContext, Result};

use crate::commodity_forward_curve;

/// Multi-day index roll window (`CM07`, e.g. S&P GSCI 5th–9th business day `20%` per day roll).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CommodityRollSchedule {
    /// Business-day ordinals within the roll month (`1`-based, e.g. `[5, 6, 7, 8, 9]`).
    pub roll_business_days: Vec<u32>,
    /// Daily roll fractions summing to `1.0` (e.g. `[0.20; 5]`).
    pub daily_weights: Vec<f64>,
}

impl CommodityRollSchedule {
    /// Standard 5-day S&P GSCI / BCOM roll schedule (`business days 5..=9`, `20%` per day).
    pub fn standard_5_day_gsci() -> Self {
        Self {
            roll_business_days: vec![5, 6, 7, 8, 9],
            daily_weights: vec![0.20; 5],
        }
    }

    /// Validates strictly increasing business days and weights summing to `1.0`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] on invalid days or weights.
    pub fn validate(&self) -> Result<()> {
        if self.roll_business_days.is_empty()
            || self.roll_business_days.len() != self.daily_weights.len()
        {
            return Err(Error::InvalidSpecification(
                "CommodityRollSchedule requires matching non-empty days and weights".into(),
            ));
        }
        let mut sum = 0.0;
        for i in 0..self.roll_business_days.len() {
            let d = self.roll_business_days[i];
            let w = self.daily_weights[i];
            if d == 0
                || !w.is_finite()
                || w <= 0.0
                || (i > 0 && d <= self.roll_business_days[i - 1])
            {
                return Err(Error::InvalidSpecification(
                    "CommodityRollSchedule days must be strictly increasing >= 1 and weights > 0"
                        .into(),
                ));
            }
            sum += w;
        }
        if (sum - 1.0).abs() > 1e-9 {
            return Err(Error::InvalidSpecification(format!(
                "CommodityRollSchedule weights must sum to 1.0, found {sum}"
            )));
        }
        Ok(())
    }

    /// Returns `(front_weight, next_weight)` after the close of `business_day_ordinal` (`1`-based)
    /// inside a roll month.
    ///
    /// # Errors
    ///
    /// Propagates schedule validation errors.
    pub fn contract_weights_after_bday(&self, business_day_ordinal: u32) -> Result<(f64, f64)> {
        self.validate()?;
        let mut rolled = 0.0;
        for (&d, &w) in self.roll_business_days.iter().zip(&self.daily_weights) {
            if d <= business_day_ordinal {
                rolled += w;
            }
        }
        let rolled_clamped = rolled.clamp(0.0, 1.0);
        Ok((1.0 - rolled_clamped, rolled_clamped))
    }
}

/// Decomposition of commodity curve slope into annualized roll yield and total return (`CM07`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CommodityRollYieldReport {
    /// Front futures price $F_1$.
    pub front_price: f64,
    /// Deferred futures price $F_2$.
    pub deferred_price: f64,
    /// Year fraction $\Delta \tau > 0$ between front and deferred expiries.
    pub tenor_gap_years: f64,
    /// Annualized log roll yield $\frac{\ln(F_1 / F_2)}{\Delta \tau}$ (`> 0` in backwardation, `< 0` in contango).
    pub annualized_roll_yield: f64,
    /// Annualized collateral T-bill / OIS rate $r$.
    pub collateral_rate: f64,
    /// Expected total return (`annualized_roll_yield + collateral_rate`) under static spot expectation.
    pub static_curve_total_carry: f64,
}

/// Evaluates front-to-deferred roll yield and collateralized total carry (`CM07`).
///
/// # Errors
///
/// Propagates missing curve, date ordering, or discount-curve errors.
pub fn evaluate_commodity_roll_yield(
    market: &Market<f64>,
    context: &MarketContext,
    index: &IndexId,
    front_month: ContractMonth,
    front_expiry: Date,
    deferred_month: ContractMonth,
    deferred_expiry: Date,
) -> Result<CommodityRollYieldReport> {
    if deferred_month <= front_month || deferred_expiry <= front_expiry {
        return Err(Error::InvalidSpecification(
            "evaluate_commodity_roll_yield requires deferred_month > front_month".into(),
        ));
    }
    let curve = commodity_forward_curve(market, index)?;
    let f1 = curve.price_for_month(front_month, front_expiry)?;
    let f2 = curve.price_for_month(deferred_month, deferred_expiry)?;
    let gap = DayCount::Act365F.year_fraction(
        front_expiry,
        deferred_expiry,
        DayCountContext::default(),
    )?;
    let roll_yield = (f1 / f2).ln() / gap;
    let idx_meta = crate::commodity_index(&context.reference_data, index)?;
    let t_def = DayCount::Act365F
        .year_fraction(
            context.valuation,
            deferred_expiry,
            DayCountContext::default(),
        )?
        .max(1.0 / 365.0);
    let df = market
        .discount(idx_meta.currency, idx_meta.currency)?
        .value(deferred_expiry)?;
    let collateral_rate = -df.ln() / t_def;
    Ok(CommodityRollYieldReport {
        front_price: f1,
        deferred_price: f2,
        tenor_gap_years: gap,
        annualized_roll_yield: roll_yield,
        collateral_rate,
        static_curve_total_carry: roll_yield + collateral_rate,
    })
}

/// Output of simulating a short-dated futures stack-and-roll hedge against a strip of long-dated
/// physical delivery commitments (`CM07`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct StackAndRollHedgeReport {
    /// Unhedged PV change of the long-dated forward commitments under the curve shock.
    pub physical_commitment_pnl: f64,
    /// Immediate futures variation-margin cashflow on the front-month stack (`liquidity flow`).
    pub front_stack_variation_margin: f64,
    /// Net hedged P&L (`physical_commitment_pnl + front_stack_variation_margin`), isolating curve-slope
    /// / backwardation-to-contango basis risk (`Metallgesellschaft` tail basis).
    pub net_basis_pnl: f64,
    /// Optimal minimum-variance stack ratio `h* <= 1.0` given Samuelson damping factor `exp(-kappa * T_i)`.
    pub tailed_stack_ratio: f64,
}

/// Evaluates a front-month stack-and-roll hedge (`long` or `short` front futures stacked at `stack_ratio`)
/// against a strip of `(maturity_years, quantity, initial_forward, shocked_forward)` physical commitments,
/// together with the Samuelson-damped (`kappa > 0`) minimum-variance tailed hedge ratio (`CM07`).
///
/// For a marketer short long-dated fixed-price physical deliveries (`commitment_is_short_physical == true`,
/// so rising forward prices lose money on the physical book) hedged by going *long* the front contract:
/// if the market flips from backwardation into contango (`front drops` while `back rises` or falls less),
/// `front_stack_variation_margin < 0` creates an immediate cash margin drain and negative `net_basis_pnl`.
///
/// # Errors
///
/// Returns [`Error::InvalidSpecification`] if commitments are empty or parameters are invalid.
pub fn simulate_stack_and_roll_hedge(
    commitments: &[(f64, f64, f64, f64)],
    front_initial: f64,
    front_shocked: f64,
    commitment_is_short_physical: bool,
    applied_stack_ratio: f64,
    samuelson_kappa: f64,
    discount_rate: f64,
) -> Result<StackAndRollHedgeReport> {
    if commitments.is_empty()
        || front_initial <= 0.0
        || front_shocked <= 0.0
        || !applied_stack_ratio.is_finite()
        || applied_stack_ratio < 0.0
        || samuelson_kappa < 0.0
    {
        return Err(Error::InvalidSpecification(
            "simulate_stack_and_roll_hedge invalid inputs".into(),
        ));
    }
    let phys_sign = if commitment_is_short_physical {
        -1.0
    } else {
        1.0
    };
    let hedge_sign = -phys_sign;

    let mut phys_pnl = 0.0;
    let mut total_qty = 0.0;
    let mut weighted_tail = 0.0;
    for &(t_mat, qty, f_init, f_shock) in commitments {
        if t_mat <= 0.0 || qty <= 0.0 || f_init <= 0.0 || f_shock <= 0.0 {
            return Err(Error::InvalidSpecification(
                "simulate_stack_and_roll_hedge commitment entries must be positive".into(),
            ));
        }
        let df = (-discount_rate * t_mat).exp();
        phys_pnl += phys_sign * qty * (f_shock - f_init) * df;
        total_qty += qty;
        weighted_tail += qty * df * (-samuelson_kappa * t_mat).exp() * (f_init / front_initial);
    }
    let stack_qty = applied_stack_ratio * total_qty;
    let vm = hedge_sign * stack_qty * (front_shocked - front_initial);
    let tailed_ratio = weighted_tail / total_qty;
    Ok(StackAndRollHedgeReport {
        physical_commitment_pnl: phys_pnl,
        front_stack_variation_margin: vm,
        net_basis_pnl: phys_pnl + vm,
        tailed_stack_ratio: tailed_ratio,
    })
}
