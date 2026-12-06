//! Credit desk relative-value, carry/roll-down, CS01 vs Jump-to-Default (`JTD`) curve trades,
//! index-vs-intrinsic skew/basis analytics, liquid credit hedge sets, and `SA-CCR` regulatory
//! decomposition (`CR07`).

use tenorquant_core::{
    BusinessDayConvention, Date, DayCount, DayCountContext, Frequency, GenerationDirection,
    RollConvention, ScheduleSpec, StubConvention, Tenor,
};
use tenorquant_data::{Measure, Side, template_key};
use tenorquant_market::{Error, Market, MarketContext, Result};
use tenorquant_pricing::{
    Priceable, SaCcrAssetClass, SaCcrCreditQuality, SaCcrDecomposable, SaCcrTradeAttributes,
};

use crate::{
    CdsIndex, CreditCurveKey, CreditDefaultSwap, DatedCdsIndex, ProtectionSide, StandardCds, cs01,
    jump_to_default_pnl,
};

/// Horizon survival-curve evolution assumption for credit carry and roll-down (`CR07`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreditRollRule {
    /// Holds constant-tenor survival/hazard shape immobile (`Market::slid`), capturing roll-down
    /// along an upward-sloping credit curve conditional on survival to `horizon_date`.
    ConstantTenorHazard,
    /// Evolves survival curves along forward conditional survival $Q(T) / Q(t_{\mathrm{hor}})$
    /// (`Market::rolled`).
    RealisedForwardSurvival,
}

/// Decomposed carry and roll-down report for a credit position conditional on no default before
/// `horizon_date` (`CR07`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CreditCarryRollReport {
    /// Valuation-date clean/dirty present value.
    pub initial_pv: f64,
    /// Horizon present value under the selected [`CreditRollRule`] conditional on survival.
    pub horizon_pv: f64,
    /// Running coupon cash paid/received in `(valuation, horizon_date]`.
    pub coupon_cash: f64,
    /// Total horizon P&L conditional on survival (`horizon_pv - initial_pv + coupon_cash`).
    pub total_carry_roll_pnl: f64,
}

/// Evaluates credit carry and roll-down conditional on survival to `horizon_date` (`CR07`).
///
/// # Errors
///
/// Propagates market roll/slide or pricing errors.
pub fn evaluate_credit_carry_roll<P: Priceable>(
    product: &P,
    market: &Market<f64>,
    context: &MarketContext,
    horizon_date: Date,
    coupon_cash_in_horizon: f64,
    rule: CreditRollRule,
) -> Result<CreditCarryRollReport> {
    if horizon_date < context.valuation {
        return Err(Error::InvalidSpecification(
            "horizon_date cannot precede context.valuation".into(),
        ));
    }
    let initial_pv = *product.price(market, context)?.pv();
    if horizon_date == context.valuation {
        return Ok(CreditCarryRollReport {
            initial_pv,
            horizon_pv: initial_pv,
            coupon_cash: 0.0,
            total_carry_roll_pnl: 0.0,
        });
    }
    let evolved_mkt = match rule {
        CreditRollRule::ConstantTenorHazard => market.slid(horizon_date)?,
        CreditRollRule::RealisedForwardSurvival => market.rolled(horizon_date)?,
    };
    let hor_ctx = MarketContext {
        valuation: horizon_date,
        reference_data: std::sync::Arc::clone(&context.reference_data),
        logger: context.logger.clone(),
        missing_fixing_policy: context.missing_fixing_policy,
    };
    let horizon_pv = *product.price(&evolved_mkt, &hor_ctx)?.pv();
    Ok(CreditCarryRollReport {
        initial_pv,
        horizon_pv,
        coupon_cash: coupon_cash_in_horizon,
        total_carry_roll_pnl: horizon_pv - initial_pv + coupon_cash_in_horizon,
    })
}

/// Weighting rule for a two-leg credit curve trade (`5s10s` steepener/flattener) (`CR07`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreditCurveWeighting {
    /// Scales the short-dated leg notional so net parallel `CS01 == 0` (leaving non-zero Jump-to-Default exposure!).
    Cs01Neutral,
    /// Matches protected notional (`N_short == N_long`) so net default loss `JTD ≈ 0` (leaving non-zero spread `CS01`!).
    JumpToDefaultNeutral,
}

