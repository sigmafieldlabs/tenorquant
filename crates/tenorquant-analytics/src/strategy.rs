//! Asset-neutral carry, roll-down, breakeven, and risk-adjusted expected-return reports (`AN06`).

use tenorquant_core::{CalendarId, Currency, Date, DayCount, DayCountContext, Matrix};
use tenorquant_data::{Fixing, IndexId, QuoteKey, Timestamp};
use tenorquant_market::{Curve, CurveId, Error, Market, MarketContext, Result};

use crate::portfolio::convert_amount;
use crate::{Portfolio, RiskVector};

/// Horizon market-evolution convention used by strategy reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RollHorizonRule {
    /// Curves evolve along forward discount/survival/FX rates (`Market::rolled`).
    RealisedForwards,
    /// Relative tenor curve shapes remain immobile (`Market::slid`).
    UnchangedTermStructure,
}

/// Horizon, financing, and interim-fixing configuration for [`evaluate_carry_and_roll`].
#[derive(Debug, Clone, PartialEq)]
pub struct StrategyHorizonSpec {
    /// Target evaluation horizon (`>= context.valuation`).
    pub horizon_date: Date,
    /// Reporting currency for portfolio totals.
    pub reporting_currency: Currency,
    /// Annualised `Act/365F` cash financing rate applied to initial `base_pv` (`0.0` for unfunded).
    pub funding_rate: f64,
    /// Optional overnight/RFR indices `(index, calendar, day_count)` whose daily fixings in
    /// `[valuation, horizon_date)` are populated deterministically from the base market.
    pub overnight_indices: Vec<(IndexId, CalendarId, DayCount)>,
}

impl StrategyHorizonSpec {
    /// Creates an unfunded horizon specification with no interim fixing projections.
    pub fn new(horizon_date: Date, reporting_currency: Currency) -> Self {
        Self {
            horizon_date,
            reporting_currency,
            funding_rate: 0.0,
            overnight_indices: Vec::new(),
        }
    }

    /// Sets an annualised `Act/365F` funding rate on initial capital/PV.
    pub fn with_funding_rate(mut self, funding_rate: f64) -> Self {
        self.funding_rate = funding_rate;
        self
    }

    /// Registers overnight indices whose `[valuation, horizon_date)` fixings should be projected.
    pub fn with_overnight_indices(mut self, indices: Vec<(IndexId, CalendarId, DayCount)>) -> Self {
        self.overnight_indices = indices;
        self
    }
}

/// Per-trade carry and roll-down attribution in reporting currency.
#[derive(Debug, Clone, PartialEq)]
pub struct PositionStrategyReport {
    /// Stable trade identifier.
    pub trade_id: String,
    /// Initial reporting-currency present value at `valuation_date`.
    pub base_pv: f64,
    /// Reporting-currency PV on `horizon_date` under [`RollHorizonRule::RealisedForwards`].
    pub realised_forward_pv: f64,
    /// Reporting-currency PV on `horizon_date` under [`RollHorizonRule::UnchangedTermStructure`].
    pub unchanged_curve_pv: f64,
    /// Realised contractual cashflows in `(valuation_date, horizon_date]` in reporting currency.
    pub interim_cashflows: f64,
    /// Cash financing charge on `base_pv` over `[valuation_date, horizon_date]`.
    pub funding_cost: f64,
    /// Net carry `realised_forward_pv + interim_cashflows - funding_cost - base_pv`.
    pub carry: f64,
    /// Pure term-structure roll-down `unchanged_curve_pv - realised_forward_pv`.
    pub roll_down: f64,
    /// Total expected unchanged-curve P&L `carry + roll_down`.
    pub total_expected_pnl: f64,
}

