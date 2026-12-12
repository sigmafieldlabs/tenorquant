//! Resolution and scalar-generic `Priceable` adapters for the full `TradePayloadSpec`
//! catalogue (`ADR-0021`, `AP01`–`AP07`).

use std::collections::BTreeMap;
use std::sync::Arc;

use tenorquant_commodity::{
    AveragePriceOption, AveragePriceSwap, CommodityAccumulator, CommodityExerciseStyle,
    CommodityForward, CommodityFuture, CommodityFutureOption, CommoditySpreadOption,
    SwingContractScopeSpec, ThreeWayProducerHedge, ZeroCostCollar, commodity_forward_curve,
    commodity_future_contract, commodity_index, commodity_option_contract,
};
use tenorquant_core::{
    BusinessDayConvention, CalendarId, ContractMonth, Currency, Date, DayCount, DayCountContext,
    Diagnostics, Frequency, GenerationDirection, Pcg64, Quantity, Real, RollConvention,
    ScheduleSpec, StubConvention, Tenor, inverse_normal_cdf,
};
use tenorquant_credit::{
    CdsIndex, CdsIndexConstituent, CdsOptionStrike, CreditDefaultSwap, CreditVolSurface,
    DatedCdsIndex, ProtectionSide, RiskyBond, SingleNameCdsOption, cds_legal_convention, cs01,
    entity_credit_fact, jump_to_default_pnl, survival_curve,
};
use tenorquant_data::{
    ConventionId, CurrencyPair, IndexId, InstrumentKey, Measure, QuoteKey, Side, Template, Term,
};
use tenorquant_equity::{
    AmericanStockOption, CliquetOption, DividendSwap, EquityAccumulator, EquityBarrierOption,
    EquityBlackScholesModel, EquityHestonModel, EquityHestonParams, EquityLinkedNote,
    EquityReturnKind, EquitySwap, EquitySwapPeriod, VarianceSwap, VolatilitySwap, equity_index,
    equity_spot, equity_vol_surface, listed_option_contract, single_stock,
};
use tenorquant_fx::{
    CrossCurrencySwap, FxDeposit, FxForward, MtmReset, NonDeliverableForward, NonDeliverableSwap,
    RfrXcsTrade,
};
use tenorquant_hybrids::{
    ContingentCds, CrossAssetLegSpec, CrossAssetWorstOfNote, QuantoCds, QuantoForward,
};
use tenorquant_market::{
    ConstantCurve, Curve, CurveId, Market as EngineMarket, MarketContext, OptionType, VolatilityId,
    VolatilityModel, bachelier_price, black_price, forward_option_price, fx_forward_curve,
    fx_settlement_date, fx_spot,
};
use tenorquant_pricing::{
    AveragingKind, AveragingSchedule, BarrierDirection, BarrierKnock, BarrierMonitoring,
    BarrierSpec, DiscreteDividendOptionInput, EngineSpec, Instrument, Model, ModelId, Priceable,
    PricingResult, SaCcrCreditQuality, SmoothingConfig, price_discrete_dividend_tree,
};
use tenorquant_rates::{
    BondAssetSwap, BondAssetSwapKind, BondFuture, ClearingProfileCatalogue, CmsCapFloor, CmsCoupon,
    CmsLeg, CmsLegSpec, CmsPayoffKind, CmsSpreadOption, CpiInterpolation, FORECAST_ROUTING_ID,
    FixedRateBond, FixedVsIborSwap, ForecastRouting, ForecastRoutingKind, FrnIndex,
    FuturesMarginStyle, IborLeg, InflationCapFloorKind, InflationLinkedBond, InflationObservation,
    InstrumentConventionCatalogue, Ois, OisTrade, RepoContract, RfrLeg, SpreadHandling, StirFuture,
    StirFutureKind, StirFutureOption, YearOnYearInflationSwap, YoYCapFloorPeriod,
    YoYInflationCapFloor, ZeroCouponInflationCapFloor, ZeroCouponInflationSwap, ZeroCouponSwap,
    caplet_surface, forecast_curve, swaption_cube,
};

use crate::TradePayloadSpec;
use crate::conventions::{
    credit_convention_id, enforce_convention_verification, parse_credit_curve_key,
    parse_currency_pair, resolve_cds_maturity,
};
use crate::market::{
    Market, default_calendar_for_currency, resolve_commodity_expiry, resolve_equity_contract_expiry,
};
use crate::quotes::parse_shorthand_key;
use crate::registration::{currency_from_index, spot_period_dates};
use crate::{Error, Result, ValidationReport};

pub(crate) type ResolvedPayloadTuple = (
    Instrument,
    Currency,
    Option<f64>,
    Option<f64>,
    Option<(f64, f64)>,
);

fn single_err(path: &str, message: impl Into<String>) -> Error {
    let mut r = ValidationReport::new();
    r.push(path, message);
    Error::Validation(r)
}

fn dummy_key(conv: &str, tenor: Tenor, measure: Measure) -> Result<QuoteKey> {
    Ok(QuoteKey {
        instrument: InstrumentKey::Template(Template {
            convention: conv
                .parse()
                .map_err(|e: tenorquant_core::Error| single_err("convention", e.to_string()))?,
            term: Term::Tenor(tenor),
            strike: None,
        }),
        measure,
        side: Side::Mid,
    })
}

pub(crate) fn payload_summary(spec: &TradePayloadSpec) -> String {
    match spec {
        TradePayloadSpec::IborSwap {
            convention,
            second_convention,
            tenor,
            pay_first,
            ..
        } => {
            let c1 = convention.split('.').next().unwrap_or(convention);
            let dir = if *pay_first { "Pay" } else { "Rec" };
            match second_convention {
                Some(sec) => format!("{c1} {tenor} Basis ({sec}, {dir})"),
                None => format!("{c1} {tenor} IRS ({dir})"),
            }
        }
        TradePayloadSpec::StirFuture {
            convention,
            start_tenor,
            length_tenor,
            ..
        } => {
            let ccy = convention.split('.').next().unwrap_or(convention);
            format!("{ccy} {start_tenor}x{length_tenor} STIR Fut")
        }
        TradePayloadSpec::BondFuture {
            currency,
            delivery_date,
            ..
        } => format!("{currency} Bond Fut ({delivery_date})"),
        TradePayloadSpec::BondAssetSwap {
            currency,
            coupon_rate,
            market_value_mode,
            ..
        } => {
            let mode = if *market_value_mode { "MV" } else { "Par" };
            format!("{currency} {:.2}% {mode} ASW", coupon_rate * 100.0)
        }
        TradePayloadSpec::ZcInflationSwap {
            cpi_index, tenor, ..
        } => format!("{cpi_index} {tenor} ZCIIS"),
        TradePayloadSpec::YoyInflationSwap {
            cpi_index, tenor, ..
        } => format!("{cpi_index} {tenor} YoYIIS"),
        TradePayloadSpec::InflationLinkedBond {
            currency,
            real_coupon_rate,
            ..
        } => format!("{currency} {:.2}% Linker", real_coupon_rate * 100.0),
        TradePayloadSpec::InflationCapFloor {
            cpi_index,
            tenor,
            is_cap,
            is_yoy,
            ..
        } => {
            let fam = if *is_yoy { "YoY" } else { "ZC" };
            let opt = if *is_cap { "Cap" } else { "Floor" };
            format!("{cpi_index} {tenor} {fam} {opt}")
        }
        TradePayloadSpec::FxNdf {
            pair,
            settlement_or_tenor,
            ..
        } => format!("{pair} {settlement_or_tenor} NDF"),
        TradePayloadSpec::MtmCrossCurrencySwap {
            base_ois_convention,
            quote_ois_convention,
            tenor,
            ..
        } => {
            let b = base_ois_convention
                .split('.')
                .next()
                .unwrap_or(base_ois_convention);
            let q = quote_ois_convention
                .split('.')
                .next()
                .unwrap_or(quote_ois_convention);
            format!("{b}/{q} {tenor} MTM-XCS")
        }
        TradePayloadSpec::CdsOption {
            credit_id,
            expiry_or_tenor,
            payer,
            ..
        } => {
            let ent = credit_id.split('.').next().unwrap_or(credit_id);
            let side = if *payer { "Payer" } else { "Rec" };
            format!("{ent} {expiry_or_tenor} CDS Opt ({side})")
        }
        TradePayloadSpec::EquityTrs {
            underlying, tenor, ..
        } => format!("{underlying} {tenor} TRS"),
        TradePayloadSpec::DividendSwap {
            underlying,
            maturity_date,
            ..
        } => format!("{underlying} Div Swap ({maturity_date})"),
        TradePayloadSpec::AmericanStockOption {
            underlying,
            expiry_or_tenor,
            strike,
            call,
            ..
        } => {
            let opt = if *call { "Call" } else { "Put" };
            format!("{underlying} {expiry_or_tenor} {strike:.1} Am {opt}")
        }
        TradePayloadSpec::VarianceSwap {
            underlying,
            expiry_or_month,
            is_volatility_swap,
            ..
        } => {
            let kind = if *is_volatility_swap { "Vol" } else { "Var" };
            format!("{underlying} {expiry_or_month} {kind} Swap")
        }
        TradePayloadSpec::DispersionSwap {
            index_underlying,
            expiry_or_month,
            ..
        } => format!("{index_underlying} {expiry_or_month} Dispersion"),
        TradePayloadSpec::CommodityForward {
            index,
            contract_month,
            contract_id,
            ..
        } => match contract_id {
            Some(_) => format!("{index} {contract_month} Fut"),
            None => format!("{index} {contract_month} Fwd"),
        },
        TradePayloadSpec::AveragePriceSwap {
            index, end_date, ..
        } => format!("{index} CMA Swap ({end_date})"),
        TradePayloadSpec::AveragePriceOption {
            index,
            end_date,
            call,
            ..
        } => {
            let opt = if *call { "Call" } else { "Put" };
            format!("{index} APO {opt} ({end_date})")
        }
        TradePayloadSpec::CommoditySpreadOption {
            leg1_index,
            leg2_index,
            call,
            ..
        } => {
            let opt = if *call { "Call" } else { "Put" };
            format!("{leg1_index}-{leg2_index} Spread {opt}")
        }
        TradePayloadSpec::CommoditySwing {
            index,
            contract_month,
            ..
        } => format!("{index} {contract_month} Swing"),
        TradePayloadSpec::QuantoCds {
            credit_id,
            settlement_currency,
            maturity_or_tenor,
            ..
        } => {
            let ent = credit_id.split('.').next().unwrap_or(credit_id);
            format!("{ent} {maturity_or_tenor} Quanto CDS ({settlement_currency})")
        }
        TradePayloadSpec::CrossAssetWorstOf {
            currency,
            maturity_date,
            ..
        } => format!("{currency} Cross-Asset Worst-Of ({maturity_date})"),
        TradePayloadSpec::CreditIndex {
            family,
            series,
            version,
            maturity_or_tenor,
            protection_buyer,
            ..
        } => {
            let side = if *protection_buyer { "Buy" } else { "Sell" };
            format!("{family} S{series}V{version} {maturity_or_tenor} ({side})")
        }
        TradePayloadSpec::CreditAssetSwap {
            credit_id,
            coupon_rate,
            market_value_mode,
            ..
        } => {
            let ent = credit_id.split('.').next().unwrap_or(credit_id);
            let mode = if *market_value_mode { "MV" } else { "Par" };
            format!("{ent} {:.2}% Risky {mode} ASW", coupon_rate * 100.0)
        }
        TradePayloadSpec::ZeroCouponSwap {
            currency,
            tenor_or_maturity,
            pay_fixed,
            ..
        } => {
            let dir = if *pay_fixed { "Pay" } else { "Rec" };
            format!("{currency} {tenor_or_maturity} ZC Swap ({dir})")
        }
        TradePayloadSpec::BondRepo {
            currency,
            end_date,
            reverse_repo,
            ..
        } => {
            let kind = if *reverse_repo { "Rev Repo" } else { "Repo" };
            format!("{currency} Bond {kind} ({end_date})")
        }
        TradePayloadSpec::CmsCapFloor {
            convention,
            tenor,
            cms_swap_tenor,
            cap_strike,
            floor_strike,
            ..
        } => {
            let ccy = convention.split('.').next().unwrap_or(convention);
            let kind = match (cap_strike, floor_strike) {
                (Some(_), Some(_)) => "Collar",
                (Some(_), None) => "Cap",
                _ => "Floor",
            };
            format!("{ccy} {tenor} CMS {cms_swap_tenor} {kind}")
        }
        TradePayloadSpec::CmsSpreadOption {
            convention,
            option_tenor,
            cms_tenor_1,
            cms_tenor_2,
            is_cap,
            ..
        } => {
            let ccy = convention.split('.').next().unwrap_or(convention);
            let kind = if *is_cap { "Cap" } else { "Floor" };
            format!("{ccy} {option_tenor} CMS {cms_tenor_1}-{cms_tenor_2} {kind}")
        }
        TradePayloadSpec::StirFutureOption {
            convention,
            start_tenor,
            price_strike,
            call,
            ..
        } => {
            let ccy = convention.split('.').next().unwrap_or(convention);
            let opt = if *call { "Call" } else { "Put" };
            format!("{ccy} {start_tenor} STIR Opt {price_strike:.2} {opt}")
        }
        TradePayloadSpec::BondFutureOption {
            currency,
            expiry_date,
            price_strike,
            call,
            ..
        } => {
            let opt = if *call { "Call" } else { "Put" };
            format!("{currency} Bond Fut Opt {price_strike:.1} {opt} ({expiry_date})")
        }
        TradePayloadSpec::FxDeposit {
            currency,
            end_or_tenor,
            placer,
            ..
        } => {
            let side = if *placer { "Place" } else { "Borrow" };
            format!("{currency} {end_or_tenor} FX Depo ({side})")
        }
        TradePayloadSpec::NonDeliverableSwap {
            pair,
            tenor,
            pay_fixed,
            ..
        } => {
            let dir = if *pay_fixed { "Pay" } else { "Rec" };
            format!("{pair} {tenor} NDS ({dir})")
        }
        TradePayloadSpec::EquityLinkedNote {
            underlying,
            expiry_or_tenor,
            participation,
            ..
        } => format!(
            "{underlying} {expiry_or_tenor} {:.0}% ELN",
            participation * 100.0
        ),
        TradePayloadSpec::EquityAccumulator {
            underlying,
            accumulation_strike,
            ..
        } => format!("{underlying} Accumulator @ {accumulation_strike:.1}"),
        TradePayloadSpec::EquityBarrierOption {
            underlying,
            expiry_or_tenor,
            call,
            barrier_direction_up,
            barrier_knock_in,
            ..
        } => {
            let dir = if *barrier_direction_up { "U" } else { "D" };
            let ki = if *barrier_knock_in { "I" } else { "O" };
            let opt = if *call { "Call" } else { "Put" };
            format!("{underlying} {expiry_or_tenor} {dir}&{ki} {opt}")
        }
        TradePayloadSpec::EquityCliquet {
            underlying,
            base_coupon,
            ..
        } => {
            let kind = if *base_coupon > 0.0 {
                "Napoleon"
            } else {
                "Cliquet"
            };
            format!("{underlying} {kind}")
        }
        TradePayloadSpec::CommodityFutureOption {
            index,
            contract_month,
            strike,
            call,
            ..
        } => {
            let opt = if *call { "Call" } else { "Put" };
            format!("{index} {contract_month} {strike:.1} Fut {opt}")
        }
        TradePayloadSpec::CommodityCollar {
            index,
            contract_month,
            sub_put_strike,
            ..
        } => {
            let kind = if sub_put_strike.is_some() {
                "3-Way Hedge"
            } else {
                "Collar"
            };
            format!("{index} {contract_month} {kind}")
        }
        TradePayloadSpec::CommodityAccumulator {
            index,
            contract_month,
            is_consumer_buy,
            ..
        } => {
            let kind = if *is_consumer_buy {
                "Accumulator"
            } else {
                "Decumulator"
            };
            format!("{index} {contract_month} {kind}")
        }
        TradePayloadSpec::QuantoForward {
            underlying,
            fx_pair,
            expiry_or_tenor,
            ..
        } => format!("{underlying} ({fx_pair}) {expiry_or_tenor} Quanto Fwd"),
        TradePayloadSpec::ContingentCds {
            currency,
            maturity_years,
            ..
        } => format!("{currency} {maturity_years:.1}Y Contingent CDS"),
        _ => "Derivative Trade".to_owned(),
    }
}

pub(crate) fn validate_payload_static(spec: &TradePayloadSpec) -> Result<()> {
    let mut r = ValidationReport::new();
    match spec {
        TradePayloadSpec::IborSwap { notional, .. }
        | TradePayloadSpec::ZcInflationSwap { notional, .. }
        | TradePayloadSpec::YoyInflationSwap { notional, .. }
        | TradePayloadSpec::InflationLinkedBond { notional, .. }
        | TradePayloadSpec::InflationCapFloor { notional, .. }
        | TradePayloadSpec::BondAssetSwap { notional, .. }
        | TradePayloadSpec::CdsOption { notional, .. }
        | TradePayloadSpec::CrossAssetWorstOf { notional, .. } => {
            if !notional.is_finite() || *notional <= 0.0 {
                r.push("payload.notional", "notional must be positive and finite");
            }
        }
        TradePayloadSpec::StirFuture {
            contracts,
            contract_notional,
            ..
        }
        | TradePayloadSpec::BondFuture {
            contracts,
            contract_notional,
            ..
        } => {
            if !contracts.is_finite()
                || *contracts <= 0.0
                || !contract_notional.is_finite()
                || *contract_notional <= 0.0
            {
                r.push(
                    "payload.contracts",
                    "contracts and contract_notional must be positive",
                );
            }
        }
        TradePayloadSpec::FxNdf { base_notional, .. }
        | TradePayloadSpec::MtmCrossCurrencySwap { base_notional, .. } => {
            if !base_notional.is_finite() || *base_notional <= 0.0 {
                r.push("payload.base_notional", "base_notional must be positive");
            }
        }
        TradePayloadSpec::EquityTrs { shares, .. } => {
            if !shares.is_finite() || *shares <= 0.0 {
                r.push("payload.shares", "shares must be positive");
            }
        }
        TradePayloadSpec::DividendSwap { multiplier, .. } => {
            if !multiplier.is_finite() || *multiplier <= 0.0 {
                r.push("payload.multiplier", "multiplier must be positive");
            }
        }
        TradePayloadSpec::AmericanStockOption {
            strike,
            contracts,
            multiplier,
            ..
        } => {
            if *strike <= 0.0 || *contracts <= 0.0 || *multiplier <= 0.0 {
                r.push(
                    "payload.american_stock_option",
                    "strike, contracts, and multiplier must be positive",
                );
            }
        }
        TradePayloadSpec::VarianceSwap {
            strike_vol,
            vega_notional,
            total_days,
            ..
        } => {
            if *strike_vol <= 0.0 || *vega_notional <= 0.0 || *total_days == 0 {
                r.push(
                    "payload.variance_swap",
                    "strike_vol, vega_notional, and total_days must be positive",
                );
            }
        }
        TradePayloadSpec::DispersionSwap {
            index_strike_vol,
            vega_notional,
            constituents,
            ..
        } => {
            if *index_strike_vol <= 0.0 || *vega_notional <= 0.0 || constituents.is_empty() {
                r.push(
                    "payload.dispersion_swap",
                    "dispersion_swap requires positive index_strike_vol, vega_notional, and constituents",
                );
            }
        }
        TradePayloadSpec::CommodityForward {
            quantity, strike, ..
        }
        | TradePayloadSpec::AveragePriceSwap {
            quantity,
            fixed_price: strike,
            ..
        }
        | TradePayloadSpec::AveragePriceOption {
            quantity, strike, ..
        } => {
            if !quantity.is_finite() || *quantity <= 0.0 || !strike.is_finite() || *strike <= 0.0 {
                r.push(
                    "payload.commodity",
                    "commodity quantity and strike/fixed_price must be positive",
                );
            }
        }
        TradePayloadSpec::CommoditySpreadOption {
            quantity,
            leg1_vol,
            leg2_vol,
            correlation,
            ..
        } => {
            if *quantity <= 0.0
                || *leg1_vol <= 0.0
                || *leg2_vol <= 0.0
                || !(-1.0..=1.0).contains(correlation)
            {
                r.push(
                    "payload.commodity_spread_option",
                    "invalid quantity, volatilities, or correlation",
                );
            }
        }
        TradePayloadSpec::CommoditySwing {
            strike,
            volatility,
            exercise_dates_count,
            ..
        } => {
            if *strike <= 0.0 || *volatility <= 0.0 || *exercise_dates_count == 0 {
                r.push("payload.commodity_swing", "invalid strike, vol, or count");
            }
        }
        TradePayloadSpec::QuantoCds {
            notional_settle_ccy,
            recovery_rate,
            fx_jump_on_default,
            ..
        } => {
            if *notional_settle_ccy <= 0.0
                || !(0.0..1.0).contains(recovery_rate)
                || fx_jump_on_default.abs() >= 0.95
            {
                r.push("payload.quanto_cds", "invalid notional, recovery, or jump");
            }
        }
        TradePayloadSpec::CreditIndex {
            notional,
            series,
            version,
            constituents,
            ..
        } => {
            if *notional <= 0.0 || *series == 0 || *version == 0 || constituents.is_empty() {
                r.push(
                    "payload.credit_index",
                    "credit_index requires positive notional, series, version, and constituents",
                );
            }
        }
        TradePayloadSpec::CreditAssetSwap {
            notional,
            recovery_rate,
            ..
        } => {
            if *notional <= 0.0 || !(0.0..1.0).contains(recovery_rate) {
                r.push(
                    "payload.credit_asset_swap",
                    "credit_asset_swap requires positive notional and recovery in [0, 1)",
                );
            }
        }
        TradePayloadSpec::ZeroCouponSwap { notional, .. }
        | TradePayloadSpec::FxDeposit { notional, .. }
        | TradePayloadSpec::EquityLinkedNote { notional, .. }
        | TradePayloadSpec::EquityCliquet { notional, .. }
        | TradePayloadSpec::CmsSpreadOption { notional, .. } => {
            if !notional.is_finite() || *notional <= 0.0 {
                r.push("payload.notional", "notional must be positive and finite");
            }
        }
        TradePayloadSpec::BondRepo {
            notional,
            haircut,
            start_date,
            end_date,
            ..
        } => {
            if *notional <= 0.0 || !(0.0..1.0).contains(haircut) || end_date <= start_date {
                r.push(
                    "payload.bond_repo",
                    "bond_repo requires positive notional, haircut in [0, 1), and end_date > start_date",
                );
            }
        }
        TradePayloadSpec::CmsCapFloor {
            notional,
            cap_strike,
            floor_strike,
            ..
        } => {
            if *notional <= 0.0 || (cap_strike.is_none() && floor_strike.is_none()) {
                r.push(
                    "payload.cms_cap_floor",
                    "cms_cap_floor requires positive notional and cap_strike and/or floor_strike",
                );
            }
        }
        TradePayloadSpec::StirFutureOption {
            contracts,
            point_value,
            price_strike,
            ..
        } => {
            if *contracts <= 0.0 || *point_value <= 0.0 || *price_strike <= 0.0 {
                r.push(
                    "payload.stir_future_option",
                    "contracts, point_value, and price_strike must be positive",
                );
            }
        }
        TradePayloadSpec::BondFutureOption {
            contracts,
            contract_notional,
            price_strike,
            price_volatility,
            ..
        } => {
            if *contracts <= 0.0
                || *contract_notional <= 0.0
                || *price_strike <= 0.0
                || *price_volatility <= 0.0
            {
                r.push(
                    "payload.bond_future_option",
                    "contracts, notional, strike, and volatility must be positive",
                );
            }
        }
        TradePayloadSpec::NonDeliverableSwap { base_notional, .. } => {
            if *base_notional <= 0.0 {
                r.push("payload.base_notional", "base_notional must be positive");
            }
        }
        TradePayloadSpec::EquityAccumulator {
            shares_per_period,
            accumulation_strike,
            knock_out_barrier,
            observation_times,
            ..
        } => {
            if *shares_per_period <= 0.0
                || *accumulation_strike <= 0.0
                || *knock_out_barrier <= *accumulation_strike
                || observation_times.is_empty()
            {
                r.push(
                    "payload.equity_accumulator",
                    "invalid shares, strike/barrier ordering, or empty observation_times",
                );
            }
        }
        TradePayloadSpec::EquityBarrierOption {
            strike,
            multiplier,
            barrier_level,
            ..
        } => {
            if *strike <= 0.0 || *multiplier <= 0.0 || *barrier_level <= 0.0 {
                r.push(
                    "payload.equity_barrier_option",
                    "strike, multiplier, and barrier_level must be positive",
                );
            }
        }
        TradePayloadSpec::CommodityFutureOption {
            strike,
            contracts,
            volatility,
            ..
        } => {
            if *strike <= 0.0 || *contracts <= 0.0 || *volatility <= 0.0 {
                r.push(
                    "payload.commodity_future_option",
                    "strike, contracts, and volatility must be positive",
                );
            }
        }
        TradePayloadSpec::CommodityCollar {
            quantity,
            put_strike,
            vol_put,
            vol_call,
            ..
        } => {
            if *quantity <= 0.0 || *put_strike <= 0.0 || *vol_put <= 0.0 || *vol_call <= 0.0 {
                r.push(
                    "payload.commodity_collar",
                    "quantity, put_strike, and volatilities must be positive",
                );
            }
        }
        TradePayloadSpec::CommodityAccumulator {
            strike,
            base_quantity_per_period,
            fixing_times,
            volatility,
            ..
        } => {
            if *strike <= 0.0
                || *base_quantity_per_period <= 0.0
                || fixing_times.is_empty()
                || *volatility <= 0.0
            {
                r.push(
                    "payload.commodity_accumulator",
                    "invalid strike, quantity, fixing_times, or volatility",
                );
            }
        }
        TradePayloadSpec::QuantoForward {
            quanto_multiplier,
            sigma_asset,
            rho_asset_fx,
            ..
        } => {
            if *quanto_multiplier <= 0.0 || *sigma_asset <= 0.0 || rho_asset_fx.abs() >= 1.0 {
                r.push(
                    "payload.quanto_forward",
                    "invalid quanto_multiplier, sigma_asset, or rho_asset_fx",
                );
            }
        }
        TradePayloadSpec::ContingentCds {
            notional,
            mtm_normal_vol,
            rho_exposure_hazard,
            recovery_rate,
            maturity_years,
            ..
        } => {
            if *notional <= 0.0
                || *mtm_normal_vol <= 0.0
                || rho_exposure_hazard.abs() >= 1.0
                || !(0.0..1.0).contains(recovery_rate)
                || *maturity_years <= 0.0
            {
                r.push(
                    "payload.contingent_cds",
                    "invalid notional, MTM vol, correlation, recovery, or maturity",
                );
            }
        }
        _ => {}
    }
    if r.is_empty() {
        Ok(())
    } else {
        Err(Error::Validation(r))
    }
}

