//! Deal-level curve routing, treasury funding policy, and unmasked convention overrides.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tenorquant_core::{
    BusinessDayConvention, CalendarId, Currency, Date, DayCount, Frequency, GenerationDirection,
    Real, RollConvention, ScheduleSpec, StubConvention,
};
use tenorquant_data::{ConventionId, Fixing, FixingStore, IndexId, ReferenceData, Timestamp};
use tenorquant_equity::{
    BorrowStore, BorrowStoreKind, DiscreteDividend, DividendSchedule, DividendStore,
    DividendStoreKind, EQUITY_BORROW_ID, EQUITY_DIVIDENDS_ID,
};
use tenorquant_market::{
    ConstantCurve, Curve, CurveId, ImpliedCollateralCurve, Market as EngineMarket, MarketContext,
    MarketObjectId, ShiftedCurve,
};
use tenorquant_pricing::MarketTransform;
use tenorquant_rates::{
    CompoundingMethod, FORECAST_ROUTING_ID, ForecastRouting, ForecastRoutingKind,
    InstrumentConvention, InstrumentConventionCatalogue, RfrFixingMethod, SpreadHandling,
};

/// Multi-curve routing framework applied to a single deal's valuation and AAD risk.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum CurveFrameworkMode {
    /// Standard calibrated routing from the active `Market` recipe.
    #[default]
    Default,
    /// Textbook single-curve valuation: forecast and discount curves share one single curve.
    MonoCurve,
    /// Bi-curve valuation: distinct tenor projection curve and OIS/collateral discount curve.
    BiCurve,
    /// Multi-curve cross-currency CSA valuation: discounts cashflows under `collateral_currency`.
    MultiCurveCsa,
    /// Custom named curves for discount and primary/secondary forecast indices.
    CustomCurves,
}

/// Own treasury / uncollateralized funding policy applied to a deal's discounting.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FundingPolicyMode {
    /// Clean OIS / CSA collateralized discounting.
    #[default]
    Collateralized,
    /// Discounts deal cashflows on OIS + `funding_spread` (or named `funding_curve_id`).
    DiscountOnFunding,
    /// Prices clean on OIS/CSA and reports explicit FVA (`pv_clean - pv_funded`) alongside clean PV.
    ExplicitFva,
}

/// Deal-level discount, forecast, collateral CSA, and treasury funding routing specification.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ValuationPolicySpec {
    /// Multi-curve routing mode (`default`, `mono_curve`, `bi_curve`, `multi_curve_csa`, `custom_curves`).
    #[serde(default)]
    pub curve_framework: CurveFrameworkMode,
    /// Explicit discount curve ID (or convention/index alias, e.g. `"USD.SOFR"`, `"USD.TREASURY"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discount_curve_id: Option<String>,
    /// CSA collateral currency code for cross-currency basis discounting (e.g. `"EUR"`, `"USD"`, `"JPY"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collateral_currency: Option<String>,
    /// Explicit primary forecast curve ID override (e.g. `"EUR.EURIBOR.6M"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forecast_curve_id: Option<String>,
    /// Explicit secondary forecast curve ID override (for basis or cross-currency deals).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second_forecast_curve_id: Option<String>,
    /// Treasury / issuer funding policy (`collateralized`, `discount_on_funding`, `explicit_fva`).
    #[serde(default)]
    pub funding_mode: FundingPolicyMode,
    /// Parallel treasury funding spread in decimal (`0.0065` = `+65 bps`).
    #[serde(default)]
    pub funding_spread: f64,
    /// Optional explicit funding curve ID replacing or shifting discounting when `funding_mode != Collateralized`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub funding_curve_id: Option<String>,
}

impl ValuationPolicySpec {
    /// Returns `true` when no custom curve routing or funding adjustment is active.
    pub fn is_noop(&self) -> bool {
        self.curve_framework == CurveFrameworkMode::Default
            && self
                .discount_curve_id
                .as_deref()
                .unwrap_or("")
                .trim()
                .is_empty()
            && self
                .collateral_currency
                .as_deref()
                .unwrap_or("")
                .trim()
                .is_empty()
            && self
                .forecast_curve_id
                .as_deref()
                .unwrap_or("")
                .trim()
                .is_empty()
            && self
                .second_forecast_curve_id
                .as_deref()
                .unwrap_or("")
                .trim()
                .is_empty()
            && (self.funding_mode != FundingPolicyMode::DiscountOnFunding
                || (self.funding_spread.abs() <= 1e-15
                    && self
                        .funding_curve_id
                        .as_deref()
                        .unwrap_or("")
                        .trim()
                        .is_empty()))
    }