/// Asset-neutral portfolio carry, roll-down, breakeven, and expected-return report (`AN06`).
#[derive(Debug, Clone, PartialEq)]
pub struct StrategyReport {
    /// Base valuation date.
    pub valuation_date: Date,
    /// Target horizon date.
    pub horizon_date: Date,
    /// Horizon fraction in `Act/365F` years.
    pub horizon_years: f64,
    /// Reporting currency.
    pub reporting_currency: Currency,
    /// Per-position carry and roll-down breakdown.
    pub positions: Vec<PositionStrategyReport>,
    /// Portfolio initial PV.
    pub base_pv: f64,
    /// Portfolio interim contractual cashflows.
    pub interim_cashflows: f64,
    /// Portfolio financing cost.
    pub funding_cost: f64,
    /// Portfolio carry.
    pub carry: f64,
    /// Portfolio roll-down.
    pub roll_down: f64,
    /// Portfolio total expected P&L (`carry + roll_down`).
    pub total_expected_pnl: f64,
    /// Optional sum of quote-bucketed delta (`PV / +1bp`).
    pub parallel_dv01: Option<f64>,
    /// Optional parallel quote shift (in bp) that offsets `total_expected_pnl`.
    pub breakeven_parallel_bp: Option<f64>,
    /// Optional 1-sigma horizon P&L volatility from annual quote covariance.
    pub horizon_pnl_std_dev: Option<f64>,
    /// Optional annualised information ratio `(expected_annual_pnl / annual_pnl_std_dev)`.
    pub information_ratio: Option<f64>,
}

/// Populates unrecorded daily overnight fixings in `[context.valuation, horizon_date)` from
/// `market`'s curves (`slide_spot_rate = false` uses forward overnight rates along `market`;
/// `slide_spot_rate = true` holds the spot overnight rate at `context.valuation` constant).
///
/// # Errors
///
/// Propagates calendar, curve, or fixing-store validation errors.
pub fn populate_forward_fixings(
    market: &Market<f64>,
    context: &MarketContext,
    horizon_date: Date,
    indices: &[(IndexId, CalendarId, DayCount)],
    slide_spot_rate: bool,
) -> Result<Market<f64>> {
    if indices.is_empty() || horizon_date <= context.valuation {
        return Ok(market.clone());
    }
    let mut store = market.fixings().clone();
    let published = Timestamp::new(format!("{horizon_date}T17:00:00Z"))?;

    for (index, cal_id, day_count) in indices {
        let curve_id = CurveId::new(index.as_str())?;
        let Ok(curve) = market.curve(&curve_id) else {
            continue;
        };
        let cal = context.reference_data.calendar(cal_id)?;
        let spot_d0 = if cal.is_business_day(context.valuation)? {
            context.valuation
        } else {
            cal.next_business_day(context.valuation)?
        };
        let spot_d1 = cal.next_business_day(spot_d0)?;
        let spot_tau = day_count.year_fraction(spot_d0, spot_d1, DayCountContext::default())?;
        let spot_rate = (curve.value(spot_d0)? / curve.value(spot_d1)? - 1.0) / spot_tau;

        let mut cursor = spot_d0;
        while cursor < horizon_date {
            let next_bd = cal.next_business_day(cursor)?;
            if store.get(index, cursor).is_none() {
                let rate = if slide_spot_rate {
                    spot_rate
                } else {
                    let tau =
                        day_count.year_fraction(cursor, next_bd, DayCountContext::default())?;
                    (curve.value(cursor)? / curve.value(next_bd)? - 1.0) / tau
                };
                store = store.with_fixing(
                    index.clone(),
                    cursor,
                    Fixing {
                        value: rate,
                        published: published.clone(),
                        revised: false,
                        sequence: None,
                    },
                )?;
            }
            cursor = next_bd;
        }
    }
    market.to_builder().with_fixings(store).build()
}