// ---------------------------------------------------------------------------
// Scalar-generic `Priceable` wrappers for domain products
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct ScaledPriceable<P: Priceable + Clone> {
    inner: P,
    scale: f64,
}

impl<P: Priceable + Clone> Priceable for ScaledPriceable<P> {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let pv = self.inner.price(market, context)?.pv().clone();
        Ok(PricingResult::new(pv * T::from_f64(self.scale)))
    }
}

#[derive(Clone)]
struct StirFuturePosition {
    future: StirFuture,
    quoted_price: f64,
    scale: f64,
}

impl Priceable for StirFuturePosition {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let model_px = self.future.price(market, context)?;
        // 1 price point (100 bps) on a 3M (`0.25Y`) contract of `contract_notional` = `0.0025 * contract_notional`
        let pv = (model_px - T::from_f64(self.quoted_price)) * T::from_f64(self.scale);
        Ok(PricingResult::new(pv))
    }
}

#[derive(Clone)]
struct BondFuturePosition {
    future: BondFuture,
    scale: f64,
}

impl Priceable for BondFuturePosition {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        // Basis per 100 face = `clean_bond - futures_price * CF`; long future gains when `clean_bond / CF - futures_price` rises
        let basis = self.future.basis(market, context)?;
        let implied_fut_diff = basis / T::from_f64(self.future.conversion_factor);
        Ok(PricingResult::new(
            implied_fut_diff * T::from_f64(self.scale),
        ))
    }
}

#[derive(Clone)]
struct BondAssetSwapInstrument {
    asw: BondAssetSwap,
    clean_price: f64,
    spread: f64,
}

impl Priceable for BondAssetSwapInstrument {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let val = self.asw.value(
            T::from_f64(self.clean_price),
            T::from_f64(self.spread),
            market,
            context,
        )?;
        Ok(PricingResult::new(val.npv))
    }
}

#[derive(Clone)]
struct InflationCapFloorInstrument {
    currency: Currency,
    observation: InflationObservation,
    start: Date,
    end_dates: Vec<Date>,
    notional: f64,
    strike: f64,
    kind: InflationCapFloorKind,
    is_yoy: bool,
    cpi_vol: f64,
    base_cpi: f64,
    sign: f64,
}

impl Priceable for InflationCapFloorInstrument {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let disc = market.discount(self.currency, self.currency)?;
        let val = context.valuation;
        if !self.is_yoy {
            let end = *self.end_dates.last().ok_or_else(|| {
                tenorquant_market::Error::InvalidSpecification("missing inflation end date".into())
            })?;
            let mat =
                DayCount::Act365F.year_fraction(self.start, end, DayCountContext::default())?;
            let t_exp = DayCount::Act365F
                .year_fraction(val, end, DayCountContext::default())?
                .max(1e-4);
            let fwd_cpi = self.observation.value(market, end)?;
            let df = disc.value(end)?;
            let opt = ZeroCouponInflationCapFloor {
                kind: self.kind,
                notional: self.notional,
                maturity: mat.max(t_exp),
                annual_strike: self.strike,
                base_cpi: self.base_cpi,
                forward_cpi: fwd_cpi,
                nominal_df: df,
                cpi_volatility: T::from_f64(self.cpi_vol),
            };
            return Ok(PricingResult::new(opt.price()? * T::from_f64(self.sign)));
        }

        let mut periods = Vec::with_capacity(self.end_dates.len());
        let mut prev = self.start;
        for &d in &self.end_dates {
            let pay_t = DayCount::Act365F
                .year_fraction(val, d, DayCountContext::default())?
                .max(1e-4);
            let yf = DayCount::Act365F
                .year_fraction(prev, d, DayCountContext::default())?
                .max(1e-4);
            let i_prev = if prev <= val {
                T::from_f64(self.base_cpi)
            } else {
                self.observation.value(market, prev)?
            };
            let i_end = self.observation.value(market, d)?;
            let yoy = i_end / i_prev - T::from_f64(1.0);
            periods.push(YoYCapFloorPeriod {
                payment_time: pay_t,
                year_fraction: yf,
                nominal_df: disc.value(d)?,
                forward_yoy_rate: yoy,
                volatility: T::from_f64(self.cpi_vol),
            });
            prev = d;
        }
        let opt = YoYInflationCapFloor {
            kind: self.kind,
            notional: self.notional,
            strike: T::from_f64(self.strike),
            quotation_model: VolatilityModel::ShiftedBlack76 { shift: 1.0 },
            periods,
        };
        Ok(PricingResult::new(opt.price()? * T::from_f64(self.sign)))
    }
}

#[derive(Clone)]
struct InlineCdsOptionInstrument {
    option: SingleNameCdsOption,
    spread_vol: f64,
    sign: f64,
}

impl Priceable for InlineCdsOptionInstrument {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        // Evaluate directly using `CreditVolSurface::flat` if `vol_id` is not already in `market`
        if let Ok(v) = self.option.valuation(market, context) {
            return Ok(PricingResult::new(v.npv * T::from_f64(self.sign)));
        }
        let tau_exp = DayCount::Act365F.year_fraction(
            context.valuation,
            self.option.expiry_date,
            DayCountContext::default(),
        )?;
        let und_val = self.option.underlying.valuation(market, context)?;
        let fwd_spread = und_val.protection_leg.clone() / und_val.risky_annuity.clone();
        let k_eff = match self.option.strike {
            CdsOptionStrike::Spread(k) => T::from_f64(k),
            CdsOptionStrike::UpfrontPrice(p) => {
                let surv = survival_curve(market, &self.option.underlying.credit)?;
                let disc = market.discount(
                    self.option.underlying.credit.currency,
                    self.option.underlying.credit.currency,
                )?;
                let fwd_rpv01 =
                    und_val.risky_annuity.clone() / T::from_f64(self.option.underlying.notional);
                let cond = fwd_rpv01
                    / (disc.value(self.option.expiry_date)?
                        * surv.value(self.option.expiry_date)?);
                T::from_f64(self.option.underlying.coupon) + T::from_f64(1.0 - p / 100.0) / cond
            }
        };
        let _ = CreditVolSurface::flat(context.valuation, T::from_f64(self.spread_vol))?;
        let opt_type = match self.option.underlying.side {
            ProtectionSide::Buyer => OptionType::Call,
            ProtectionSide::Seller => OptionType::Put,
        };
        let unit = black_price(
            fwd_spread,
            k_eff,
            T::from_f64(1.0),
            T::from_f64(self.spread_vol),
            T::from_f64(tau_exp),
            opt_type,
        )?;
        Ok(PricingResult::new(
            und_val.risky_annuity * unit * T::from_f64(self.sign),
        ))
    }
}

#[derive(Clone)]
struct AmericanStockTreeOrPde {
    option: AmericanStockOption,
    use_tree: bool,
    tree_steps: usize,
    pde_grid: (usize, usize),
}

impl Priceable for AmericanStockTreeOrPde {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let pv = if self.use_tree {
            self.option.price_tree(market, context, self.tree_steps)?
        } else {
            self.option
                .price_pde(market, context, self.pde_grid.0, self.pde_grid.1)?
        };
        Ok(PricingResult::new(pv))
    }
}

#[derive(Clone)]
struct DispersionPackageInstrument {
    index_leg: VarianceSwap,
    currency: Currency,
    expiry: Date,
    constituents: Vec<(IndexId, f64, f64, f64)>,
    vega_notional: f64,
    long_dispersion: bool,
}

impl Priceable for DispersionPackageInstrument {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        // Index variance swap PV (long variance):
        let idx_pv = self.index_leg.price(market, context)?.pv().clone();
        let df = market
            .discount(self.currency, self.currency)?
            .value(self.expiry)?;
        let mut const_pv = T::from_f64(0.0);
        for (stk_id, weight, flat_vol, k_vol) in &self.constituents {
            // Touch equity_spot if calibrated so AD tracks spot/vol where applicable
            let spot_scale = equity_spot(market, stk_id)
                .map(|s| s.clone() / s)
                .unwrap_or_else(|_| T::from_f64(1.0));
            let var_notional = weight * self.vega_notional / (2.0 * k_vol.max(0.01));
            let leg_val = T::from_f64(var_notional * (flat_vol * flat_vol - k_vol * k_vol))
                * df.clone()
                * spot_scale;
            const_pv = const_pv + leg_val;
        }
        let net = if self.long_dispersion {
            const_pv - idx_pv
        } else {
            idx_pv - const_pv
        };
        Ok(PricingResult::new(net))
    }
}

#[derive(Clone)]
struct ApoMarketInstrument {
    index: IndexId,
    currency: Currency,
    obs_dates: Vec<Date>,
    payment_date: Date,
    apo: AveragePriceOption,
    vol: f64,
}

impl Priceable for ApoMarketInstrument {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        _context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let curve = commodity_forward_curve(market, &self.index)?;
        let mut fwds = Vec::with_capacity(self.obs_dates.len());
        let mut vols = Vec::with_capacity(self.obs_dates.len());
        for &d in &self.obs_dates {
            let (_, f) = curve.prompt_for_observation_date(d)?;
            fwds.push(f);
            vols.push(T::from_f64(self.vol));
        }
        let df = market
            .discount(self.currency, self.currency)?
            .value(self.payment_date)?;
        let pv = self.apo.price_turnbull_wakeman(&fwds, &vols, df)?;
        Ok(PricingResult::new(pv))
    }
}

#[derive(Clone)]
struct SpreadOptionMarketInstrument {
    leg1_index: IndexId,
    leg1_cm: ContractMonth,
    leg1_exp: Date,
    leg1_vol: f64,
    leg2_index: IndexId,
    leg2_cm: ContractMonth,
    leg2_exp: Date,
    leg2_vol: f64,
    currency: Currency,
    expiry_date: Date,
    option: CommoditySpreadOption,
    exact_quadrature: bool,
}

impl Priceable for SpreadOptionMarketInstrument {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        _context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let f1 = commodity_forward_curve(market, &self.leg1_index)?
            .price_for_month(self.leg1_cm, self.leg1_exp)?;
        let f2 = commodity_forward_curve(market, &self.leg2_index)?
            .price_for_month(self.leg2_cm, self.leg2_exp)?;
        let df = market
            .discount(self.currency, self.currency)?
            .value(self.expiry_date)?;
        let pv = if self.exact_quadrature {
            self.option.price_exact_quadrature(
                f1,
                f2,
                T::from_f64(self.leg1_vol),
                T::from_f64(self.leg2_vol),
                df,
            )?
        } else {
            self.option.price_kirk(
                f1,
                f2,
                T::from_f64(self.leg1_vol),
                T::from_f64(self.leg2_vol),
                df,
            )?
        };
        Ok(PricingResult::new(pv))
    }
}

#[derive(Clone)]
struct SwingStripInstrument {
    index: IndexId,
    cm: ContractMonth,
    fut_expiry: Date,
    currency: Currency,
    maturity_date: Date,
    maturity_years: f64,
    strike: f64,
    vol: f64,
    base_volume: f64,
    swing_volume: f64,
    sign: f64,
}

impl Priceable for SwingStripInstrument {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        _context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let f = commodity_forward_curve(market, &self.index)?
            .price_for_month(self.cm, self.fut_expiry)?;
        let df = market
            .discount(self.currency, self.currency)?
            .value(self.maturity_date)?;
        let base_leg =
            (f.clone() - T::from_f64(self.strike)) * df.clone() * T::from_f64(self.base_volume);
        let opt_unit = if self.swing_volume > 0.0 {
            black_price(
                f,
                T::from_f64(self.strike),
                df,
                T::from_f64(self.vol),
                T::from_f64(self.maturity_years),
                OptionType::Call,
            )? * T::from_f64(self.swing_volume)
        } else {
            T::from_f64(0.0)
        };
        Ok(PricingResult::new(
            (base_leg + opt_unit) * T::from_f64(self.sign),
        ))
    }
}

#[derive(Clone)]
struct QuantoCdsMarketInstrument {
    credit_key: tenorquant_credit::CreditCurveKey,
    settle_ccy: Currency,
    maturity_date: Date,
    maturity_years: f64,
    quanto: QuantoCds,
}

impl Priceable for QuantoCdsMarketInstrument {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        _context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let surv = survival_curve(market, &self.credit_key)?.value(self.maturity_date)?;
        let h_liq = (-surv.ln()? / T::from_f64(self.maturity_years)).max(T::from_f64(0.0));
        let df = market
            .discount(self.settle_ccy, self.settle_ccy)?
            .value(self.maturity_date)?;
        let r_settle = -df.ln()? / T::from_f64(self.maturity_years);
        let (_, pv) = self.quanto.price_and_par_spread(h_liq, r_settle)?;
        Ok(PricingResult::new(pv))
    }
}

#[derive(Clone)]
struct CrossAssetWorstOfMarketInstrument {
    currency: Currency,
    maturity_date: Date,
    note: CrossAssetWorstOfNote,
    legs: Vec<(String, f64, f64, f64, f64)>,
    chol: Vec<Vec<f64>>,
    mc_paths: usize,
    mc_seed: u64,
}

impl Priceable for CrossAssetWorstOfMarketInstrument {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let df_dom = market
            .discount(self.currency, self.currency)?
            .value(self.maturity_date)?;
        let r_dom = -df_dom.clone().ln()? / T::from_f64(self.note.maturity);
        let mut leg_specs = Vec::with_capacity(self.legs.len());
        for (asset_id, s0, vol, q_fx_vol, q_corr) in &self.legs {
            let (curr_spot, carry) = if let Some(pair_raw) = asset_id.strip_prefix("FX:") {
                let p = parse_currency_pair(pair_raw)
                    .map_err(tenorquant_market::Error::InvalidSpecification)?;
                let spot = fx_spot(market, &p)?;
                let df_b = market.discount(p.base, p.base)?.value(self.maturity_date)?;
                let df_q = market
                    .discount(p.quote, p.quote)?
                    .value(self.maturity_date)?;
                let c = (df_b / df_q).ln()? / T::from_f64(self.note.maturity);
                (spot, c)
            } else if let Some(cm_rest) = asset_id.strip_prefix("CM:") {
                let mut parts = cm_rest.split(':');
                let idx_str = parts.next().unwrap_or("WTI");
                let cm_str = parts.next().unwrap_or("Z27");
                let idx: IndexId = idx_str.parse().map_err(|e: tenorquant_core::Error| {
                    tenorquant_market::Error::InvalidSpecification(e.to_string())
                })?;
                let cm: ContractMonth = cm_str.parse().map_err(|e: tenorquant_core::Error| {
                    tenorquant_market::Error::InvalidSpecification(e.to_string())
                })?;
                let exp = resolve_commodity_expiry(&idx, cm, &context.reference_data)
                    .map_err(|e| tenorquant_market::Error::InvalidSpecification(e.to_string()))?;
                let f = commodity_forward_curve(market, &idx)?.price_for_month(cm, exp)?;
                (f, T::from_f64(0.0))
            } else {
                let idx: IndexId = asset_id.parse().map_err(|e: tenorquant_core::Error| {
                    tenorquant_market::Error::InvalidSpecification(e.to_string())
                })?;
                let s = equity_spot(market, &idx)?;
                (s, r_dom.clone())
            };
            leg_specs.push(CrossAssetLegSpec {
                initial_spot: T::from_f64(*s0),
                current_spot: curr_spot,
                carry_rate: carry,
                volatility: T::from_f64(*vol),
                quanto_fx_vol: T::from_f64(*q_fx_vol),
                quanto_corr: T::from_f64(*q_corr),
            });
        }
        let pv = self
            .note
            .price_mc(&leg_specs, &self.chol, df_dom, self.mc_paths, self.mc_seed)?;
        Ok(PricingResult::new(pv))
    }
}

#[derive(Clone)]
struct SeasonedCdsIndexInstrument {
    index: CdsIndex,
}

impl Priceable for SeasonedCdsIndexInstrument {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        if self.index.schedule.effective_date >= context.valuation {
            return self.index.price(market, context);
        }
        if self.index.schedule.termination_date <= context.valuation {
            return Ok(PricingResult::new(T::from_f64(0.0)));
        }
        let mut rolled = self.index.clone();
        rolled.schedule.effective_date = context.valuation;
        rolled.price(market, context)
    }
}

#[derive(Clone)]
struct CreditAssetSwapMarketInstrument {
    risky_bond: RiskyBond,
    asw: BondAssetSwap,
    clean_price_override: Option<f64>,
    spread: f64,
}

impl Priceable for CreditAssetSwapMarketInstrument {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let clean_px = match self.clean_price_override {
            Some(px) => T::from_f64(px),
            None => {
                let dirty_pv = self.risky_bond.value(market, context)?;
                let acc = self
                    .risky_bond
                    .bond
                    .accrued_interest(context.valuation, context)?;
                (dirty_pv - T::from_f64(acc)) * T::from_f64(100.0 / self.risky_bond.bond.notional)
            }
        };
        let val = self
            .asw
            .value(clean_px, T::from_f64(self.spread), market, context)?;
        Ok(PricingResult::new(val.npv))
    }
}

#[derive(Clone)]
struct ScaledZeroCouponSwap {
    swap: ZeroCouponSwap,
    scale: f64,
}

impl Priceable for ScaledZeroCouponSwap {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let pv = self.swap.price(market, context)?.pv().clone();
        Ok(PricingResult::new(pv * T::from_f64(self.scale)))
    }
}

#[derive(Clone)]
struct CmsCollarInstrument {
    cap: CmsCapFloor,
    floor: CmsCapFloor,
    sign: f64,
}

impl Priceable for CmsCollarInstrument {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let cap_pv = self.cap.price(market, context)?.pv().clone();
        let flr_pv = self.floor.price(market, context)?.pv().clone();
        Ok(PricingResult::new(
            (cap_pv - flr_pv) * T::from_f64(self.sign),
        ))
    }
}

#[derive(Clone)]
struct CmsSpreadOptionMarketInstrument {
    convention: ConventionId,
    currency: Currency,
    coupons_1: Vec<CmsCoupon>,
    coupons_2: Vec<CmsCoupon>,
    weight_1: f64,
    weight_2: f64,
    strike: f64,
    correlation: f64,
    option_type: OptionType,
    use_lognormal_copula: bool,
    vol_1_override: Option<f64>,
    vol_2_override: Option<f64>,
    sign: f64,
}