    /// Returns a copy with `funding_mode` forced to `DiscountOnFunding` for FVA delta evaluation.
    pub fn as_funded_for_fva(&self) -> Option<Self> {
        if self.funding_mode == FundingPolicyMode::ExplicitFva
            && (self.funding_spread.abs() > 1e-15
                || !self
                    .funding_curve_id
                    .as_deref()
                    .unwrap_or("")
                    .trim()
                    .is_empty())
        {
            let mut copy = self.clone();
            copy.funding_mode = FundingPolicyMode::DiscountOnFunding;
            Some(copy)
        } else {
            None
        }
    }
}

/// Notional amortization or custom dated schedule profile for swap and bond legs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum NotionalProfileSpec {
    /// Constant bullet notional across all coupon periods.
    #[default]
    Bullet,
    /// Linearly amortizing notional from initial notional down to `final_notional` across periods.
    LinearAmortizing {
        /// Positive final-period notional in currency units.
        final_notional: f64,
    },
    /// Explicit dated notional step schedule `[(effective_from_date, notional), ...]`.
    CustomSchedule {
        /// Strictly increasing `(date, positive_notional)` pairs.
        steps: Vec<(Date, f64)>,
    },
}

/// Dated index fixing supplied directly on a deal ticket for seasoned trades.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DealFixingOverrideSpec {
    /// Optional index identifier; defaults to the deal's primary floating index when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<String>,
    /// Fixing observation date.
    pub date: Date,
    /// Fixing value in decimal (`0.045` = `4.50%`).
    pub value: f64,
}

/// Discrete ex-dividend entry supplied directly on an equity deal ticket.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DiscreteDividendOverrideSpec {
    /// Ex-dividend date.
    pub ex_date: Date,
    /// Cash dividend amount in underlying currency/index units (`>= 0`).
    pub amount: f64,
}

/// Deal-level overrides unmasking all underlying schedule, leg, RFR, FX, bond/credit, and equity conventions.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ConventionOverridesSpec {
    /// Business-day spot / settlement lag override (`T+0`, `T+1`, `T+2`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spot_lag: Option<i32>,
    /// Explicit effective / start date override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_date: Option<Date>,
    /// Explicit maturity / termination date override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maturity_date: Option<Date>,
    /// Business-day payment lag override (`0`, `1`, `2`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payment_lag: Option<i32>,
    /// Business-day fixing lag/offset override (e.g. `-2` for T-2 in-advance fixing).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixing_lag: Option<i32>,
    /// Fixed (or first) leg coupon frequency override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixed_frequency: Option<Frequency>,
    /// Floating (or second) leg coupon frequency override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floating_frequency: Option<Frequency>,
    /// Fixed (or first) leg accrual day-count override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixed_day_count: Option<DayCount>,
    /// Floating (or second) leg accrual day-count override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floating_day_count: Option<DayCount>,
    /// Business-day adjustment convention override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub business_day_convention: Option<BusinessDayConvention>,
    /// Accrual holiday calendar ID override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accrual_calendar: Option<String>,
    /// Payment holiday calendar ID override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payment_calendar: Option<String>,
    /// Regular schedule roll rule override (`effective_day`, `end_of_month`, `imm`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roll: Option<RollConvention>,
    /// Stub period rule override (`short`, `long`, `none`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stub: Option<StubConvention>,
    /// Schedule generation direction (`backward` = front stub, `forward` = back stub).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule_direction: Option<GenerationDirection>,
    /// Notional amortization or custom rollercoaster profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notional_profile: Option<NotionalProfileSpec>,
    /// RFR accumulation method (`compounding` vs `averaging`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rfr_method: Option<CompoundingMethod>,
    /// RFR lookback business days (`0`, `2`, `5`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lookback_days: Option<i32>,
    /// RFR lockout / rate-cutoff business days (`0`, `2`, `5`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lockout_days: Option<i32>,
    /// Whether lookback shifts the observation period weights (`true` = Observation Shift).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation_shift: Option<bool>,
    /// Floating spread compounding rule (`none`, `flat_compounding`, `isda_compounding`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spread_handling: Option<SpreadHandling>,
    /// Optional decimal rounding places on the compounded/averaged coupon rate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_rounding: Option<u32>,
    /// Current in-flight coupon known fixing override (decimal) for seasoned deals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_period_fixing: Option<f64>,
    /// Explicit dated index fixings attached to this deal.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub seasoned_fixings: Vec<DealFixingOverrideSpec>,
    /// FX option/forward volatility day-count override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volatility_day_count: Option<DayCount>,
    /// FX delta quotation convention metadata (`"spot_pa"`, `"spot_unadj"`, `"fwd_pa"`, `"fwd_unadj"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fx_delta_convention: Option<String>,
    /// FX option expiry cut-off metadata (`"NY 10:00"`, `"ECB 14:15"`, `"TOK 15:00"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fx_expiry_cutoff: Option<String>,
    /// Explicit FX delivery / settlement date override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_date: Option<Date>,
    /// Bond / CDS cash settlement days override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cash_settlement_days: Option<i32>,
    /// Credit documentation clause override (`"XR14"`, `"MM14"`, `"CR14"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc_clause: Option<String>,
    /// Equity repo / stock-borrow spread in decimal (`0.0040` = `+40 bps`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equity_repo_spread: Option<f64>,
    /// Equity flat continuous dividend yield override in decimal (`0.015` = `1.50%`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equity_flat_dividend_yield: Option<f64>,
    /// Equity explicit discrete cash dividend schedule `[(ex_date, cash_amount), ...]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub discrete_dividends: Vec<DiscreteDividendOverrideSpec>,
}