/// Evaluates asset-neutral carry and roll-down for `portfolio` from `context.valuation` to
/// `spec.horizon_date`.
///
/// Guarantees the exact additive decomposition `carry + roll_down == total_expected_pnl` at both
/// position and portfolio levels.
///
/// # Errors
///
/// Returns an error if `spec.horizon_date < context.valuation`, `spec.funding_rate` is non-finite,
/// or market rolling/pricing fails.
pub fn evaluate_carry_and_roll(
    portfolio: &Portfolio,
    market: &Market<f64>,
    context: &MarketContext,
    spec: &StrategyHorizonSpec,
) -> Result<StrategyReport> {
    if spec.horizon_date < context.valuation || !spec.funding_rate.is_finite() {
        return Err(Error::InvalidSpecification(
            "strategy horizon_date must be >= valuation and funding_rate must be finite".into(),
        ));
    }
    let horizon_years = DayCount::Act365F.year_fraction(
        context.valuation,
        spec.horizon_date,
        DayCountContext::default(),
    )?;
    let base_val = portfolio.pv(market, context, spec.reporting_currency)?;
    if spec.horizon_date == context.valuation {
        let positions = base_val
            .positions
            .iter()
            .map(|pos| PositionStrategyReport {
                trade_id: pos.trade_id.clone(),
                base_pv: pos.pv,
                realised_forward_pv: pos.pv,
                unchanged_curve_pv: pos.pv,
                interim_cashflows: 0.0,
                funding_cost: 0.0,
                carry: 0.0,
                roll_down: 0.0,
                total_expected_pnl: 0.0,
            })
            .collect();
        return Ok(StrategyReport {
            valuation_date: context.valuation,
            horizon_date: spec.horizon_date,
            horizon_years: 0.0,
            reporting_currency: spec.reporting_currency,
            positions,
            base_pv: base_val.total,
            interim_cashflows: 0.0,
            funding_cost: 0.0,
            carry: 0.0,
            roll_down: 0.0,
            total_expected_pnl: 0.0,
            parallel_dv01: None,
            breakeven_parallel_bp: None,
            horizon_pnl_std_dev: None,
            information_ratio: None,
        });
    }

    let with_fwd_fixings = populate_forward_fixings(
        market,
        context,
        spec.horizon_date,
        &spec.overnight_indices,
        false,
    )?;
    let with_slid_fixings = populate_forward_fixings(
        market,
        context,
        spec.horizon_date,
        &spec.overnight_indices,
        true,
    )?;

    let rolled_market = with_fwd_fixings.rolled(spec.horizon_date)?;
    let slid_market = with_slid_fixings.slid(spec.horizon_date)?;
    let mut horizon_context = context.clone();
    horizon_context.valuation = spec.horizon_date;

    let rolled_val = portfolio.pv(&rolled_market, &horizon_context, spec.reporting_currency)?;
    let slid_val = portfolio.pv(&slid_market, &horizon_context, spec.reporting_currency)?;
    let flows = portfolio.cashflows_between(context.valuation, spec.horizon_date)?;

    let mut positions = Vec::with_capacity(portfolio.trades.len());
    let mut total_cash = 0.0_f64;
    let mut total_funding = 0.0_f64;
    let mut total_carry = 0.0_f64;
    let mut total_roll = 0.0_f64;
    let mut total_pnl = 0.0_f64;

    for idx in 0..portfolio.trades.len() {
        let b_pos = base_val.positions.get(idx).ok_or_else(|| {
            Error::InvalidSpecification("missing base position in strategy evaluation".into())
        })?;
        let r_pos = rolled_val.positions.get(idx).ok_or_else(|| {
            Error::InvalidSpecification("missing rolled position in strategy evaluation".into())
        })?;
        let s_pos = slid_val.positions.get(idx).ok_or_else(|| {
            Error::InvalidSpecification("missing slid position in strategy evaluation".into())
        })?;

        let mut pos_cash = 0.0_f64;
        for flow in &flows {
            if flow.trade_id == b_pos.trade_id {
                pos_cash += convert_amount(
                    &rolled_market,
                    flow.currency,
                    spec.reporting_currency,
                    flow.conversion,
                    flow.amount,
                )?;
            }
        }
        let pos_funding = b_pos.pv * spec.funding_rate * horizon_years;
        let carry = (r_pos.pv + pos_cash - pos_funding) - b_pos.pv;
        let roll_down = s_pos.pv - r_pos.pv;
        let expected_pnl = carry + roll_down;

        total_cash += pos_cash;
        total_funding += pos_funding;
        total_carry += carry;
        total_roll += roll_down;
        total_pnl += expected_pnl;

        positions.push(PositionStrategyReport {
            trade_id: b_pos.trade_id.clone(),
            base_pv: b_pos.pv,
            realised_forward_pv: r_pos.pv,
            unchanged_curve_pv: s_pos.pv,
            interim_cashflows: pos_cash,
            funding_cost: pos_funding,
            carry,
            roll_down,
            total_expected_pnl: expected_pnl,
        });
    }

    Ok(StrategyReport {
        valuation_date: context.valuation,
        horizon_date: spec.horizon_date,
        horizon_years,
        reporting_currency: spec.reporting_currency,
        positions,
        base_pv: base_val.total,
        interim_cashflows: total_cash,
        funding_cost: total_funding,
        carry: total_carry,
        roll_down: total_roll,
        total_expected_pnl: total_pnl,
        parallel_dv01: None,
        breakeven_parallel_bp: None,
        horizon_pnl_std_dev: None,
        information_ratio: None,
    })
}

