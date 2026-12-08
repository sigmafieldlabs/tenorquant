//! Resolution and scalar-generic `Priceable` adapters for the full 42-product `TradePayloadSpec`
//! catalogue (`ADR-0021`, `AP01`–`AP07`).

use std::collections::BTreeMap;

use tenorquant_commodity::{
    AveragePriceOption, AveragePriceSwap, CommodityForward, CommodityFuture, CommoditySpreadOption,
    SwingContractScopeSpec, commodity_forward_curve, commodity_future_contract, commodity_index,
};
use tenorquant_core::{
    BusinessDayConvention, CalendarId, ContractMonth, Currency, Date, DayCount, DayCountContext,
    Diagnostics, Frequency, GenerationDirection, Quantity, Real, RollConvention, ScheduleSpec,
    StubConvention, Tenor,
};
use tenorquant_credit::{
    CdsOptionStrike, CreditDefaultSwap, CreditVolSurface, ProtectionSide, SingleNameCdsOption,
    cds_legal_convention, cs01, entity_credit_fact, jump_to_default_pnl, survival_curve,
};
use tenorquant_data::{
    ConventionId, CurrencyPair, IndexId, InstrumentKey, Measure, QuoteKey, Side, Template, Term,
};
use tenorquant_equity::{
    AmericanStockOption, DividendSwap, EquityReturnKind, EquitySwap, EquitySwapPeriod,
    VarianceSwap, VolatilitySwap, equity_index, equity_spot, listed_option_contract, single_stock,
};
use tenorquant_fx::{CrossCurrencySwap, FxForward, MtmReset, NonDeliverableForward, RfrXcsTrade};
use tenorquant_hybrids::{CrossAssetLegSpec, CrossAssetWorstOfNote, QuantoCds};
use tenorquant_market::{
    Curve, CurveId, Market as EngineMarket, MarketContext, OptionType, VolatilityId,
    VolatilityModel, black_price, fx_forward_curve, fx_settlement_date, fx_spot,
};
use tenorquant_pricing::{
    AveragingKind, AveragingSchedule, Instrument, Priceable, PricingResult, SaCcrCreditQuality,
};
use tenorquant_rates::{
    BasisSwap, BondAssetSwap, BondAssetSwapKind, BondFuture, ClearingProfileCatalogue,
    CpiInterpolation, FixedRateBond, FrnIndex, InflationCapFloorKind, InflationLinkedBond,
    InflationObservation, InstrumentConventionCatalogue, Ois, OisTrade, SpreadHandling, StirFuture,
    StirFutureKind, YearOnYearInflationSwap, YoYCapFloorPeriod, YoYInflationCapFloor,
    ZeroCouponInflationCapFloor, ZeroCouponInflationSwap,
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
}

impl Priceable for AmericanStockTreeOrPde {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<PricingResult<T>> {
        let pv = if self.use_tree {
            self.option.price_tree(market, context, 160)?
        } else {
            self.option.price_pde(market, context, 180, 140)?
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
            .price_mc(&leg_specs, &self.chol, df_dom, 512, 42)?;
        Ok(PricingResult::new(pv))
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

// ---------------------------------------------------------------------------
// Market resolution entry point for all specialized `TradePayloadSpec` variants
// ---------------------------------------------------------------------------

pub(crate) fn resolve_payload(
    trade_id: &str,
    quantity: f64,
    spec: &TradePayloadSpec,
    market: &Market,
    diagnostics: &mut Diagnostics,
) -> Result<ResolvedPayloadTuple> {
    validate_payload_static(spec)?;
    let reference = market.conventions();
    let context = market.engine_context();
    let engine = market.engine_market();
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
            let conv = reference
                .get::<InstrumentConventionCatalogue>(&conv_id)
                .map_err(|e| single_err("convention", e.to_string()))?;
            enforce_convention_verification(
                conv.status,
                "rates convention",
                conv.id.as_str(),
                "trade.convention",
                allow_prov,
                &mut validation,
                diagnostics,
            );
            if !validation.is_empty() {
                return Err(Error::Validation(validation));
            }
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
                let sec_conv = reference
                    .get::<InstrumentConventionCatalogue>(&sec_id)
                    .map_err(|e| single_err("second_convention", e.to_string()))?;
                let ois1 = Ois::from_convention(
                    &conv,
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
                let ois2 = Ois::from_convention(
                    &sec_conv,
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
                let qk = dummy_key(conv.id.as_str(), tenor_parsed, Measure::Spread)?;
                let mut probe = BasisSwap {
                    first: ois1.floating.clone(),
                    second: ois2.floating.clone(),
                    spread_on_first: true,
                    spread: 0.0,
                    quote_key: qk.clone(),
                };
                probe.first.fixing.spread_handling = SpreadHandling::FlatCompounding;
                let par = probe.par_spread(engine, context)?;
                let sp = fixed_or_spread.unwrap_or(par);
                let mut first_leg = ois1.floating;
                first_leg.spread = sp;
                first_leg.fixing.spread_handling = SpreadHandling::FlatCompounding;
                let basis = BasisSwap {
                    first: first_leg,
                    second: ois2.floating,
                    spread_on_first: true,
                    spread: sp,
                    quote_key: qk,
                };
                let sign = if *pay_first { -1.0 } else { 1.0 };
                Ok((
                    Instrument::new(ScaledPriceable {
                        inner: basis,
                        scale: sign,
                    }),
                    ccy,
                    Some(par),
                    None,
                    None,
                ))
            } else {
                // Fixed-vs-float swap: use convention (OIS or IRS fallback onto OIS projection curve)
                let build_swap = |rate: f64| -> tenorquant_market::Result<Ois> {
                    if conv.rfr_fixing.is_some() {
                        Ois::from_convention(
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
                        )
                    } else {
                        let fallback_id: ConventionId = match ccy.code().as_str() {
                            "EUR" => "EUR.ESTR.OIS",
                            "GBP" => "GBP.SONIA.OIS",
                            "JPY" => "JPY.TONA.OIS",
                            _ => "USD.SOFR.OIS",
                        }
                        .parse()?;
                        let fb = reference.get::<InstrumentConventionCatalogue>(&fallback_id)?;
                        Ois::from_convention(
                            &fb,
                            OisTrade {
                                date: t_date,
                                tenor: tenor_parsed,
                                fixed_rate: rate,
                                notional: *notional,
                                currency: ccy,
                                pay_fixed: *pay_first,
                            },
                            reference,
                        )
                    }
                };
                let probe = build_swap(fixed_or_spread.unwrap_or(0.0))?;
                let par = probe.par_rate(engine, context)?;
                let swap = match fixed_or_spread {
                    Some(_) => probe,
                    None => build_swap(par)?,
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
                }),
                ccy,
                Some(*strike_ratio),
                None,
                None,
            ))
        }

        _ => Err(single_err(
            "payload",
            "unexpected standard TradePayloadSpec routed to specialized resolver",
        )),
    }
}