impl Priceable for CmsSpreadOptionMarketInstrument {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let cube = swaption_cube(market, &self.convention)?;
        let disc = market.discount(self.currency, self.currency)?;
        let mut total = T::from_f64(0.0);
        for (c1, c2) in self.coupons_1.iter().zip(&self.coupons_2) {
            if c1.payment_date <= context.valuation {
                continue;
            }
            let t_exp = DayCount::Act365F
                .year_fraction(
                    context.valuation,
                    c1.fixing_date,
                    DayCountContext::default(),
                )?
                .max(0.05);
            let yf = c1
                .day_count
                .year_fraction(c1.accrual_start, c1.accrual_end, DayCountContext::default())?
                .max(1e-4);
            let f1 = c1.convexity_adjusted_rate_with_cube(cube.as_ref(), market, context)?;
            let f2 = c2.convexity_adjusted_rate_with_cube(cube.as_ref(), market, context)?;
            let raw_v1 = match self.vol_1_override {
                Some(v) => T::from_f64(v),
                None => cube.volatility(t_exp, c1.swap_tenor_years, f1.clone(), f1.clone())?,
            };
            let raw_v2 = match self.vol_2_override {
                Some(v) => T::from_f64(v),
                None => cube.volatility(t_exp, c2.swap_tenor_years, f2.clone(), f2.clone())?,
            };
            let (v1, v2) = if self.use_lognormal_copula {
                let s1 = if self.vol_1_override.is_some()
                    || matches!(cube.model(), VolatilityModel::Black76)
                {
                    raw_v1
                } else {
                    raw_v1 / f1.clone().max(T::from_f64(0.005))
                };
                let s2 = if self.vol_2_override.is_some()
                    || matches!(cube.model(), VolatilityModel::Black76)
                {
                    raw_v2
                } else {
                    raw_v2 / f2.clone().max(T::from_f64(0.005))
                };
                (s1, s2)
            } else {
                (raw_v1, raw_v2)
            };
            let df = disc.value(c1.payment_date)?;
            let opt = CmsSpreadOption {
                option_type: self.option_type,
                notional_accrual: c1.notional * yf,
                discount_factor: df,
                expiry: t_exp,
                leg1: (f1, v1, self.weight_1),
                leg2: (f2, v2, self.weight_2),
                strike: T::from_f64(self.strike),
                correlation: T::from_f64(self.correlation),
            };
            let period_pv = if self.use_lognormal_copula {
                opt.price_lognormal_copula()?
            } else {
                opt.price_normal()?
            };
            total = total + period_pv;
        }
        Ok(PricingResult::new(total * T::from_f64(self.sign)))
    }
}

#[derive(Clone)]
struct StirFutureOptionMarketInstrument {
    option: StirFutureOption,
    contracts: f64,
    normal_vol_override: Option<f64>,
}

impl Priceable for StirFutureOptionMarketInstrument {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        if let Some(norm_vol) = self.normal_vol_override {
            let rate_strike = 1.0 - self.option.price_strike / 100.0;
            let futures_price = self.option.future.price(market, context)?;
            let implied_rate = (T::from_f64(100.0) - futures_price) / T::from_f64(100.0);
            let rate_opt_type = match self.option.option_type {
                OptionType::Call => OptionType::Put,
                OptionType::Put => OptionType::Call,
            };
            let t_exp = DayCount::Act365F
                .year_fraction(
                    context.valuation,
                    self.option.expiry_date,
                    DayCountContext::default(),
                )?
                .max(1e-4);
            let df = match self.option.margin_style {
                FuturesMarginStyle::DiscountedUpfront => market
                    .discount(self.option.currency, self.option.currency)?
                    .value(self.option.expiry_date)?,
                FuturesMarginStyle::FuturesMargined => T::from_f64(1.0),
            };
            let unit_opt = bachelier_price(
                implied_rate,
                T::from_f64(rate_strike),
                df,
                T::from_f64(norm_vol),
                T::from_f64(t_exp),
                rate_opt_type,
            )?;
            let sign = if self.option.long { 1.0 } else { -1.0 };
            return Ok(PricingResult::new(
                unit_opt * T::from_f64(sign * self.contracts * 100.0 * self.option.point_value),
            ));
        }
        if let Ok(res) = self.option.price(market, context) {
            return Ok(PricingResult::new(
                res.pv().clone() * T::from_f64(self.contracts),
            ));
        }
        // Fallback if CapletSurface is not calibrated for this secondary currency index:
        let rate_strike = 1.0 - self.option.price_strike / 100.0;
        let futures_price = self.option.future.price(market, context)?;
        let implied_rate = (T::from_f64(100.0) - futures_price) / T::from_f64(100.0);
        let rate_opt_type = match self.option.option_type {
            OptionType::Call => OptionType::Put,
            OptionType::Put => OptionType::Call,
        };
        let t_exp = DayCount::Act365F
            .year_fraction(
                context.valuation,
                self.option.expiry_date,
                DayCountContext::default(),
            )?
            .max(1e-4);
        let df = match self.option.margin_style {
            FuturesMarginStyle::DiscountedUpfront => market
                .discount(self.option.currency, self.option.currency)?
                .value(self.option.expiry_date)?,
            FuturesMarginStyle::FuturesMargined => T::from_f64(1.0),
        };
        let unit_opt = forward_option_price(
            VolatilityModel::Normal,
            implied_rate,
            T::from_f64(rate_strike),
            df,
            T::from_f64(0.0085),
            T::from_f64(t_exp),
            rate_opt_type,
        )?;
        let sign = if self.option.long { 1.0 } else { -1.0 };
        Ok(PricingResult::new(
            unit_opt * T::from_f64(sign * self.contracts * 100.0 * self.option.point_value),
        ))
    }
}

#[derive(Clone)]
struct BondFutureOptionMarketInstrument {
    future: BondFuture,
    expiry_date: Date,
    price_strike: f64,
    option_type: OptionType,
    price_volatility: f64,
    is_american: bool,
    tree_steps: usize,
    futures_margined: bool,
    scale: f64,
}

impl Priceable for BondFutureOptionMarketInstrument {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let forward_price = self.future.fair_futures_price(market, context)?;
        let ccy = self.future.bond.currency;
        let t_exp = DayCount::Act365F
            .year_fraction(
                context.valuation,
                self.expiry_date,
                DayCountContext::default(),
            )?
            .max(1e-4);
        let df = if self.futures_margined {
            T::from_f64(1.0)
        } else {
            market.discount(ccy, ccy)?.value(self.expiry_date)?
        };
        let unit = if self.is_american {
            let r = -df.ln()? / T::from_f64(t_exp);
            let inp = DiscreteDividendOptionInput {
                spot: forward_price,
                strike: T::from_f64(self.price_strike),
                maturity: t_exp,
                risk_free_rate: r.clone(),
                dividend_plus_borrow_rate: r,
                volatility: T::from_f64(self.price_volatility),
                option_type: self.option_type,
                is_american: true,
                dividends: Vec::new(),
            };
            price_discrete_dividend_tree(&inp, self.tree_steps.max(16))?
        } else {
            black_price(
                forward_price,
                T::from_f64(self.price_strike),
                df,
                T::from_f64(self.price_volatility),
                T::from_f64(t_exp),
                self.option_type,
            )?
        };
        Ok(PricingResult::new(unit * T::from_f64(self.scale)))
    }
}

struct EquityModelParams<'a> {
    underlying: &'a IndexId,
    currency: Currency,
    expiry_date: Date,
    ref_strike: f64,
    volatility_override: Option<f64>,
    dividend_yield: f64,
    heston_params: Option<(f64, f64, f64, f64, f64)>,
}

fn build_equity_model_for_market<T: Real>(
    market: &EngineMarket<T>,
    params: &EquityModelParams<'_>,
) -> tenorquant_market::Result<Arc<dyn Model<T>>> {
    let disc = market.discount(params.currency, params.currency)?;
    let spot = equity_spot(market, params.underlying)?;
    let carry = Arc::new(ConstantCurve::new(
        disc.valuation_date(),
        T::from_f64(params.dividend_yield),
        DayCount::Act365F,
    ));
    let model_id = ModelId::new("EQ.STRUCT.MODEL")?;
    if let Some((v0, kappa, theta, xi, rho)) = params.heston_params {
        return Ok(Arc::new(EquityHestonModel::new(
            model_id,
            spot,
            disc,
            carry,
            EquityHestonParams {
                v0,
                kappa,
                theta,
                xi,
                rho,
            },
            Vec::new(),
        )?));
    }
    let vol = match params.volatility_override {
        Some(v) => T::from_f64(v),
        None => {
            let candidate_contracts = match params.underlying.as_str() {
                "SPX" => ["CBOE.SPX.OPT"],
                "HSI" => ["HKEX.HSI.OPT"],
                "AAPL" => ["OCC.AAPL.OPT"],
                _ => ["CBOE.SPX.OPT"],
            };
            let mut resolved = None;
            for cid_str in candidate_contracts {
                if let Ok(cid) = cid_str.parse::<ConventionId>()
                    && cid_str.contains(params.underlying.as_str())
                    && let Ok(surf) = equity_vol_surface(market, &cid)
                    && let Ok(iv) = surf.volatility(
                        params.expiry_date,
                        spot.clone(),
                        T::from_f64(params.ref_strike.max(1e-4)),
                    )
                {
                    resolved = Some(iv);
                    break;
                }
            }
            resolved.unwrap_or_else(|| T::from_f64(0.20))
        }
    };
    Ok(Arc::new(EquityBlackScholesModel::new(
        model_id,
        spot,
        disc,
        carry,
        vol,
        Vec::new(),
    )?))
}

#[derive(Clone)]
struct EquityLinkedNoteMarketInstrument {
    underlying: IndexId,
    currency: Currency,
    expiry_date: Date,
    notional: f64,
    initial_spot_override: Option<f64>,
    maturity: f64,
    fixed_coupon: f64,
    upside_strike_ratio: f64,
    participation: f64,
    upside_cap_return: Option<f64>,
    downside_put_strike_ratio: Option<f64>,
    volatility_override: Option<f64>,
    dividend_yield: f64,
    heston_params: Option<(f64, f64, f64, f64, f64)>,
    cos_terms: Option<usize>,
}

impl Priceable for EquityLinkedNoteMarketInstrument {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let s0 = match self.initial_spot_override {
            Some(s) => s,
            None => equity_spot(market, &self.underlying)?.value(),
        };
        let rem_mat = if self.expiry_date <= context.valuation {
            1e-4
        } else {
            DayCount::Act365F
                .year_fraction(
                    context.valuation,
                    self.expiry_date,
                    DayCountContext::default(),
                )
                .unwrap_or(self.maturity)
                .max(1e-4)
        };
        let model = build_equity_model_for_market(
            market,
            &EquityModelParams {
                underlying: &self.underlying,
                currency: self.currency,
                expiry_date: self.expiry_date,
                ref_strike: s0 * self.upside_strike_ratio,
                volatility_override: self.volatility_override,
                dividend_yield: self.dividend_yield,
                heston_params: self.heston_params,
            },
        )?;
        let engine = if self.heston_params.is_some() || self.cos_terms.is_some() {
            EngineSpec::Cos {
                expansion_terms: self.cos_terms.unwrap_or(128).max(16),
                truncation_std_devs: 10.0,
            }
        } else {
            EngineSpec::ClosedForm
        };
        let note = EquityLinkedNote {
            notional: self.notional,
            initial_spot: s0,
            maturity: rem_mat,
            fixed_coupon: self.fixed_coupon,
            upside_strike_ratio: self.upside_strike_ratio,
            participation: self.participation,
            upside_cap_return: self.upside_cap_return,
            downside_put_strike_ratio: self.downside_put_strike_ratio,
        };
        Ok(PricingResult::new(note.price(model.as_ref(), &engine)?))
    }
}

#[derive(Clone)]
struct EquityAccumulatorMarketInstrument {
    underlying: IndexId,
    currency: Currency,
    expiry_date: Date,
    acc: EquityAccumulator,
    volatility_override: Option<f64>,
    dividend_yield: f64,
    heston_params: Option<(f64, f64, f64, f64, f64)>,
    mc_paths: usize,
    mc_seed: u64,
    sign: f64,
}

impl Priceable for EquityAccumulatorMarketInstrument {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        _context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let model = build_equity_model_for_market(
            market,
            &EquityModelParams {
                underlying: &self.underlying,
                currency: self.currency,
                expiry_date: self.expiry_date,
                ref_strike: self.acc.accumulation_strike,
                volatility_override: self.volatility_override,
                dividend_yield: self.dividend_yield,
                heston_params: self.heston_params,
            },
        )?;
        let pv = self
            .acc
            .price_mc(model.as_ref(), self.mc_paths.max(32), self.mc_seed)?;
        Ok(PricingResult::new(pv * T::from_f64(self.sign)))
    }
}

#[derive(Clone)]
struct EquityBarrierMarketInstrument {
    underlying: IndexId,
    currency: Currency,
    expiry_date: Date,
    option: EquityBarrierOption,
    volatility_override: Option<f64>,
    dividend_yield: f64,
    heston_params: Option<(f64, f64, f64, f64, f64)>,
    engine_spec: EngineSpec,
    sign: f64,
}

impl Priceable for EquityBarrierMarketInstrument {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        _context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let model = build_equity_model_for_market(
            market,
            &EquityModelParams {
                underlying: &self.underlying,
                currency: self.currency,
                expiry_date: self.expiry_date,
                ref_strike: self.option.strike,
                volatility_override: self.volatility_override,
                dividend_yield: self.dividend_yield,
                heston_params: self.heston_params,
            },
        )?;
        let pv = self.option.price(model.as_ref(), &self.engine_spec)?;
        Ok(PricingResult::new(pv * T::from_f64(self.sign)))
    }
}

#[derive(Clone)]
struct EquityCliquetMarketInstrument {
    underlying: IndexId,
    currency: Currency,
    expiry_date: Date,
    cliquet: CliquetOption,
    ref_spot: f64,
    volatility_override: Option<f64>,
    dividend_yield: f64,
    heston_params: Option<(f64, f64, f64, f64, f64)>,
    mc_paths: usize,
    steps_per_period: usize,
    mc_seed: u64,
    sign: f64,
}

impl Priceable for EquityCliquetMarketInstrument {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        _context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let model = build_equity_model_for_market(
            market,
            &EquityModelParams {
                underlying: &self.underlying,
                currency: self.currency,
                expiry_date: self.expiry_date,
                ref_strike: self.ref_spot,
                volatility_override: self.volatility_override,
                dividend_yield: self.dividend_yield,
                heston_params: self.heston_params,
            },
        )?;
        let pv = self.cliquet.price_mc(
            model.as_ref(),
            self.mc_paths.max(32),
            self.steps_per_period.max(1),
            self.mc_seed,
        )?;
        Ok(PricingResult::new(pv * T::from_f64(self.sign)))
    }
}

#[derive(Clone)]
struct CommodityFutureOptionMarketInstrument {
    index: IndexId,
    currency: Currency,
    cm: ContractMonth,
    fut_expiry: Date,
    opt_expiry: Date,
    option_type: OptionType,
    strike: f64,
    volatility: f64,
    is_american: bool,
    use_tree: bool,
    tree_steps: usize,
    scale: f64,
}

impl Priceable for CommodityFutureOptionMarketInstrument {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let f = commodity_forward_curve(market, &self.index)?
            .price_for_month(self.cm, self.fut_expiry)?;
        let t_opt = DayCount::Act365F
            .year_fraction(
                context.valuation,
                self.opt_expiry,
                DayCountContext::default(),
            )?
            .max(1e-4);
        let df = market
            .discount(self.currency, self.currency)?
            .value(self.opt_expiry)?;
        let r = -df.ln()? / T::from_f64(t_opt);
        let k_t = T::from_f64(self.strike);
        let v_t = T::from_f64(self.volatility);
        let unit = if self.is_american && self.use_tree {
            CommodityFutureOption::price_american_tree(
                self.option_type,
                f,
                k_t,
                t_opt,
                r,
                v_t,
                self.tree_steps.max(16),
            )?
        } else {
            let ex = if self.is_american {
                CommodityExerciseStyle::American
            } else {
                CommodityExerciseStyle::European
            };
            CommodityFutureOption::price_direct(self.option_type, ex, f, k_t, t_opt, r, v_t)?
        };
        Ok(PricingResult::new(unit * T::from_f64(self.scale)))
    }
}

#[derive(Clone)]
struct CommodityCollarMarketInstrument {
    index: IndexId,
    currency: Currency,
    cm: ContractMonth,
    fut_expiry: Date,
    collar: ZeroCostCollar,
    three_way: Option<(ThreeWayProducerHedge, f64)>,
    vol_put: f64,
    vol_call: f64,
}

impl Priceable for CommodityCollarMarketInstrument {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        _context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let f = commodity_forward_curve(market, &self.index)?
            .price_for_month(self.cm, self.fut_expiry)?;
        let df = market
            .discount(self.currency, self.currency)?
            .value(self.fut_expiry)?;
        let pv = if let Some((ref tw, vol_sub)) = self.three_way {
            let raw = tw.price(
                f,
                T::from_f64(vol_sub),
                T::from_f64(self.vol_put),
                T::from_f64(self.vol_call),
                df,
            )?;
            if self.collar.is_producer_hedge {
                raw
            } else {
                -raw
            }
        } else {
            self.collar
                .price(f, T::from_f64(self.vol_put), T::from_f64(self.vol_call), df)?
        };
        Ok(PricingResult::new(pv))
    }
}

#[derive(Clone)]
struct CommodityAccumulatorMarketInstrument {
    index: IndexId,
    currency: Currency,
    cm: ContractMonth,
    fut_expiry: Date,
    maturity_years: f64,
    acc: CommodityAccumulator,
    volatility: f64,
    mc_paths: usize,
    mc_seed: u64,
}

impl Priceable for CommodityAccumulatorMarketInstrument {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        _context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let f0 = commodity_forward_curve(market, &self.index)?
            .price_for_month(self.cm, self.fut_expiry)?;
        let df = market
            .discount(self.currency, self.currency)?
            .value(self.fut_expiry)?;
        let r = -df.ln()? / T::from_f64(self.maturity_years.max(1e-4));
        let pv = self.acc.price_mc(
            f0,
            T::from_f64(self.volatility),
            r,
            self.mc_paths.max(32),
            self.mc_seed,
        )?;
        Ok(PricingResult::new(pv))
    }
}

#[derive(Clone)]
struct QuantoForwardMarketInstrument {
    underlying: IndexId,
    for_ccy: Currency,
    dom_ccy: Currency,
    expiry_date: Date,
    qf: QuantoForward,
    sigma_asset: f64,
    sigma_fx: f64,
    rho_asset_fx: f64,
    dividend_yield: f64,
}

impl Priceable for QuantoForwardMarketInstrument {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        _context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let spot = equity_spot(market, &self.underlying)?;
        let df_for = market
            .discount(self.for_ccy, self.for_ccy)?
            .value(self.expiry_date)?;
        let df_dom = market
            .discount(self.dom_ccy, self.dom_ccy)?
            .value(self.expiry_date)?;
        let r_for = -df_for.ln()? / T::from_f64(self.qf.maturity);
        let q_fwd = self.qf.fair_quanto_forward(
            spot,
            r_for,
            T::from_f64(self.dividend_yield),
            T::from_f64(self.sigma_asset),
            T::from_f64(self.sigma_fx),
            T::from_f64(self.rho_asset_fx),
        );
        Ok(PricingResult::new(self.qf.price(q_fwd, df_dom)?))
    }
}

#[derive(Clone)]
struct ContingentCdsMarketInstrument {
    credit_key: Option<tenorquant_credit::CreditCurveKey>,
    currency: Currency,
    maturity_date: Date,
    ccds: ContingentCds,
    steps: usize,
    paths: usize,
    seed: u64,
    sign: f64,
}

impl Priceable for ContingentCdsMarketInstrument {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        _context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let df_mat = market
            .discount(self.currency, self.currency)?
            .value(self.maturity_date)?;
        let r_rf = -df_mat.ln()? / T::from_f64(self.ccds.maturity);
        let h0 = match &self.credit_key {
            Some(key) => {
                let surv = survival_curve(market, key)?.value(self.maturity_date)?;
                (-surv.ln()? / T::from_f64(self.ccds.maturity)).max(T::from_f64(1e-5))
            }
            None => T::from_f64(self.ccds.base_hazard.max(1e-5)),
        };
        let ln_h0 = h0.ln()?;
        let steps = self.steps.max(8);
        let paths = self.paths.max(32);
        let dt = self.ccds.maturity / (steps as f64);
        let sqrt_dt = dt.sqrt();
        let orth = (1.0 - self.ccds.rho_exposure_hazard * self.ccds.rho_exposure_hazard).sqrt();
        let mut total_pv = T::from_f64(0.0);

        for p in 0..paths {
            let mut rng = Pcg64::for_path(self.seed, p as u64, 2 * steps);
            let mut mtm = self.ccds.initial_mtm;
            let mut ln_h = ln_h0.clone();
            let mut surv = T::from_f64(1.0);
            let mut path_prot = T::from_f64(0.0);
            for step in 0..steps {
                let t_mid = (step as f64 + 0.5) * dt;
                let z1 = inverse_normal_cdf(rng.next_open_u01())?;
                let z2 = inverse_normal_cdf(rng.next_open_u01())?;
                let dw_h = self.ccds.rho_exposure_hazard * z1 + orth * z2;
                let pull = ((self.ccds.maturity - t_mid) / self.ccds.maturity)
                    .max(0.15)
                    .sqrt();
                mtm += self.ccds.notional * self.ccds.mtm_normal_vol * pull * sqrt_dt * z1;
                let drift_shift = -0.5 * self.ccds.hazard_vol * self.ccds.hazard_vol * dt
                    + self.ccds.hazard_vol * sqrt_dt * dw_h;
                ln_h = ln_h.clone()
                    + (ln_h0.clone() - ln_h) * T::from_f64(0.8 * dt)
                    + T::from_f64(drift_shift);
                let h = ln_h
                    .clone()
                    .max(T::from_f64(-20.0))
                    .min(T::from_f64(5.0))
                    .exp();
                let s_next = surv.clone() * (-h * T::from_f64(dt)).exp();
                let dp = surv - s_next.clone();
                surv = s_next;
                if mtm > 0.0 {
                    let df = (-r_rf.clone() * T::from_f64(t_mid)).exp();
                    path_prot = path_prot + dp * df * T::from_f64(self.ccds.lgd * mtm);
                }
            }
            total_pv = total_pv + path_prot;
        }
        Ok(PricingResult::new(
            total_pv * T::from_f64(self.sign / (paths as f64)),
        ))
    }
}

fn equicorrelation_cholesky(d: usize, rho: f64) -> Result<Vec<Vec<f64>>> {
    if d < 2 || !(-1.0 / ((d as f64) - 1.0) + 1e-4..0.999).contains(&rho) {
        return Err(single_err(
            "correlation",
            format!("invalid {d}x{d} equicorrelation {rho}"),
        ));
    }
    let mut a = vec![vec![0.0_f64; d]; d];
    for i in 0..d {
        for j in 0..=i {
            let mut sum = if i == j { 1.0 } else { rho };
            for k in 0..j {
                sum -= a[i][k] * a[j][k];
            }
            if i == j {
                a[i][i] = sum.max(1e-12).sqrt();
            } else {
                a[i][j] = sum / a[j][j];
            }
        }
    }
    Ok(a)
}