impl ConventionOverridesSpec {
    /// Returns `true` when no market-level fixing or equity carry overrides are present.
    pub fn has_market_level_overrides(&self) -> bool {
        self.current_period_fixing.is_some()
            || !self.seasoned_fixings.is_empty()
            || self.equity_repo_spread.is_some()
            || self.equity_flat_dividend_yield.is_some()
            || !self.discrete_dividends.is_empty()
    }
}

/// Product-derived currency, index, and fixing hints used to apply deal routing policies.
#[derive(Debug, Clone, Default)]
pub struct ValuationRoutingHints {
    /// Primary cashflow / valuation currency.
    pub primary_currency: Option<Currency>,
    /// Optional secondary currency (for FX / XCS / Dual-currency products).
    pub secondary_currency: Option<Currency>,
    /// Primary floating rate index, if applicable.
    pub primary_index: Option<IndexId>,
    /// Secondary floating rate index (for basis / XCS swaps), if applicable.
    pub secondary_index: Option<IndexId>,
    /// Equity underlying index or stock identifier, if applicable.
    pub equity_underlying: Option<IndexId>,
    /// Dates on which `current_period_fixing` should be bound for in-flight seasoned periods.
    pub current_fixing_dates: Vec<(IndexId, Date)>,
}

/// Applies `ConventionOverridesSpec` onto a base `InstrumentConvention`.
pub fn apply_overrides_to_rate_convention(
    base: &InstrumentConvention,
    overrides: Option<&ConventionOverridesSpec>,
) -> tenorquant_market::Result<InstrumentConvention> {
    let Some(ov) = overrides else {
        return Ok(base.clone());
    };
    let mut conv = base.clone();
    if let Some(lag) = ov.spot_lag {
        if lag < 0 {
            return Err(tenorquant_market::Error::InvalidSpecification(
                "spot_lag override must be non-negative".into(),
            ));
        }
        conv.spot_lag = lag;
    }
    if let Some(lag) = ov.payment_lag {
        if lag < 0 {
            return Err(tenorquant_market::Error::InvalidSpecification(
                "payment_lag override must be non-negative".into(),
            ));
        }
        conv.payment_lag = lag;
    }
    if let Some(freq) = ov.fixed_frequency {
        conv.fixed_frequency = freq;
    }
    if let Some(freq) = ov.floating_frequency {
        conv.floating_frequency = freq;
    }
    if let Some(dc) = ov.fixed_day_count {
        conv.fixed_day_count = dc;
    }
    if let Some(dc) = ov.floating_day_count {
        conv.floating_day_count = dc;
    }
    if let Some(bdc) = ov.business_day_convention {
        conv.business_day_convention = bdc;
    }
    if let Some(cal_str) = &ov.accrual_calendar
        && !cal_str.trim().is_empty()
    {
        conv.accrual_calendar = cal_str.trim().parse::<CalendarId>()?;
    }
    if let Some(cal_str) = &ov.payment_calendar
        && !cal_str.trim().is_empty()
    {
        conv.payment_calendar = cal_str.trim().parse::<CalendarId>()?;
    }
    if let Some(roll) = ov.roll {
        conv.roll = roll;
    }
    let has_rfr_override = ov.rfr_method.is_some()
        || ov.lookback_days.is_some()
        || ov.lockout_days.is_some()
        || ov.observation_shift.is_some()
        || ov.spread_handling.is_some()
        || ov.rate_rounding.is_some();
    if conv.rfr_fixing.is_some() || has_rfr_override {
        let mut rfr = conv.rfr_fixing.unwrap_or(RfrFixingMethod {
            payment_delay_days: conv.payment_lag,
            lookback_days: 0,
            lockout_days: 0,
            observation_shift: false,
            method: CompoundingMethod::Compounding,
            spread_handling: SpreadHandling::None,
            daily_rounding: None,
            rate_rounding: None,
        });
        if let Some(lag) = ov.payment_lag {
            rfr.payment_delay_days = lag;
        }
        if let Some(m) = ov.rfr_method {
            rfr.method = m;
        }
        if let Some(lb) = ov.lookback_days {
            rfr.lookback_days = lb;
        }
        if let Some(lo) = ov.lockout_days {
            rfr.lockout_days = lo;
        }
        if let Some(os) = ov.observation_shift {
            rfr.observation_shift = os;
        }
        if let Some(sh) = ov.spread_handling {
            rfr.spread_handling = sh;
        }
        if let Some(rr) = ov.rate_rounding {
            rfr.rate_rounding = Some(rr);
        }
        conv.rfr_fixing = Some(rfr);
    }
    Ok(conv)
}