/// Complete risk and carry analytics for a two-leg single-name credit curve trade (`CR07`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CreditCurveTradeReport {
    /// Weighting convention applied.
    pub weighting: CreditCurveWeighting,
    /// Scaled notional of the short-tenor leg.
    pub short_leg_notional: f64,
    /// Notional of the long-tenor leg.
    pub long_leg_notional: f64,
    /// Net parallel `1bp` hazard-shift `CS01` across both legs (`~0` when `Cs01Neutral`).
    pub net_cs01: f64,
    /// Net immediate Jump-to-Default (`JTD`) P&L at `valuation_date` (`~0` when `JumpToDefaultNeutral`,
    /// up to small upfront/MTM differences).
    pub net_jump_to_default_pnl: f64,
    /// Combined horizon carry + roll-down P&L conditional on survival.
    pub carry_and_roll_pnl: f64,
    /// Breakeven steepening (`bps` widening of long leg relative to short leg) over the horizon.
    pub breakeven_steepening_bps: f64,
}

/// Evaluates a two-leg single-name credit curve trade (e.g. `5s10s` steepener: sell 5Y protection +
/// buy 10Y protection) under either [`CreditCurveWeighting::Cs01Neutral`] or
/// [`CreditCurveWeighting::JumpToDefaultNeutral`], explicitly reporting both residual `CS01` and
/// residual `JTD` (`CR07`).
///
/// # Errors
///
/// Propagates pricing, `cs01`, or `jump_to_default_pnl` errors.
pub fn evaluate_credit_curve_trade(
    short_leg_template: &CreditDefaultSwap,
    long_leg: &CreditDefaultSwap,
    weighting: CreditCurveWeighting,
    market: &Market<f64>,
    context: &MarketContext,
    horizon_date: Date,
    roll_rule: CreditRollRule,
) -> Result<CreditCurveTradeReport> {
    if short_leg_template.credit != long_leg.credit {
        return Err(Error::InvalidSpecification(
            "CreditCurveTrade requires both legs to reference the same CreditCurveKey".into(),
        ));
    }
    if short_leg_template.side == long_leg.side {
        return Err(Error::InvalidSpecification(
            "CreditCurveTrade requires opposite ProtectionSide directions on short and long legs"
                .into(),
        ));
    }

    let unit_short_cs01 = cs01(short_leg_template, market, context)? / short_leg_template.notional;
    let long_cs01 = cs01(long_leg, market, context)?;
    if unit_short_cs01.abs() <= 1e-12 {
        return Err(Error::InvalidSpecification(
            "short leg has zero unit CS01 in evaluate_credit_curve_trade".into(),
        ));
    }

    let short_notional = match weighting {
        CreditCurveWeighting::Cs01Neutral => long_cs01.abs() / unit_short_cs01.abs(),
        CreditCurveWeighting::JumpToDefaultNeutral => long_leg.notional,
    };

    let mut short_leg = short_leg_template.clone();
    short_leg.notional = short_notional;

    let scaled_short_cs01 = cs01(&short_leg, market, context)?;
    let net_cs01 = scaled_short_cs01 + long_cs01;

    let jtd_short = jump_to_default_pnl(&short_leg, market, context)?;
    let jtd_long = jump_to_default_pnl(long_leg, market, context)?;
    let net_jtd = jtd_short + jtd_long;

    let dt_hor = DayCount::Act360.year_fraction(
        context.valuation,
        horizon_date,
        DayCountContext::default(),
    )?;
    let sign_short = match short_leg.side {
        ProtectionSide::Buyer => -1.0,
        ProtectionSide::Seller => 1.0,
    };
    let sign_long = match long_leg.side {
        ProtectionSide::Buyer => -1.0,
        ProtectionSide::Seller => 1.0,
    };
    let cpn_short = sign_short * short_leg.notional * short_leg.coupon * dt_hor;
    let cpn_long = sign_long * long_leg.notional * long_leg.coupon * dt_hor;

    // Build forward-effective legs if horizon_date <= effective_date, else evaluate on current schedule
    // if effective_date >= horizon_date; for spot-starting schedules we advance effective_date to horizon_date
    // to isolate clean roll-down over remaining maturity!
    let mut short_hor = short_leg.clone();
    if short_hor.schedule.effective_date < horizon_date {
        short_hor.schedule.effective_date = horizon_date;
    }
    let mut long_hor = long_leg.clone();
    if long_hor.schedule.effective_date < horizon_date {
        long_hor.schedule.effective_date = horizon_date;
    }

    let evolved_mkt = match roll_rule {
        CreditRollRule::ConstantTenorHazard => market.slid(horizon_date)?,
        CreditRollRule::RealisedForwardSurvival => market.rolled(horizon_date)?,
    };
    let hor_ctx = MarketContext {
        valuation: horizon_date,
        reference_data: std::sync::Arc::clone(&context.reference_data),
        logger: context.logger.clone(),
        missing_fixing_policy: context.missing_fixing_policy,
    };
    let pv0 = *short_leg.price(market, context)?.pv() + *long_leg.price(market, context)?.pv();
    let pv_h = *short_hor.price(&evolved_mkt, &hor_ctx)?.pv()
        + *long_hor.price(&evolved_mkt, &hor_ctx)?.pv();
    let carry_roll = pv_h - pv0 + cpn_short + cpn_long;
    let breakeven_bps = if long_cs01.abs() > 1e-12 {
        -carry_roll / long_cs01.abs()
    } else {
        0.0
    };

    Ok(CreditCurveTradeReport {
        weighting,
        short_leg_notional: short_notional,
        long_leg_notional: long_leg.notional,
        net_cs01,
        net_jump_to_default_pnl: net_jtd,
        carry_and_roll_pnl: carry_roll,
        breakeven_steepening_bps: breakeven_bps,
    })
}