#[derive(Clone)]
struct FallbackForecastIborSwap {
    swap: FixedVsIborSwap,
}

impl FallbackForecastIborSwap {
    fn ensure_route<T: Real>(
        market: &EngineMarket<T>,
        index: &IndexId,
        ccy: Currency,
    ) -> tenorquant_market::Result<Option<EngineMarket<T>>> {
        if forecast_curve(market, index).is_ok() {
            return Ok(None);
        }
        let Some(disc_id) = market.discount_route_id(ccy, ccy).cloned() else {
            return Ok(None);
        };
        let mut builder = market.to_builder();
        let route_id = tenorquant_market::MarketObjectId::new(FORECAST_ROUTING_ID)?;
        let idx = index.clone();
        builder.update_object::<ForecastRoutingKind>(route_id, ForecastRouting::new, |routing| {
            routing.insert(idx, disc_id);
        });
        Ok(Some(builder.build()?))
    }

    fn par_rate<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<T> {
        if let Some(routed) =
            Self::ensure_route(market, &self.swap.floating.index, self.swap.fixed.currency)?
        {
            self.swap.par_rate(&routed, context)
        } else {
            self.swap.par_rate(market, context)
        }
    }
}

impl Priceable for FallbackForecastIborSwap {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        if let Some(routed) =
            Self::ensure_route(market, &self.swap.floating.index, self.swap.fixed.currency)?
        {
            self.swap.price(&routed, context)
        } else {
            self.swap.price(market, context)
        }
    }
}

#[derive(Clone)]
enum FlexibleFloatLeg {
    Rfr(RfrLeg),
    Ibor(IborLeg),
}

impl FlexibleFloatLeg {
    fn index(&self) -> &IndexId {
        match self {
            Self::Rfr(leg) => &leg.index,
            Self::Ibor(leg) => &leg.index,
        }
    }

    fn currency(&self) -> Currency {
        match self {
            Self::Rfr(leg) => leg.currency,
            Self::Ibor(leg) => leg.currency,
        }
    }

    fn with_spread(mut self, spread: f64) -> Self {
        match &mut self {
            Self::Rfr(leg) => {
                leg.spread = spread;
                leg.fixing.spread_handling = SpreadHandling::FlatCompounding;
            }
            Self::Ibor(leg) => {
                leg.spread = spread;
            }
        }
        self
    }

    fn annuity<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<T> {
        match self {
            Self::Rfr(leg) => leg.annuity(market, context),
            Self::Ibor(leg) => leg.annuity(market, context),
        }
    }

    fn pv<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<T> {
        match self {
            Self::Rfr(leg) => leg.pv(market, context),
            Self::Ibor(leg) => leg.pv(market, context),
        }
    }
}

#[derive(Clone)]
struct FlexibleBasisSwap {
    first: FlexibleFloatLeg,
    second: FlexibleFloatLeg,
    pay_first: bool,
}

impl FlexibleBasisSwap {
    fn ensure_routes<T: Real>(
        &self,
        market: &EngineMarket<T>,
    ) -> tenorquant_market::Result<Option<EngineMarket<T>>> {
        let mut missing = Vec::new();
        for leg in [&self.first, &self.second] {
            if forecast_curve(market, leg.index()).is_err()
                && let Some(disc_id) = market
                    .discount_route_id(leg.currency(), leg.currency())
                    .cloned()
            {
                missing.push((leg.index().clone(), disc_id));
            }
        }
        if missing.is_empty() {
            return Ok(None);
        }
        let mut builder = market.to_builder();
        let route_id = tenorquant_market::MarketObjectId::new(FORECAST_ROUTING_ID)?;
        builder.update_object::<ForecastRoutingKind>(route_id, ForecastRouting::new, |routing| {
            for (idx, cid) in missing {
                routing.insert(idx, cid);
            }
        });
        Ok(Some(builder.build()?))
    }

    fn par_spread<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<T> {
        let routed = self.ensure_routes(market)?;
        let m = routed.as_ref().unwrap_or(market);
        let ann = self.first.annuity(m, context)?;
        if ann.value().abs() <= 1e-14 {
            return Err(tenorquant_market::Error::InvalidSpecification(
                "basis swap annuity is zero".into(),
            ));
        }
        let first_zero = self.first.clone().with_spread(0.0).pv(m, context)?;
        let second_pv = self.second.pv(m, context)?;
        Ok((second_pv - first_zero) / ann)
    }
}

impl Priceable for FlexibleBasisSwap {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let routed = self.ensure_routes(market)?;
        let m = routed.as_ref().unwrap_or(market);
        let p1 = self.first.pv(m, context)?;
        let p2 = self.second.pv(m, context)?;
        Ok(PricingResult::new(if self.pay_first {
            p2 - p1
        } else {
            p1 - p2
        }))
    }
}

pub(crate) fn payload_routing_hints(
    spec: &TradePayloadSpec,
    reference: &tenorquant_data::ReferenceData,
) -> crate::policy::ValuationRoutingHints {
    let mut hints = crate::policy::ValuationRoutingHints::default();
    let resolve_conv = |conv_str: &str| -> Option<(Currency, IndexId)> {
        let cid: ConventionId = conv_str.parse().ok()?;
        let conv = reference.get::<InstrumentConventionCatalogue>(&cid).ok()?;
        let ccy = currency_from_index(&conv.index).ok()?;
        Some((ccy, conv.index.clone()))
    };
    let resolve_pair = |pair_str: &str| -> Option<(Currency, Currency)> {
        let p = parse_currency_pair(pair_str).ok()?;
        Some((p.quote, p.base))
    };
    let resolve_eq = |idx_str: &str| -> Option<(Currency, IndexId)> {
        let idx: IndexId = idx_str.trim().parse().ok()?;
        if let Ok(meta) = equity_index(reference, &idx) {
            return Some((meta.currency, idx));
        }
        if let Ok(stk) = single_stock(reference, &idx) {
            return Some((stk.currency, idx));
        }
        if let Ok(cid) = idx_str.trim().parse::<ConventionId>()
            && let Ok(opt) = listed_option_contract(reference, &cid)
        {
            return Some((opt.currency, opt.underlying.clone()));
        }
        None
    };

    match spec {
        TradePayloadSpec::IborSwap {
            convention,
            second_convention,
            ..
        } => {
            if let Some((ccy, idx)) = resolve_conv(convention) {
                hints.primary_currency = Some(ccy);
                hints.primary_index = Some(idx);
            }
            if let Some(sec) = second_convention
                && let Some((_, sec_idx)) = resolve_conv(sec)
            {
                hints.secondary_index = Some(sec_idx);
            }
        }
        TradePayloadSpec::Ois { convention, .. }
        | TradePayloadSpec::Deposit { convention, .. }
        | TradePayloadSpec::Fra { convention, .. }
        | TradePayloadSpec::Frn { convention, .. }
        | TradePayloadSpec::Swaption { convention, .. }
        | TradePayloadSpec::CapFloor { convention, .. }
        | TradePayloadSpec::CmsSwap { convention, .. }
        | TradePayloadSpec::StirFuture { convention, .. }
        | TradePayloadSpec::StirFutureOption { convention, .. }
        | TradePayloadSpec::CmsCapFloor { convention, .. }
        | TradePayloadSpec::CmsSpreadOption { convention, .. } => {
            if let Some((ccy, idx)) = resolve_conv(convention) {
                hints.primary_currency = Some(ccy);
                hints.primary_index = Some(idx);
            }
        }
        TradePayloadSpec::FixedBond { currency, .. }
        | TradePayloadSpec::Bill { currency, .. }
        | TradePayloadSpec::BondRepo { currency, .. }
        | TradePayloadSpec::ZeroCouponSwap { currency, .. }
        | TradePayloadSpec::BondAssetSwap { currency, .. }
        | TradePayloadSpec::BondFuture { currency, .. }
        | TradePayloadSpec::BondFutureOption { currency, .. }
        | TradePayloadSpec::ZcInflationSwap { currency, .. }
        | TradePayloadSpec::YoyInflationSwap { currency, .. }
        | TradePayloadSpec::InflationLinkedBond { currency, .. }
        | TradePayloadSpec::InflationCapFloor { currency, .. } => {
            hints.primary_currency = Currency::new(currency).ok();
        }
        TradePayloadSpec::FxForward { pair, .. }
        | TradePayloadSpec::FxSwap { pair, .. }
        | TradePayloadSpec::FxOption { pair, .. }
        | TradePayloadSpec::FxDigital { pair, .. }
        | TradePayloadSpec::FxNdf { pair, .. } => {
            if let Some((q, b)) = resolve_pair(pair) {
                hints.primary_currency = Some(q);
                hints.secondary_currency = Some(b);
            }
        }
        TradePayloadSpec::FxDeposit { currency, .. } => {
            hints.primary_currency = Currency::new(currency).ok();
        }
        TradePayloadSpec::CrossCurrencySwap {
            base_ois_convention,
            quote_ois_convention,
            ..
        }
        | TradePayloadSpec::MtmCrossCurrencySwap {
            base_ois_convention,
            quote_ois_convention,
            ..
        } => {
            if let Some((q_ccy, q_idx)) = resolve_conv(quote_ois_convention) {
                hints.primary_currency = Some(q_ccy);
                hints.primary_index = Some(q_idx);
            }
            if let Some((b_ccy, b_idx)) = resolve_conv(base_ois_convention) {
                hints.secondary_currency = Some(b_ccy);
                hints.secondary_index = Some(b_idx);
            }
        }
        TradePayloadSpec::StandardCds { credit_id, .. }
        | TradePayloadSpec::RiskyBond { credit_id, .. }
        | TradePayloadSpec::CreditAssetSwap { credit_id, .. }
        | TradePayloadSpec::CdsOption { credit_id, .. } => {
            if let Ok(key) = parse_credit_curve_key(credit_id) {
                hints.primary_currency = Some(key.currency);
            }
        }
        TradePayloadSpec::IndexForward { index, .. }
        | TradePayloadSpec::EquityTrs {
            underlying: index, ..
        }
        | TradePayloadSpec::DividendSwap {
            underlying: index, ..
        }
        | TradePayloadSpec::AmericanStockOption {
            underlying: index, ..
        }
        | TradePayloadSpec::EquityBarrierOption {
            underlying: index, ..
        }
        | TradePayloadSpec::EquityLinkedNote {
            underlying: index, ..
        }
        | TradePayloadSpec::EquityAccumulator {
            underlying: index, ..
        }
        | TradePayloadSpec::VarianceSwap {
            underlying: index, ..
        } => {
            if let Some((ccy, eq_id)) = resolve_eq(index) {
                hints.primary_currency = Some(ccy);
                hints.equity_underlying = Some(eq_id);
            }
        }
        TradePayloadSpec::IndexOption { contract_id, .. } => {
            if let Some((ccy, eq_id)) = resolve_eq(contract_id) {
                hints.primary_currency = Some(ccy);
                hints.equity_underlying = Some(eq_id);
            }
        }
        _ => {}
    }
    hints
}

// ---------------------------------------------------------------------------
// Market resolution entry point for all specialized `TradePayloadSpec` variants
// ---------------------------------------------------------------------------