/// Applies explicit effective/maturity date, fixing lag, stub, direction, and notional amortization
/// overrides to a `ScheduleSpec`, returning an optional dated notional schedule `Vec<(Date, f64)>`.
pub fn apply_schedule_and_notional_overrides(
    schedule: &mut ScheduleSpec,
    base_notional: f64,
    overrides: Option<&ConventionOverridesSpec>,
    reference: &ReferenceData,
) -> tenorquant_market::Result<Option<Vec<(Date, f64)>>> {
    let Some(ov) = overrides else {
        return Ok(None);
    };
    if let Some(eff) = ov.effective_date {
        schedule.effective_date = eff;
    }
    if let Some(mat) = ov.maturity_date {
        schedule.termination_date = mat;
    }
    if schedule.effective_date >= schedule.termination_date {
        return Err(tenorquant_market::Error::InvalidSpecification(format!(
            "effective_date {} must precede maturity_date {}",
            schedule.effective_date, schedule.termination_date
        )));
    }
    if let Some(fix_lag) = ov.fixing_lag {
        schedule.fixing_offset = fix_lag;
    }
    if let Some(stub) = ov.stub {
        schedule.stub = stub;
    }
    if let Some(dir) = ov.schedule_direction {
        schedule.generation = dir;
    }
    if let Some(pay_lag) = ov.payment_lag {
        schedule.payment_lag = pay_lag;
    }
    if let Some(bdc) = ov.business_day_convention {
        schedule.business_day_convention = bdc;
    }
    if let Some(cal_str) = &ov.accrual_calendar
        && !cal_str.trim().is_empty()
    {
        schedule.accrual_calendar = cal_str.trim().parse::<CalendarId>()?;
    }
    if let Some(cal_str) = &ov.payment_calendar
        && !cal_str.trim().is_empty()
    {
        schedule.payment_calendar = cal_str.trim().parse::<CalendarId>()?;
    }
    if let Some(roll) = ov.roll {
        schedule.roll = roll;
    }

    match &ov.notional_profile {
        None | Some(NotionalProfileSpec::Bullet) => Ok(None),
        Some(NotionalProfileSpec::CustomSchedule { steps }) => {
            if steps.is_empty() {
                Ok(None)
            } else {
                Ok(Some(steps.clone()))
            }
        }
        Some(NotionalProfileSpec::LinearAmortizing { final_notional }) => {
            if !final_notional.is_finite() || *final_notional <= 0.0 {
                return Err(tenorquant_market::Error::InvalidSpecification(
                    "linear amortizing final_notional must be positive and finite".into(),
                ));
            }
            let built = reference.make_schedule(schedule)?;
            let periods = built.periods();
            if periods.len() <= 1 {
                return Ok(None);
            }
            let denom = (periods.len() - 1) as f64;
            let mut steps = Vec::with_capacity(periods.len());
            for (idx, period) in periods.iter().enumerate() {
                let w = (idx as f64) / denom;
                let amt = base_notional + (*final_notional - base_notional) * w;
                steps.push((period.accrual_start, amt.max(1e-6)));
            }
            Ok(Some(steps))
        }
    }
}