/// Enriches a [`StrategyReport`] with parallel DV01, breakeven parallel shift (bp), horizon P&L
/// volatility, and annualised information ratio from `delta` and `annual_covariance` (in canonical
/// decimal quote units² per year).
///
/// # Errors
///
/// Returns an error if `annual_covariance` is not square of size `quote_keys.len()` or produces a
/// negative variance beyond numerical round-off.
pub fn with_risk_adjusted_return(
    mut report: StrategyReport,
    delta: &RiskVector,
    quote_keys: &[QuoteKey],
    annual_covariance: &Matrix,
) -> Result<StrategyReport> {
    let n = quote_keys.len();
    if annual_covariance.rows() != n || annual_covariance.columns() != n {
        return Err(Error::InvalidSpecification(
            "with_risk_adjusted_return covariance dimensions must match quote_keys".into(),
        ));
    }
    let parallel_dv01: f64 = delta.values.values().sum();
    report.parallel_dv01 = Some(parallel_dv01);
    report.breakeven_parallel_bp = if parallel_dv01.abs() > 1e-12 {
        Some(-report.total_expected_pnl / parallel_dv01)
    } else {
        None
    };

    if n > 0 {
        let mut g = Vec::with_capacity(n);
        for key in quote_keys {
            // `delta` is PV per +1bp (+1e-4 quote move), so PV per +1.0 quote move is `1e4 * delta`.
            g.push(delta.get(key) * 1e4);
        }
        let mut annual_var = 0.0_f64;
        for i in 0..n {
            for j in 0..n {
                annual_var += g.get(i).copied().unwrap_or(0.0)
                    * annual_covariance.get(i, j)?
                    * g.get(j).copied().unwrap_or(0.0);
            }
        }
        if annual_var < -1e-8 {
            return Err(Error::InvalidSpecification(
                "annual_covariance produced a negative portfolio variance".into(),
            ));
        }
        let annual_std = annual_var.max(0.0).sqrt();
        let horizon_std = annual_std * report.horizon_years.max(0.0).sqrt();
        report.horizon_pnl_std_dev = Some(horizon_std);
        report.information_ratio = if report.horizon_years > 1e-12 && annual_std > 1e-12 {
            let expected_annual_pnl = report.total_expected_pnl / report.horizon_years;
            Some(expected_annual_pnl / annual_std)
        } else {
            None
        };
    }
    Ok(report)
}

/// Ensures `Curve` trait import remains justified for doc links.
const _: Option<&dyn Curve<f64>> = None;