pub(crate) fn resolve_payload(
    trade_id: &str,
    quantity: f64,
    spec: &TradePayloadSpec,
    market: &Market,
    engine: &EngineMarket<f64>,
    overrides: Option<&crate::policy::ConventionOverridesSpec>,
    diagnostics: &mut Diagnostics,
) -> Result<ResolvedPayloadTuple> {
    validate_payload_static(spec)?;
    let reference = market.conventions();
    let context = market.engine_context();
    let allow_prov = market.allow_provisional();
    let mut validation = ValidationReport::new();

    match spec {
        TradePayloadSpec::IborSwap {
            convention,
            second_convention,
            tenor,
            notional,
            fixed_or_spread,
            pay_first,
            trade_date,
        } => {
            let conv_id: ConventionId = convention
                .parse()
                .map_err(|e: tenorquant_core::Error| single_err("convention", e.to_string()))?;
            let raw_conv = reference
                .get::<InstrumentConventionCatalogue>(&conv_id)
                .map_err(|e| single_err("convention", e.to_string()))?;
            enforce_convention_verification(
                raw_conv.status,
                "rates convention",
                raw_conv.id.as_str(),
                "trade.convention",
                allow_prov,
                &mut validation,
                diagnostics,
            );
            if !validation.is_empty() {
                return Err(Error::Validation(validation));
            }
            let conv = crate::policy::apply_overrides_to_rate_convention(&raw_conv, overrides)?;
            let tenor_parsed: Tenor = tenor
                .parse()
                .map_err(|e: tenorquant_core::Error| single_err("tenor", e.to_string()))?;
            let ccy = currency_from_index(&conv.index)?;
            let t_date = trade_date.unwrap_or_else(|| market.as_of_date());

            if let Some(sec_raw) = second_convention {
                let sec_id: ConventionId =
                    sec_raw.parse().map_err(|e: tenorquant_core::Error| {
                        single_err("second_convention", e.to_string())
                    })?;
                let sec_conv_raw = reference
                    .get::<InstrumentConventionCatalogue>(&sec_id)
                    .map_err(|e| single_err("second_convention", e.to_string()))?;
                let mut sec_conv = sec_conv_raw.as_ref().clone();
                if let Some(ov) = overrides {
                    if let Some(f2) = ov.floating_frequency {
                        sec_conv.floating_frequency = f2;
                    }
                    if let Some(dc2) = ov.floating_day_count {
                        sec_conv.floating_day_count = dc2;
                    }
                }
                let build_float_leg = |c: &tenorquant_rates::InstrumentConvention| -> tenorquant_market::Result<FlexibleFloatLeg> {
                    if c.rfr_fixing.is_some() {
                        let mut ois = Ois::from_convention(
                            c,
                            OisTrade {
                                date: t_date,
                                tenor: tenor_parsed,
                                fixed_rate: 0.0,
                                notional: *notional,
                                currency: ccy,
                                pay_fixed: true,
                            },
                            reference,
                        )?;
                        let not_sched = crate::policy::apply_schedule_and_notional_overrides(
                            &mut ois.floating.schedule,
                            *notional,
                            overrides,
                            reference,
                        )?;
                        if let Some(steps) = not_sched {
                            ois = ois.with_notional_schedule(steps)?;
                        }
                        Ok(FlexibleFloatLeg::Rfr(ois.floating))
                    } else {
                        let mut irs = FixedVsIborSwap::from_convention(
                            c,
                            OisTrade {
                                date: t_date,
                                tenor: tenor_parsed,
                                fixed_rate: 0.0,
                                notional: *notional,
                                currency: ccy,
                                pay_fixed: true,
                            },
                            reference,
                        )?;
                        let not_sched = crate::policy::apply_schedule_and_notional_overrides(
                            &mut irs.floating.schedule,
                            *notional,
                            overrides,
                            reference,
                        )?;
                        if let Some(steps) = not_sched {
                            irs = irs.with_notional_schedule(steps)?;
                        }
                        Ok(FlexibleFloatLeg::Ibor(irs.floating))
                    }
                };
                let leg1 = build_float_leg(&conv)?;
                let leg2 = build_float_leg(&sec_conv)?;
                let probe = FlexibleBasisSwap {
                    first: leg1.clone(),
                    second: leg2.clone(),
                    pay_first: *pay_first,
                };
                let par = probe.par_spread(engine, context)?;
                let sp = fixed_or_spread.unwrap_or(par);
                let basis = FlexibleBasisSwap {
                    first: leg1.with_spread(sp),
                    second: leg2,
                    pay_first: *pay_first,
                };
                Ok((Instrument::new(basis), ccy, Some(par), None, None))
            } else if conv.rfr_fixing.is_some() {
                let build_ois = |rate: f64| -> tenorquant_market::Result<Ois> {
                    let mut swap = Ois::from_convention(
                        &conv,
                        OisTrade {
                            date: t_date,
                            tenor: tenor_parsed,
                            fixed_rate: rate,
                            notional: *notional,
                            currency: ccy,
                            pay_fixed: *pay_first,
                        },
                        reference,
                    )?;
                    let _ = crate::policy::apply_schedule_and_notional_overrides(
                        &mut swap.fixed.schedule,
                        *notional,
                        overrides,
                        reference,
                    )?;
                    let not_sched = crate::policy::apply_schedule_and_notional_overrides(
                        &mut swap.floating.schedule,
                        *notional,
                        overrides,
                        reference,
                    )?;
                    if let Some(steps) = not_sched {
                        swap = swap.with_notional_schedule(steps)?;
                    }
                    Ok(swap)
                };
                let probe = build_ois(fixed_or_spread.unwrap_or(0.0))?;
                let par = probe.par_rate(engine, context)?;
                let swap = match fixed_or_spread {
                    Some(_) => probe,
                    None => build_ois(par)?,
                };
                Ok((Instrument::new(swap), ccy, Some(par), None, None))
            } else {
                // Fixed-vs-IBOR / Term-Rate IRS: projects floating coupons off `conv.index` curve
                // (or falls back to domestic discount curve when no separate IBOR curve is calibrated)
                // while preserving the exact IBOR fixed & floating leg schedules and day-counts!
                let build_irs = |rate: f64| -> tenorquant_market::Result<FallbackForecastIborSwap> {
                    let mut swap = FixedVsIborSwap::from_convention(
                        &conv,
                        OisTrade {
                            date: t_date,
                            tenor: tenor_parsed,
                            fixed_rate: rate,
                            notional: *notional,
                            currency: ccy,
                            pay_fixed: *pay_first,
                        },
                        reference,
                    )?;
                    let _ = crate::policy::apply_schedule_and_notional_overrides(
                        &mut swap.fixed.schedule,
                        *notional,
                        overrides,
                        reference,
                    )?;
                    let not_sched = crate::policy::apply_schedule_and_notional_overrides(
                        &mut swap.floating.schedule,
                        *notional,
                        overrides,
                        reference,
                    )?;
                    if let Some(steps) = not_sched {
                        swap = swap.with_notional_schedule(steps)?;
                    }
                    Ok(FallbackForecastIborSwap { swap })
                };
                let probe = build_irs(fixed_or_spread.unwrap_or(0.0))?;
                let par = probe.par_rate(engine, context)?;
                let swap = match fixed_or_spread {
                    Some(_) => probe,
                    None => build_irs(par)?,
                };
                Ok((Instrument::new(swap), ccy, Some(par), None, None))
            }
        }

        TradePayloadSpec::StirFuture {
            convention,
            start_tenor,
            length_tenor,
            quoted_price,
            contracts,
            contract_notional,
            convexity_adjustment,
            long,
            trade_date,
        } => {
            let conv_id: ConventionId = convention
                .parse()
                .map_err(|e: tenorquant_core::Error| single_err("convention", e.to_string()))?;
            let conv = reference
                .get::<InstrumentConventionCatalogue>(&conv_id)
                .map_err(|e| single_err("convention", e.to_string()))?;
            let s_t: Tenor = start_tenor
                .parse()
                .map_err(|e: tenorquant_core::Error| single_err("start_tenor", e.to_string()))?;
            let l_t: Tenor = length_tenor
                .parse()
                .map_err(|e: tenorquant_core::Error| single_err("length_tenor", e.to_string()))?;
            let ccy = currency_from_index(&conv.index)?;
            let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
            let term = Term::ExpiryTenor(Box::new(Term::Tenor(s_t)), Box::new(Term::Tenor(l_t)));
            let (start, end, _) = spot_period_dates(&conv, t_date, &term, reference)?;
            let yf = conv
                .floating_day_count
                .year_fraction(start, end, DayCountContext::default())?
                .max(0.25);
            let kind = match &conv.rfr_fixing {
                Some(rfr) => StirFutureKind::Rfr(rfr.clone()),
                None => StirFutureKind::Ibor,
            };
            let fut = StirFuture {
                index: conv.index.clone(),
                calendar: conv.accrual_calendar.clone(),
                accrual_start: start,
                accrual_end: end,
                day_count: conv.floating_day_count,
                kind,
                convexity_adjustment: *convexity_adjustment,
                quote_key: dummy_key(conv.id.as_str(), l_t, Measure::Price)?,
            };
            let fair_px = fut.price(engine, context)?;
            let sign = if *long { 1.0 } else { -1.0 };
            let scale = sign * contracts * contract_notional * yf * 0.01;
            Ok((
                Instrument::new(StirFuturePosition {
                    future: fut,
                    quoted_price: *quoted_price,
                    scale,
                }),
                ccy,
                Some(fair_px),
                None,
                None,
            ))
        }

        TradePayloadSpec::BondFuture {
            currency,
            delivery_date,
            futures_price,
            contracts,
            contract_notional,
            bond_issue_date,
            bond_maturity_date,
            bond_coupon_rate,
            conversion_factor,
            long,
        } => {
            let ccy = Currency::new(currency).map_err(|e| single_err("currency", e.to_string()))?;
            let cal: CalendarId = default_calendar_for_currency(ccy).parse()?;
            let bond = FixedRateBond {
                schedule: ScheduleSpec {
                    effective_date: *bond_issue_date,
                    termination_date: *bond_maturity_date,
                    frequency: Frequency::SemiAnnual,
                    roll: RollConvention::EffectiveDay,
                    business_day_convention: BusinessDayConvention::Following,
                    accrual_calendar: cal.clone(),
                    payment_calendar: cal,
                    payment_lag: 0,
                    fixing_offset: 0,
                    generation: GenerationDirection::Backward,
                    stub: StubConvention::Short,
                },
                notional: *contract_notional,
                coupon_rate: *bond_coupon_rate,
                day_count: DayCount::ActActIcma,
                currency: ccy,
                settlement: market.as_of_date(),
                redemption: 1.0,
                quote_key: QuoteKey {
                    instrument: InstrumentKey::Security("BOND.FUT.CTD".parse()?),
                    measure: Measure::Price,
                    side: Side::Mid,
                },
            };
            let clean = bond.clean_price(engine, context)?;
            let fair_fut = clean / conversion_factor.max(1e-6);
            let bfut = BondFuture {
                bond,
                conversion_factor: *conversion_factor,
                futures_price: *futures_price,
                delivery_date: *delivery_date,
                notional: *contract_notional,
            };
            let sign = if *long { 1.0 } else { -1.0 };
            let scale = sign * contracts * (contract_notional / 100.0);
            Ok((
                Instrument::new(BondFuturePosition {
                    future: bfut,
                    scale,
                }),
                ccy,
                Some(fair_fut),
                None,
                None,
            ))
        }

        TradePayloadSpec::BondAssetSwap {
            currency,
            issue_date,
            maturity_date,
            coupon_rate,
            notional,
            bond_clean_price,
            spread,
            float_convention,
            market_value_mode,
        } => {
            let ccy = Currency::new(currency).map_err(|e| single_err("currency", e.to_string()))?;
            let conv_id: ConventionId =
                float_convention
                    .parse()
                    .map_err(|e: tenorquant_core::Error| {
                        single_err("float_convention", e.to_string())
                    })?;
            let conv = reference
                .get::<InstrumentConventionCatalogue>(&conv_id)
                .map_err(|e| single_err("float_convention", e.to_string()))?;
            let cal: CalendarId = default_calendar_for_currency(ccy).parse()?;
            let bond_sched = ScheduleSpec {
                effective_date: *issue_date,
                termination_date: *maturity_date,
                frequency: Frequency::SemiAnnual,
                roll: RollConvention::EffectiveDay,
                business_day_convention: BusinessDayConvention::Following,
                accrual_calendar: cal.clone(),
                payment_calendar: cal.clone(),
                payment_lag: 0,
                fixing_offset: 0,
                generation: GenerationDirection::Backward,
                stub: StubConvention::Short,
            };
            let float_sched = ScheduleSpec {
                effective_date: *issue_date,
                termination_date: *maturity_date,
                frequency: Frequency::Quarterly,
                roll: RollConvention::EffectiveDay,
                business_day_convention: BusinessDayConvention::ModifiedFollowing,
                accrual_calendar: conv.accrual_calendar.clone(),
                payment_calendar: conv.payment_calendar.clone(),
                payment_lag: 0,
                fixing_offset: 0,
                generation: GenerationDirection::Backward,
                stub: StubConvention::Short,
            };
            let bond = FixedRateBond {
                schedule: bond_sched,
                notional: *notional,
                coupon_rate: *coupon_rate,
                day_count: DayCount::ActActIcma,
                currency: ccy,
                settlement: market.as_of_date(),
                redemption: 1.0,
                quote_key: QuoteKey {
                    instrument: InstrumentKey::Security("BOND.ASW".parse()?),
                    measure: Measure::Price,
                    side: Side::Mid,
                },
            };
            let flt_idx = match &conv.rfr_fixing {
                Some(rfr) => FrnIndex::CompoundedRfr {
                    index: conv.index.clone(),
                    fixing: rfr.clone(),
                },
                None => FrnIndex::Ibor {
                    index: conv.index.clone(),
                    tenor: Tenor::Months(3),
                },
            };
            let asw = BondAssetSwap {
                bond,
                floating_index: flt_idx,
                floating_day_count: conv.floating_day_count,
                floating_schedule: float_sched,
                kind: if *market_value_mode {
                    BondAssetSwapKind::MarketValue
                } else {
                    BondAssetSwapKind::SeasonedParPar
                },
            };
            let zero_val = asw.value(*bond_clean_price, 0.0, engine, context)?;
            let par_spread = if zero_val.spread_annuity.abs() > 1e-12 {
                -zero_val.npv / zero_val.spread_annuity
            } else {
                0.0
            };
            let eff_spread = spread.unwrap_or(par_spread);
            Ok((
                Instrument::new(BondAssetSwapInstrument {
                    asw,
                    clean_price: *bond_clean_price,
                    spread: eff_spread,
                }),
                ccy,
                Some(par_spread),
                None,
                None,
            ))
        }

        TradePayloadSpec::ZcInflationSwap {
            cpi_index,
            currency,
            tenor,
            notional,
            fixed_rate,
            base_cpi,
            observation_lag_months,
            pay_fixed,
            trade_date,
        } => {
            let ccy = Currency::new(currency).map_err(|e| single_err("currency", e.to_string()))?;
            let tenor_p: Tenor = tenor
                .parse()
                .map_err(|e: tenorquant_core::Error| single_err("tenor", e.to_string()))?;
            let start = trade_date.unwrap_or_else(|| market.as_of_date());
            let end = tenor_p.add_to(start)?;
            let obs = InflationObservation {
                cpi_curve: CurveId::new(cpi_index)?,
                observation_lag_months: *observation_lag_months,
                interpolation: CpiInterpolation::ReferenceMonth,
            };
            let qk = dummy_key(&format!("ZCINF.{cpi_index}"), tenor_p, Measure::ParRate)?;
            let probe = ZeroCouponInflationSwap {
                start,
                end,
                payment: end,
                notional: *notional,
                fixed_rate: 0.0,
                day_count: DayCount::Act365F,
                currency: ccy,
                observation: obs.clone(),
                base_cpi: *base_cpi,
                quote_key: qk.clone(),
            };
            let par = probe.par_rate(engine, context)?;
            let zc = ZeroCouponInflationSwap {
                fixed_rate: fixed_rate.unwrap_or(par),
                ..probe
            };
            let sign = if *pay_fixed { 1.0 } else { -1.0 };
            Ok((
                Instrument::new(ScaledPriceable {
                    inner: zc,
                    scale: sign,
                }),
                ccy,
                Some(par),
                None,
                None,
            ))
        }

        TradePayloadSpec::YoyInflationSwap {
            cpi_index,
            currency,
            tenor,
            notional,
            fixed_rate,
            observation_lag_months,
            pay_fixed,
            trade_date,
        } => {
            let ccy = Currency::new(currency).map_err(|e| single_err("currency", e.to_string()))?;
            let tenor_p: Tenor = tenor
                .parse()
                .map_err(|e: tenorquant_core::Error| single_err("tenor", e.to_string()))?;
            let start = trade_date.unwrap_or_else(|| market.as_of_date());
            let end = tenor_p.add_to(start)?;
            let cal: CalendarId = default_calendar_for_currency(ccy).parse()?;
            let sched = ScheduleSpec {
                effective_date: start,
                termination_date: end,
                frequency: Frequency::Annual,
                roll: RollConvention::EffectiveDay,
                business_day_convention: BusinessDayConvention::ModifiedFollowing,
                accrual_calendar: cal.clone(),
                payment_calendar: cal,
                payment_lag: 0,
                fixing_offset: 0,
                generation: GenerationDirection::Backward,
                stub: StubConvention::Short,
            };
            let obs = InflationObservation {
                cpi_curve: CurveId::new(cpi_index)?,
                observation_lag_months: *observation_lag_months,
                interpolation: CpiInterpolation::ReferenceMonth,
            };
            let qk = dummy_key(&format!("ZCINF.{cpi_index}"), tenor_p, Measure::ParRate)?;
            let probe = YearOnYearInflationSwap {
                schedule: sched,
                notional: *notional,
                fixed_rate: 0.0,
                day_count: DayCount::Act365F,
                currency: ccy,
                observation: obs,
                bounds: None,
                quote_key: qk,
            };
            let par = probe.par_rate(engine, context)?;
            let yoy = YearOnYearInflationSwap {
                fixed_rate: fixed_rate.unwrap_or(par),
                ..probe
            };
            let sign = if *pay_fixed { 1.0 } else { -1.0 };
            Ok((
                Instrument::new(ScaledPriceable {
                    inner: yoy,
                    scale: sign,
                }),
                ccy,
                Some(par),
                None,
                None,
            ))
        }

        TradePayloadSpec::InflationLinkedBond {
            cpi_index,
            currency,
            issue_date,
            maturity_date,
            real_coupon_rate,
            notional,
            base_cpi,
            observation_lag_months,
            deflation_floor,
        } => {
            let ccy = Currency::new(currency).map_err(|e| single_err("currency", e.to_string()))?;
            let cal: CalendarId = default_calendar_for_currency(ccy).parse()?;
            let bond = FixedRateBond {
                schedule: ScheduleSpec {
                    effective_date: *issue_date,
                    termination_date: *maturity_date,
                    frequency: Frequency::SemiAnnual,
                    roll: RollConvention::EffectiveDay,
                    business_day_convention: BusinessDayConvention::Following,
                    accrual_calendar: cal.clone(),
                    payment_calendar: cal,
                    payment_lag: 0,
                    fixing_offset: 0,
                    generation: GenerationDirection::Backward,
                    stub: StubConvention::Short,
                },
                notional: *notional,
                coupon_rate: *real_coupon_rate,
                day_count: DayCount::ActActIcma,
                currency: ccy,
                settlement: market.as_of_date(),
                redemption: 1.0,
                quote_key: QuoteKey {
                    instrument: InstrumentKey::Security(
                        trade_id.parse().or_else(|_| "BOND.TIPS".parse())?,
                    ),
                    measure: Measure::Price,
                    side: Side::Mid,
                },
            };
            let acc = bond.accrued_interest(market.as_of_date(), context)? * quantity;
            let ilb = InflationLinkedBond {
                bond,
                observation: InflationObservation {
                    cpi_curve: CurveId::new(cpi_index)?,
                    observation_lag_months: *observation_lag_months,
                    interpolation: CpiInterpolation::ReferenceMonth,
                },
                base_cpi: *base_cpi,
                minimum_redemption: if *deflation_floor { Some(1.0) } else { None },
            };
            Ok((
                Instrument::new(ilb),
                ccy,
                Some(*real_coupon_rate),
                Some(acc),
                None,
            ))
        }

        TradePayloadSpec::InflationCapFloor {
            cpi_index,
            currency,
            tenor,
            notional,
            strike,
            is_cap,
            is_yoy,
            cpi_volatility,
            base_cpi,
            observation_lag_months,
            long,
            trade_date,
        } => {
            let ccy = Currency::new(currency).map_err(|e| single_err("currency", e.to_string()))?;
            let tenor_p: Tenor = tenor
                .parse()
                .map_err(|e: tenorquant_core::Error| single_err("tenor", e.to_string()))?;
            let start = trade_date.unwrap_or_else(|| market.as_of_date());
            let end = tenor_p.add_to(start)?;
            let cal: CalendarId = default_calendar_for_currency(ccy).parse()?;
            let sched = reference.make_schedule(&ScheduleSpec {
                effective_date: start,
                termination_date: end,
                frequency: Frequency::Annual,
                roll: RollConvention::EffectiveDay,
                business_day_convention: BusinessDayConvention::ModifiedFollowing,
                accrual_calendar: cal.clone(),
                payment_calendar: cal,
                payment_lag: 0,
                fixing_offset: 0,
                generation: GenerationDirection::Backward,
                stub: StubConvention::Short,
            })?;
            let end_dates: Vec<Date> = sched.periods().iter().map(|p| p.payment).collect();
            let inst = InflationCapFloorInstrument {
                currency: ccy,
                observation: InflationObservation {
                    cpi_curve: CurveId::new(cpi_index)?,
                    observation_lag_months: *observation_lag_months,
                    interpolation: CpiInterpolation::ReferenceMonth,
                },
                start,
                end_dates,
                notional: *notional,
                strike: *strike,
                kind: if *is_cap {
                    InflationCapFloorKind::Cap
                } else {
                    InflationCapFloorKind::Floor
                },
                is_yoy: *is_yoy,
                cpi_vol: *cpi_volatility,
                base_cpi: *base_cpi,
                sign: if *long { 1.0 } else { -1.0 },
            };
            Ok((Instrument::new(inst), ccy, Some(*strike), None, None))
        }

        TradePayloadSpec::FxNdf {
            pair,
            fixing_index,
            settlement_or_tenor,
            base_notional,
            fixed_forward,
            long_base,
            trade_date,
        } => {
            let parsed_pair = parse_currency_pair(pair).map_err(|m| single_err("pair", m))?;
            let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
            let settlement = if settlement_or_tenor.len() == 10
                && settlement_or_tenor.as_bytes().get(4) == Some(&b'-')
            {
                settlement_or_tenor.parse::<Date>()?
            } else {
                let ten: Tenor = settlement_or_tenor.parse()?;
                let unadj = ten.add_to(t_date)?;
                fx_settlement_date(reference, &parsed_pair, unadj).unwrap_or(unadj)
            };
            let fair = fx_forward_curve(engine, &parsed_pair)?.value(settlement)?;
            let rate = fixed_forward.unwrap_or(fair);
            let sign = if *long_base { 1.0 } else { -1.0 };
            let q_key = parse_shorthand_key(&format!("FX.FWD:{}:1Y", parsed_pair.code()))
                .map_err(|m| single_err("pair", m))?;

            if let Some(fix_raw) = fixing_index
                && let Ok(fix_id) = fix_raw.parse::<IndexId>()
                && reference.fx_fixing(&fix_id).is_ok()
            {
                let fix_date = settlement.add_days(-2)?.max(t_date);
                let ndf = NonDeliverableForward {
                    pair: parsed_pair,
                    base_notional: *base_notional,
                    fixed_forward: rate,
                    fixing_index: fix_id,
                    fixing_date: fix_date,
                    settlement,
                    quote_key: q_key,
                };
                return Ok((
                    Instrument::new(ScaledPriceable {
                        inner: ndf,
                        scale: sign,
                    }),
                    parsed_pair.quote,
                    Some(fair),
                    None,
                    None,
                ));
            }

            let fwd = FxForward {
                pair: parsed_pair,
                base_notional: *base_notional,
                fixed_forward: rate,
                settlement,
                quote_key: q_key,
            };
            Ok((
                Instrument::new(ScaledPriceable {
                    inner: fwd,
                    scale: sign,
                }),
                parsed_pair.quote,
                Some(fair),
                None,
                None,
            ))
        }

        TradePayloadSpec::MtmCrossCurrencySwap {
            base_ois_convention,
            quote_ois_convention,
            tenor,
            base_notional,
            base_spread,
            pay_base,
            clearing_profile,
            trade_date,
        } => {
            let b_id: ConventionId = base_ois_convention.parse()?;
            let q_id: ConventionId = quote_ois_convention.parse()?;
            let p_id: ConventionId = clearing_profile.parse()?;
            let b_conv = reference
                .get::<InstrumentConventionCatalogue>(&b_id)
                .map_err(|e| single_err("base_ois_convention", e.to_string()))?;
            let q_conv = reference
                .get::<InstrumentConventionCatalogue>(&q_id)
                .map_err(|e| single_err("quote_ois_convention", e.to_string()))?;
            let prof = reference
                .get::<ClearingProfileCatalogue>(&p_id)
                .map_err(|e| single_err("clearing_profile", e.to_string()))?;
            let b_ccy = currency_from_index(&b_conv.index)?;
            let q_ccy = currency_from_index(&q_conv.index)?;
            let pair = CurrencyPair::new(b_ccy, q_ccy)?;
            let spot = fx_spot(engine, &pair)?;
            let tenor_p: Tenor = tenor.parse()?;
            let t_date = trade_date.unwrap_or_else(|| market.as_of_date());

            let build_mtm = |sp: f64| -> tenorquant_market::Result<CrossCurrencySwap> {
                let (mut swap, upd_ref) = CrossCurrencySwap::from_rfr_conventions(
                    &b_conv,
                    &q_conv,
                    RfrXcsTrade {
                        date: t_date,
                        tenor: tenor_p,
                        frequency: Frequency::Quarterly,
                        pair,
                        base_notional: *base_notional,
                        initial_fx_rate: spot,
                        base_spread: sp,
                        spread_handling: SpreadHandling::FlatCompounding,
                        exchange_notionals: true,
                        pay_base: *pay_base,
                    },
                    &prof,
                    reference,
                )?;
                let sched = upd_ref.make_schedule(&swap.base_leg.schedule)?;
                let mut resets = Vec::new();
                for period in sched.periods().iter().skip(1) {
                    let pay = period.accrual_start;
                    let fix = pay.add_days(-2)?.max(t_date);
                    resets.push(MtmReset {
                        payment_date: pay,
                        fixing_date: fix,
                    });
                }
                swap.mtm_resets = resets;
                Ok(swap)
            };
            let probe = build_mtm(base_spread.unwrap_or(0.0))?;
            let par = probe.par_spread(engine, context)?;
            let swap = match base_spread {
                Some(_) => probe,
                None => build_mtm(par)?,
            };
            Ok((Instrument::new(swap), q_ccy, Some(par), None, None))
        }

        TradePayloadSpec::CdsOption {
            credit_id,
            expiry_or_tenor,
            cds_maturity_or_tenor,
            notional,
            strike_spread,
            running_coupon,
            recovery_rate,
            spread_volatility,
            payer,
            front_end_protection,
            long,
            trade_date,
        } => {
            let key = parse_credit_curve_key(credit_id).map_err(|m| single_err("credit_id", m))?;
            let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
            let expiry_date = if expiry_or_tenor.len() == 10
                && expiry_or_tenor.as_bytes().get(4) == Some(&b'-')
            {
                expiry_or_tenor.parse::<Date>()?
            } else {
                let ten: Tenor = expiry_or_tenor.parse()?;
                ten.add_to(t_date)?
            };
            let maturity = resolve_cds_maturity(expiry_date, cds_maturity_or_tenor)
                .map_err(|m| single_err("cds_maturity_or_tenor", m))?;
            let cal_str = if let Ok(fact) = entity_credit_fact(reference, &key.entity)
                && let Ok(legal) = cds_legal_convention(reference, &fact.legal_convention)
            {
                legal.calendar.to_string()
            } else {
                default_calendar_for_currency(key.currency).to_owned()
            };
            let cal: CalendarId = cal_str.parse()?;
            let sched = ScheduleSpec {
                effective_date: expiry_date,
                termination_date: maturity,
                frequency: Frequency::Quarterly,
                roll: RollConvention::EffectiveDay,
                business_day_convention: BusinessDayConvention::Following,
                accrual_calendar: cal.clone(),
                payment_calendar: cal,
                payment_lag: 0,
                fixing_offset: 0,
                generation: GenerationDirection::Backward,
                stub: StubConvention::Short,
            };
            let qk = parse_shorthand_key(&format!("{}:{maturity}", credit_convention_id(&key)))
                .map_err(|m| single_err("credit_id", m))?;
            let und_cds = CreditDefaultSwap {
                credit: key.clone(),
                schedule: sched,
                notional: *notional,
                coupon: *running_coupon,
                day_count: DayCount::Act360,
                recovery_rate: *recovery_rate,
                side: if *payer {
                    ProtectionSide::Buyer
                } else {
                    ProtectionSide::Seller
                },
                settles_accrual: true,
                pays_at_default_time: true,
                payment_convention: BusinessDayConvention::Following,
                quote_key: qk,
            };
            let und_val = und_cds.valuation(engine, context)?;
            let fwd_spread = und_val.protection_leg / und_val.risky_annuity.max(1e-12);
            let sign = if *long { 1.0 } else { -1.0 };
            let c01 = cs01(&und_cds, engine, context).unwrap_or(0.0) * 0.5 * sign * quantity;
            let jtd =
                jump_to_default_pnl(&und_cds, engine, context).unwrap_or(0.0) * sign * quantity;
            let opt = SingleNameCdsOption {
                expiry_date,
                underlying: und_cds,
                strike: CdsOptionStrike::Spread(*strike_spread),
                vol_id: VolatilityId::new("CREDIT.SPREAD.VOL")?,
                expiry_day_count: DayCount::Act365F,
                front_end_protection: *front_end_protection,
                fep_sub_steps: 12,
                saccr_credit_quality: SaCcrCreditQuality::Bbb,
            };
            Ok((
                Instrument::new(InlineCdsOptionInstrument {
                    option: opt,
                    spread_vol: *spread_volatility,
                    sign,
                }),
                key.currency,
                Some(fwd_spread),
                None,
                Some((c01, if *front_end_protection { jtd } else { 0.0 })),
            ))
        }

        TradePayloadSpec::EquityTrs {
            underlying,
            funding_convention,
            tenor,
            shares,
            initial_price,
            funding_spread,
            dividend_pass_through,
            receive_equity,
            trade_date,
        } => {
            let idx_id: IndexId = underlying.trim().parse()?;
            let ccy = if let Ok(ix) = equity_index(reference, &idx_id) {
                ix.currency
            } else {
                single_stock(reference, &idx_id)
                    .map_err(|e| single_err("underlying", e.to_string()))?
                    .currency
            };
            let conv_id: ConventionId = funding_convention.parse()?;
            let conv = reference
                .get::<InstrumentConventionCatalogue>(&conv_id)
                .map_err(|e| single_err("funding_convention", e.to_string()))?;
            let tenor_p: Tenor = tenor.parse()?;
            let start = trade_date.unwrap_or_else(|| market.as_of_date());
            let end = tenor_p.add_to(start)?;
            let sched = reference.make_schedule(&ScheduleSpec {
                effective_date: start,
                termination_date: end,
                frequency: Frequency::Quarterly,
                roll: RollConvention::EffectiveDay,
                business_day_convention: BusinessDayConvention::ModifiedFollowing,
                accrual_calendar: conv.accrual_calendar.clone(),
                payment_calendar: conv.payment_calendar.clone(),
                payment_lag: 0,
                fixing_offset: 0,
                generation: GenerationDirection::Backward,
                stub: StubConvention::Short,
            })?;
            let mut periods = Vec::with_capacity(sched.periods().len());
            for (i, p) in sched.periods().iter().enumerate() {
                let tau = conv.floating_day_count.year_fraction(
                    p.accrual_start,
                    p.accrual_end,
                    DayCountContext::default(),
                )?;
                periods.push(EquitySwapPeriod {
                    start: p.accrual_start,
                    end: p.accrual_end,
                    payment: p.payment,
                    funding_accrual: tau,
                    initial_reset_price: if i == 0 { *initial_price } else { None },
                });
            }
            let ret_kind = if *dividend_pass_through <= 0.0 {
                EquityReturnKind::PriceReturn
            } else {
                EquityReturnKind::TotalReturn {
                    dividend_pass_through_bps: (dividend_pass_through.clamp(0.0, 1.0) * 10_000.0)
                        .round() as u32,
                }
            };
            let fcast_id = CurveId::new(conv.index.as_str())?;
            let probe = EquitySwap {
                underlying: idx_id,
                shares: *shares,
                return_kind: ret_kind,
                forecast_curve: fcast_id,
                funding_spread: 0.0,
                receive_equity: *receive_equity,
                periods,
            };
            let par_sp = probe.fair_funding_spread(engine, context)?;
            let trs = EquitySwap {
                funding_spread: funding_spread.unwrap_or(par_sp),
                ..probe
            };
            Ok((Instrument::new(trs), ccy, Some(par_sp), None, None))
        }

        TradePayloadSpec::DividendSwap {
            underlying,
            start_date,
            maturity_date,
            multiplier,
            dividend_strike,
            realised_dividends,
            long_dividends,
        } => {
            let idx_id: IndexId = underlying.trim().parse()?;
            let ccy = if let Ok(ix) = equity_index(reference, &idx_id) {
                ix.currency
            } else {
                single_stock(reference, &idx_id)
                    .map_err(|e| single_err("underlying", e.to_string()))?
                    .currency
            };
            let probe = DividendSwap {
                underlying: idx_id,
                multiplier: *multiplier,
                start_date: *start_date,
                maturity: *maturity_date,
                payment_date: *maturity_date,
                dividend_strike: 0.0,
                realised_dividends_to_date: *realised_dividends,
                long_dividends: *long_dividends,
            };
            let fair = probe.fair_strike(engine, context)?;
            let swap = DividendSwap {
                dividend_strike: dividend_strike.unwrap_or(fair),
                ..probe
            };
            Ok((Instrument::new(swap), ccy, Some(fair), None, None))
        }

        TradePayloadSpec::AmericanStockOption {
            underlying,
            surface_contract_id,
            expiry_or_tenor,
            strike,
            call,
            contracts,
            multiplier,
            flat_volatility,
            use_tree,
            tree_steps,
            pde_grid,
            long,
            trade_date,
        } => {
            let idx_id: IndexId = underlying.trim().parse()?;
            let (ccy, cal_id) = if let Ok(ix) = equity_index(reference, &idx_id) {
                (ix.currency, ix.calendar.clone())
            } else {
                let stk = single_stock(reference, &idx_id)
                    .map_err(|e| single_err("underlying", e.to_string()))?;
                (stk.currency, stk.calendar.clone())
            };
            let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
            let surf_cid = match surface_contract_id {
                Some(s) if !s.trim().is_empty() => Some(s.trim().parse::<ConventionId>()?),
                _ => None,
            };
            let expiry = if let Some(cid) = &surf_cid
                && let Ok(contract) = listed_option_contract(reference, cid)
            {
                resolve_equity_contract_expiry(t_date, expiry_or_tenor, &contract, reference)
                    .map_err(|m| single_err("expiry_or_tenor", m))?
            } else if expiry_or_tenor.len() == 10
                && expiry_or_tenor.as_bytes().get(4) == Some(&b'-')
            {
                expiry_or_tenor.parse::<Date>()?
            } else {
                let ten: Tenor = expiry_or_tenor.parse()?;
                let cal = reference.calendar(&cal_id)?;
                cal.adjust(
                    ten.add_to(t_date)?,
                    BusinessDayConvention::ModifiedFollowing,
                )?
            };
            let spot = equity_spot(engine, &idx_id)?;
            let am = AmericanStockOption {
                underlying: idx_id,
                option_type: if *call {
                    OptionType::Call
                } else {
                    OptionType::Put
                },
                strike: *strike,
                expiry,
                multiplier: *multiplier,
                contracts: *contracts,
                long: *long,
                surface_contract_id: surf_cid,
                flat_volatility: *flat_volatility,
            };
            Ok((
                Instrument::new(AmericanStockTreeOrPde {
                    option: am,
                    use_tree: *use_tree,
                    tree_steps: tree_steps.unwrap_or(160).max(16),
                    pde_grid: pde_grid
                        .map(|(s, t)| (s.max(20), t.max(10)))
                        .unwrap_or((180, 140)),
                }),
                ccy,
                Some(spot),
                None,
                None,
            ))
        }

        TradePayloadSpec::VarianceSwap {
            underlying,
            surface_contract_id,
            expiry_or_month,
            strike_vol,
            vega_notional,
            is_volatility_swap,
            vol_of_vol,
            realised_variance,
            elapsed_days,
            total_days,
            long_variance,
            trade_date,
        } => {
            let idx_id: IndexId = underlying.trim().parse()?;
            let surf_id: ConventionId = surface_contract_id.trim().parse()?;
            let contract = listed_option_contract(reference, &surf_id)
                .map_err(|e| single_err("surface_contract_id", e.to_string()))?;
            let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
            let expiry =
                resolve_equity_contract_expiry(t_date, expiry_or_month, &contract, reference)
                    .map_err(|m| single_err("expiry_or_month", m))?;
            let var_notional = if *is_volatility_swap {
                *vega_notional
            } else {
                vega_notional / (2.0 * strike_vol.max(0.01))
            };
            let var_swap = VarianceSwap {
                underlying: idx_id,
                surface_contract_id: surf_id,
                expiry,
                payment_date: expiry,
                strike_vol: *strike_vol,
                variance_notional: var_notional,
                realised_variance_to_date: *realised_variance,
                elapsed_observations: *elapsed_days,
                total_observations: *total_days,
                long_variance: *long_variance,
            };
            if *is_volatility_swap {
                let vs = VolatilitySwap {
                    underlying_var_swap: var_swap,
                    vol_of_vol: *vol_of_vol,
                };
                let fair_vol = vs.fair_volatility_strike(engine, context)?;
                Ok((
                    Instrument::new(vs),
                    contract.currency,
                    Some(fair_vol),
                    None,
                    None,
                ))
            } else {
                let fair_var = var_swap.fair_remaining_variance(engine, context)?;
                Ok((
                    Instrument::new(var_swap),
                    contract.currency,
                    Some(fair_var.sqrt()),
                    None,
                    None,
                ))
            }
        }

        TradePayloadSpec::DispersionSwap {
            index_underlying,
            index_surface_id,
            expiry_or_month,
            index_strike_vol,
            constituents,
            vega_notional,
            long_dispersion,
            trade_date,
        } => {
            let idx_id: IndexId = index_underlying.trim().parse()?;
            let surf_id: ConventionId = index_surface_id.trim().parse()?;
            let contract = listed_option_contract(reference, &surf_id)
                .map_err(|e| single_err("index_surface_id", e.to_string()))?;
            let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
            let expiry =
                resolve_equity_contract_expiry(t_date, expiry_or_month, &contract, reference)
                    .map_err(|m| single_err("expiry_or_month", m))?;
            let index_leg = VarianceSwap {
                underlying: idx_id,
                surface_contract_id: surf_id,
                expiry,
                payment_date: expiry,
                strike_vol: *index_strike_vol,
                variance_notional: vega_notional / (2.0 * index_strike_vol.max(0.01)),
                realised_variance_to_date: 0.0,
                elapsed_observations: 0,
                total_observations: 252,
                long_variance: true,
            };
            let fair_idx_vol = index_leg.fair_remaining_variance(engine, context)?.sqrt();
            let mut parsed_const = Vec::with_capacity(constituents.len());
            for (s_id, w, fv, kv) in constituents {
                parsed_const.push((s_id.parse::<IndexId>()?, *w, *fv, *kv));
            }
            let pkg = DispersionPackageInstrument {
                index_leg,
                currency: contract.currency,
                expiry,
                constituents: parsed_const,
                vega_notional: *vega_notional,
                long_dispersion: *long_dispersion,
            };
            Ok((
                Instrument::new(pkg),
                contract.currency,
                Some(fair_idx_vol),
                None,
                None,
            ))
        }

        TradePayloadSpec::CommodityForward {
            index,
            contract_month,
            quantity: vol_qty,
            strike,
            contract_id,
            long,
        } => {
            let idx_id: IndexId = index.trim().parse()?;
            let meta = commodity_index(reference, &idx_id)
                .map_err(|e| single_err("index", e.to_string()))?;
            let cm: ContractMonth = contract_month
                .trim()
                .parse()
                .map_err(|e: tenorquant_core::Error| single_err("contract_month", e.to_string()))?;
            if let Some(cid_raw) = contract_id
                && !cid_raw.trim().is_empty()
            {
                let cid: ConventionId = cid_raw.trim().parse()?;
                let fut_meta = commodity_future_contract(reference, &cid)
                    .map_err(|e| single_err("contract_id", e.to_string()))?;
                let fut = CommodityFuture {
                    contract_id: cid.clone(),
                    contract_month: cm,
                    contracts: *vol_qty,
                    trade_price: *strike,
                    long: *long,
                    quote_key: dummy_key(cid.as_str(), Tenor::Months(1), Measure::Price)?,
                };
                let fair = fut.fair_price(engine, context)?;
                return Ok((
                    Instrument::new(fut),
                    fut_meta.currency,
                    Some(fair),
                    None,
                    None,
                ));
            }
            let expiry = resolve_commodity_expiry(&idx_id, cm, reference)?;
            let fwd = CommodityForward {
                index: idx_id,
                basis_id: None,
                contract_month: cm,
                expiry_date: expiry,
                payment_date: expiry,
                quantity: Quantity {
                    amount: *vol_qty,
                    unit: meta.unit,
                },
                strike: *strike,
                long: *long,
            };
            let fair = fwd.fair_forward(engine, context)?;
            Ok((Instrument::new(fwd), meta.currency, Some(fair), None, None))
        }

        TradePayloadSpec::AveragePriceSwap {
            index,
            start_date,
            end_date,
            payment_date,
            quantity: vol_qty,
            fixed_price,
            pay_fixed,
        } => {
            let idx_id: IndexId = index.trim().parse()?;
            let meta = commodity_index(reference, &idx_id)
                .map_err(|e| single_err("index", e.to_string()))?;
            let cal = reference.calendar(&meta.pricing_calendar)?;
            let sched = AveragingSchedule::all_business_days(
                *start_date,
                *end_date,
                cal,
                AveragingKind::Arithmetic,
            )?;
            let mut realised = BTreeMap::new();
            for &d in &sched.scheduled_dates {
                if d <= market.as_of_date()
                    && let Some(fx) = engine.fixings().get(&idx_id, d)
                {
                    realised.insert(d, fx.value);
                }
            }
            let aps = AveragePriceSwap {
                index: idx_id,
                averaging_schedule: sched,
                disrupted_dates: Vec::new(),
                realised_fixings: realised,
                payment_date: *payment_date,
                quantity: Quantity {
                    amount: *vol_qty,
                    unit: meta.unit,
                },
                fixed_price: *fixed_price,
                pay_fixed: *pay_fixed,
            };
            let fair = aps.fair_average_price(engine, context)?;
            Ok((Instrument::new(aps), meta.currency, Some(fair), None, None))
        }

        TradePayloadSpec::AveragePriceOption {
            index,
            start_date,
            end_date,
            payment_date,
            quantity: vol_qty,
            strike,
            call,
            volatility,
            past_fixing_count,
            past_running_sum,
            long,
        } => {
            let idx_id: IndexId = index.trim().parse()?;
            let meta = commodity_index(reference, &idx_id)
                .map_err(|e| single_err("index", e.to_string()))?;
            let cal = reference.calendar(&meta.pricing_calendar)?;
            let sched = AveragingSchedule::all_business_days(
                *start_date,
                *end_date,
                cal,
                AveragingKind::Arithmetic,
            )?;
            let val = market.as_of_date();
            let mut obs_dates = Vec::new();
            let mut fut_times = Vec::new();
            for &d in &sched.scheduled_dates {
                if d > val {
                    obs_dates.push(d);
                    fut_times.push(DayCount::Act365F.year_fraction(
                        val,
                        d,
                        DayCountContext::default(),
                    )?);
                }
            }
            if fut_times.is_empty() {
                return Err(single_err(
                    "end_date",
                    "AveragePriceOption requires at least one future observation date",
                ));
            }
            let apo = AveragePriceOption {
                option_type: if *call {
                    OptionType::Call
                } else {
                    OptionType::Put
                },
                strike: *strike,
                past_fixing_count: *past_fixing_count,
                past_running_sum: *past_running_sum,
                future_fixing_times: fut_times,
                quantity: *vol_qty,
                long: *long,
            };
            let curve = commodity_forward_curve(engine, &idx_id)?;
            let (_, sample_fwd) = curve.prompt_for_observation_date(obs_dates[0])?;
            Ok((
                Instrument::new(ApoMarketInstrument {
                    index: idx_id,
                    currency: meta.currency,
                    obs_dates,
                    payment_date: *payment_date,
                    apo,
                    vol: *volatility,
                }),
                meta.currency,
                Some(sample_fwd),
                None,
                None,
            ))
        }

        TradePayloadSpec::CommoditySpreadOption {
            leg1_index,
            leg1_month,
            leg1_vol,
            leg2_index,
            leg2_month,
            leg2_vol,
            expiry_date,
            quantity: vol_qty,
            strike,
            correlation,
            call,
            use_exact_quadrature,
            long,
        } => {
            let idx1: IndexId = leg1_index.trim().parse()?;
            let idx2: IndexId = leg2_index.trim().parse()?;
            let meta1 = commodity_index(reference, &idx1)
                .map_err(|e| single_err("leg1_index", e.to_string()))?;
            let cm1: ContractMonth = leg1_month.trim().parse()?;
            let cm2: ContractMonth = leg2_month.trim().parse()?;
            let exp1 = resolve_commodity_expiry(&idx1, cm1, reference)?;
            let exp2 = resolve_commodity_expiry(&idx2, cm2, reference)?;
            let mat = DayCount::Act365F.year_fraction(
                market.as_of_date(),
                *expiry_date,
                DayCountContext::default(),
            )?;
            let f1 = commodity_forward_curve(engine, &idx1)?.price_for_month(cm1, exp1)?;
            let f2 = commodity_forward_curve(engine, &idx2)?.price_for_month(cm2, exp2)?;
            let cso = CommoditySpreadOption {
                option_type: if *call {
                    OptionType::Call
                } else {
                    OptionType::Put
                },
                strike: *strike,
                maturity: mat,
                correlation: *correlation,
                quantity: Quantity {
                    amount: *vol_qty,
                    unit: meta1.unit,
                },
                long: *long,
            };
            Ok((
                Instrument::new(SpreadOptionMarketInstrument {
                    leg1_index: idx1,
                    leg1_cm: cm1,
                    leg1_exp: exp1,
                    leg1_vol: *leg1_vol,
                    leg2_index: idx2,
                    leg2_cm: cm2,
                    leg2_exp: exp2,
                    leg2_vol: *leg2_vol,
                    currency: meta1.currency,
                    expiry_date: *expiry_date,
                    option: cso,
                    exact_quadrature: *use_exact_quadrature,
                }),
                meta1.currency,
                Some(f1 - f2),
                None,
                None,
            ))
        }

        TradePayloadSpec::CommoditySwing {
            index,
            contract_month,
            maturity_date,
            strike,
            volatility,
            min_daily_quantity,
            max_daily_quantity,
            min_cumulative_quantity,
            max_cumulative_quantity,
            exercise_dates_count,
            long,
        } => {
            let scope = SwingContractScopeSpec {
                min_daily_quantity: *min_daily_quantity,
                max_daily_quantity: *max_daily_quantity,
                min_cumulative_quantity: *min_cumulative_quantity,
                max_cumulative_quantity: *max_cumulative_quantity,
                exercise_dates_count: *exercise_dates_count,
            };
            scope
                .check_decoupled_strip_feasibility()
                .map_err(|e| single_err("commodity_swing", e.to_string()))?;
            let idx_id: IndexId = index.trim().parse()?;
            let meta = commodity_index(reference, &idx_id)
                .map_err(|e| single_err("index", e.to_string()))?;
            let cm: ContractMonth = contract_month.trim().parse()?;
            let fut_exp = resolve_commodity_expiry(&idx_id, cm, reference)?;
            let mat = DayCount::Act365F.year_fraction(
                market.as_of_date(),
                *maturity_date,
                DayCountContext::default(),
            )?;
            let f = commodity_forward_curve(engine, &idx_id)?.price_for_month(cm, fut_exp)?;
            let n = *exercise_dates_count as f64;
            let inst = SwingStripInstrument {
                index: idx_id,
                cm,
                fut_expiry: fut_exp,
                currency: meta.currency,
                maturity_date: *maturity_date,
                maturity_years: mat,
                strike: *strike,
                vol: *volatility,
                base_volume: n * min_daily_quantity,
                swing_volume: n * (max_daily_quantity - min_daily_quantity).max(0.0),
                sign: if *long { 1.0 } else { -1.0 },
            };
            Ok((Instrument::new(inst), meta.currency, Some(f), None, None))
        }

        TradePayloadSpec::QuantoCds {
            credit_id,
            settlement_currency,
            maturity_or_tenor,
            notional_settle_ccy,
            running_coupon,
            recovery_rate,
            fx_jump_on_default,
            protection_buyer,
            trade_date,
        } => {
            let key = parse_credit_curve_key(credit_id).map_err(|m| single_err("credit_id", m))?;
            let settle_ccy = Currency::new(settlement_currency)
                .map_err(|e| single_err("settlement_currency", e.to_string()))?;
            let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
            let mat_date = resolve_cds_maturity(t_date, maturity_or_tenor)
                .map_err(|m| single_err("maturity_or_tenor", m))?;
            let mat_yrs = DayCount::Act365F
                .year_fraction(market.as_of_date(), mat_date, DayCountContext::default())?
                .max(0.25);
            let n_steps = ((mat_yrs * 4.0).round() as usize).max(4);
            let mut pay_times = Vec::with_capacity(n_steps);
            for k in 1..=n_steps {
                pay_times.push(mat_yrs * (k as f64) / (n_steps as f64));
            }
            let quanto = QuantoCds {
                notional_settle_ccy: *notional_settle_ccy,
                running_coupon: *running_coupon,
                lgd: 1.0 - *recovery_rate,
                fx_jump_on_default: *fx_jump_on_default,
                payment_times: pay_times,
                is_protection_buyer: *protection_buyer,
            };
            let surv = survival_curve(engine, &key)?.value(mat_date)?;
            let h_liq = (-surv.ln() / mat_yrs).max(0.0);
            let df = engine.discount(settle_ccy, settle_ccy)?.value(mat_date)?;
            let r_set = -df.ln() / mat_yrs;
            let (par_sp, _) = quanto.price_and_par_spread(h_liq, r_set)?;
            let sign = if *protection_buyer { 1.0 } else { -1.0 };
            let approx_cs01 =
                sign * notional_settle_ccy * mat_yrs * 1e-4 * (1.0 + fx_jump_on_default) * quantity;
            let approx_jtd = sign
                * notional_settle_ccy
                * (1.0 - recovery_rate)
                * (1.0 + fx_jump_on_default)
                * quantity;
            Ok((
                Instrument::new(QuantoCdsMarketInstrument {
                    credit_key: key,
                    settle_ccy,
                    maturity_date: mat_date,
                    maturity_years: mat_yrs,
                    quanto,
                }),
                settle_ccy,
                Some(par_sp),
                None,
                Some((approx_cs01, approx_jtd)),
            ))
        }

        TradePayloadSpec::CrossAssetWorstOf {
            currency,
            notional,
            maturity_date,
            redemption_floor_pct,
            upside_participation,
            strike_ratio,
            legs,
            correlation,
            mc_paths,
            mc_seed,
        } => {
            let ccy = Currency::new(currency).map_err(|e| single_err("currency", e.to_string()))?;
            let mat = DayCount::Act365F.year_fraction(
                market.as_of_date(),
                *maturity_date,
                DayCountContext::default(),
            )?;
            let chol = equicorrelation_cholesky(legs.len(), *correlation)?;
            let note = CrossAssetWorstOfNote {
                notional: *notional,
                redemption_floor_pct: *redemption_floor_pct,
                upside_participation: *upside_participation,
                strike_ratio: *strike_ratio,
                maturity: mat,
                soft_min_temperature: 0.015,
            };
            Ok((
                Instrument::new(CrossAssetWorstOfMarketInstrument {
                    currency: ccy,
                    maturity_date: *maturity_date,
                    note,
                    legs: legs.clone(),
                    chol,
                    mc_paths: mc_paths.unwrap_or(512).max(32),
                    mc_seed: mc_seed.unwrap_or(42),
                }),
                ccy,
                Some(*strike_ratio),
                None,
                None,
            ))
        }

        TradePayloadSpec::CreditIndex {
            family,
            series,
            version,
            currency,
            effective_date,
            maturity_or_tenor,
            notional,
            coupon,
            quoted_index_spread: _,
            constituents,
            protection_buyer,
            settles_accrual,
            pays_at_default_time,
            trade_date,
        } => {
            let ccy = Currency::new(currency).map_err(|e| single_err("currency", e.to_string()))?;
            let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
            let orig_eff = effective_date.unwrap_or(t_date);
            let mat = resolve_cds_maturity(orig_eff, maturity_or_tenor)
                .map_err(|m| single_err("maturity_or_tenor", m))?;
            let eff = orig_eff.max(market.as_of_date());
            let cal: CalendarId = default_calendar_for_currency(ccy).parse()?;
            let sched = ScheduleSpec {
                effective_date: eff,
                termination_date: mat,
                frequency: Frequency::Quarterly,
                roll: RollConvention::EffectiveDay,
                business_day_convention: BusinessDayConvention::Following,
                accrual_calendar: cal.clone(),
                payment_calendar: cal,
                payment_lag: 0,
                fixing_offset: 0,
                generation: GenerationDirection::Backward,
                stub: StubConvention::Short,
            };
            let weight_sum: f64 = constituents.iter().map(|(_, w, _)| *w).sum();
            if weight_sum <= 0.0 {
                return Err(single_err(
                    "constituents",
                    "constituent weights must be positive",
                ));
            }
            let mut parsed_const = Vec::with_capacity(constituents.len());
            let mut total_cs01 = 0.0_f64;
            let mut total_jtd = 0.0_f64;
            let side = if *protection_buyer {
                ProtectionSide::Buyer
            } else {
                ProtectionSide::Seller
            };
            let first_key = parse_credit_curve_key(&constituents[0].0)
                .map_err(|m| single_err("constituents[0]", m))?;
            let qk = parse_shorthand_key(&format!("{}:{mat}", credit_convention_id(&first_key)))
                .map_err(|m| single_err("credit_index", m))?;
            for (cid, raw_w, rec) in constituents {
                let ck =
                    parse_credit_curve_key(cid).map_err(|m| single_err("constituents.id", m))?;
                let norm_w = *raw_w / weight_sum;
                let sub_cds = CreditDefaultSwap {
                    credit: ck.clone(),
                    schedule: sched.clone(),
                    notional: *notional * norm_w,
                    coupon: *coupon,
                    day_count: DayCount::Act360,
                    recovery_rate: *rec,
                    side,
                    settles_accrual: *settles_accrual,
                    pays_at_default_time: *pays_at_default_time,
                    payment_convention: BusinessDayConvention::Following,
                    quote_key: qk.clone(),
                };
                total_cs01 += cs01(&sub_cds, engine, context).unwrap_or(0.0) * quantity;
                total_jtd +=
                    jump_to_default_pnl(&sub_cds, engine, context).unwrap_or(0.0) * quantity;
                parsed_const.push(CdsIndexConstituent {
                    credit: ck,
                    recovery_rate: *rec,
                    weight: norm_w,
                });
            }
            let idx = CdsIndex {
                schedule: sched,
                currency: ccy,
                notional: *notional,
                coupon: *coupon,
                day_count: DayCount::Act360,
                settles_accrual: *settles_accrual,
                pays_at_default_time: *pays_at_default_time,
                payment_convention: BusinessDayConvention::Following,
                side,
                constituents: parsed_const,
                quote_key: qk,
            };
            let dated = DatedCdsIndex::new(family.clone(), *series, *version, eff, idx)?;
            let intrinsic = dated.index.intrinsic_spread(engine, context)?;
            Ok((
                Instrument::new(SeasonedCdsIndexInstrument { index: dated.index }),
                ccy,
                Some(intrinsic),
                None,
                Some((total_cs01, total_jtd)),
            ))
        }

        TradePayloadSpec::CreditAssetSwap {
            credit_id,
            issue_date,
            maturity_date,
            coupon_rate,
            notional,
            recovery_rate,
            bond_clean_price,
            spread,
            float_convention,
            frequency,
            day_count,
            market_value_mode,
        } => {
            let key = parse_credit_curve_key(credit_id).map_err(|m| single_err("credit_id", m))?;
            let ccy = key.currency;
            let conv_id: ConventionId = float_convention.parse()?;
            let conv = reference
                .get::<InstrumentConventionCatalogue>(&conv_id)
                .map_err(|e| single_err("float_convention", e.to_string()))?;
            let cal: CalendarId = default_calendar_for_currency(ccy).parse()?;
            let bond_sched = ScheduleSpec {
                effective_date: *issue_date,
                termination_date: *maturity_date,
                frequency: frequency.unwrap_or(Frequency::SemiAnnual),
                roll: RollConvention::EffectiveDay,
                business_day_convention: BusinessDayConvention::Following,
                accrual_calendar: cal.clone(),
                payment_calendar: cal,
                payment_lag: 0,
                fixing_offset: 0,
                generation: GenerationDirection::Backward,
                stub: StubConvention::Short,
            };
            let float_sched = ScheduleSpec {
                effective_date: *issue_date,
                termination_date: *maturity_date,
                frequency: Frequency::Quarterly,
                roll: RollConvention::EffectiveDay,
                business_day_convention: BusinessDayConvention::ModifiedFollowing,
                accrual_calendar: conv.accrual_calendar.clone(),
                payment_calendar: conv.payment_calendar.clone(),
                payment_lag: 0,
                fixing_offset: 0,
                generation: GenerationDirection::Backward,
                stub: StubConvention::Short,
            };
            let bond = FixedRateBond {
                schedule: bond_sched,
                notional: *notional,
                coupon_rate: *coupon_rate,
                day_count: day_count.unwrap_or(DayCount::ActActIcma),
                currency: ccy,
                settlement: market.as_of_date(),
                redemption: 1.0,
                quote_key: QuoteKey {
                    instrument: InstrumentKey::Security("CREDIT.BOND.ASW".parse()?),
                    measure: Measure::Price,
                    side: Side::Mid,
                },
            };
            let acc = bond.accrued_interest(market.as_of_date(), context)?;
            let risky = RiskyBond {
                bond: bond.clone(),
                credit: key,
                recovery_rate: *recovery_rate,
            };
            let clean_f64 = match bond_clean_price {
                Some(px) => *px,
                None => (risky.value(engine, context)? - acc) * (100.0 / *notional),
            };
            let flt_idx = match &conv.rfr_fixing {
                Some(rfr) => FrnIndex::CompoundedRfr {
                    index: conv.index.clone(),
                    fixing: rfr.clone(),
                },
                None => FrnIndex::Ibor {
                    index: conv.index.clone(),
                    tenor: Tenor::Months(3),
                },
            };
            let asw = BondAssetSwap {
                bond,
                floating_index: flt_idx,
                floating_day_count: conv.floating_day_count,
                floating_schedule: float_sched,
                kind: if *market_value_mode {
                    BondAssetSwapKind::MarketValue
                } else {
                    BondAssetSwapKind::SeasonedParPar
                },
            };
            let zero_val = asw.value(clean_f64, 0.0, engine, context)?;
            let par_spread = if zero_val.spread_annuity.abs() > 1e-12 {
                -zero_val.npv / zero_val.spread_annuity
            } else {
                0.0
            };
            let c01 = if bond_clean_price.is_none() {
                cs01(&risky, engine, context).unwrap_or(0.0) * quantity
            } else {
                0.0
            };
            let jtd = if bond_clean_price.is_none() {
                jump_to_default_pnl(&risky, engine, context).unwrap_or(0.0) * quantity
            } else {
                0.0
            };
            Ok((
                Instrument::new(CreditAssetSwapMarketInstrument {
                    risky_bond: risky,
                    asw,
                    clean_price_override: *bond_clean_price,
                    spread: spread.unwrap_or(par_spread),
                }),
                ccy,
                Some(par_spread),
                Some(acc * quantity),
                Some((c01, jtd)),
            ))
        }

        TradePayloadSpec::ZeroCouponSwap {
            currency,
            tenor_or_maturity,
            effective_date,
            notional,
            fixed_rate,
            day_count,
            pay_fixed,
            trade_date,
        } => {
            let ccy = Currency::new(currency).map_err(|e| single_err("currency", e.to_string()))?;
            let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
            let start = effective_date.unwrap_or(t_date);
            let end = if tenor_or_maturity.len() == 10
                && tenor_or_maturity.as_bytes().get(4) == Some(&b'-')
            {
                tenor_or_maturity.parse::<Date>()?
            } else {
                let ten: Tenor = tenor_or_maturity.parse()?;
                ten.add_to(start)?
            };
            let probe_start = start.max(market.as_of_date());
            let par = if probe_start < end {
                let probe = ZeroCouponSwap {
                    start: probe_start,
                    end,
                    payment: end,
                    notional: *notional,
                    fixed_rate: 0.0,
                    day_count: *day_count,
                    currency: ccy,
                    quote_key: dummy_key("USD.SOFR.OIS", Tenor::Years(5), Measure::ParRate)?,
                };
                probe.par_rate(engine, context)?
            } else {
                0.0
            };
            let swap = ZeroCouponSwap {
                start,
                end,
                payment: end,
                notional: *notional,
                fixed_rate: fixed_rate.unwrap_or(par),
                day_count: *day_count,
                currency: ccy,
                quote_key: dummy_key("USD.SOFR.OIS", Tenor::Years(5), Measure::ParRate)?,
            };
            let sign = if *pay_fixed { -1.0 } else { 1.0 };
            Ok((
                Instrument::new(ScaledZeroCouponSwap { swap, scale: sign }),
                ccy,
                Some(par),
                None,
                None,
            ))
        }

        TradePayloadSpec::BondRepo {
            currency,
            bond_issue_date,
            bond_maturity_date,
            bond_coupon_rate,
            bond_frequency,
            bond_day_count,
            notional,
            start_date,
            end_date,
            repo_rate,
            haircut,
            repo_day_count,
            reverse_repo,
        } => {
            let ccy = Currency::new(currency).map_err(|e| single_err("currency", e.to_string()))?;
            let cal: CalendarId = default_calendar_for_currency(ccy).parse()?;
            let bond = FixedRateBond {
                schedule: ScheduleSpec {
                    effective_date: *bond_issue_date,
                    termination_date: *bond_maturity_date,
                    frequency: *bond_frequency,
                    roll: RollConvention::EffectiveDay,
                    business_day_convention: BusinessDayConvention::Following,
                    accrual_calendar: cal.clone(),
                    payment_calendar: cal,
                    payment_lag: 0,
                    fixing_offset: 0,
                    generation: GenerationDirection::Backward,
                    stub: StubConvention::Short,
                },
                notional: *notional,
                coupon_rate: *bond_coupon_rate,
                day_count: *bond_day_count,
                currency: ccy,
                settlement: *start_date,
                redemption: 1.0,
                quote_key: QuoteKey {
                    instrument: InstrumentKey::Security("BOND.REPO.COLL".parse()?),
                    measure: Measure::Price,
                    side: Side::Mid,
                },
            };
            let disc = engine.discount(ccy, ccy)?;
            let eff_start = (*start_date).max(market.as_of_date());
            let tau = repo_day_count
                .year_fraction(eff_start, *end_date, DayCountContext::default())?
                .max(1e-4);
            let par_repo = (disc.value(eff_start)? / disc.value(*end_date)? - 1.0) / tau;
            let repo = RepoContract {
                bond,
                start_date: *start_date,
                end_date: *end_date,
                repo_rate: repo_rate.unwrap_or(par_repo),
                haircut: *haircut,
                day_count: *repo_day_count,
                reverse_repo: *reverse_repo,
            };
            Ok((Instrument::new(repo), ccy, Some(par_repo), None, None))
        }

        TradePayloadSpec::CmsCapFloor {
            convention,
            tenor,
            cms_swap_tenor,
            notional,
            gearing,
            cap_strike,
            floor_strike,
            frequency,
            day_count,
            replication,
            long,
            trade_date,
        } => {
            let conv_id: ConventionId = convention.parse()?;
            let conv = reference
                .get::<InstrumentConventionCatalogue>(&conv_id)
                .map_err(|e| single_err("convention", e.to_string()))?;
            let ccy = currency_from_index(&conv.index)?;
            let tenor_p: Tenor = tenor.parse()?;
            let cms_t: Tenor = cms_swap_tenor.parse()?;
            let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
            let ois = Ois::from_convention(
                &conv,
                OisTrade {
                    date: t_date,
                    tenor: tenor_p,
                    fixed_rate: 0.0,
                    notional: *notional,
                    currency: ccy,
                    pay_fixed: true,
                },
                reference,
            )?;
            let mut sched = ois.fixed.schedule.clone();
            if let Some(freq) = frequency {
                sched.frequency = *freq;
            }
            let dc = day_count.unwrap_or(ois.fixed.day_count);
            let rep_cfg = replication.unwrap_or_default();
            let swaplet_leg = CmsLeg::from_schedule(
                CmsLegSpec {
                    schedule: sched.clone(),
                    cms_swap_tenor: cms_t,
                    notional: *notional,
                    day_count: dc,
                    currency: ccy,
                    gearing: *gearing,
                    spread: 0.0,
                    payoff: CmsPayoffKind::Swaplet,
                    replication: rep_cfg,
                },
                &conv,
                reference,
            )?;
            let ann = swaplet_leg.annuity(engine, context)?.max(1e-12);
            let par_cms = swaplet_leg.pv(engine, context)? / ann;
            let sign = if *long { 1.0 } else { -1.0 };

            match (cap_strike, floor_strike) {
                (Some(k_cap), Some(k_flr)) => {
                    let cap_leg = CmsLeg::from_schedule(
                        CmsLegSpec {
                            schedule: sched.clone(),
                            cms_swap_tenor: cms_t,
                            notional: *notional,
                            day_count: dc,
                            currency: ccy,
                            gearing: *gearing,
                            spread: 0.0,
                            payoff: CmsPayoffKind::Caplet { strike: *k_cap },
                            replication: rep_cfg,
                        },
                        &conv,
                        reference,
                    )?;
                    let flr_leg = CmsLeg::from_schedule(
                        CmsLegSpec {
                            schedule: sched,
                            cms_swap_tenor: cms_t,
                            notional: *notional,
                            day_count: dc,
                            currency: ccy,
                            gearing: *gearing,
                            spread: 0.0,
                            payoff: CmsPayoffKind::Floorlet { strike: *k_flr },
                            replication: rep_cfg,
                        },
                        &conv,
                        reference,
                    )?;
                    Ok((
                        Instrument::new(CmsCollarInstrument {
                            cap: CmsCapFloor {
                                leg: cap_leg,
                                long: true,
                            },
                            floor: CmsCapFloor {
                                leg: flr_leg,
                                long: true,
                            },
                            sign,
                        }),
                        ccy,
                        Some(par_cms),
                        None,
                        None,
                    ))
                }
                (Some(k_cap), None) => {
                    let cap_leg = CmsLeg::from_schedule(
                        CmsLegSpec {
                            schedule: sched,
                            cms_swap_tenor: cms_t,
                            notional: *notional,
                            day_count: dc,
                            currency: ccy,
                            gearing: *gearing,
                            spread: 0.0,
                            payoff: CmsPayoffKind::Caplet { strike: *k_cap },
                            replication: rep_cfg,
                        },
                        &conv,
                        reference,
                    )?;
                    Ok((
                        Instrument::new(CmsCapFloor {
                            leg: cap_leg,
                            long: *long,
                        }),
                        ccy,
                        Some(par_cms),
                        None,
                        None,
                    ))
                }
                (None, Some(k_flr)) => {
                    let flr_leg = CmsLeg::from_schedule(
                        CmsLegSpec {
                            schedule: sched,
                            cms_swap_tenor: cms_t,
                            notional: *notional,
                            day_count: dc,
                            currency: ccy,
                            gearing: *gearing,
                            spread: 0.0,
                            payoff: CmsPayoffKind::Floorlet { strike: *k_flr },
                            replication: rep_cfg,
                        },
                        &conv,
                        reference,
                    )?;
                    Ok((
                        Instrument::new(CmsCapFloor {
                            leg: flr_leg,
                            long: *long,
                        }),
                        ccy,
                        Some(par_cms),
                        None,
                        None,
                    ))
                }
                (None, None) => Err(single_err(
                    "cms_cap_floor",
                    "requires cap_strike and/or floor_strike",
                )),
            }
        }

        TradePayloadSpec::CmsSpreadOption {
            convention,
            option_tenor,
            cms_tenor_1,
            weight_1,
            cms_tenor_2,
            weight_2,
            notional,
            strike,
            correlation,
            is_cap,
            multi_period,
            use_lognormal_copula,
            vol_1_override,
            vol_2_override,
            replication,
            long,
            trade_date,
        } => {
            if correlation.abs() >= 1.0 {
                return Err(single_err(
                    "correlation",
                    "CmsSpreadOption requires |correlation| < 1",
                ));
            }
            let conv_id: ConventionId = convention.parse()?;
            let conv = reference
                .get::<InstrumentConventionCatalogue>(&conv_id)
                .map_err(|e| single_err("convention", e.to_string()))?;
            let ccy = currency_from_index(&conv.index)?;
            let opt_t: Tenor = option_tenor.parse()?;
            let cms1_t: Tenor = cms_tenor_1.parse()?;
            let cms2_t: Tenor = cms_tenor_2.parse()?;
            let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
            let ois = Ois::from_convention(
                &conv,
                OisTrade {
                    date: t_date,
                    tenor: opt_t,
                    fixed_rate: 0.0,
                    notional: *notional,
                    currency: ccy,
                    pay_fixed: true,
                },
                reference,
            )?;
            let mut sched = ois.fixed.schedule.clone();
            if !*multi_period {
                sched.frequency = Frequency::Annual;
            }
            let rep_cfg = replication.unwrap_or_default();
            let mut leg1 = CmsLeg::from_schedule(
                CmsLegSpec {
                    schedule: sched.clone(),
                    cms_swap_tenor: cms1_t,
                    notional: *notional,
                    day_count: ois.fixed.day_count,
                    currency: ccy,
                    gearing: 1.0,
                    spread: 0.0,
                    payoff: CmsPayoffKind::Swaplet,
                    replication: rep_cfg,
                },
                &conv,
                reference,
            )?;
            let mut leg2 = CmsLeg::from_schedule(
                CmsLegSpec {
                    schedule: sched,
                    cms_swap_tenor: cms2_t,
                    notional: *notional,
                    day_count: ois.fixed.day_count,
                    currency: ccy,
                    gearing: 1.0,
                    spread: 0.0,
                    payoff: CmsPayoffKind::Swaplet,
                    replication: rep_cfg,
                },
                &conv,
                reference,
            )?;
            if !*multi_period
                && !leg1.coupons.is_empty()
                && let (Some(last1), Some(last2)) = (leg1.coupons.pop(), leg2.coupons.pop())
            {
                leg1.coupons = vec![last1];
                leg2.coupons = vec![last2];
            }
            let cube = swaption_cube(engine, &conv_id)?;
            let sample_spread = if let (Some(c1), Some(c2)) =
                (leg1.coupons.last(), leg2.coupons.last())
            {
                let f1 = c1.convexity_adjusted_rate_with_cube(cube.as_ref(), engine, context)?;
                let f2 = c2.convexity_adjusted_rate_with_cube(cube.as_ref(), engine, context)?;
                *weight_1 * f1 - *weight_2 * f2
            } else {
                0.0
            };
            Ok((
                Instrument::new(CmsSpreadOptionMarketInstrument {
                    convention: conv_id,
                    currency: ccy,
                    coupons_1: leg1.coupons,
                    coupons_2: leg2.coupons,
                    weight_1: *weight_1,
                    weight_2: *weight_2,
                    strike: *strike,
                    correlation: *correlation,
                    option_type: if *is_cap {
                        OptionType::Call
                    } else {
                        OptionType::Put
                    },
                    use_lognormal_copula: *use_lognormal_copula,
                    vol_1_override: *vol_1_override,
                    vol_2_override: *vol_2_override,
                    sign: if *long { 1.0 } else { -1.0 },
                }),
                ccy,
                Some(sample_spread),
                None,
                None,
            ))
        }

        TradePayloadSpec::StirFutureOption {
            convention,
            start_tenor,
            length_tenor,
            expiry_date,
            price_strike,
            call,
            contracts,
            point_value,
            convexity_adjustment,
            futures_margined,
            normal_vol_override,
            long,
            trade_date,
        } => {
            let conv_id: ConventionId = convention.parse()?;
            let conv = reference
                .get::<InstrumentConventionCatalogue>(&conv_id)
                .map_err(|e| single_err("convention", e.to_string()))?;
            let s_t: Tenor = start_tenor.parse()?;
            let l_t: Tenor = length_tenor.parse()?;
            let ccy = currency_from_index(&conv.index)?;
            let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
            let term = Term::ExpiryTenor(Box::new(Term::Tenor(s_t)), Box::new(Term::Tenor(l_t)));
            let (start, end, _) = spot_period_dates(&conv, t_date, &term, reference)?;
            let exp_d = expiry_date.unwrap_or(start);
            let kind = match &conv.rfr_fixing {
                Some(rfr) => StirFutureKind::Rfr(rfr.clone()),
                None => StirFutureKind::Ibor,
            };
            let fut = StirFuture {
                index: conv.index.clone(),
                calendar: conv.accrual_calendar.clone(),
                accrual_start: start,
                accrual_end: end,
                day_count: conv.floating_day_count,
                kind,
                convexity_adjustment: *convexity_adjustment,
                quote_key: dummy_key(conv.id.as_str(), l_t, Measure::Price)?,
            };
            let fair_px = fut.price(engine, context)?;
            let _ = caplet_surface(engine, &conv.index);
            let opt = StirFutureOption {
                future: fut,
                expiry_date: exp_d,
                price_strike: *price_strike,
                option_type: if *call {
                    OptionType::Call
                } else {
                    OptionType::Put
                },
                currency: ccy,
                point_value: *point_value,
                margin_style: if *futures_margined {
                    FuturesMarginStyle::FuturesMargined
                } else {
                    FuturesMarginStyle::DiscountedUpfront
                },
                long: *long,
            };
            Ok((
                Instrument::new(StirFutureOptionMarketInstrument {
                    option: opt,
                    contracts: *contracts,
                    normal_vol_override: *normal_vol_override,
                }),
                ccy,
                Some(fair_px),
                None,
                None,
            ))
        }

        TradePayloadSpec::BondFutureOption {
            currency,
            expiry_date,
            delivery_date,
            futures_price,
            price_strike,
            call,
            contracts,
            contract_notional,
            bond_issue_date,
            bond_maturity_date,
            bond_coupon_rate,
            conversion_factor,
            price_volatility,
            is_american,
            tree_steps,
            futures_margined,
            long,
        } => {
            if expiry_date > delivery_date || *expiry_date < market.as_of_date() {
                return Err(single_err(
                    "expiry_date",
                    "BondFutureOption requires valuation <= expiry_date <= delivery_date",
                ));
            }
            let ccy = Currency::new(currency).map_err(|e| single_err("currency", e.to_string()))?;
            let cal: CalendarId = default_calendar_for_currency(ccy).parse()?;
            let bond = FixedRateBond {
                schedule: ScheduleSpec {
                    effective_date: *bond_issue_date,
                    termination_date: *bond_maturity_date,
                    frequency: Frequency::SemiAnnual,
                    roll: RollConvention::EffectiveDay,
                    business_day_convention: BusinessDayConvention::Following,
                    accrual_calendar: cal.clone(),
                    payment_calendar: cal,
                    payment_lag: 0,
                    fixing_offset: 0,
                    generation: GenerationDirection::Backward,
                    stub: StubConvention::Short,
                },
                notional: *contract_notional,
                coupon_rate: *bond_coupon_rate,
                day_count: DayCount::ActActIcma,
                currency: ccy,
                settlement: market.as_of_date(),
                redemption: 1.0,
                quote_key: QuoteKey {
                    instrument: InstrumentKey::Security("BOND.FUT.OPT.CTD".parse()?),
                    measure: Measure::Price,
                    side: Side::Mid,
                },
            };
            let bfut = BondFuture {
                bond,
                conversion_factor: *conversion_factor,
                futures_price: *futures_price,
                delivery_date: *delivery_date,
                notional: *contract_notional,
            };
            let fair_fut = bfut.fair_futures_price(engine, context)?;
            let sign = if *long { 1.0 } else { -1.0 };
            let scale = sign * contracts * (contract_notional / 100.0);
            Ok((
                Instrument::new(BondFutureOptionMarketInstrument {
                    future: bfut,
                    expiry_date: *expiry_date,
                    price_strike: *price_strike,
                    option_type: if *call {
                        OptionType::Call
                    } else {
                        OptionType::Put
                    },
                    price_volatility: *price_volatility,
                    is_american: *is_american,
                    tree_steps: *tree_steps,
                    futures_margined: *futures_margined,
                    scale,
                }),
                ccy,
                Some(fair_fut),
                None,
                None,
            ))
        }

        TradePayloadSpec::FxDeposit {
            currency,
            start_date,
            end_or_tenor,
            notional,
            rate,
            day_count,
            placer,
            trade_date,
        } => {
            let ccy = Currency::new(currency).map_err(|e| single_err("currency", e.to_string()))?;
            let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
            let start = start_date.unwrap_or(t_date);
            let end = if end_or_tenor.len() == 10 && end_or_tenor.as_bytes().get(4) == Some(&b'-') {
                end_or_tenor.parse::<Date>()?
            } else {
                let ten: Tenor = end_or_tenor.parse()?;
                ten.add_to(start)?
            };
            let probe_start = start.max(market.as_of_date());
            let fair = if probe_start < end {
                let probe = FxDeposit {
                    currency: ccy,
                    start: probe_start,
                    end,
                    notional: *notional,
                    rate: 0.0,
                    day_count: *day_count,
                    quote_key: dummy_key("USD.SOFR.OIS", Tenor::Months(3), Measure::ParRate)?,
                };
                probe.fair_rate(engine, context)?
            } else {
                0.0
            };
            let depo = FxDeposit {
                currency: ccy,
                start,
                end,
                notional: *notional,
                rate: rate.unwrap_or(fair),
                day_count: *day_count,
                quote_key: dummy_key("USD.SOFR.OIS", Tenor::Months(3), Measure::ParRate)?,
            };
            let sign = if *placer { 1.0 } else { -1.0 };
            Ok((
                Instrument::new(ScaledPriceable {
                    inner: depo,
                    scale: sign,
                }),
                ccy,
                Some(fair),
                None,
                None,
            ))
        }

        TradePayloadSpec::NonDeliverableSwap {
            pair,
            base_ois_convention,
            fixing_index,
            tenor,
            base_notional,
            fixed_rate,
            floating_spread,
            pay_fixed,
            trade_date,
        } => {
            let parsed_pair = parse_currency_pair(pair).map_err(|m| single_err("pair", m))?;
            let b_id: ConventionId = base_ois_convention.parse()?;
            let b_conv = reference
                .get::<InstrumentConventionCatalogue>(&b_id)
                .map_err(|e| single_err("base_ois_convention", e.to_string()))?;
            let tenor_p: Tenor = tenor.parse()?;
            let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
            let ois = Ois::from_convention(
                &b_conv,
                OisTrade {
                    date: t_date,
                    tenor: tenor_p,
                    fixed_rate: fixed_rate.unwrap_or(0.0),
                    notional: *base_notional,
                    currency: parsed_pair.base,
                    pay_fixed: *pay_fixed,
                },
                reference,
            )?;
            let mut flt_leg = ois.floating;
            flt_leg.spread = *floating_spread;
            flt_leg.fixing.spread_handling = SpreadHandling::FlatCompounding;
            let fix_idx: IndexId = match fixing_index {
                Some(s) if !s.trim().is_empty() => s.trim().parse()?,
                _ => format!("WMR.{}.1600.LDN", parsed_pair.code()).parse()?,
            };
            let qk = dummy_key(b_conv.id.as_str(), tenor_p, Measure::ParRate)?;
            let probe = NonDeliverableSwap {
                fixed: ois.fixed,
                floating: flt_leg,
                pair: parsed_pair,
                fixing_index: fix_idx,
                pay_fixed: *pay_fixed,
                quote_key: qk,
            };
            let par = probe.par_rate(engine, context)?;
            let mut nds = probe;
            if fixed_rate.is_none() {
                nds.fixed.fixed_rate = par;
            }
            Ok((
                Instrument::new(nds),
                parsed_pair.quote,
                Some(par),
                None,
                None,
            ))
        }

        TradePayloadSpec::EquityLinkedNote {
            underlying,
            notional,
            initial_spot,
            expiry_or_tenor,
            fixed_coupon,
            upside_strike_ratio,
            participation,
            upside_cap_return,
            downside_put_strike_ratio,
            volatility_override,
            dividend_yield,
            heston_params,
            cos_terms,
            trade_date,
        } => {
            let idx_id: IndexId = underlying.trim().parse()?;
            let ccy = if let Ok(ix) = equity_index(reference, &idx_id) {
                ix.currency
            } else {
                single_stock(reference, &idx_id)
                    .map_err(|e| single_err("underlying", e.to_string()))?
                    .currency
            };
            let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
            let expiry = if expiry_or_tenor.len() == 10
                && expiry_or_tenor.as_bytes().get(4) == Some(&b'-')
            {
                expiry_or_tenor.parse::<Date>()?
            } else {
                let ten: Tenor = expiry_or_tenor.parse()?;
                ten.add_to(t_date)?
            };
            let mat = DayCount::Act365F
                .year_fraction(market.as_of_date(), expiry, DayCountContext::default())?
                .max(1e-4);
            let spot = equity_spot(engine, &idx_id)?;
            Ok((
                Instrument::new(EquityLinkedNoteMarketInstrument {
                    underlying: idx_id,
                    currency: ccy,
                    expiry_date: expiry,
                    notional: *notional,
                    initial_spot_override: *initial_spot,
                    maturity: mat,
                    fixed_coupon: *fixed_coupon,
                    upside_strike_ratio: *upside_strike_ratio,
                    participation: *participation,
                    upside_cap_return: *upside_cap_return,
                    downside_put_strike_ratio: *downside_put_strike_ratio,
                    volatility_override: *volatility_override,
                    dividend_yield: *dividend_yield,
                    heston_params: *heston_params,
                    cos_terms: *cos_terms,
                }),
                ccy,
                Some(initial_spot.unwrap_or(spot)),
                None,
                None,
            ))
        }

        TradePayloadSpec::EquityAccumulator {
            underlying,
            shares_per_period,
            accumulation_strike,
            knock_out_barrier,
            downside_gearing,
            guaranteed_periods,
            observation_times,
            smoothing_half_width,
            volatility_override,
            dividend_yield,
            heston_params,
            mc_paths,
            mc_seed,
            long,
        } => {
            let idx_id: IndexId = underlying.trim().parse()?;
            let ccy = if let Ok(ix) = equity_index(reference, &idx_id) {
                ix.currency
            } else {
                single_stock(reference, &idx_id)
                    .map_err(|e| single_err("underlying", e.to_string()))?
                    .currency
            };
            let max_t = observation_times.last().copied().unwrap_or(1.0).max(0.05);
            let expiry = market
                .as_of_date()
                .add_days((max_t * 365.0).round() as i32)?;
            let spot = equity_spot(engine, &idx_id)?;
            let acc = EquityAccumulator {
                shares_per_period: *shares_per_period,
                accumulation_strike: *accumulation_strike,
                knock_out_barrier: *knock_out_barrier,
                downside_gearing: *downside_gearing,
                guaranteed_periods: *guaranteed_periods,
                observation_times: observation_times.clone(),
                smoothing_half_width: *smoothing_half_width,
            };
            Ok((
                Instrument::new(EquityAccumulatorMarketInstrument {
                    underlying: idx_id,
                    currency: ccy,
                    expiry_date: expiry,
                    acc,
                    volatility_override: *volatility_override,
                    dividend_yield: *dividend_yield,
                    heston_params: *heston_params,
                    mc_paths: *mc_paths,
                    mc_seed: *mc_seed,
                    sign: if *long { 1.0 } else { -1.0 },
                }),
                ccy,
                Some(spot),
                None,
                None,
            ))
        }

        TradePayloadSpec::EquityBarrierOption {
            underlying,
            call,
            strike,
            multiplier,
            expiry_or_tenor,
            barrier_direction_up,
            barrier_knock_in,
            barrier_level,
            upper_barrier_level,
            rebate,
            discrete_monitoring_count,
            volatility_override,
            dividend_yield,
            heston_params,
            use_mc,
            pde_space_steps,
            pde_time_steps,
            mc_paths,
            mc_seed,
            long,
            trade_date,
        } => {
            let idx_id: IndexId = underlying.trim().parse()?;
            let ccy = if let Ok(ix) = equity_index(reference, &idx_id) {
                ix.currency
            } else {
                single_stock(reference, &idx_id)
                    .map_err(|e| single_err("underlying", e.to_string()))?
                    .currency
            };
            let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
            let expiry = if expiry_or_tenor.len() == 10
                && expiry_or_tenor.as_bytes().get(4) == Some(&b'-')
            {
                expiry_or_tenor.parse::<Date>()?
            } else {
                let ten: Tenor = expiry_or_tenor.parse()?;
                ten.add_to(t_date)?
            };
            let mat = DayCount::Act365F
                .year_fraction(market.as_of_date(), expiry, DayCountContext::default())?
                .max(1e-4);
            let monitoring = match discrete_monitoring_count {
                Some(n) if *n >= 1 => {
                    let mut times = Vec::with_capacity(*n);
                    for k in 1..=*n {
                        times.push(mat * (k as f64) / (*n as f64));
                    }
                    BarrierMonitoring::Discrete { times }
                }
                _ => BarrierMonitoring::Continuous,
            };
            let knock = if *barrier_knock_in {
                BarrierKnock::In
            } else {
                BarrierKnock::Out
            };
            let barrier = match upper_barrier_level {
                Some(hi) if *hi > *barrier_level => BarrierSpec {
                    knock,
                    lower_level: Some(*barrier_level),
                    upper_level: Some(*hi),
                    rebate: *rebate,
                    monitoring,
                },
                _ => BarrierSpec::single(
                    if *barrier_direction_up {
                        BarrierDirection::Up
                    } else {
                        BarrierDirection::Down
                    },
                    knock,
                    *barrier_level,
                    *rebate,
                    monitoring,
                ),
            };
            let opt = EquityBarrierOption {
                option_type: if *call {
                    OptionType::Call
                } else {
                    OptionType::Put
                },
                strike: *strike,
                multiplier: *multiplier,
                maturity: mat,
                barrier,
            };
            let engine_spec =
                if *use_mc || heston_params.is_some() || discrete_monitoring_count.is_some() {
                    EngineSpec::MonteCarlo {
                        paths: (*mc_paths).max(32),
                        seed: *mc_seed,
                        quasi_random: true,
                        antithetic: true,
                        brownian_bridge: false,
                        lsmc_basis: None,
                        smoothing_half_width: Some(0.01 * strike.max(1.0)),
                    }
                } else {
                    EngineSpec::Pde1D {
                        space_steps: (*pde_space_steps).max(40),
                        time_steps: (*pde_time_steps).max(20),
                        std_devs: 5.5,
                        rannacher_steps: 2,
                    }
                };
            let spot = equity_spot(engine, &idx_id)?;
            Ok((
                Instrument::new(EquityBarrierMarketInstrument {
                    underlying: idx_id,
                    currency: ccy,
                    expiry_date: expiry,
                    option: opt,
                    volatility_override: *volatility_override,
                    dividend_yield: *dividend_yield,
                    heston_params: *heston_params,
                    engine_spec,
                    sign: if *long { 1.0 } else { -1.0 },
                }),
                ccy,
                Some(spot),
                None,
                None,
            ))
        }

        TradePayloadSpec::EquityCliquet {
            underlying,
            notional,
            reset_times,
            local_floor,
            local_cap,
            global_floor,
            global_cap,
            base_coupon,
            volatility_override,
            dividend_yield,
            heston_params,
            mc_paths,
            steps_per_period,
            mc_seed,
            long,
        } => {
            if reset_times.is_empty() || local_cap < local_floor {
                return Err(single_err(
                    "equity_cliquet",
                    "requires non-empty reset_times and local_cap >= local_floor",
                ));
            }
            let idx_id: IndexId = underlying.trim().parse()?;
            let ccy = if let Ok(ix) = equity_index(reference, &idx_id) {
                ix.currency
            } else {
                single_stock(reference, &idx_id)
                    .map_err(|e| single_err("underlying", e.to_string()))?
                    .currency
            };
            let max_t = reset_times.last().copied().unwrap_or(1.0).max(0.05);
            let expiry = market
                .as_of_date()
                .add_days((max_t * 365.0).round() as i32)?;
            let spot = equity_spot(engine, &idx_id)?;
            let cliquet = CliquetOption {
                notional: *notional,
                reset_times: reset_times.clone(),
                local_floor: *local_floor,
                local_cap: *local_cap,
                global_floor: *global_floor,
                global_cap: *global_cap,
                base_coupon: *base_coupon,
            };
            Ok((
                Instrument::new(EquityCliquetMarketInstrument {
                    underlying: idx_id,
                    currency: ccy,
                    expiry_date: expiry,
                    cliquet,
                    ref_spot: spot,
                    volatility_override: *volatility_override,
                    dividend_yield: *dividend_yield,
                    heston_params: *heston_params,
                    mc_paths: *mc_paths,
                    steps_per_period: *steps_per_period,
                    mc_seed: *mc_seed,
                    sign: if *long { 1.0 } else { -1.0 },
                }),
                ccy,
                Some(spot),
                None,
                None,
            ))
        }

        TradePayloadSpec::CommodityFutureOption {
            index,
            option_contract_id,
            contract_month,
            strike,
            call,
            contracts,
            lot_size_override,
            volatility,
            is_american,
            use_tree,
            tree_steps,
            long,
        } => {
            let idx_id: IndexId = index.trim().parse()?;
            let meta = commodity_index(reference, &idx_id)
                .map_err(|e| single_err("index", e.to_string()))?;
            let cm: ContractMonth = contract_month.trim().parse()?;
            let fut_exp = resolve_commodity_expiry(&idx_id, cm, reference)?;
            let (opt_exp, lot, ccy) = if let Some(cid_raw) = option_contract_id
                && !cid_raw.trim().is_empty()
                && let Ok(cid) = cid_raw.trim().parse::<ConventionId>()
                && let Ok(opt_c) = commodity_option_contract(reference, &cid)
                && let Ok(fut_c) = commodity_future_contract(reference, &opt_c.underlying_future)
            {
                let oe = opt_c.expiry_date(cm, reference).unwrap_or(fut_exp);
                let l = lot_size_override
                    .unwrap_or_else(|| fut_c.lot_size_in_index_unit(&meta).unwrap_or(1000.0));
                (oe, l, fut_c.currency)
            } else {
                let default_lot = match idx_id.as_str() {
                    "HENRY_HUB" => 10_000.0,
                    "GOLD" => 100.0,
                    _ => 1_000.0,
                };
                (
                    fut_exp.add_days(-3)?.max(market.as_of_date()),
                    lot_size_override.unwrap_or(default_lot),
                    meta.currency,
                )
            };
            let fair_fut =
                commodity_forward_curve(engine, &idx_id)?.price_for_month(cm, fut_exp)?;
            let sign = if *long { 1.0 } else { -1.0 };
            Ok((
                Instrument::new(CommodityFutureOptionMarketInstrument {
                    index: idx_id,
                    currency: ccy,
                    cm,
                    fut_expiry: fut_exp,
                    opt_expiry: opt_exp,
                    option_type: if *call {
                        OptionType::Call
                    } else {
                        OptionType::Put
                    },
                    strike: *strike,
                    volatility: *volatility,
                    is_american: *is_american,
                    use_tree: *use_tree,
                    tree_steps: *tree_steps,
                    scale: sign * contracts * lot,
                }),
                ccy,
                Some(fair_fut),
                None,
                None,
            ))
        }

        TradePayloadSpec::CommodityCollar {
            index,
            contract_month,
            quantity: vol_qty,
            put_strike,
            call_strike,
            sub_put_strike,
            vol_put,
            vol_call,
            vol_sub_put,
            producer_hedge,
        } => {
            let idx_id: IndexId = index.trim().parse()?;
            let meta = commodity_index(reference, &idx_id)
                .map_err(|e| single_err("index", e.to_string()))?;
            let cm: ContractMonth = contract_month.trim().parse()?;
            let fut_exp = resolve_commodity_expiry(&idx_id, cm, reference)?;
            let mat = DayCount::Act365F
                .year_fraction(market.as_of_date(), fut_exp, DayCountContext::default())?
                .max(1e-4);
            let f0 = commodity_forward_curve(engine, &idx_id)?.price_for_month(cm, fut_exp)?;
            let df0 = engine
                .discount(meta.currency, meta.currency)?
                .value(fut_exp)?;
            let solved_call = match call_strike {
                Some(k_c) => *k_c,
                None => ZeroCostCollar::solve_zero_cost_call_strike(
                    *put_strike,
                    f0,
                    *vol_put,
                    *vol_call,
                    mat,
                    df0,
                )
                .map_err(|e| single_err("call_strike", e.to_string()))?,
            };
            let qty_obj = Quantity {
                amount: *vol_qty,
                unit: meta.unit,
            };
            let collar = ZeroCostCollar {
                is_producer_hedge: *producer_hedge,
                put_strike: *put_strike,
                call_strike: solved_call,
                maturity: mat,
                quantity: qty_obj,
            };
            let three_way = match sub_put_strike {
                Some(k_sub) => {
                    if *k_sub <= 0.0 || *k_sub >= *put_strike || solved_call <= *put_strike {
                        return Err(single_err(
                            "sub_put_strike",
                            "requires 0 < sub_put_strike < put_strike < call_strike",
                        ));
                    }
                    Some((
                        ThreeWayProducerHedge {
                            sub_put_strike: *k_sub,
                            put_strike: *put_strike,
                            call_strike: solved_call,
                            maturity: mat,
                            quantity: qty_obj,
                        },
                        vol_sub_put.unwrap_or(*vol_put + 0.03),
                    ))
                }
                None => None,
            };
            Ok((
                Instrument::new(CommodityCollarMarketInstrument {
                    index: idx_id,
                    currency: meta.currency,
                    cm,
                    fut_expiry: fut_exp,
                    collar,
                    three_way,
                    vol_put: *vol_put,
                    vol_call: *vol_call,
                }),
                meta.currency,
                Some(solved_call),
                None,
                None,
            ))
        }

        TradePayloadSpec::CommodityAccumulator {
            index,
            contract_month,
            is_consumer_buy,
            strike,
            knock_out_barrier,
            base_quantity_per_period,
            gearing_ratio,
            fixing_times,
            volatility,
            smoothing_half_width,
            mc_paths,
            mc_seed,
        } => {
            let idx_id: IndexId = index.trim().parse()?;
            let meta = commodity_index(reference, &idx_id)
                .map_err(|e| single_err("index", e.to_string()))?;
            let cm: ContractMonth = contract_month.trim().parse()?;
            let fut_exp = resolve_commodity_expiry(&idx_id, cm, reference)?;
            let mat = DayCount::Act365F
                .year_fraction(market.as_of_date(), fut_exp, DayCountContext::default())?
                .max(1e-4);
            let f0 = commodity_forward_curve(engine, &idx_id)?.price_for_month(cm, fut_exp)?;
            let acc = CommodityAccumulator {
                is_consumer_buy: *is_consumer_buy,
                strike: *strike,
                knock_out_barrier: *knock_out_barrier,
                base_quantity_per_period: *base_quantity_per_period,
                gearing_ratio: *gearing_ratio,
                fixing_times: fixing_times.clone(),
                smoothing: if *smoothing_half_width > 0.0 {
                    Some(SmoothingConfig {
                        half_width: *smoothing_half_width,
                    })
                } else {
                    None
                },
            };
            Ok((
                Instrument::new(CommodityAccumulatorMarketInstrument {
                    index: idx_id,
                    currency: meta.currency,
                    cm,
                    fut_expiry: fut_exp,
                    maturity_years: mat,
                    acc,
                    volatility: *volatility,
                    mc_paths: *mc_paths,
                    mc_seed: *mc_seed,
                }),
                meta.currency,
                Some(f0),
                None,
                None,
            ))
        }

        TradePayloadSpec::QuantoForward {
            underlying,
            fx_pair,
            expiry_or_tenor,
            strike_foreign,
            quanto_multiplier,
            sigma_asset,
            sigma_fx,
            rho_asset_fx,
            dividend_yield,
            long,
            trade_date,
        } => {
            let idx_id: IndexId = underlying.trim().parse()?;
            let parsed_pair = parse_currency_pair(fx_pair).map_err(|m| single_err("fx_pair", m))?;
            let t_date = trade_date.unwrap_or_else(|| market.as_of_date());
            let expiry = if expiry_or_tenor.len() == 10
                && expiry_or_tenor.as_bytes().get(4) == Some(&b'-')
            {
                expiry_or_tenor.parse::<Date>()?
            } else {
                let ten: Tenor = expiry_or_tenor.parse()?;
                ten.add_to(t_date)?
            };
            let mat = DayCount::Act365F
                .year_fraction(market.as_of_date(), expiry, DayCountContext::default())?
                .max(1e-4);
            let spot = equity_spot(engine, &idx_id)?;
            let df_for = engine
                .discount(parsed_pair.base, parsed_pair.base)?
                .value(expiry)?;
            let r_for = -df_for.ln() / mat;
            let probe = QuantoForward {
                strike: 0.0,
                quanto_multiplier: *quanto_multiplier,
                maturity: mat,
                long: *long,
            };
            let fair_qf = probe.fair_quanto_forward(
                spot,
                r_for,
                *dividend_yield,
                *sigma_asset,
                *sigma_fx,
                *rho_asset_fx,
            );
            let qf = QuantoForward {
                strike: strike_foreign.unwrap_or(fair_qf),
                ..probe
            };
            Ok((
                Instrument::new(QuantoForwardMarketInstrument {
                    underlying: idx_id,
                    for_ccy: parsed_pair.base,
                    dom_ccy: parsed_pair.quote,
                    expiry_date: expiry,
                    qf,
                    sigma_asset: *sigma_asset,
                    sigma_fx: *sigma_fx,
                    rho_asset_fx: *rho_asset_fx,
                    dividend_yield: *dividend_yield,
                }),
                parsed_pair.quote,
                Some(fair_qf),
                None,
                None,
            ))
        }

        TradePayloadSpec::ContingentCds {
            credit_id,
            currency,
            notional,
            initial_mtm,
            mtm_normal_vol,
            base_hazard,
            hazard_vol,
            rho_exposure_hazard,
            recovery_rate,
            maturity_years,
            mc_steps,
            mc_paths,
            mc_seed,
            protection_buyer,
        } => {
            let ccy = Currency::new(currency).map_err(|e| single_err("currency", e.to_string()))?;
            let mat_date = market
                .as_of_date()
                .add_days((maturity_years * 365.0).round() as i32)?;
            let parsed_key = match credit_id {
                Some(s) if !s.trim().is_empty() => {
                    Some(parse_credit_curve_key(s).map_err(|m| single_err("credit_id", m))?)
                }
                _ => None,
            };
            let eff_h0 = if let Some(ref k) = parsed_key {
                let surv = survival_curve(engine, k)?.value(mat_date)?;
                (-surv.ln() / maturity_years).max(1e-5)
            } else {
                base_hazard.max(1e-5)
            };
            let df_mat = engine.discount(ccy, ccy)?.value(mat_date)?;
            let r_rf = -df_mat.ln() / maturity_years;
            let ccds = ContingentCds {
                notional: *notional,
                initial_mtm: *initial_mtm,
                mtm_normal_vol: *mtm_normal_vol,
                base_hazard: eff_h0,
                hazard_vol: *hazard_vol,
                rho_exposure_hazard: *rho_exposure_hazard,
                lgd: 1.0 - *recovery_rate,
                risk_free_rate: r_rf,
                maturity: *maturity_years,
            };
            let sign = if *protection_buyer { 1.0 } else { -1.0 };
            let jtd = sign * initial_mtm.max(0.0) * (1.0 - *recovery_rate) * quantity;
            let approx_cs01 = sign
                * (initial_mtm.max(0.0) + 0.4 * notional * mtm_normal_vol * maturity_years.sqrt())
                * (1.0 - *recovery_rate)
                * maturity_years
                * 1e-4
                * quantity;
            Ok((
                Instrument::new(ContingentCdsMarketInstrument {
                    credit_key: parsed_key,
                    currency: ccy,
                    maturity_date: mat_date,
                    ccds,
                    steps: *mc_steps,
                    paths: *mc_paths,
                    seed: *mc_seed,
                    sign,
                }),
                ccy,
                Some(eff_h0 * (1.0 - *recovery_rate)),
                None,
                Some((approx_cs01, jtd)),
            ))
        }

        _ => Err(single_err(
            "payload",
            "unexpected standard TradePayloadSpec routed to specialized resolver",
        )),
    }
}