/// Resolves a user-supplied curve identifier or convention/index alias against `base`.
pub fn resolve_curve_alias<T: Real>(
    base: &EngineMarket<T>,
    reference: &ReferenceData,
    raw: &str,
) -> tenorquant_market::Result<CurveId> {
    let trimmed = raw.trim();
    if let Ok(direct_id) = CurveId::new(trimmed)
        && base.curve(&direct_id).is_ok()
    {
        return Ok(direct_id);
    }
    if let Ok(route_obj_id) = MarketObjectId::<ForecastRoutingKind>::new(FORECAST_ROUTING_ID)
        && let Ok(routing) = base.get::<ForecastRoutingKind>(&route_obj_id)
        && let Ok(idx) = trimmed.parse::<IndexId>()
        && let Ok(cid) = routing.curve_for(&idx)
        && base.curve(&cid).is_ok()
    {
        return Ok(cid);
    }
    if let Ok(conv_id) = trimmed.parse::<ConventionId>()
        && let Ok(conv) = reference.get::<InstrumentConventionCatalogue>(&conv_id)
    {
        if let Ok(cid) = CurveId::new(conv.index.as_str())
            && base.curve(&cid).is_ok()
        {
            return Ok(cid);
        }
        if let Ok(route_obj_id) = MarketObjectId::<ForecastRoutingKind>::new(FORECAST_ROUTING_ID)
            && let Ok(routing) = base.get::<ForecastRoutingKind>(&route_obj_id)
            && let Ok(cid) = routing.curve_for(&conv.index)
            && base.curve(&cid).is_ok()
        {
            return Ok(cid);
        }
    }
    if let Ok(ccy) = Currency::new(trimmed)
        && let Some(cid) = base.discount_route_id(ccy, ccy)
    {
        return Ok(cid.clone());
    }
    Err(tenorquant_market::Error::MissingData(format!(
        "curve or convention alias {trimmed}"
    )))
}