/// Index vs single-name constituent intrinsic skew/basis report (`CR07`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IndexIntrinsicBasisReport {
    /// Number of constituents in the index.
    pub constituent_count: usize,
    /// Market-quoted index running spread (decimal).
    pub quoted_spread: f64,
    /// Theoretical intrinsic spread implied by constituent single-name survival curves.
    pub intrinsic_spread: f64,
    /// Spread skew (`quoted_spread - intrinsic_spread`, in decimal units; multiply by `1e4` for `bps`).
    pub spread_basis: f64,
    /// Market-implied buyer upfront PV `(quoted_spread - coupon) * risky_annuity`.
    pub quoted_buyer_npv: f64,
    /// Intrinsic constituent-summed buyer PV `protection_leg - premium_leg`.
    pub intrinsic_buyer_npv: f64,
    /// Upfront PV skew (`quoted_buyer_npv - intrinsic_buyer_npv`).
    pub pv_basis: f64,
}

/// Computes index-vs-constituent intrinsic spread and PV skew (`CR07`).
///
/// # Errors
///
/// Propagates constituent valuation errors.
pub fn evaluate_index_intrinsic_basis(
    index: &CdsIndex,
    quoted_index_spread: f64,
    market: &Market<f64>,
    context: &MarketContext,
) -> Result<IndexIntrinsicBasisReport> {
    if !quoted_index_spread.is_finite() || quoted_index_spread < 0.0 {
        return Err(Error::InvalidSpecification(
            "quoted_index_spread must be finite and non-negative".into(),
        ));
    }
    let val = index.valuation(market, context)?;
    if val.risky_annuity <= 0.0 {
        return Err(Error::InvalidSpecification(
            "index risky_annuity must be positive".into(),
        ));
    }
    let intrinsic_spread = val.protection_leg / val.risky_annuity;
    let spread_basis = quoted_index_spread - intrinsic_spread;
    let quoted_buyer_npv = (quoted_index_spread - index.coupon) * val.risky_annuity;
    let intrinsic_buyer_npv = val.protection_leg - val.premium_leg;
    Ok(IndexIntrinsicBasisReport {
        constituent_count: index.constituents.len(),
        quoted_spread: quoted_index_spread,
        intrinsic_spread,
        spread_basis,
        quoted_buyer_npv,
        intrinsic_buyer_npv,
        pv_basis: quoted_buyer_npv - intrinsic_buyer_npv,
    })
}

/// One benchmark tenor CDS instrument and its unit sensitivities returned by
/// [`build_credit_hedge_set`] (`CR07`).
#[derive(Debug, Clone)]
pub struct CreditHedgeBenchmark {
    /// Tenor pillar (e.g. `1Y`, `3Y`, `5Y`, `7Y`, `10Y`).
    pub tenor: Tenor,
    /// Benchmark protection-buyer [`CreditDefaultSwap`] (`notional = 1_000_000`).
    pub instrument: CreditDefaultSwap,
    /// Fair par spread at `valuation_date`.
    pub par_spread: f64,
    /// `1bp` parallel `CS01` per `$1M` notional.
    pub cs01_per_million: f64,
    /// Immediate Jump-to-Default P&L per `$1M` notional.
    pub jtd_per_million: f64,
}