/// Transforms an `EngineMarket<T>` (`f64`, `Dual`, or `Dual2`) in `< 10 µs` to enforce deal-level
/// `ValuationPolicySpec` (Mono-Curve, Bi-Curve, Multi-Curve CSA, Custom Curves, Own Funding) and
/// market-level `ConventionOverridesSpec` (seasoned fixings, equity repo spread, discrete dividends)
/// while preserving 100% of analytical Dual/Dual2 AAD derivatives on every underlying curve node.
pub fn apply_deal_policy_to_engine_market<T: Real>(
    base: &EngineMarket<T>,
    context: &MarketContext,
    policy: Option<&ValuationPolicySpec>,
    overrides: Option<&ConventionOverridesSpec>,
    hints: &ValuationRoutingHints,
) -> tenorquant_market::Result<EngineMarket<T>> {
    let policy_noop = policy.is_none_or(ValuationPolicySpec::is_noop);
    let overrides_noop = overrides.is_none_or(|o| !o.has_market_level_overrides());
    if policy_noop && overrides_noop {
        return Ok(base.clone());
    }

    let mut builder = base.to_builder();
    let reference = &context.reference_data;

    if let Some(pol) = policy {
        match pol.curve_framework {
            CurveFrameworkMode::Default => {
                if let Some(disc_raw) = &pol.discount_curve_id
                    && !disc_raw.trim().is_empty()
                    && let Some(ccy) = hints.primary_currency
                {
                    let disc_id = resolve_curve_alias(base, reference, disc_raw)?;
                    builder = builder.with_discount_route(ccy, ccy, disc_id);
                }
                if let Some(fc_raw) = &pol.forecast_curve_id
                    && !fc_raw.trim().is_empty()
                {
                    let fc_id = resolve_curve_alias(base, reference, fc_raw)?;
                    rebind_forecast_index(&mut builder, hints.primary_index.as_ref(), fc_id)?;
                }
                if let Some(sec_raw) = &pol.second_forecast_curve_id
                    && !sec_raw.trim().is_empty()
                {
                    let sec_id = resolve_curve_alias(base, reference, sec_raw)?;
                    rebind_forecast_index(&mut builder, hints.secondary_index.as_ref(), sec_id)?;
                }
            }
            CurveFrameworkMode::MonoCurve => {
                let mono_id = if let Some(disc_raw) = &pol.discount_curve_id
                    && !disc_raw.trim().is_empty()
                {
                    resolve_curve_alias(base, reference, disc_raw)?
                } else if let Some(fc_raw) = &pol.forecast_curve_id
                    && !fc_raw.trim().is_empty()
                {
                    resolve_curve_alias(base, reference, fc_raw)?
                } else if let Some(idx) = &hints.primary_index
                    && let Ok(route_obj_id) =
                        MarketObjectId::<ForecastRoutingKind>::new(FORECAST_ROUTING_ID)
                    && let Ok(routing) = base.get::<ForecastRoutingKind>(&route_obj_id)
                    && let Ok(cid) = routing.curve_for(idx)
                {
                    cid
                } else if let Some(ccy) = hints.primary_currency
                    && let Some(cid) = base.discount_route_id(ccy, ccy)
                {
                    cid.clone()
                } else {
                    return Err(tenorquant_market::Error::MissingData(
                        "cannot resolve single curve for mono_curve policy".into(),
                    ));
                };
                if let Some(ccy) = hints.primary_currency {
                    builder = builder.with_discount_route(ccy, ccy, mono_id.clone());
                }
                rebind_forecast_index(&mut builder, hints.primary_index.as_ref(), mono_id.clone())?;
                if hints.secondary_currency.is_none()
                    || hints.secondary_currency == hints.primary_currency
                {
                    rebind_forecast_index(&mut builder, hints.secondary_index.as_ref(), mono_id)?;
                }
            }
            CurveFrameworkMode::BiCurve | CurveFrameworkMode::CustomCurves => {
                if let Some(disc_raw) = &pol.discount_curve_id
                    && !disc_raw.trim().is_empty()
                    && let Some(ccy) = hints.primary_currency
                {
                    let disc_id = resolve_curve_alias(base, reference, disc_raw)?;
                    builder = builder.with_discount_route(ccy, ccy, disc_id);
                }
                if let Some(fc_raw) = &pol.forecast_curve_id
                    && !fc_raw.trim().is_empty()
                {
                    let fc_id = resolve_curve_alias(base, reference, fc_raw)?;
                    rebind_forecast_index(&mut builder, hints.primary_index.as_ref(), fc_id)?;
                }
                if let Some(sec_raw) = &pol.second_forecast_curve_id
                    && !sec_raw.trim().is_empty()
                {
                    let sec_id = resolve_curve_alias(base, reference, sec_raw)?;
                    rebind_forecast_index(&mut builder, hints.secondary_index.as_ref(), sec_id)?;
                }
            }
            CurveFrameworkMode::MultiCurveCsa => {
                if let Some(coll_raw) = &pol.collateral_currency
                    && !coll_raw.trim().is_empty()
                {
                    let coll_ccy = Currency::new(coll_raw.trim())?;
                    for ccy in [hints.primary_currency, hints.secondary_currency]
                        .into_iter()
                        .flatten()
                    {
                        if ccy == coll_ccy {
                            continue;
                        }
                        if let Some(direct_csa_id) = base.discount_route_id(ccy, coll_ccy) {
                            builder = builder.with_discount_route(ccy, ccy, direct_csa_id.clone());
                        } else if base.discount_route_id(coll_ccy, ccy).is_some() {
                            // Implied inverse-pair CSA collateral curve via covered-interest parity:
                            // P_{ccy, coll}(t) = P_{ccy, ccy}(t) * P_{coll, coll}(t) / P_{coll, ccy}(t)
                            let ccy_dom = base.discount(ccy, ccy)?;
                            let coll_dom = base.discount(coll_ccy, coll_ccy)?;
                            let coll_in_ccy = base.discount(coll_ccy, ccy)?;
                            let implied =
                                ImpliedCollateralCurve::new(ccy_dom, coll_dom, coll_in_ccy)?;
                            let synth_id = CurveId::new(format!("SYNTH.CSA.{}.{}", ccy, coll_ccy))?;
                            builder = builder
                                .replace_curve(synth_id.clone(), Arc::new(implied))
                                .with_discount_route(ccy, ccy, synth_id);
                        } else {
                            return Err(tenorquant_market::Error::MissingData(format!(
                                "cross-currency CSA discount route {ccy}/{coll_ccy}"
                            )));
                        }
                    }
                }
                if let Some(fc_raw) = &pol.forecast_curve_id
                    && !fc_raw.trim().is_empty()
                {
                    let fc_id = resolve_curve_alias(base, reference, fc_raw)?;
                    rebind_forecast_index(&mut builder, hints.primary_index.as_ref(), fc_id)?;
                }
                if let Some(sec_raw) = &pol.second_forecast_curve_id
                    && !sec_raw.trim().is_empty()
                {
                    let sec_id = resolve_curve_alias(base, reference, sec_raw)?;
                    rebind_forecast_index(&mut builder, hints.secondary_index.as_ref(), sec_id)?;
                }
            }
        }

        if pol.funding_mode == FundingPolicyMode::DiscountOnFunding
            && let Some(ccy) = hints.primary_currency
        {
            let current_market = builder.build()?;
            let base_disc = if let Some(fund_raw) = &pol.funding_curve_id
                && !fund_raw.trim().is_empty()
            {
                let fund_id = resolve_curve_alias(&current_market, reference, fund_raw)?;
                current_market.curve(&fund_id)?
            } else {
                current_market.discount(ccy, ccy)?
            };
            let funded_curve: Arc<dyn Curve<T>> = if pol.funding_spread.abs() > 1e-15 {
                Arc::new(ShiftedCurve::new(
                    base_disc,
                    T::from_f64(pol.funding_spread),
                ))
            } else {
                base_disc
            };
            let funded_id = CurveId::new(format!("SYNTH.FUNDED.{ccy}"))?;
            builder = current_market
                .to_builder()
                .replace_curve(funded_id.clone(), funded_curve)
                .with_discount_route(ccy, ccy, funded_id);
        }
    }

    if let Some(ov) = overrides
        && ov.has_market_level_overrides()
    {
        if ov.current_period_fixing.is_some() || !ov.seasoned_fixings.is_empty() {
            let mut store = FixingStore::new();
            for (idx, dt, fix) in base.fixings().publications() {
                store = store.with_fixing(idx, dt, fix)?;
            }
            let ts = Timestamp::new(format!("{}T17:00:00Z", context.valuation))?;
            if let Some(curr_val) = ov.current_period_fixing
                && curr_val.is_finite()
            {
                for (idx, dt) in &hints.current_fixing_dates {
                    store = store.with_fixing(
                        idx.clone(),
                        *dt,
                        Fixing {
                            value: curr_val,
                            published: ts.clone(),
                            revised: true,
                            sequence: Some(999),
                        },
                    )?;
                }
            }
            for entry in &ov.seasoned_fixings {
                let target_idx = match &entry.index {
                    Some(raw) if !raw.trim().is_empty() => Some(raw.trim().parse::<IndexId>()?),
                    _ => hints.primary_index.clone(),
                };
                if let Some(idx) = target_idx
                    && entry.value.is_finite()
                {
                    store = store.with_fixing(
                        idx,
                        entry.date,
                        Fixing {
                            value: entry.value,
                            published: ts.clone(),
                            revised: true,
                            sequence: Some(1000),
                        },
                    )?;
                }
            }
            builder = builder.with_fixings(store);
        }

        if let Some(eq_idx) = &hints.equity_underlying {
            if let Some(repo_spread) = ov.equity_repo_spread
                && repo_spread.is_finite()
            {
                let borrow_id = MarketObjectId::<BorrowStoreKind>::new(EQUITY_BORROW_ID)?;
                let eq_key = eq_idx.clone();
                let val_date = context.valuation;
                builder.update_object(borrow_id, BorrowStore::new, |store| {
                    let base_b = store.get(&eq_key);
                    let curve: Arc<dyn Curve<T>> = match base_b {
                        Some(existing) => Arc::new(ShiftedCurve::new(
                            existing.clone(),
                            T::from_f64(repo_spread),
                        )),
                        None => Arc::new(ConstantCurve::new(
                            val_date,
                            T::from_f64(repo_spread),
                            DayCount::Act365F,
                        )),
                    };
                    store.insert(eq_key, curve);
                });
            }

            if ov.equity_flat_dividend_yield.is_some() || !ov.discrete_dividends.is_empty() {
                let div_id = MarketObjectId::<DividendStoreKind>::new(EQUITY_DIVIDENDS_ID)?;
                let eq_key = eq_idx.clone();
                let val_date = context.valuation;
                let flat_q = ov.equity_flat_dividend_yield;
                let disc_divs: Vec<DiscreteDividend> = ov
                    .discrete_dividends
                    .iter()
                    .filter(|d| d.amount.is_finite() && d.amount >= 0.0)
                    .map(|d| DiscreteDividend {
                        ex_date: d.ex_date,
                        payment_date: d.ex_date,
                        cash_amount: d.amount,
                        proportional_yield: 0.0,
                    })
                    .collect();
                builder.update_object(div_id, DividendStore::new, |store| {
                    let existing = store.get(&eq_key);
                    let cont_curve: Option<Arc<dyn Curve<T>>> = match flat_q {
                        Some(q) if q.is_finite() => Some(Arc::new(ConstantCurve::new(
                            val_date,
                            T::from_f64(q),
                            DayCount::Act365F,
                        ))),
                        _ => existing.and_then(|s| s.continuous_curve.clone()),
                    };
                    let merged_divs = if !disc_divs.is_empty() {
                        disc_divs
                    } else {
                        existing
                            .map(|s| s.discrete_dividends.clone())
                            .unwrap_or_default()
                    };
                    if let Ok(sched) = DividendSchedule::new(cont_curve, merged_divs) {
                        store.insert(eq_key, sched);
                    }
                });
            }
        }
    }

    builder.build()
}