/// Builds a liquid benchmark single-name CDS hedge set across `tenors` (`CR07` / `AN07`).
///
/// # Errors
///
/// Propagates schedule, curve, or sensitivity errors.
pub fn build_credit_hedge_set(
    credit: &CreditCurveKey,
    recovery_rate: f64,
    running_coupon: f64,
    calendar_id: &str,
    tenors: &[Tenor],
    market: &Market<f64>,
    context: &MarketContext,
) -> Result<Vec<CreditHedgeBenchmark>> {
    if tenors.is_empty() {
        return Err(Error::InvalidSpecification(
            "build_credit_hedge_set requires at least one tenor".into(),
        ));
    }
    let cal: tenorquant_core::CalendarId = calendar_id.parse()?;
    let mut out = Vec::with_capacity(tenors.len());
    for &tenor in tenors {
        let term_date = tenor.add_to(context.valuation)?;
        let qk = template_key(
            &format!("{}.CDS", credit.entity),
            &tenor.to_string(),
            Measure::ParRate,
            Side::Mid,
        )?;
        let cds = CreditDefaultSwap {
            credit: credit.clone(),
            schedule: ScheduleSpec {
                effective_date: context.valuation,
                termination_date: term_date,
                frequency: Frequency::Quarterly,
                roll: RollConvention::Day(20),
                business_day_convention: BusinessDayConvention::Following,
                accrual_calendar: cal.clone(),
                payment_calendar: cal.clone(),
                payment_lag: 0,
                fixing_offset: 0,
                generation: GenerationDirection::Backward,
                stub: StubConvention::Short,
            },
            notional: 1_000_000.0,
            coupon: running_coupon,
            recovery_rate,
            day_count: DayCount::Act360,
            settles_accrual: true,
            pays_at_default_time: true,
            payment_convention: BusinessDayConvention::Following,
            side: ProtectionSide::Buyer,
            quote_key: qk,
        };
        let par = cds.fair_spread(market, context)?;
        let c01 = cs01(&cds, market, context)?;
        let jtd = jump_to_default_pnl(&cds, market, context)?;
        out.push(CreditHedgeBenchmark {
            tenor,
            instrument: cds,
            par_spread: par,
            cs01_per_million: c01,
            jtd_per_million: jtd,
        });
    }
    Ok(out)
}

impl SaCcrDecomposable for CreditDefaultSwap {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let dc = DayCount::Act365F;
        let val = context.valuation;
        let s_years = dc
            .year_fraction(
                val,
                self.schedule.effective_date.max(val),
                DayCountContext::default(),
            )?
            .max(0.0);
        let e_years = dc
            .year_fraction(
                val,
                self.schedule.termination_date,
                DayCountContext::default(),
            )?
            .max(s_years + 1.0 / 365.0);
        let sign = match self.side {
            ProtectionSide::Buyer => 1.0,
            ProtectionSide::Seller => -1.0,
        };
        let mtm = *self.price(market, context)?.pv();
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_owned(),
            asset_class: SaCcrAssetClass::CreditSingleName,
            hedging_set: "CREDIT".into(),
            entity_or_subtype: self.credit.entity.as_str().to_owned(),
            credit_quality: Some(SaCcrCreditQuality::Bbb),
            notional: self.notional,
            supervisory_delta: sign,
            start_years: s_years,
            end_years: e_years,
            maturity_years: e_years,
            current_mtm: mtm,
        })
    }
}

impl SaCcrDecomposable for StandardCds {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let dc = DayCount::Act365F;
        let val = context.valuation;
        let s_years = dc
            .year_fraction(val, self.trade_date.max(val), DayCountContext::default())?
            .max(0.0);
        let e_years = dc
            .year_fraction(val, self.maturity, DayCountContext::default())?
            .max(s_years + 1.0 / 365.0);
        let sign = match self.side {
            ProtectionSide::Buyer => 1.0,
            ProtectionSide::Seller => -1.0,
        };
        let mtm = *self.price(market, context)?.pv();
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_owned(),
            asset_class: SaCcrAssetClass::CreditSingleName,
            hedging_set: "CREDIT".into(),
            entity_or_subtype: self.credit.entity.as_str().to_owned(),
            credit_quality: Some(SaCcrCreditQuality::Bbb),
            notional: self.notional,
            supervisory_delta: sign,
            start_years: s_years,
            end_years: e_years,
            maturity_years: e_years,
            current_mtm: mtm,
        })
    }
}

impl SaCcrDecomposable for DatedCdsIndex {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let dc = DayCount::Act365F;
        let val = context.valuation;
        let s_years = dc
            .year_fraction(
                val,
                self.effective_date.max(val),
                DayCountContext::default(),
            )?
            .max(0.0);
        let e_years = dc
            .year_fraction(
                val,
                self.index.schedule.termination_date,
                DayCountContext::default(),
            )?
            .max(s_years + 1.0 / 365.0);
        let sign = match self.index.side {
            ProtectionSide::Buyer => 1.0,
            ProtectionSide::Seller => -1.0,
        };
        let mtm = *self.index.price(market, context)?.pv();
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_owned(),
            asset_class: SaCcrAssetClass::CreditIndex,
            hedging_set: "CREDIT".into(),
            entity_or_subtype: format!("{}.S{}", self.family, self.series),
            credit_quality: Some(SaCcrCreditQuality::IndexInvestmentGrade),
            notional: self.index.notional,
            supervisory_delta: sign,
            start_years: s_years,
            end_years: e_years,
            maturity_years: e_years,
            current_mtm: mtm,
        })
    }
}