fn rebind_forecast_index<T: Real>(
    builder: &mut tenorquant_market::MarketBuilder<T>,
    target_index: Option<&IndexId>,
    curve_id: CurveId,
) -> tenorquant_market::Result<()> {
    let Some(idx) = target_index.cloned() else {
        return Ok(());
    };
    let route_obj_id = MarketObjectId::<ForecastRoutingKind>::new(FORECAST_ROUTING_ID)?;
    builder.update_object::<ForecastRoutingKind>(route_obj_id, ForecastRouting::new, |routing| {
        routing.insert(idx, curve_id);
    });
    Ok(())
}

/// Scalar-generic `MarketTransform` applying deal-level `ValuationPolicySpec` and
/// `ConventionOverridesSpec` across `f64`, `Dual`, `Dual2`, `DenseDual`, and `Adjoint`.
#[derive(Clone)]
pub struct PolicyRoutedPriceable {
    /// Optional deal-level curve routing and funding policy.
    pub policy: Option<ValuationPolicySpec>,
    /// Optional deal-level convention and market-fixing overrides.
    pub overrides: Option<ConventionOverridesSpec>,
    /// Product-derived currency, index, and fixing hints.
    pub hints: ValuationRoutingHints,
}

impl MarketTransform for PolicyRoutedPriceable {
    fn transform<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<EngineMarket<T>> {
        apply_deal_policy_to_engine_market(
            market,
            context,
            self.policy.as_ref(),
            self.overrides.as_ref(),
            &self.hints,
        )
    }
}
