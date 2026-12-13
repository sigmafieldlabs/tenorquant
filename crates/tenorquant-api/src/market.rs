//! Convention-driven `Market` calibration, topological staging, and lazy `OnceLock` AD lifting.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};

use tenorquant_commodity::{
    CommodityForwardCurveBuilder, CommodityForwardQuote, CommodityFutureCatalogue,
    MonthlySeasonalityProfile, commodity_forward_curve, commodity_index,
};
use tenorquant_core::{
    BusinessDayConvention, CalendarId, ContractMonth, Currency, Date, DayCount, DayCountContext,
    Diagnostics, Dual, Dual2, Extrapolation, Frequency, GenerationDirection, Real, ResidualScalar,
    ScheduleSpec, StubConvention, Tenor, VariableId,
};
use tenorquant_credit::{
    CreditCurveKey, ProtectionSide, StandardCds, StandardCdsConvention, SurvivalCurveBuilder,
    cds_legal_convention, entity_credit_fact, survival_curve,
};
use tenorquant_data::{
    AsOf, CalendarEntry, ConventionId, CurrencyPair, IndexId, MarketSnapshot, QuoteKey,
    ReferenceData, SnapshotBuilder,
};
use tenorquant_equity::{
    DiscreteDividend, DividendYieldCurveBuilder, EquitySpotBuilder, EquitySpotQuote,
    EquitySsviSurfaceBuilder, IndexForward, ListedIndexOption, equity_forward_price, equity_index,
    equity_spot as engine_equity_spot, equity_vol_surface, listed_option_contract,
    parse_contract_month_code, single_stock,
};
use tenorquant_fx::{
    CrossCurrencySwap, FxOptionConventionCatalogue, FxSmileObservable, FxSmileSurfaceBuilder,
    FxSpotQuote, RfrXcsTrade, fx_vol_surface, fx_vol_surface_by_id,
};
use tenorquant_market::{
    CalibrationInstrument, ChainSolveResult, Curve, CurveId, CurveSpec, CurveValueKind,
    FxSpotBuilder, InterpolationMethod, Market as EngineMarket, MarketBuilder, MarketContext,
    MarketObjectBuilder, MarketObjectId, NodeCurve, NodeCurveBuilder, SabrParameters,
    SolverAlgorithm, SolverDiagnostics, SolverOptions, SolverProgram, SolverStage, VolatilityId,
    VolatilityModel, fx_forward_curve, fx_settlement_calendar, fx_settlement_date, fx_spot,
    solve_chain,
};
use tenorquant_rates::{
    CapFloor, CapFloorKind, CapletObservation, CapletSurfaceBuilder, CapletSurfaceSpec,
    ClearingProfileCatalogue, CpiCurveBuilder, CpiInterpolation, FORECAST_ROUTING_ID,
    FixedVsIborSwap, ForecastRouting, ForecastRoutingKind, InflationObservation,
    InstrumentConvention, InstrumentConventionCatalogue, Ois, OisTrade, RateCurveBuilder,
    RateCurveSpec, ReferenceMonth, SpreadHandling, Swaption, SwaptionAtmCubeBuilder,
    SwaptionAtmCubeSpec, SwaptionSettlement, SwaptionStrike, SwaptionTrade,
    ZeroCouponInflationSwap, caplet_surface, forecast_curve, forward_rate as engine_forward_rate,
    swaption_cube,
};

use crate::conventions::{
    credit_convention_id, enforce_convention_verification, parse_credit_curve_key,
    parse_currency_pair, resolve_cds_maturity, standard_reference_data,
};
use crate::quotes::{Quotes, format_shorthand_key, parse_shorthand_key};
use crate::registration::currency_from_index;
use crate::reports::{
    ChartSeries, Report, ReportChart, ReportTable, fmt_bps, fmt_num, fmt_pct, fmt_residual_bps,
};
use crate::{Error, Result, ValidationReport};

/// Per-stage convergence and conditioning summary exposed on a calibrated [`Market`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct StageSummary {
    /// Topological stage name (`"rates"`, `"fx"`, `"credit_xcs"`).
    pub name: String,
    /// Solver diagnostics for this stage.
    pub diagnostics: SolverDiagnostics,
    /// Number of calibrated variables in this stage.
    pub variable_count: usize,
    /// Maximum absolute instrument residual at convergence.
    pub max_abs_residual: f64,
}

#[derive(Clone)]
struct CollateralCurveBuilder {
    spec: CurveSpec,
    cashflow_currency: Currency,
    collateral_currency: Currency,
    initial_values: Vec<f64>,
    variables: Vec<VariableId>,
}

impl CollateralCurveBuilder {
    fn new(
        spec: CurveSpec,
        cashflow_currency: Currency,
        collateral_currency: Currency,
        initial_values: Vec<f64>,
    ) -> tenorquant_market::Result<Self> {
        let variables = spec
            .nodes
            .iter()
            .skip(1)
            .map(|date| VariableId::new(format!("{}|{date}", spec.id)))
            .collect::<tenorquant_core::Result<Vec<_>>>()?;
        Ok(Self {
            spec,
            cashflow_currency,
            collateral_currency,
            initial_values,
            variables,
        })
    }
}

impl<T: Real> MarketObjectBuilder<T> for CollateralCurveBuilder {
    fn variables(&self) -> &[VariableId] {
        &self.variables
    }

    fn initial_values(&self) -> &[f64] {
        &self.initial_values
    }

    fn build(
        &self,
        parameters: &[T],
        market: &mut MarketBuilder<T>,
        _context: &MarketContext,
    ) -> tenorquant_market::Result<()> {
        let mut values = Vec::with_capacity(parameters.len() + 1);
        values.push(T::from_f64(1.0));
        values.extend_from_slice(parameters);
        let curve = NodeCurve::new(self.spec.clone(), values)?;
        let replacement = std::mem::take(market);
        *market = replacement
            .with_curve(self.spec.id.clone(), Arc::new(curve))?
            .with_discount_route(
                self.cashflow_currency,
                self.collateral_currency,
                self.spec.id.clone(),
            );
        Ok(())
    }
}

/// Pillar input value convention for [`MarketStageSpec::DirectRateCurve`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum DirectRateInputKind {
    /// Zero-rate pillars (`ZERO:<CURVE_ID>:<PILLAR>`).
    #[default]
    ZeroRate,
    /// Raw discount-factor pillars (`DF:<CURVE_ID>:<PILLAR>`).
    DiscountFactor,
}

/// Zero-rate compounding convention for [`MarketStageSpec::DirectRateCurve`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ZeroCompoundingKind {
    /// Continuously compounded (`DF = exp(-r * t)`).
    #[default]
    Continuous,
    /// Annually compounded (`DF = (1 + r)^(-t)`).
    Annual,
    /// Semi-annually compounded (`DF = (1 + r/2)^(-2*t)`).
    SemiAnnual,
    /// Simply compounded (`DF = 1 / (1 + r * t)`).
    Simple,
}

/// Pillar input value convention for [`MarketStageSpec::DirectCreditCurve`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum DirectCreditInputKind {
    /// Average continuously compounded hazard-rate pillars (`HAZARD:<CREDIT_ID>:<PILLAR>`).
    #[default]
    HazardRate,
    /// Direct survival-probability pillars (`SURV:<CREDIT_ID>:<PILLAR>`).
    SurvivalProbability,
}

struct DirectRateCurveBuilder {
    base: NodeCurveBuilder,
    curve_id: CurveId,
    route_indices: Vec<IndexId>,
}

impl DirectRateCurveBuilder {
    fn new(
        spec: CurveSpec,
        route_indices: Vec<IndexId>,
        initial_values: Vec<f64>,
    ) -> tenorquant_market::Result<Self> {
        let curve_id = spec.id.clone();
        let base = NodeCurveBuilder::new(spec, initial_values)?;
        Ok(Self {
            base,
            curve_id,
            route_indices,
        })
    }
}

impl<T: Real> MarketObjectBuilder<T> for DirectRateCurveBuilder {
    fn variables(&self) -> &[VariableId] {
        <NodeCurveBuilder as MarketObjectBuilder<T>>::variables(&self.base)
    }

    fn initial_values(&self) -> &[f64] {
        <NodeCurveBuilder as MarketObjectBuilder<T>>::initial_values(&self.base)
    }

    fn build(
        &self,
        parameters: &[T],
        market: &mut MarketBuilder<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<()> {
        <NodeCurveBuilder as MarketObjectBuilder<T>>::build(
            &self.base, parameters, market, context,
        )?;
        if !self.route_indices.is_empty() {
            let route_id = MarketObjectId::new(FORECAST_ROUTING_ID)?;
            market.update_object::<ForecastRoutingKind>(
                route_id,
                ForecastRouting::new,
                |routing| {
                    for idx in &self.route_indices {
                        routing.insert(idx.clone(), self.curve_id.clone());
                    }
                },
            );
        }
        Ok(())
    }
}

/// Direct pillar observable for pre-bootstrapped zero-rate or discount-factor curves.
#[derive(Debug, Clone)]
pub struct DirectRatePillarInstrument {
    /// Target curve identifier.
    pub curve_id: CurveId,
    /// Pillar date.
    pub node_date: Date,
    /// Year fraction from valuation date under the curve day count.
    pub year_fraction: f64,
    /// Input pillar quantity (`ZeroRate` or `DiscountFactor`).
    pub input_kind: DirectRateInputKind,
    /// Zero-rate compounding convention.
    pub compounding: ZeroCompoundingKind,
    /// Canonical quote key (`ZERO:<ID>:<PILLAR>` or `DF:<ID>:<PILLAR>`).
    pub quote_key: QuoteKey,
}

impl<T: Real> CalibrationInstrument<T> for DirectRatePillarInstrument {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(
        &self,
        market: &EngineMarket<T>,
        _context: &MarketContext,
    ) -> tenorquant_market::Result<T> {
        let df = market.curve(&self.curve_id)?.value(self.node_date)?;
        match self.input_kind {
            DirectRateInputKind::DiscountFactor => Ok(df),
            DirectRateInputKind::ZeroRate => match self.compounding {
                ZeroCompoundingKind::Continuous => {
                    Ok(-(df.ln()?) / T::from_f64(self.year_fraction))
                }
                ZeroCompoundingKind::Annual => {
                    Ok(df.powf(-1.0 / self.year_fraction)? - T::from_f64(1.0))
                }
                ZeroCompoundingKind::SemiAnnual => {
                    Ok((df.powf(-0.5 / self.year_fraction)? - T::from_f64(1.0)) * T::from_f64(2.0))
                }
                ZeroCompoundingKind::Simple => Ok(
                    (T::from_f64(1.0) / df - T::from_f64(1.0)) / T::from_f64(self.year_fraction)
                ),
            },
        }
    }
}

/// Direct pillar observable for pre-bootstrapped credit hazard-rate or survival curves.
#[derive(Debug, Clone)]
pub struct DirectCreditPillarInstrument {
    /// Target survival curve identifier.
    pub curve_id: CurveId,
    /// Pillar date.
    pub node_date: Date,
    /// Year fraction from valuation date.
    pub year_fraction: f64,
    /// Input pillar quantity (`HazardRate` or `SurvivalProbability`).
    pub input_kind: DirectCreditInputKind,
    /// Canonical quote key (`HAZARD:<CREDIT_ID>:<PILLAR>` or `SURV:<CREDIT_ID>:<PILLAR>`).
    pub quote_key: QuoteKey,
}

impl<T: Real> CalibrationInstrument<T> for DirectCreditPillarInstrument {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(
        &self,
        market: &EngineMarket<T>,
        _context: &MarketContext,
    ) -> tenorquant_market::Result<T> {
        let surv = market.curve(&self.curve_id)?.value(self.node_date)?;
        match self.input_kind {
            DirectCreditInputKind::SurvivalProbability => Ok(surv),
            DirectCreditInputKind::HazardRate => {
                Ok(-(surv.ln()?) / T::from_f64(self.year_fraction))
            }
        }
    }
}

/// Benchmark IBOR swap calibration instrument optionally discounting on an explicit named curve.
#[derive(Debug, Clone)]
pub struct BenchmarkIborSwap {
    /// Underlying fixed-vs-IBOR swap.
    pub swap: FixedVsIborSwap,
    /// Optional explicit discount curve ID override.
    pub discount_curve_override: Option<CurveId>,
}

impl<T: Real> CalibrationInstrument<T> for BenchmarkIborSwap {
    fn key(&self) -> &QuoteKey {
        <FixedVsIborSwap as CalibrationInstrument<T>>::key(&self.swap)
    }

    fn value(
        &self,
        market: &EngineMarket<T>,
        context: &MarketContext,
    ) -> tenorquant_market::Result<T> {
        if let Some(disc_id) = &self.discount_curve_override {
            let ccy = self.swap.fixed.currency;
            let _ = market.curve(disc_id)?;
            let routed = market
                .to_builder()
                .with_discount_route(ccy, ccy, disc_id.clone())
                .build()?;
            self.swap.par_rate(&routed, context)
        } else {
            self.swap.par_rate(market, context)
        }
    }
}

/// Strike-space FX implied volatility observable for [`MarketStageSpec::FxStrikeVolSurface`].
#[derive(Debug, Clone)]
pub struct FxStrikeVolObservable {
    /// Surface identifier.
    pub surface_id: VolatilityId,
    /// Currency pair.
    pub pair: CurrencyPair,
    /// Option expiry date.
    pub expiry: Date,
    /// Option delivery date.
    pub delivery: Date,
    /// Option strike.
    pub strike: f64,
    /// Canonical quote key (`FXSTRIKE:<PAIR>:<EXPIRY>:<STRIKE>`).
    pub quote_key: QuoteKey,
}

impl<T: Real> CalibrationInstrument<T> for FxStrikeVolObservable {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(
        &self,
        market: &EngineMarket<T>,
        _context: &MarketContext,
    ) -> tenorquant_market::Result<T> {
        let forward = fx_forward_curve(market, &self.pair)?.value(self.delivery)?;
        let surface = fx_vol_surface_by_id(market, &self.surface_id)?;
        surface.volatility(self.expiry, forward, T::from_f64(self.strike))
    }
}

/// Validated rate-curve calibration stage recipe and benchmark instruments.
#[derive(Clone)]
pub struct ValidatedRateCurve {
    /// Rate curve specification and index metadata.
    pub spec: RateCurveSpec,
    /// Initial solver node guesses.
    pub initial_values: Vec<f64>,
    /// Benchmark OIS calibration instruments.
    pub instruments: Vec<Ois>,
}

/// Validated IBOR / term-rate projection curve stage recipe.
#[derive(Clone)]
pub struct ValidatedIborCurve {
    /// Rate curve specification and index metadata.
    pub spec: RateCurveSpec,
    /// Initial solver node guesses.
    pub initial_values: Vec<f64>,
    /// Benchmark fixed-vs-IBOR swap calibration instruments.
    pub instruments: Vec<BenchmarkIborSwap>,
}

/// Validated direct pre-bootstrapped zero-rate or discount-factor curve stage recipe.
#[derive(Clone)]
pub struct ValidatedDirectRateCurve {
    /// Curve specification.
    pub spec: CurveSpec,
    /// Indices routed to this curve in `ForecastRouting`.
    pub route_indices: Vec<IndexId>,
    /// Initial solver node guesses.
    pub initial_values: Vec<f64>,
    /// Direct pillar observables.
    pub instruments: Vec<DirectRatePillarInstrument>,
}

/// Validated direct pre-bootstrapped credit hazard/survival curve stage recipe.
#[derive(Clone)]
pub struct ValidatedDirectCreditCurve {
    /// Survival probability curve specification.
    pub spec: CurveSpec,
    /// Canonical four-part credit curve key.
    pub key: CreditCurveKey,
    /// Recovery rate metadata.
    pub recovery_rate: f64,
    /// Initial survival node guesses.
    pub initial_values: Vec<f64>,
    /// Direct pillar observables.
    pub instruments: Vec<DirectCreditPillarInstrument>,
}

/// Validated strike-grid FX SABR volatility surface stage recipe.
#[derive(Clone)]
pub struct ValidatedFxStrikeVolSurface {
    /// Surface identifier in the calibrated market.
    pub id: VolatilityId,
    /// Quoted currency pair.
    pub pair: CurrencyPair,
    /// Surface valuation date.
    pub valuation_date: Date,
    /// Time-to-expiry day-count convention.
    pub day_count: DayCount,
    /// Paired `(expiry_date, delivery_date)` pillars.
    pub expiry_deliveries: Vec<(Date, Date)>,
    /// Initial per-slice SABR parameters.
    pub initial_sabr: Vec<SabrParameters<f64>>,
    /// Strike-vol calibration observables.
    pub instruments: Vec<FxStrikeVolObservable>,
}

/// Validated FX spot calibration entry.
#[derive(Clone)]
pub struct ValidatedFxSpot {
    /// Quoted currency pair.
    pub pair: CurrencyPair,
    /// Initial FX spot guess.
    pub initial: f64,
    /// FX spot calibration instrument.
    pub instrument: FxSpotQuote,
}

/// Validated cross-currency basis collateral curve stage recipe.
#[derive(Clone)]
pub struct ValidatedXcsCurve {
    /// Collateral discount curve specification.
    pub spec: CurveSpec,
    /// Cashflow currency discounted by this curve.
    pub cashflow_currency: Currency,
    /// CSA collateral currency.
    pub collateral_currency: Currency,
    /// Initial solver node guesses.
    pub initial_values: Vec<f64>,
    /// Benchmark cross-currency basis swap instruments.
    pub instruments: Vec<CrossCurrencySwap>,
}

/// Validated credit survival curve stage recipe.
#[derive(Clone)]
pub struct ValidatedCdsCurve {
    /// Survival probability curve specification.
    pub spec: CurveSpec,
    /// Canonical four-part credit curve key.
    pub key: CreditCurveKey,
    /// Initial survival node guesses.
    pub initial_values: Vec<f64>,
    /// Benchmark standard CDS instruments.
    pub instruments: Vec<StandardCds>,
}

/// Validated ATM swaption volatility cube stage recipe.
#[derive(Clone)]
pub struct ValidatedSwaptionCube {
    /// Swaption ATM cube specification.
    pub spec: SwaptionAtmCubeSpec,
    /// Initial volatility guesses.
    pub initial_values: Vec<f64>,
    /// Benchmark European swaption instruments.
    pub instruments: Vec<Swaption>,
}

/// Validated caplet volatility surface stage recipe.
#[derive(Clone)]
pub struct ValidatedCapletSurface {
    /// Caplet volatility surface specification.
    pub spec: CapletSurfaceSpec,
    /// Initial caplet volatility guesses.
    pub initial_values: Vec<f64>,
    /// Benchmark cap/floor calibration instruments.
    pub instruments: Vec<CapFloor>,
}

/// Validated FX SABR smile volatility surface stage recipe.
#[derive(Clone)]
pub struct ValidatedFxVolSurface {
    /// Surface identifier in the calibrated market.
    pub id: VolatilityId,
    /// Quoted currency pair.
    pub pair: CurrencyPair,
    /// Surface valuation date.
    pub valuation_date: Date,
    /// Time-to-expiry day-count convention.
    pub day_count: DayCount,
    /// Paired `(expiry_date, delivery_date)` pillars.
    pub expiry_deliveries: Vec<(Date, Date)>,
    /// Initial per-slice SABR parameters.
    pub initial_sabr: Vec<SabrParameters<f64>>,
    /// Smile calibration observables (ATM, risk-reversals, butterflies).
    pub instruments: Vec<FxSmileObservable>,
}

/// Validated equity index or single-stock spot calibration entry.
#[derive(Clone)]
pub struct ValidatedEquitySpot {
    /// Equity underlying identifier.
    pub index: IndexId,
    /// Initial spot level.
    pub initial: f64,
    /// Equity spot calibration instrument.
    pub instrument: EquitySpotQuote,
}

/// Validated equity implied dividend/repo yield curve stage recipe.
#[derive(Clone)]
pub struct ValidatedEquityDivCurve {
    /// Equity underlying identifier.
    pub index: IndexId,
    /// Dividend yield curve specification.
    pub spec: CurveSpec,
    /// Initial dividend yield guesses.
    pub initial_values: Vec<f64>,
    /// Known discrete cash dividends prior to proportional/continuous tail.
    pub discrete_dividends: Vec<DiscreteDividend>,
    /// Benchmark equity index forward instruments.
    pub instruments: Vec<IndexForward>,
}

/// Validated equity SSVI implied volatility surface stage recipe.
#[derive(Clone)]
pub struct ValidatedEquityVolSurface {
    /// Surface identifier in the calibrated market.
    pub id: VolatilityId,
    /// Listed option contract convention identifier.
    pub contract_id: ConventionId,
    /// Underlying equity index or stock identifier.
    pub underlying: IndexId,
    /// Surface valuation date.
    pub valuation_date: Date,
    /// Time-to-expiry day-count convention.
    pub day_count: DayCount,
    /// Initial `(expiry_date, theta, rho, phi)` SSVI slice seeds.
    pub initial_slices: Vec<(Date, f64, f64, f64)>,
    /// Listed index option calibration instruments.
    pub instruments: Vec<ListedIndexOption>,
}

/// Validated commodity seasonal forward curve stage recipe.
#[derive(Clone)]
pub struct ValidatedCommodityForwardCurve {
    /// Commodity index identifier.
    pub index: IndexId,
    /// Contract month pillars `(month, expiry_date, initial_price)`.
    pub pillars: Vec<(ContractMonth, Date, f64)>,
    /// Monthly seasonality profile.
    pub seasonality: MonthlySeasonalityProfile,
    /// Benchmark commodity forward/future instruments.
    pub instruments: Vec<CommodityForwardQuote>,
}

/// Validated inflation CPI forward index curve stage recipe.
#[derive(Clone)]
pub struct ValidatedCpiCurve {
    /// CPI curve identifier.
    pub id: CurveId,
    /// Curve valuation date.
    pub valuation_date: Date,
    /// Historical base `(reference_month, cpi_level)` anchor.
    pub base_anchor: (ReferenceMonth, f64),
    /// Calibrated forward reference months.
    pub months: Vec<ReferenceMonth>,
    /// Initial forward CPI node guesses.
    pub initial_values: Vec<f64>,
    /// Optional 12-month multiplicative seasonality weights.
    pub seasonality: Option<[f64; 12]>,
    /// Benchmark zero-coupon inflation swap instruments.
    pub instruments: Vec<ZeroCouponInflationSwap>,
}

/// Validated topological calibration recipe backing a calibrated [`Market`].
#[derive(Clone)]
pub struct MarketRecipe {
    /// Root-finding solver algorithm.
    pub algorithm: SolverAlgorithm,
    /// Solver tolerances and iteration limits.
    pub options: SolverOptions,
    /// Rate discount/projection curves calibrated in this market.
    pub rate_curves: Vec<ValidatedRateCurve>,
    /// Direct pre-bootstrapped zero-rate or discount-factor curves calibrated in stage 1.
    pub direct_rate_curves: Vec<ValidatedDirectRateCurve>,
    /// Multi-curve IBOR / term-rate projection curves calibrated after OIS discount curves.
    pub ibor_curves: Vec<ValidatedIborCurve>,
    /// FX spot rates calibrated in this market.
    pub fx_spots: Vec<ValidatedFxSpot>,
    /// Cross-currency collateral discount curves calibrated in this market.
    pub xcs_curves: Vec<ValidatedXcsCurve>,
    /// Credit survival curves calibrated in this market.
    pub cds_curves: Vec<ValidatedCdsCurve>,
    /// Direct pre-bootstrapped credit hazard/survival curves calibrated in this market.
    pub direct_credit_curves: Vec<ValidatedDirectCreditCurve>,
    /// Swaption ATM volatility cubes calibrated in this market.
    pub swaption_cubes: Vec<ValidatedSwaptionCube>,
    /// Caplet volatility surfaces calibrated in this market.
    pub caplet_surfaces: Vec<ValidatedCapletSurface>,
    /// FX SABR smile surfaces calibrated in this market.
    pub fx_vol_surfaces: Vec<ValidatedFxVolSurface>,
    /// FX strike-grid SABR surfaces calibrated in this market.
    pub fx_strike_vol_surfaces: Vec<ValidatedFxStrikeVolSurface>,
    /// Equity spot levels calibrated in this market.
    pub equity_spots: Vec<ValidatedEquitySpot>,
    /// Equity implied dividend/repo curves calibrated in this market.
    pub equity_div_curves: Vec<ValidatedEquityDivCurve>,
    /// Equity SSVI volatility surfaces calibrated in this market.
    pub equity_vol_surfaces: Vec<ValidatedEquityVolSurface>,
    /// Commodity seasonal forward curves calibrated in this market.
    pub commodity_forward_curves: Vec<ValidatedCommodityForwardCurve>,
    /// Inflation CPI forward curves calibrated in this market.
    pub cpi_curves: Vec<ValidatedCpiCurve>,
}

impl MarketRecipe {
    pub(crate) fn instantiate_stages<T: ResidualScalar>(
        &self,
        full_snapshot: &MarketSnapshot,
        warm_parameters: Option<&[Vec<f64>]>,
    ) -> tenorquant_market::Result<Vec<SolverStage<T>>> {
        let mut stages = Vec::new();
        let mut stage_idx = 0_usize;

        if !self.rate_curves.is_empty() || !self.direct_rate_curves.is_empty() {
            let mut builders: Vec<Arc<dyn MarketObjectBuilder<T>>> = Vec::new();
            let mut instruments: Vec<Arc<dyn CalibrationInstrument<T>>> = Vec::new();
            for rc in &self.rate_curves {
                builders.push(Arc::new(RateCurveBuilder::new(
                    rc.spec.clone(),
                    rc.initial_values.clone(),
                )?));
                for ois in &rc.instruments {
                    instruments.push(Arc::new(ois.clone()));
                }
            }
            for drc in &self.direct_rate_curves {
                builders.push(Arc::new(DirectRateCurveBuilder::new(
                    drc.spec.clone(),
                    drc.route_indices.clone(),
                    drc.initial_values.clone(),
                )?));
                for inst in &drc.instruments {
                    instruments.push(Arc::new(inst.clone()));
                }
            }
            let mut program = SolverProgram::new(builders, instruments)?
                .with_options(self.algorithm, self.options);
            if let Some(warm) = warm_parameters.and_then(|all| all.get(stage_idx)) {
                program = program.warm_start(warm)?;
            }
            let snap = stage_snapshot(full_snapshot, &program.required_quotes())?;
            stages.push(SolverStage::new("rates", program, snap));
            stage_idx += 1;
        }

        if !self.ibor_curves.is_empty() {
            let mut builders: Vec<Arc<dyn MarketObjectBuilder<T>>> = Vec::new();
            let mut instruments: Vec<Arc<dyn CalibrationInstrument<T>>> = Vec::new();
            for ic in &self.ibor_curves {
                builders.push(Arc::new(RateCurveBuilder::new(
                    ic.spec.clone(),
                    ic.initial_values.clone(),
                )?));
                for swap in &ic.instruments {
                    instruments.push(Arc::new(swap.clone()));
                }
            }
            let mut program = SolverProgram::new(builders, instruments)?
                .with_options(self.algorithm, self.options);
            if let Some(warm) = warm_parameters.and_then(|all| all.get(stage_idx)) {
                program = program.warm_start(warm)?;
            }
            let snap = stage_snapshot(full_snapshot, &program.required_quotes())?;
            stages.push(SolverStage::new("ibor_rates", program, snap));
            stage_idx += 1;
        }

        if !self.fx_spots.is_empty() {
            let mut builders: Vec<Arc<dyn MarketObjectBuilder<T>>> = Vec::new();
            let mut instruments: Vec<Arc<dyn CalibrationInstrument<T>>> = Vec::new();
            for fx in &self.fx_spots {
                builders.push(Arc::new(FxSpotBuilder::new(fx.pair, fx.initial)?));
                instruments.push(Arc::new(fx.instrument.clone()));
            }
            let mut program = SolverProgram::new(builders, instruments)?
                .with_options(self.algorithm, self.options);
            if let Some(warm) = warm_parameters.and_then(|all| all.get(stage_idx)) {
                program = program.warm_start(warm)?;
            }
            let snap = stage_snapshot(full_snapshot, &program.required_quotes())?;
            stages.push(SolverStage::new("fx", program, snap));
            stage_idx += 1;
        }

        if !self.xcs_curves.is_empty()
            || !self.cds_curves.is_empty()
            || !self.direct_credit_curves.is_empty()
        {
            let mut builders: Vec<Arc<dyn MarketObjectBuilder<T>>> = Vec::new();
            let mut instruments: Vec<Arc<dyn CalibrationInstrument<T>>> = Vec::new();
            for xcs in &self.xcs_curves {
                builders.push(Arc::new(CollateralCurveBuilder::new(
                    xcs.spec.clone(),
                    xcs.cashflow_currency,
                    xcs.collateral_currency,
                    xcs.initial_values.clone(),
                )?));
                for inst in &xcs.instruments {
                    instruments.push(Arc::new(inst.clone()));
                }
            }
            for cds in &self.cds_curves {
                builders.push(Arc::new(SurvivalCurveBuilder::new(
                    cds.spec.clone(),
                    cds.key.clone(),
                    cds.initial_values.clone(),
                )?));
                for inst in &cds.instruments {
                    instruments.push(Arc::new(inst.clone()));
                }
            }
            for dcc in &self.direct_credit_curves {
                builders.push(Arc::new(SurvivalCurveBuilder::new(
                    dcc.spec.clone(),
                    dcc.key.clone(),
                    dcc.initial_values.clone(),
                )?));
                for inst in &dcc.instruments {
                    instruments.push(Arc::new(inst.clone()));
                }
            }
            let mut program = SolverProgram::new(builders, instruments)?
                .with_options(self.algorithm, self.options);
            if let Some(warm) = warm_parameters.and_then(|all| all.get(stage_idx)) {
                program = program.warm_start(warm)?;
            }
            let snap = stage_snapshot(full_snapshot, &program.required_quotes())?;
            stages.push(SolverStage::new("credit_xcs", program, snap));
            stage_idx += 1;
        }

        if !self.swaption_cubes.is_empty() || !self.caplet_surfaces.is_empty() {
            let mut builders: Vec<Arc<dyn MarketObjectBuilder<T>>> = Vec::new();
            let mut instruments: Vec<Arc<dyn CalibrationInstrument<T>>> = Vec::new();
            for sc in &self.swaption_cubes {
                builders.push(Arc::new(SwaptionAtmCubeBuilder::new(
                    sc.spec.clone(),
                    sc.initial_values.clone(),
                )?));
                for inst in &sc.instruments {
                    instruments.push(Arc::new(inst.clone()));
                }
            }
            for cs in &self.caplet_surfaces {
                builders.push(Arc::new(CapletSurfaceBuilder::new(
                    cs.spec.clone(),
                    cs.initial_values.clone(),
                )?));
                for inst in &cs.instruments {
                    instruments.push(Arc::new(inst.clone()));
                }
            }
            let mut program = SolverProgram::new(builders, instruments)?
                .with_options(self.algorithm, self.options);
            if let Some(warm) = warm_parameters.and_then(|all| all.get(stage_idx)) {
                program = program.warm_start(warm)?;
            }
            let snap = stage_snapshot(full_snapshot, &program.required_quotes())?;
            stages.push(SolverStage::new("rates_vol", program, snap));
            stage_idx += 1;
        }

        if !self.fx_vol_surfaces.is_empty() || !self.fx_strike_vol_surfaces.is_empty() {
            let mut builders: Vec<Arc<dyn MarketObjectBuilder<T>>> = Vec::new();
            let mut instruments: Vec<Arc<dyn CalibrationInstrument<T>>> = Vec::new();
            for fv in &self.fx_vol_surfaces {
                builders.push(Arc::new(FxSmileSurfaceBuilder::new(
                    fv.id.clone(),
                    fv.pair,
                    fv.valuation_date,
                    fv.day_count,
                    fv.expiry_deliveries.clone(),
                    &fv.initial_sabr,
                )?));
                for inst in &fv.instruments {
                    instruments.push(Arc::new(inst.clone()));
                }
            }
            for fsv in &self.fx_strike_vol_surfaces {
                builders.push(Arc::new(FxSmileSurfaceBuilder::new(
                    fsv.id.clone(),
                    fsv.pair,
                    fsv.valuation_date,
                    fsv.day_count,
                    fsv.expiry_deliveries.clone(),
                    &fsv.initial_sabr,
                )?));
                for inst in &fsv.instruments {
                    instruments.push(Arc::new(inst.clone()));
                }
            }
            let mut program = SolverProgram::new(builders, instruments)?
                .with_options(self.algorithm, self.options);
            if let Some(warm) = warm_parameters.and_then(|all| all.get(stage_idx)) {
                program = program.warm_start(warm)?;
            }
            let snap = stage_snapshot(full_snapshot, &program.required_quotes())?;
            stages.push(SolverStage::new("fx_vol", program, snap));
            stage_idx += 1;
        }

        if !self.equity_spots.is_empty() {
            let mut builders: Vec<Arc<dyn MarketObjectBuilder<T>>> = Vec::new();
            let mut instruments: Vec<Arc<dyn CalibrationInstrument<T>>> = Vec::new();
            for eq in &self.equity_spots {
                builders.push(Arc::new(EquitySpotBuilder::new(
                    eq.index.clone(),
                    eq.initial,
                )?));
                instruments.push(Arc::new(eq.instrument.clone()));
            }
            let mut program = SolverProgram::new(builders, instruments)?
                .with_options(self.algorithm, self.options);
            if let Some(warm) = warm_parameters.and_then(|all| all.get(stage_idx)) {
                program = program.warm_start(warm)?;
            }
            let snap = stage_snapshot(full_snapshot, &program.required_quotes())?;
            stages.push(SolverStage::new("equity_spot", program, snap));
            stage_idx += 1;
        }

        if !self.equity_div_curves.is_empty() {
            let mut builders: Vec<Arc<dyn MarketObjectBuilder<T>>> = Vec::new();
            let mut instruments: Vec<Arc<dyn CalibrationInstrument<T>>> = Vec::new();
            for dc in &self.equity_div_curves {
                builders.push(Arc::new(DividendYieldCurveBuilder::new(
                    dc.index.clone(),
                    dc.spec.clone(),
                    dc.initial_values.clone(),
                    dc.discrete_dividends.clone(),
                )?));
                for inst in &dc.instruments {
                    instruments.push(Arc::new(inst.clone()));
                }
            }
            let mut program = SolverProgram::new(builders, instruments)?
                .with_options(self.algorithm, self.options);
            if let Some(warm) = warm_parameters.and_then(|all| all.get(stage_idx)) {
                program = program.warm_start(warm)?;
            }
            let snap = stage_snapshot(full_snapshot, &program.required_quotes())?;
            stages.push(SolverStage::new("equity_dividends", program, snap));
            stage_idx += 1;
        }

        if !self.equity_vol_surfaces.is_empty() {
            let mut builders: Vec<Arc<dyn MarketObjectBuilder<T>>> = Vec::new();
            let mut instruments: Vec<Arc<dyn CalibrationInstrument<T>>> = Vec::new();
            for ev in &self.equity_vol_surfaces {
                builders.push(Arc::new(EquitySsviSurfaceBuilder::new(
                    ev.id.clone(),
                    ev.contract_id.clone(),
                    ev.underlying.clone(),
                    ev.valuation_date,
                    ev.day_count,
                    &ev.initial_slices,
                )?));
                for inst in &ev.instruments {
                    instruments.push(Arc::new(inst.clone()));
                }
            }
            let mut program = SolverProgram::new(builders, instruments)?
                .with_options(self.algorithm, self.options);
            if let Some(warm) = warm_parameters.and_then(|all| all.get(stage_idx)) {
                program = program.warm_start(warm)?;
            }
            let snap = stage_snapshot(full_snapshot, &program.required_quotes())?;
            stages.push(SolverStage::new("equity_vol", program, snap));
            stage_idx += 1;
        }

        if !self.commodity_forward_curves.is_empty() {
            let mut builders: Vec<Arc<dyn MarketObjectBuilder<T>>> = Vec::new();
            let mut instruments: Vec<Arc<dyn CalibrationInstrument<T>>> = Vec::new();
            for cm in &self.commodity_forward_curves {
                builders.push(Arc::new(CommodityForwardCurveBuilder::new(
                    cm.index.clone(),
                    cm.pillars.clone(),
                    cm.seasonality,
                )?));
                for inst in &cm.instruments {
                    instruments.push(Arc::new(inst.clone()));
                }
            }
            let mut program = SolverProgram::new(builders, instruments)?
                .with_options(self.algorithm, self.options);
            if let Some(warm) = warm_parameters.and_then(|all| all.get(stage_idx)) {
                program = program.warm_start(warm)?;
            }
            let snap = stage_snapshot(full_snapshot, &program.required_quotes())?;
            stages.push(SolverStage::new("commodity_forwards", program, snap));
            stage_idx += 1;
        }

        if !self.cpi_curves.is_empty() {
            let mut builders: Vec<Arc<dyn MarketObjectBuilder<T>>> = Vec::new();
            let mut instruments: Vec<Arc<dyn CalibrationInstrument<T>>> = Vec::new();
            for cpi in &self.cpi_curves {
                builders.push(Arc::new(
                    CpiCurveBuilder::new(
                        cpi.id.clone(),
                        cpi.valuation_date,
                        cpi.months.clone(),
                        cpi.initial_values.clone(),
                        cpi.seasonality,
                    )?
                    .with_base_anchor(
                        cpi.base_anchor.0,
                        cpi.base_anchor.1,
                        Extrapolation::Flat,
                    )?,
                ));
                for inst in &cpi.instruments {
                    instruments.push(Arc::new(inst.clone()));
                }
            }
            let mut program = SolverProgram::new(builders, instruments)?
                .with_options(self.algorithm, self.options);
            if let Some(warm) = warm_parameters.and_then(|all| all.get(stage_idx)) {
                program = program.warm_start(warm)?;
            }
            let snap = stage_snapshot(full_snapshot, &program.required_quotes())?;
            stages.push(SolverStage::new("inflation_cpi", program, snap));
        }

        Ok(stages)
    }

    pub(crate) fn build_scalar_market(
        &self,
        stage_parameters: &[Vec<f64>],
        fixings: tenorquant_data::FixingStore,
        context: &MarketContext,
    ) -> tenorquant_market::Result<EngineMarket<f64>> {
        let mut builder = MarketBuilder::<f64>::new().with_fixings(fixings);
        let mut stage_idx = 0_usize;

        if !self.rate_curves.is_empty() || !self.direct_rate_curves.is_empty() {
            let params = stage_parameters.get(stage_idx).ok_or_else(|| {
                tenorquant_market::Error::InvalidSpecification(
                    "missing rate stage parameters".into(),
                )
            })?;
            let mut offset = 0_usize;
            for rc in &self.rate_curves {
                let obj = RateCurveBuilder::new(rc.spec.clone(), rc.initial_values.clone())?;
                let len = MarketObjectBuilder::<f64>::variables(&obj).len();
                let slice = params.get(offset..offset + len).ok_or_else(|| {
                    tenorquant_market::Error::InvalidSpecification(
                        "rate parameter slice out of bounds".into(),
                    )
                })?;
                obj.build(slice, &mut builder, context)?;
                offset += len;
            }
            for drc in &self.direct_rate_curves {
                let obj = DirectRateCurveBuilder::new(
                    drc.spec.clone(),
                    drc.route_indices.clone(),
                    drc.initial_values.clone(),
                )?;
                let len = MarketObjectBuilder::<f64>::variables(&obj).len();
                let slice = params.get(offset..offset + len).ok_or_else(|| {
                    tenorquant_market::Error::InvalidSpecification(
                        "direct rate parameter slice out of bounds".into(),
                    )
                })?;
                obj.build(slice, &mut builder, context)?;
                offset += len;
            }
            stage_idx += 1;
        }

        if !self.ibor_curves.is_empty() {
            let params = stage_parameters.get(stage_idx).ok_or_else(|| {
                tenorquant_market::Error::InvalidSpecification(
                    "missing ibor_rates stage parameters".into(),
                )
            })?;
            let mut offset = 0_usize;
            for ic in &self.ibor_curves {
                let obj = RateCurveBuilder::new(ic.spec.clone(), ic.initial_values.clone())?;
                let len = MarketObjectBuilder::<f64>::variables(&obj).len();
                let slice = params.get(offset..offset + len).ok_or_else(|| {
                    tenorquant_market::Error::InvalidSpecification(
                        "IBOR curve parameter slice out of bounds".into(),
                    )
                })?;
                obj.build(slice, &mut builder, context)?;
                offset += len;
            }
            stage_idx += 1;
        }

        if !self.fx_spots.is_empty() {
            let params = stage_parameters.get(stage_idx).ok_or_else(|| {
                tenorquant_market::Error::InvalidSpecification("missing FX stage parameters".into())
            })?;
            let mut offset = 0_usize;
            for fx in &self.fx_spots {
                let obj = FxSpotBuilder::new(fx.pair, fx.initial)?;
                let len = MarketObjectBuilder::<f64>::variables(&obj).len();
                let slice = params.get(offset..offset + len).ok_or_else(|| {
                    tenorquant_market::Error::InvalidSpecification(
                        "FX parameter slice out of bounds".into(),
                    )
                })?;
                obj.build(slice, &mut builder, context)?;
                offset += len;
            }
            stage_idx += 1;
        }

        if !self.xcs_curves.is_empty()
            || !self.cds_curves.is_empty()
            || !self.direct_credit_curves.is_empty()
        {
            let params = stage_parameters.get(stage_idx).ok_or_else(|| {
                tenorquant_market::Error::InvalidSpecification(
                    "missing dependent stage parameters".into(),
                )
            })?;
            let mut offset = 0_usize;
            for xcs in &self.xcs_curves {
                let obj = CollateralCurveBuilder::new(
                    xcs.spec.clone(),
                    xcs.cashflow_currency,
                    xcs.collateral_currency,
                    xcs.initial_values.clone(),
                )?;
                let len = MarketObjectBuilder::<f64>::variables(&obj).len();
                let slice = params.get(offset..offset + len).ok_or_else(|| {
                    tenorquant_market::Error::InvalidSpecification(
                        "XCS parameter slice out of bounds".into(),
                    )
                })?;
                obj.build(slice, &mut builder, context)?;
                offset += len;
            }
            for cds in &self.cds_curves {
                let obj = SurvivalCurveBuilder::new(
                    cds.spec.clone(),
                    cds.key.clone(),
                    cds.initial_values.clone(),
                )?;
                let len = MarketObjectBuilder::<f64>::variables(&obj).len();
                let slice = params.get(offset..offset + len).ok_or_else(|| {
                    tenorquant_market::Error::InvalidSpecification(
                        "CDS parameter slice out of bounds".into(),
                    )
                })?;
                obj.build(slice, &mut builder, context)?;
                offset += len;
            }
            for dcc in &self.direct_credit_curves {
                let obj = SurvivalCurveBuilder::new(
                    dcc.spec.clone(),
                    dcc.key.clone(),
                    dcc.initial_values.clone(),
                )?;
                let len = MarketObjectBuilder::<f64>::variables(&obj).len();
                let slice = params.get(offset..offset + len).ok_or_else(|| {
                    tenorquant_market::Error::InvalidSpecification(
                        "direct credit parameter slice out of bounds".into(),
                    )
                })?;
                obj.build(slice, &mut builder, context)?;
                offset += len;
            }
            stage_idx += 1;
        }

        if !self.swaption_cubes.is_empty() || !self.caplet_surfaces.is_empty() {
            let params = stage_parameters.get(stage_idx).ok_or_else(|| {
                tenorquant_market::Error::InvalidSpecification(
                    "missing rates_vol stage parameters".into(),
                )
            })?;
            let mut offset = 0_usize;
            for sc in &self.swaption_cubes {
                let obj = SwaptionAtmCubeBuilder::new(sc.spec.clone(), sc.initial_values.clone())?;
                let len = MarketObjectBuilder::<f64>::variables(&obj).len();
                let slice = params.get(offset..offset + len).ok_or_else(|| {
                    tenorquant_market::Error::InvalidSpecification(
                        "swaption cube parameter slice out of bounds".into(),
                    )
                })?;
                obj.build(slice, &mut builder, context)?;
                offset += len;
            }
            for cs in &self.caplet_surfaces {
                let obj = CapletSurfaceBuilder::new(cs.spec.clone(), cs.initial_values.clone())?;
                let len = MarketObjectBuilder::<f64>::variables(&obj).len();
                let slice = params.get(offset..offset + len).ok_or_else(|| {
                    tenorquant_market::Error::InvalidSpecification(
                        "caplet surface parameter slice out of bounds".into(),
                    )
                })?;
                obj.build(slice, &mut builder, context)?;
                offset += len;
            }
            stage_idx += 1;
        }

        if !self.fx_vol_surfaces.is_empty() || !self.fx_strike_vol_surfaces.is_empty() {
            let params = stage_parameters.get(stage_idx).ok_or_else(|| {
                tenorquant_market::Error::InvalidSpecification(
                    "missing fx_vol stage parameters".into(),
                )
            })?;
            let mut offset = 0_usize;
            for fv in &self.fx_vol_surfaces {
                let obj = FxSmileSurfaceBuilder::new(
                    fv.id.clone(),
                    fv.pair,
                    fv.valuation_date,
                    fv.day_count,
                    fv.expiry_deliveries.clone(),
                    &fv.initial_sabr,
                )?;
                let len = MarketObjectBuilder::<f64>::variables(&obj).len();
                let slice = params.get(offset..offset + len).ok_or_else(|| {
                    tenorquant_market::Error::InvalidSpecification(
                        "FX vol surface parameter slice out of bounds".into(),
                    )
                })?;
                obj.build(slice, &mut builder, context)?;
                offset += len;
            }
            for fsv in &self.fx_strike_vol_surfaces {
                let obj = FxSmileSurfaceBuilder::new(
                    fsv.id.clone(),
                    fsv.pair,
                    fsv.valuation_date,
                    fsv.day_count,
                    fsv.expiry_deliveries.clone(),
                    &fsv.initial_sabr,
                )?;
                let len = MarketObjectBuilder::<f64>::variables(&obj).len();
                let slice = params.get(offset..offset + len).ok_or_else(|| {
                    tenorquant_market::Error::InvalidSpecification(
                        "FX strike vol surface parameter slice out of bounds".into(),
                    )
                })?;
                obj.build(slice, &mut builder, context)?;
                offset += len;
            }
            stage_idx += 1;
        }

        if !self.equity_spots.is_empty() {
            let params = stage_parameters.get(stage_idx).ok_or_else(|| {
                tenorquant_market::Error::InvalidSpecification(
                    "missing equity_spot stage parameters".into(),
                )
            })?;
            let mut offset = 0_usize;
            for eq in &self.equity_spots {
                let obj = EquitySpotBuilder::new(eq.index.clone(), eq.initial)?;
                let len = MarketObjectBuilder::<f64>::variables(&obj).len();
                let slice = params.get(offset..offset + len).ok_or_else(|| {
                    tenorquant_market::Error::InvalidSpecification(
                        "equity spot parameter slice out of bounds".into(),
                    )
                })?;
                obj.build(slice, &mut builder, context)?;
                offset += len;
            }
            stage_idx += 1;
        }

        if !self.equity_div_curves.is_empty() {
            let params = stage_parameters.get(stage_idx).ok_or_else(|| {
                tenorquant_market::Error::InvalidSpecification(
                    "missing equity_dividends stage parameters".into(),
                )
            })?;
            let mut offset = 0_usize;
            for dc in &self.equity_div_curves {
                let obj = DividendYieldCurveBuilder::new(
                    dc.index.clone(),
                    dc.spec.clone(),
                    dc.initial_values.clone(),
                    dc.discrete_dividends.clone(),
                )?;
                let len = MarketObjectBuilder::<f64>::variables(&obj).len();
                let slice = params.get(offset..offset + len).ok_or_else(|| {
                    tenorquant_market::Error::InvalidSpecification(
                        "equity dividend curve parameter slice out of bounds".into(),
                    )
                })?;
                obj.build(slice, &mut builder, context)?;
                offset += len;
            }
            stage_idx += 1;
        }

        if !self.equity_vol_surfaces.is_empty() {
            let params = stage_parameters.get(stage_idx).ok_or_else(|| {
                tenorquant_market::Error::InvalidSpecification(
                    "missing equity_vol stage parameters".into(),
                )
            })?;
            let mut offset = 0_usize;
            for ev in &self.equity_vol_surfaces {
                let obj = EquitySsviSurfaceBuilder::new(
                    ev.id.clone(),
                    ev.contract_id.clone(),
                    ev.underlying.clone(),
                    ev.valuation_date,
                    ev.day_count,
                    &ev.initial_slices,
                )?;
                let len = MarketObjectBuilder::<f64>::variables(&obj).len();
                let slice = params.get(offset..offset + len).ok_or_else(|| {
                    tenorquant_market::Error::InvalidSpecification(
                        "equity vol surface parameter slice out of bounds".into(),
                    )
                })?;
                obj.build(slice, &mut builder, context)?;
                offset += len;
            }
            stage_idx += 1;
        }

        if !self.commodity_forward_curves.is_empty() {
            let params = stage_parameters.get(stage_idx).ok_or_else(|| {
                tenorquant_market::Error::InvalidSpecification(
                    "missing commodity_forwards stage parameters".into(),
                )
            })?;
            let mut offset = 0_usize;
            for cm in &self.commodity_forward_curves {
                let obj = CommodityForwardCurveBuilder::new(
                    cm.index.clone(),
                    cm.pillars.clone(),
                    cm.seasonality,
                )?;
                let len = MarketObjectBuilder::<f64>::variables(&obj).len();
                let slice = params.get(offset..offset + len).ok_or_else(|| {
                    tenorquant_market::Error::InvalidSpecification(
                        "commodity forward curve parameter slice out of bounds".into(),
                    )
                })?;
                obj.build(slice, &mut builder, context)?;
                offset += len;
            }
            stage_idx += 1;
        }

        if !self.cpi_curves.is_empty() {
            let params = stage_parameters.get(stage_idx).ok_or_else(|| {
                tenorquant_market::Error::InvalidSpecification(
                    "missing inflation_cpi stage parameters".into(),
                )
            })?;
            let mut offset = 0_usize;
            for cpi in &self.cpi_curves {
                let obj = CpiCurveBuilder::new(
                    cpi.id.clone(),
                    cpi.valuation_date,
                    cpi.months.clone(),
                    cpi.initial_values.clone(),
                    cpi.seasonality,
                )?
                .with_base_anchor(
                    cpi.base_anchor.0,
                    cpi.base_anchor.1,
                    Extrapolation::Flat,
                )?;
                let len = MarketObjectBuilder::<f64>::variables(&obj).len();
                let slice = params.get(offset..offset + len).ok_or_else(|| {
                    tenorquant_market::Error::InvalidSpecification(
                        "CPI curve parameter slice out of bounds".into(),
                    )
                })?;
                obj.build(slice, &mut builder, context)?;
                offset += len;
            }
        }

        builder.build()
    }
}

fn stage_snapshot(
    full: &MarketSnapshot,
    required: &BTreeSet<QuoteKey>,
) -> tenorquant_market::Result<MarketSnapshot> {
    let mut builder = SnapshotBuilder::new(AsOf {
        date: full.as_of().date,
        close: full.as_of().close.clone(),
    });
    for key in required {
        let quote = full.quote(key).ok_or_else(|| {
            tenorquant_market::Error::MissingData(format!("quote {}", format_shorthand_key(key)))
        })?;
        builder = builder.with_canonical_quote(key.clone(), quote.clone())?;
    }
    for (index, date, fixing) in full.fixings().publications() {
        builder = builder.with_fixing(index, date, fixing)?;
    }
    Ok(builder.build(full.reference_data_version())?)
}

struct MarketInner {
    quotes: Quotes,
    context: MarketContext,
    allow_provisional: bool,
    recipe: MarketRecipe,
    stage_parameters: Vec<Vec<f64>>,
    market_f64: EngineMarket<f64>,
    dual_chain: ChainSolveResult<Dual>,
    dual2_chain: OnceLock<ChainSolveResult<Dual2>>,
    stages: Vec<StageSummary>,
    diagnostics: Diagnostics,
    fx_pairs: Vec<CurrencyPair>,
}

/// Immutable convention-calibrated market handle with lazy `OnceLock` AD lifting.
///
/// Pure valuation, par-rate solving, cashflows, and theta evaluate on `Market<f64>`, first-order
/// quote sensitivities use the analytical `Dual` Jacobian chain, and second-order quote Hessians
/// (`gamma`, `explain` with `second_order = true`) lazily warm-start and cache the `Dual2` chain on
/// first request without exposing AD scalar types in front-door signatures.
#[derive(Clone)]
pub struct Market {
    inner: Arc<MarketInner>,
}

impl Market {
    /// Begins configuring a convention-driven calibration over `quotes`.
    pub fn calibrate(quotes: &Quotes) -> MarketCalibrator {
        MarketCalibrator::new(quotes.clone())
    }

    /// Calibrates a [`Market`] from a versioned [`MarketSpec`] (`ADR-0021`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] if `schema_version != 1` or stage calibration fails.
    pub fn calibrate_spec(quotes: &Quotes, spec: &MarketSpec) -> Result<Self> {
        spec.calibrate(quotes)
    }

    /// Parses a versioned [`MarketSpec`] JSON payload and calibrates a [`Market`] (`ADR-0021`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] if JSON parsing, schema version, or calibration fails.
    pub fn calibrate_from_json(quotes: &Quotes, spec_json: &str) -> Result<Self> {
        let spec = MarketSpec::from_json(spec_json)?;
        Self::calibrate_spec(quotes, &spec)
    }

    /// Valuation/close date of this calibrated market.
    pub fn as_of_date(&self) -> Date {
        self.inner.context.valuation
    }

    /// Underlying [`Quotes`] container used to calibrate this market.
    pub fn quotes(&self) -> &Quotes {
        &self.inner.quotes
    }

    /// Immutable reference-data catalogue (including derived FX joint calendars) used by this market.
    pub fn conventions(&self) -> &ReferenceData {
        &self.inner.context.reference_data
    }

    /// Whether provisional conventions were explicitly admitted on this market.
    pub fn allow_provisional(&self) -> bool {
        self.inner.allow_provisional
    }

    /// Calculation diagnostics and convention warnings raised during calibration.
    pub fn diagnostics(&self) -> &Diagnostics {
        &self.inner.diagnostics
    }

    /// Per-stage solver diagnostics and residual summaries in topological solve order.
    pub fn stage_summaries(&self) -> &[StageSummary] {
        &self.inner.stages
    }

    /// Underlying Tier 2 scalar `Market<f64>`.
    pub fn engine_market(&self) -> &EngineMarket<f64> {
        &self.inner.market_f64
    }

    /// Underlying Tier 2 [`MarketContext`].
    pub fn engine_context(&self) -> &MarketContext {
        &self.inner.context
    }

    pub(crate) fn fx_pairs(&self) -> &[CurrencyPair] {
        &self.inner.fx_pairs
    }

    /// Validated topological calibration recipe and benchmark instruments backing this market.
    pub fn recipe(&self) -> &MarketRecipe {
        &self.inner.recipe
    }

    pub(crate) fn dual_chain(&self) -> &ChainSolveResult<Dual> {
        &self.inner.dual_chain
    }

    pub(crate) fn dual_stages(&self) -> Result<Vec<SolverStage<Dual>>> {
        Ok(self.inner.recipe.instantiate_stages::<Dual>(
            self.inner.quotes.snapshot(),
            Some(&self.inner.stage_parameters),
        )?)
    }

    pub(crate) fn dual2_stages(&self) -> Result<Vec<SolverStage<Dual2>>> {
        Ok(self.inner.recipe.instantiate_stages::<Dual2>(
            self.inner.quotes.snapshot(),
            Some(&self.inner.stage_parameters),
        )?)
    }

    /// Lazily lifts and caches the warm-started second-order `Dual2` Hessian chain.
    pub(crate) fn dual2_chain(&self) -> Result<&ChainSolveResult<Dual2>> {
        if let Some(cached) = self.inner.dual2_chain.get() {
            return Ok(cached);
        }
        let stages = self.dual2_stages()?;
        let solved = solve_chain(&stages, &self.inner.context)?;
        let _ = self.inner.dual2_chain.set(solved);
        self.inner.dual2_chain.get().ok_or_else(|| {
            Error::Market(tenorquant_market::Error::InvalidSpecification(
                "failed to initialize cached Dual2 chain".into(),
            ))
        })
    }

    /// Returns the single-currency discount factor for `currency` on `date`.
    ///
    /// # Errors
    ///
    /// Propagates missing-curve or domain errors.
    pub fn discount_factor(&self, currency: Currency, date: Date) -> Result<f64> {
        Ok(self
            .inner
            .market_f64
            .discount(currency, currency)?
            .value(date)?)
    }

    /// Returns the continuously compounded zero rate for `currency` on `date` using `day_count`.
    ///
    /// # Errors
    ///
    /// Propagates missing-curve or date-domain errors.
    pub fn zero_rate(&self, currency: Currency, date: Date, day_count: DayCount) -> Result<f64> {
        Ok(self
            .inner
            .market_f64
            .discount(currency, currency)?
            .zero_rate(date, day_count)?)
    }

    /// Returns the simple forward rate for `index` over `[start, end)` using `day_count`.
    ///
    /// # Errors
    ///
    /// Propagates missing-forecast-route or domain errors.
    pub fn forward_rate(
        &self,
        index: &str,
        start: Date,
        end: Date,
        day_count: DayCount,
    ) -> Result<f64> {
        let index_id: IndexId = index.parse()?;
        Ok(engine_forward_rate(
            &self.inner.market_f64,
            &index_id,
            start,
            end,
            day_count,
        )?)
    }

    /// Returns calibrated spot FX for `pair_code` (`"EURUSD"` or `"EUR/USD"`).
    ///
    /// # Errors
    ///
    /// Returns an error for a malformed pair or missing FX spot.
    pub fn fx_spot(&self, pair_code: &str) -> Result<f64> {
        let pair = parse_currency_pair(pair_code).map_err(|msg| {
            let mut report = ValidationReport::new();
            report.push("pair", msg);
            Error::Validation(report)
        })?;
        Ok(fx_spot(&self.inner.market_f64, &pair)?)
    }

    /// Returns covered-interest-parity forward FX for `pair_code` on `settlement`.
    ///
    /// # Errors
    ///
    /// Returns an error for a malformed pair or missing FX/discount curves.
    pub fn fx_forward(&self, pair_code: &str, settlement: Date) -> Result<f64> {
        let pair = parse_currency_pair(pair_code).map_err(|msg| {
            let mut report = ValidationReport::new();
            report.push("pair", msg);
            Error::Validation(report)
        })?;
        Ok(fx_forward_curve(&self.inner.market_f64, &pair)?.value(settlement)?)
    }

    /// Returns calibrated survival probability for `credit_id` (`"ENTITY.TIER.CCY.DOC"`) on `date`.
    ///
    /// # Errors
    ///
    /// Returns an error for a malformed credit identifier or missing survival curve.
    pub fn survival_probability(&self, credit_id: &str, date: Date) -> Result<f64> {
        let key = parse_credit_curve_key(credit_id).map_err(|msg| {
            let mut report = ValidationReport::new();
            report.push("credit_id", msg);
            Error::Validation(report)
        })?;
        Ok(survival_curve(&self.inner.market_f64, &key)?.value(date)?)
    }

    /// Queries annualised swaption volatility from `convention`'s calibrated cube.
    ///
    /// # Errors
    ///
    /// Propagates invalid convention ID, missing swaption cube, or domain errors.
    pub fn swaption_vol(
        &self,
        convention: &str,
        expiry_years: f64,
        swap_tenor_years: f64,
        forward: f64,
        strike: f64,
    ) -> Result<f64> {
        let conv_id: ConventionId = convention.parse()?;
        Ok(swaption_cube(&self.inner.market_f64, &conv_id)?.volatility(
            expiry_years,
            swap_tenor_years,
            forward,
            strike,
        )?)
    }

    /// Queries annualised caplet volatility from `index`'s calibrated caplet surface.
    ///
    /// # Errors
    ///
    /// Propagates invalid index ID, missing caplet surface, or domain errors.
    pub fn caplet_vol(&self, index: &str, expiry_years: f64, strike: f64) -> Result<f64> {
        let idx: IndexId = index.parse()?;
        Ok(caplet_surface(&self.inner.market_f64, &idx)?.volatility(expiry_years, strike)?)
    }

    /// Queries annualised Garman–Kohlhagen FX volatility from `pair_code`'s calibrated smile
    /// surface at `(expiry, strike)`.
    ///
    /// # Errors
    ///
    /// Propagates invalid pair code, missing FX spot/discount/vol surface, or date-domain errors.
    pub fn fx_vol(&self, pair_code: &str, expiry: Date, strike: f64) -> Result<f64> {
        let pair = parse_currency_pair(pair_code).map_err(|msg| {
            let mut report = ValidationReport::new();
            report.push("pair", msg);
            Error::Validation(report)
        })?;
        let delivery = fx_settlement_date(&self.inner.context.reference_data, &pair, expiry)?;
        let forward = fx_forward_curve(&self.inner.market_f64, &pair)?.value(delivery)?;
        let surface = fx_vol_surface(&self.inner.market_f64, &pair)?;
        Ok(surface.volatility(expiry, forward, strike)?)
    }

    /// Queries the calibrated spot level of a published equity `index` (`"SPX"`, `"HSI"`, etc.).
    ///
    /// # Errors
    ///
    /// Propagates invalid index ID or missing equity spot store/entry.
    pub fn equity_spot(&self, index: &str) -> Result<f64> {
        let idx: IndexId = index.parse()?;
        Ok(engine_equity_spot(&self.inner.market_f64, &idx)?)
    }

    /// Queries the arbitrage-free spot–forward parity equity index forward `F(0, delivery)`.
    ///
    /// # Errors
    ///
    /// Propagates invalid index ID, missing spot/discount/dividend curves, or domain errors.
    pub fn equity_forward(&self, index: &str, delivery: Date) -> Result<f64> {
        let idx: IndexId = index.parse()?;
        Ok(equity_forward_price(
            &self.inner.market_f64,
            &self.inner.context,
            &idx,
            delivery,
        )?)
    }

    /// Queries Black-76 implied volatility on `contract_id`'s calibrated SSVI surface at
    /// `(expiry, strike)` (`"CBOE.SPX.OPT"`, `"HKEX.HSI.OPT"`, etc.).
    ///
    /// # Errors
    ///
    /// Propagates invalid contract ID, missing spot/forward/surface, or domain errors.
    pub fn equity_vol(&self, contract_id: &str, expiry: Date, strike: f64) -> Result<f64> {
        let conv_id: ConventionId = contract_id.parse()?;
        let contract = listed_option_contract(&self.inner.context.reference_data, &conv_id)?;
        let forward = equity_forward_price(
            &self.inner.market_f64,
            &self.inner.context,
            &contract.underlying,
            expiry,
        )?;
        let surface = equity_vol_surface(&self.inner.market_f64, &conv_id)?;
        Ok(surface.volatility(expiry, forward, strike)?)
    }

    /// Queries the calibrated commodity futures/forward price for `(index, contract_month)`.
    ///
    /// # Errors
    ///
    /// Propagates invalid index/contract-month codes or missing commodity curve errors.
    pub fn commodity_forward(&self, index: &str, contract_month: &str) -> Result<f64> {
        let idx: IndexId = index.parse()?;
        let cm: ContractMonth = contract_month.parse()?;
        let expiry = resolve_commodity_expiry(&idx, cm, &self.inner.context.reference_data)?;
        let curve = commodity_forward_curve(&self.inner.market_f64, &idx)?;
        Ok(curve.price_for_month(cm, expiry)?)
    }

    /// Queries the calibrated raw CPI level for `cpi_curve_id` (e.g. `"US.CPI"` or `"CPI.US.CPI.U"`) on `date`.
    ///
    /// # Errors
    ///
    /// Propagates invalid curve ID or missing CPI curve errors.
    pub fn cpi_value(&self, cpi_curve_id: &str, date: Date) -> Result<f64> {
        let cid = CurveId::new(cpi_curve_id)?;
        Ok(self.inner.market_f64.curve(&cid)?.value(date)?)
    }

    /// Queries the discount factor or curve value of any named `curve_id` on `date`.
    ///
    /// # Errors
    ///
    /// Propagates invalid curve ID, missing curve, or date-domain errors.
    pub fn curve_discount_factor_by_id(&self, curve_id: &str, date: Date) -> Result<f64> {
        let cid = CurveId::new(curve_id)?;
        Ok(self.inner.market_f64.curve(&cid)?.value(date)?)
    }

    /// Queries the continuously compounded zero rate of any named `curve_id` on `date` using `day_count`.
    ///
    /// # Errors
    ///
    /// Propagates invalid curve ID, missing curve, or date-domain errors.
    pub fn curve_zero_rate_by_id(
        &self,
        curve_id: &str,
        date: Date,
        day_count: DayCount,
    ) -> Result<f64> {
        let cid = CurveId::new(curve_id)?;
        Ok(self
            .inner
            .market_f64
            .curve(&cid)?
            .zero_rate(date, day_count)?)
    }

    /// Returns all calibrated curve identifiers in deterministic order.
    pub fn curve_ids(&self) -> Vec<String> {
        self.inner
            .market_f64
            .curve_ids()
            .map(ToString::to_string)
            .collect()
    }

    /// Returns all registered `(index_id, curve_id)` forecast routes.
    pub fn forecast_routes(&self) -> Vec<(String, String)> {
        let Ok(id) = MarketObjectId::<ForecastRoutingKind>::new(FORECAST_ROUTING_ID) else {
            return Vec::new();
        };
        let Ok(routing) = self.inner.market_f64.get::<ForecastRoutingKind>(&id) else {
            return Vec::new();
        };
        routing
            .routes()
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// Returns all registered `(cashflow_currency, collateral_currency, curve_id)` discount routes.
    pub fn discount_routes(&self) -> Vec<(String, String, String)> {
        self.inner
            .market_f64
            .discount_routes()
            .iter()
            .map(|((ccy, coll), cid)| (ccy.to_string(), coll.to_string(), cid.to_string()))
            .collect()
    }

    /// Renders a structured calibration tearsheet (80-column text and light/dark HTML + inline SVG).
    pub fn report(&self) -> Report {
        let as_of = self.as_of_date();
        let max_res = self
            .inner
            .stages
            .iter()
            .map(|s| s.max_abs_residual)
            .fold(0.0_f64, f64::max);
        let recipe = &self.inner.recipe;
        let num_vars = self.inner.dual_chain.variables.len();
        let num_stages = self.inner.stages.len();

        let n_rates = recipe.rate_curves.len();
        let n_vols = recipe.fx_vol_surfaces.len()
            + recipe.equity_vol_surfaces.len()
            + recipe.swaption_cubes.len()
            + recipe.caplet_surfaces.len();
        let n_credit_xcs = recipe.cds_curves.len() + recipe.xcs_curves.len();

        let hash_short: String = self.inner.quotes.hash().chars().take(12).collect();
        let mut prov = vec![format!(
            "As of {as_of} · {} market quotes · digest {hash_short}",
            self.inner.quotes.len()
        )];
        prov.push(format!(
            "{n_rates} rate curves · {n_vols} vol surfaces · {n_credit_xcs} credit/basis curves"
        ));

        let mut nav = vec![("overview", "Overview")];
        if n_rates > 0 {
            nav.push(("curves", "Yield curves"));
        }
        if n_vols > 0 {
            nav.push(("smiles", "Volatility smiles"));
        }
        nav.push(("objects", "Calibrated objects"));
        nav.push(("stages", "Solver stages"));

        let mut report = Report::new(
            "Market Calibration Report",
            format!(
                "As-of {as_of} | Quotes {} | Hash {hash_short}",
                self.inner.quotes.len()
            ),
        )
        .with_kicker("MULTI-STAGE CURVE & VOLATILITY CALIBRATION")
        .with_provenance(prov)
        .with_overview_lead(
            "Calibrated term structures, implied-volatility smiles, and solver convergence at a glance",
        )
        .with_nav(nav);

        // Build 3-tier headline KPI cards adapting to what was calibrated.
        if let Some(rc) = recipe.rate_curves.first()
            && let Some(ccy) = rc.spec.curve.currency
            && let Ok(target_5y) = as_of.add_days(365 * 5 + 14)
        {
            let probe = rc
                .spec
                .curve
                .nodes
                .iter()
                .rev()
                .find(|&&d| d <= target_5y && d > as_of)
                .copied()
                .or_else(|| rc.spec.curve.nodes.last().copied())
                .unwrap_or(target_5y);
            if let (Ok(zr), Ok(df)) = (
                self.zero_rate(ccy, probe, DayCount::Act365F),
                self.discount_factor(ccy, probe),
            ) {
                let yrs = DayCount::Act365F
                    .year_fraction(as_of, probe, DayCountContext::default())
                    .unwrap_or(5.0);
                report = report.with_metric_detail(
                    format!("{} {:.0}Y zero rate", ccy, yrs.round().max(1.0)),
                    fmt_pct(zr, 2),
                    format!("{} · DF {}", rc.spec.index, fmt_num(df, 4)),
                );
            }
        }

        if let Some(ev) = recipe.equity_vol_surfaces.first()
            && let Some(&(exp, _, _, _)) = ev.initial_slices.get(ev.initial_slices.len() / 2)
            && let Ok(spot) = self.equity_spot(ev.underlying.as_str())
            && let Ok(fwd) = self.equity_forward(ev.underlying.as_str(), exp)
            && let Ok(iv) = self.equity_vol(ev.contract_id.as_str(), exp, spot)
        {
            report = report.with_metric_detail(
                format!("{} ATM implied vol", ev.underlying),
                fmt_pct(iv, 2),
                format!("Spot {} · Fwd {}", fmt_num(spot, 0), fmt_num(fwd, 0)),
            );
        } else if let Some(sc) = recipe.swaption_cubes.first()
            && let (Some(&exp), Some(&ten)) =
                (sc.spec.expiries.first(), sc.spec.swap_tenors.first())
            && let Ok(vol) = self.swaption_vol(sc.spec.convention.as_str(), exp, ten, 0.04, 0.04)
        {
            report = report.with_metric_detail(
                format!("{} {:.0}Yx{:.0}Y vol", sc.spec.convention, exp, ten),
                fmt_bps(vol, 1),
                "Normal ATM swaption vol",
            );
        }

        if let Some(fv) = recipe.fx_vol_surfaces.first()
            && let Some(&(exp, deliv)) = fv.expiry_deliveries.last()
            && let Ok(spot) = self.fx_spot(&fv.pair.code())
            && let Ok(fwd) = self.fx_forward(&fv.pair.code(), deliv)
            && let Ok(iv) = self.fx_vol(&fv.pair.code(), exp, fwd)
        {
            report = report.with_metric_detail(
                format!("{}/{} ATM vol", fv.pair.base, fv.pair.quote),
                fmt_pct(iv, 2),
                format!("Spot {} · SABR smile", fmt_num(spot, 4)),
            );
        } else if let Some(fx) = recipe.fx_spots.first()
            && let Ok(spot) = self.fx_spot(&fx.pair.code())
        {
            report = report.with_metric_detail(
                format!("{}/{} spot", fx.pair.base, fx.pair.quote),
                fmt_num(spot, 4),
                "Calibrated FX spot pillar",
            );
        }

        if let Some(cds) = recipe.cds_curves.first()
            && let Some(&mat) = cds.spec.nodes.last()
            && let Ok(surv) = survival_curve(&self.inner.market_f64, &cds.key)
            && let Ok(sp) = surv.value(mat)
        {
            let yrs = DayCount::Act365F
                .year_fraction(as_of, mat, DayCountContext::default())
                .unwrap_or(5.0);
            report = report.with_metric_detail(
                format!("{} {:.0}Y survival", cds.key.entity, yrs.round().max(1.0)),
                fmt_pct(sp, 2),
                format!("ISDA {} · {}", cds.key.doc_clause, cds.key.currency),
            );
        }

        report = report.with_metric_detail(
            "Max solver residual",
            fmt_residual_bps(max_res),
            format!("{num_stages} stages · {num_vars} calibrated pillars"),
        );

        // Chart 1: Multi-currency zero-rate term structures (or single-curve zero rates).
        let mut chart_count = 0_usize;
        if !recipe.rate_curves.is_empty() {
            let max_node = recipe
                .rate_curves
                .iter()
                .filter_map(|rc| rc.spec.curve.nodes.last().copied())
                .max()
                .unwrap_or(as_of);
            let max_days = DayCount::Act365F
                .year_fraction(as_of, max_node, DayCountContext::default())
                .map_or(1826.0, |yf| (yf * 365.25).max(365.0)) as i64;
            let candidate_grid: &[(&str, i32)] = &[
                ("6M", 182),
                ("1Y", 365),
                ("2Y", 730),
                ("3Y", 1095),
                ("5Y", 1826),
                ("7Y", 2557),
                ("10Y", 3652),
            ];
            let active_grid: Vec<(&str, i32)> = candidate_grid
                .iter()
                .copied()
                .filter(|(_, d)| i64::from(*d) <= max_days + 45)
                .collect();

            let mut rate_series = Vec::new();
            for rc in &recipe.rate_curves {
                if let Ok(curve) = forecast_curve(&self.inner.market_f64, &rc.spec.index) {
                    let mut pts = Vec::new();
                    for &(lbl, days) in &active_grid {
                        if let Ok(d) = as_of.add_days(days)
                            && let Ok(zr) = curve.zero_rate(d, DayCount::Act365F)
                        {
                            pts.push((lbl.to_owned(), zr * 100.0));
                        }
                    }
                    if pts.is_empty() {
                        for &node in rc.spec.curve.nodes.iter().skip(1) {
                            if let Ok(zr) = curve.zero_rate(node, DayCount::Act365F) {
                                pts.push((node.to_string(), zr * 100.0));
                            }
                        }
                    }
                    if let Some((_, last_r)) = pts.last() {
                        let name = rc.spec.index.as_str().replace('.', " ");
                        rate_series.push(ChartSeries::new(
                            name,
                            format!("{}%", fmt_num(*last_r, 2)),
                            pts,
                        ));
                    }
                }
            }
            if !rate_series.is_empty() {
                report = report.with_chart(
                    ReportChart::multi_line("RFR zero-rate term structures", "%", rate_series)
                        .with_subtitle(
                            "Continuously compounded Act/365F zero rates across calibrated tenors",
                        )
                        .with_section_id("curves"),
                );
                chart_count += 1;
            }
        }

        // Chart 2: Equity SSVI option-chain volatility smiles (if calibrated).
        for ev in &recipe.equity_vol_surfaces {
            if let Ok(spot) = self.equity_spot(ev.underlying.as_str()) {
                let k_lo = (spot * 0.88 / 50.0).round() * 50.0;
                let k_hi = (spot * 1.12 / 50.0).round() * 50.0;
                let n_pts = 8_usize;
                let strikes: Vec<f64> = (0..=n_pts)
                    .map(|i| k_lo + (k_hi - k_lo) * (i as f64 / n_pts as f64))
                    .collect();
                let mut smile_series = Vec::new();
                for &(exp, _, _, _) in &ev.initial_slices {
                    let mut pts = Vec::new();
                    for &k in &strikes {
                        if let Ok(iv) = self.equity_vol(ev.contract_id.as_str(), exp, k) {
                            pts.push((fmt_num(k, 0), iv * 100.0));
                        }
                    }
                    let atm = self
                        .equity_vol(ev.contract_id.as_str(), exp, spot)
                        .map_or_else(|_| String::new(), |v| fmt_pct(v, 1));
                    if !pts.is_empty() {
                        smile_series.push(ChartSeries::new(format_short_month(exp), atm, pts));
                    }
                }
                if !smile_series.is_empty() {
                    report = report.with_chart(
                        ReportChart::multi_line(
                            format!("{} SSVI implied-volatility smiles", ev.underlying),
                            "%",
                            smile_series,
                        )
                        .with_subtitle("Arbitrage-free SSVI total-variance smiles fitted to listed option chains")
                        .with_section_id("smiles"),
                    );
                    chart_count += 1;
                }
            }
        }

        // Chart 3: FX SABR volatility smiles (if calibrated).
        for fv in &recipe.fx_vol_surfaces {
            if let Ok(spot) = self.fx_spot(&fv.pair.code()) {
                let k_lo = spot * 0.93;
                let k_hi = spot * 1.07;
                let n_pts = 8_usize;
                let strikes: Vec<f64> = (0..=n_pts)
                    .map(|i| k_lo + (k_hi - k_lo) * (i as f64 / n_pts as f64))
                    .collect();
                let mut fx_series = Vec::new();
                for &(exp, deliv) in &fv.expiry_deliveries {
                    let fwd = self.fx_forward(&fv.pair.code(), deliv).unwrap_or(spot);
                    let mut pts = Vec::new();
                    for &k in &strikes {
                        if let Ok(iv) = self.fx_vol(&fv.pair.code(), exp, k) {
                            pts.push((fmt_num(k, 3), iv * 100.0));
                        }
                    }
                    let atm = self
                        .fx_vol(&fv.pair.code(), exp, fwd)
                        .map_or_else(|_| String::new(), |v| fmt_pct(v, 2));
                    if !pts.is_empty() {
                        fx_series.push(ChartSeries::new(format_short_month(exp), atm, pts));
                    }
                }
                if !fx_series.is_empty() {
                    let sec = if recipe.equity_vol_surfaces.is_empty() {
                        "smiles"
                    } else {
                        "fx-smiles"
                    };
                    report = report.with_chart(
                        ReportChart::multi_line(
                            format!("{}/{} SABR volatility smiles", fv.pair.base, fv.pair.quote),
                            "%",
                            fx_series,
                        )
                        .with_subtitle("Calibrated from interdealer ATM straddle, 25-delta risk reversal, and butterfly quotes")
                        .with_section_id(sec),
                    );
                    chart_count += 1;
                }
            }
        }

        if chart_count >= 2 {
            report = report.with_paired_charts_at(0);
        }

        // Table 1: Calibrated market objects summary.
        let mut obj_rows: Vec<Vec<String>> = Vec::new();
        for rc in &recipe.rate_curves {
            let n_pillars = rc.spec.curve.nodes.len().saturating_sub(1);
            let last_date = rc.spec.curve.nodes.last().copied().unwrap_or(as_of);
            let (zr_txt, df_txt) =
                if let Ok(curve) = forecast_curve(&self.inner.market_f64, &rc.spec.index) {
                    let zr = curve
                        .zero_rate(last_date, DayCount::Act365F)
                        .map_or_else(|_| "—".into(), |r| fmt_pct(r, 2));
                    let df = curve
                        .value(last_date)
                        .map_or_else(|_| "—".into(), |d| fmt_num(d, 4));
                    (zr, df)
                } else {
                    ("—".into(), "—".into())
                };
            obj_rows.push(vec![
                rc.spec.index.to_string(),
                "OIS Discount / Forecast".into(),
                n_pillars.to_string(),
                zr_txt,
                df_txt,
            ]);
        }
        for xcs in &recipe.xcs_curves {
            let n_pillars = xcs.spec.nodes.len().saturating_sub(1);
            let last_date = xcs.spec.nodes.last().copied().unwrap_or(as_of);
            let df_txt = self
                .inner
                .market_f64
                .discount(xcs.cashflow_currency, xcs.collateral_currency)
                .and_then(|c| c.value(last_date))
                .map_or_else(|_| "—".into(), |d| fmt_num(d, 4));
            obj_rows.push(vec![
                format!("{}/{} XCS", xcs.cashflow_currency, xcs.collateral_currency),
                "RFR Cross-Currency Collateral".into(),
                n_pillars.to_string(),
                format!("{} collat.", xcs.collateral_currency),
                df_txt,
            ]);
        }
        for cds in &recipe.cds_curves {
            let n_pillars = cds.spec.nodes.len().saturating_sub(1);
            let last_date = cds.spec.nodes.last().copied().unwrap_or(as_of);
            let surv_txt = survival_curve(&self.inner.market_f64, &cds.key)
                .and_then(|c| c.value(last_date))
                .map_or_else(|_| "—".into(), |s| fmt_pct(s, 2));
            obj_rows.push(vec![
                format!("{}.{}", cds.key.entity, cds.key.currency),
                format!("ISDA {} Survival", cds.key.doc_clause),
                n_pillars.to_string(),
                surv_txt.clone(),
                surv_txt,
            ]);
        }
        for fv in &recipe.fx_vol_surfaces {
            let n_exp = fv.expiry_deliveries.len();
            let atm_txt = fv
                .expiry_deliveries
                .last()
                .and_then(|&(exp, deliv)| {
                    let fwd = self.fx_forward(&fv.pair.code(), deliv).ok()?;
                    self.fx_vol(&fv.pair.code(), exp, fwd).ok()
                })
                .map_or_else(|| "—".into(), |v| fmt_pct(v, 2));
            obj_rows.push(vec![
                format!("{}/{} Vol", fv.pair.base, fv.pair.quote),
                "FX SABR Smile Surface".into(),
                (n_exp * 3).to_string(),
                atm_txt.clone(),
                atm_txt,
            ]);
        }
        for ev in &recipe.equity_vol_surfaces {
            let n_exp = ev.initial_slices.len();
            let atm_txt = ev
                .initial_slices
                .last()
                .and_then(|&(exp, _, _, _)| {
                    let spot = self.equity_spot(ev.underlying.as_str()).ok()?;
                    self.equity_vol(ev.contract_id.as_str(), exp, spot).ok()
                })
                .map_or_else(|| "—".into(), |v| fmt_pct(v, 2));
            obj_rows.push(vec![
                ev.contract_id.to_string(),
                "Equity SSVI Smile Surface".into(),
                (n_exp * 3).to_string(),
                atm_txt.clone(),
                atm_txt,
            ]);
        }
        if !obj_rows.is_empty() {
            report = report.with_table(
                ReportTable::new(
                    "Calibrated Curves & Volatility Surfaces",
                    vec![
                        "Market Object".into(),
                        "Methodology".into(),
                        "Pillars".into(),
                        "Terminal Rate / Vol".into(),
                        "Terminal DF / Metric".into(),
                    ],
                    obj_rows,
                )
                .with_subtitle(
                    "Every pillar re-prices its benchmark instrument within solver tolerance",
                )
                .with_section_id("objects"),
            );
        }

        // Table 2: Stage convergence diagnostics.
        let stage_rows: Vec<Vec<String>> = self
            .inner
            .stages
            .iter()
            .map(|stage| {
                vec![
                    stage.name.clone(),
                    stage.variable_count.to_string(),
                    stage.diagnostics.iterations.to_string(),
                    fmt_residual_bps(stage.max_abs_residual),
                    fmt_num(stage.diagnostics.condition_number, 1),
                ]
            })
            .collect();
        report
            .with_table(
                ReportTable::new(
                    "Calibration Stages",
                    vec![
                        "Stage".into(),
                        "Variables".into(),
                        "Iterations".into(),
                        "Max Residual".into(),
                        "Condition No.".into(),
                    ],
                    stage_rows,
                )
                .with_subtitle(
                    "Topological dependency stages solved with analytical Dual Jacobians",
                )
                .with_section_id("stages"),
            )
            .with_diagnostics(self.inner.diagnostics.clone())
    }
}

fn format_short_month(date: Date) -> String {
    let m = match date.month() {
        1 => "Jan",
        2 => "Feb",
        3 => "Mar",
        4 => "Apr",
        5 => "May",
        6 => "Jun",
        7 => "Jul",
        8 => "Aug",
        9 => "Sep",
        10 => "Oct",
        11 => "Nov",
        12 => "Dec",
        _ => "Exp",
    };
    format!("{m} {:02}", date.year() % 100)
}

struct RequestedRateCurve {
    convention: String,
    tenors: Vec<String>,
    interpolation: Option<InterpolationMethod>,
    day_count: Option<DayCount>,
}

struct RequestedIborCurve {
    convention: String,
    tenors: Vec<String>,
    discount_curve: Option<String>,
    interpolation: Option<InterpolationMethod>,
}

struct RequestedDirectRateCurve {
    curve_id: String,
    currency: Option<String>,
    is_discount_default: bool,
    route_index: Option<String>,
    input_kind: DirectRateInputKind,
    compounding: ZeroCompoundingKind,
    day_count: Option<DayCount>,
    interpolation: Option<InterpolationMethod>,
    pillars: Vec<String>,
}

struct RequestedXcsCurve {
    base_ois_convention: String,
    quote_ois_convention: String,
    tenors: Vec<String>,
    interpolation: Option<InterpolationMethod>,
}

struct RequestedDirectCreditCurve {
    credit_id: String,
    input_kind: DirectCreditInputKind,
    recovery_rate: f64,
    interpolation: Option<InterpolationMethod>,
    pillars: Vec<String>,
}

struct RequestedFxStrikeVolSurface {
    pair: String,
    expiries: Vec<String>,
    strikes: Vec<f64>,
}

struct RequestedCdsCurve {
    credit_id: String,
    terms: Vec<String>,
    coupon: f64,
    recovery_rate: f64,
    use_upfront: bool,
}

struct RequestedSwaptionAtmCube {
    convention: String,
    expiries: Vec<String>,
    swap_tenors: Vec<String>,
    model: VolatilityModel,
}

struct RequestedCapletSurface {
    convention: String,
    tenors: Vec<String>,
    strike: f64,
    model: VolatilityModel,
}

struct RequestedFxVolSurface {
    pair: String,
    expiries: Vec<String>,
}

struct RequestedEquityDivCurve {
    index: String,
    tenors: Vec<String>,
    discrete_dividends: Vec<DiscreteDividend>,
}

struct RequestedEquityVolSurface {
    contract_id: String,
    expiries: Vec<String>,
    strikes: Vec<f64>,
}

struct RequestedCommodityForwardCurve {
    index: String,
    contract_months: Vec<String>,
    seasonality: Option<[f64; 12]>,
}

struct RequestedCpiCurve {
    index: String,
    currency: String,
    base_cpi: f64,
    observation_lag_months: u32,
    tenors: Vec<String>,
    seasonality: Option<[f64; 12]>,
}

/// Builder configuring convention-driven multi-stage calibration into a [`Market`].
pub struct MarketCalibrator {
    quotes: Quotes,
    conventions: Option<ReferenceData>,
    allow_provisional: bool,
    algorithm: SolverAlgorithm,
    options: SolverOptions,
    rate_curves: Vec<RequestedRateCurve>,
    direct_rate_curves: Vec<RequestedDirectRateCurve>,
    ibor_curves: Vec<RequestedIborCurve>,
    fx_spots: Vec<String>,
    xcs_curves: Vec<RequestedXcsCurve>,
    cds_curves: Vec<RequestedCdsCurve>,
    direct_credit_curves: Vec<RequestedDirectCreditCurve>,
    swaption_cubes: Vec<RequestedSwaptionAtmCube>,
    caplet_surfaces: Vec<RequestedCapletSurface>,
    fx_vol_surfaces: Vec<RequestedFxVolSurface>,
    fx_strike_vol_surfaces: Vec<RequestedFxStrikeVolSurface>,
    equity_spots: Vec<String>,
    equity_div_curves: Vec<RequestedEquityDivCurve>,
    equity_vol_surfaces: Vec<RequestedEquityVolSurface>,
    commodity_forward_curves: Vec<RequestedCommodityForwardCurve>,
    cpi_curves: Vec<RequestedCpiCurve>,
}

impl MarketCalibrator {
    fn new(quotes: Quotes) -> Self {
        Self {
            quotes,
            conventions: None,
            allow_provisional: false,
            algorithm: SolverAlgorithm::LevenbergMarquardt,
            options: SolverOptions::default(),
            rate_curves: Vec::new(),
            direct_rate_curves: Vec::new(),
            ibor_curves: Vec::new(),
            fx_spots: Vec::new(),
            xcs_curves: Vec::new(),
            cds_curves: Vec::new(),
            direct_credit_curves: Vec::new(),
            swaption_cubes: Vec::new(),
            caplet_surfaces: Vec::new(),
            fx_vol_surfaces: Vec::new(),
            fx_strike_vol_surfaces: Vec::new(),
            equity_spots: Vec::new(),
            equity_div_curves: Vec::new(),
            equity_vol_surfaces: Vec::new(),
            commodity_forward_curves: Vec::new(),
            cpi_curves: Vec::new(),
        }
    }

    /// Overrides the standard reference-data catalogue with a custom `ReferenceData` instance.
    pub fn conventions(mut self, conventions: ReferenceData) -> Self {
        self.conventions = Some(conventions);
        self
    }

    /// Controls whether conventions marked `Provisional` may be calibrated (defaults to `false`).
    pub fn allow_provisional(mut self, allow: bool) -> Self {
        self.allow_provisional = allow;
        self
    }

    /// Configures solver algorithm and convergence tolerances across stages.
    pub fn solver_options(mut self, algorithm: SolverAlgorithm, options: SolverOptions) -> Self {
        self.algorithm = algorithm;
        self.options = options;
        self
    }

    /// Adds a single-currency OIS rate curve stage for `convention` over `tenors`.
    pub fn rate_curve<I, S>(mut self, convention: impl Into<String>, tenors: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.rate_curves.push(RequestedRateCurve {
            convention: convention.into(),
            tenors: tenors.into_iter().map(Into::into).collect(),
            interpolation: None,
            day_count: None,
        });
        self
    }

    /// Adds a single-currency OIS rate curve stage with explicit interpolation and day-count overrides.
    pub fn rate_curve_with_options<I, S>(
        mut self,
        convention: impl Into<String>,
        tenors: I,
        interpolation: Option<InterpolationMethod>,
        day_count: Option<DayCount>,
    ) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.rate_curves.push(RequestedRateCurve {
            convention: convention.into(),
            tenors: tenors.into_iter().map(Into::into).collect(),
            interpolation,
            day_count,
        });
        self
    }

    /// Adds a multi-curve IBOR / term-rate projection curve stage (`"EUR.EURIBOR.6M.IRS"`, `"EUR.EURIBOR.3M.IRS"`).
    pub fn ibor_curve<I, S>(
        mut self,
        convention: impl Into<String>,
        tenors: I,
        discount_curve: Option<String>,
        interpolation: Option<InterpolationMethod>,
    ) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.ibor_curves.push(RequestedIborCurve {
            convention: convention.into(),
            tenors: tenors.into_iter().map(Into::into).collect(),
            discount_curve,
            interpolation,
        });
        self
    }

    /// Adds a direct pre-bootstrapped zero-rate or discount-factor curve stage (`ZERO:<ID>:<PILLAR>` / `DF:<ID>:<PILLAR>`).
    #[allow(clippy::too_many_arguments)]
    pub fn direct_rate_curve<I, S>(
        mut self,
        curve_id: impl Into<String>,
        currency: Option<String>,
        is_discount_default: bool,
        route_index: Option<String>,
        input_kind: DirectRateInputKind,
        compounding: ZeroCompoundingKind,
        day_count: Option<DayCount>,
        interpolation: Option<InterpolationMethod>,
        pillars: I,
    ) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.direct_rate_curves.push(RequestedDirectRateCurve {
            curve_id: curve_id.into(),
            currency,
            is_discount_default,
            route_index,
            input_kind,
            compounding,
            day_count,
            interpolation,
            pillars: pillars.into_iter().map(Into::into).collect(),
        });
        self
    }

    /// Adds an FX spot variable (`"EURUSD"` or `"EUR/USD"`), automatically sequenced after rate curves.
    pub fn fx_spot(mut self, pair_code: impl Into<String>) -> Self {
        self.fx_spots.push(pair_code.into());
        self
    }

    /// Adds a cross-currency `(base, quote)` collateral discount curve calibrated from RFR XCS basis spreads.
    pub fn xcs_curve<I, S>(
        mut self,
        base_ois_convention: impl Into<String>,
        quote_ois_convention: impl Into<String>,
        tenors: I,
    ) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.xcs_curves.push(RequestedXcsCurve {
            base_ois_convention: base_ois_convention.into(),
            quote_ois_convention: quote_ois_convention.into(),
            tenors: tenors.into_iter().map(Into::into).collect(),
            interpolation: None,
        });
        self
    }

    /// Adds a cross-currency `(base, quote)` collateral discount curve with an explicit interpolation override.
    pub fn xcs_curve_with_options<I, S>(
        mut self,
        base_ois_convention: impl Into<String>,
        quote_ois_convention: impl Into<String>,
        tenors: I,
        interpolation: Option<InterpolationMethod>,
    ) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.xcs_curves.push(RequestedXcsCurve {
            base_ois_convention: base_ois_convention.into(),
            quote_ois_convention: quote_ois_convention.into(),
            tenors: tenors.into_iter().map(Into::into).collect(),
            interpolation,
        });
        self
    }

    /// Adds a direct pre-bootstrapped credit hazard-rate or survival-probability curve stage.
    pub fn direct_credit_curve<I, S>(
        mut self,
        credit_id: impl Into<String>,
        input_kind: DirectCreditInputKind,
        recovery_rate: f64,
        interpolation: Option<InterpolationMethod>,
        pillars: I,
    ) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.direct_credit_curves.push(RequestedDirectCreditCurve {
            credit_id: credit_id.into(),
            input_kind,
            recovery_rate,
            interpolation,
            pillars: pillars.into_iter().map(Into::into).collect(),
        });
        self
    }

    /// Adds a strike-space FX SABR implied-volatility surface calibrated from `FXSTRIKE:<PAIR>:<EXP>:<STRIKE>` quotes.
    pub fn fx_strike_vol_surface<IE, SE, IK>(
        mut self,
        pair_code: impl Into<String>,
        expiries: IE,
        strikes: IK,
    ) -> Self
    where
        IE: IntoIterator<Item = SE>,
        SE: Into<String>,
        IK: IntoIterator<Item = f64>,
    {
        self.fx_strike_vol_surfaces
            .push(RequestedFxStrikeVolSurface {
                pair: pair_code.into(),
                expiries: expiries.into_iter().map(Into::into).collect(),
                strikes: strikes.into_iter().collect(),
            });
        self
    }

    /// Adds an ISDA standard-CDS log-linear survival curve (`"ENTITY.TIER.CCY.DOC"`), sequenced after rate curves.
    pub fn cds_curve<I, S>(
        mut self,
        credit_id: impl Into<String>,
        terms: I,
        running_coupon: f64,
        recovery_rate: f64,
    ) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.cds_curves.push(RequestedCdsCurve {
            credit_id: credit_id.into(),
            terms: terms.into_iter().map(Into::into).collect(),
            coupon: running_coupon,
            recovery_rate,
            use_upfront: false,
        });
        self
    }

    /// Adds an ISDA standard-CDS survival curve calibrated from upfront fraction quotes
    /// (`"CDS:<ENTITY.TIER.CCY.DOC>:<TERM>:<COUPON_BP>bp:upfront"`).
    pub fn cds_upfront_curve<I, S>(
        mut self,
        credit_id: impl Into<String>,
        terms: I,
        running_coupon: f64,
        recovery_rate: f64,
    ) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.cds_curves.push(RequestedCdsCurve {
            credit_id: credit_id.into(),
            terms: terms.into_iter().map(Into::into).collect(),
            coupon: running_coupon,
            recovery_rate,
            use_upfront: true,
        });
        self
    }

    /// Adds an ATM `(expiries × swap_tenors)` swaption volatility cube for `convention`
    /// (`"SWAPTION:<CONV>:<EXP>x<TENOR>"`), automatically sequenced after rate curves.
    pub fn swaption_atm_cube<IE, SE, IT, ST>(
        mut self,
        convention: impl Into<String>,
        expiries: IE,
        swap_tenors: IT,
        model: VolatilityModel,
    ) -> Self
    where
        IE: IntoIterator<Item = SE>,
        SE: Into<String>,
        IT: IntoIterator<Item = ST>,
        ST: Into<String>,
    {
        self.swaption_cubes.push(RequestedSwaptionAtmCube {
            convention: convention.into(),
            expiries: expiries.into_iter().map(Into::into).collect(),
            swap_tenors: swap_tenors.into_iter().map(Into::into).collect(),
            model,
        });
        self
    }

    /// Adds a stripped caplet volatility curve for `convention` calibrated from term cap quotes
    /// (`"CAP:<CONV>:<TENOR>:<STRIKE>"`), automatically sequenced after rate curves.
    pub fn caplet_surface<I, S>(
        mut self,
        convention: impl Into<String>,
        tenors: I,
        strike: f64,
        model: VolatilityModel,
    ) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.caplet_surfaces.push(RequestedCapletSurface {
            convention: convention.into(),
            tenors: tenors.into_iter().map(Into::into).collect(),
            strike,
            model,
        });
        self
    }

    /// Adds a convention-aware FX volatility smile surface (`"FXOPT:<PAIR>:<EXP>:ATM"`, `25RR`,
    /// `25BF`) sequenced automatically after domestic/foreign rate curves and FX spot (`FX03/AP03`).
    pub fn fx_vol_surface<I, S>(mut self, pair_code: impl Into<String>, expiries: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.fx_vol_surfaces.push(RequestedFxVolSurface {
            pair: pair_code.into(),
            expiries: expiries.into_iter().map(Into::into).collect(),
        });
        self
    }

    /// Adds a calibrated equity index spot variable (`"EQ.SPOT:<INDEX>"`, e.g. `"SPX"`, `"HSI"`).
    pub fn equity_spot(mut self, index: impl Into<String>) -> Self {
        self.equity_spots.push(index.into());
        self
    }

    /// Adds a continuous dividend-discount curve for `index` calibrated from index forward quotes
    /// (`"EQ.FWD:<INDEX>:<TENOR>"`), sequenced after rate curves and `equity_spot` (`EQ02/AP05`).
    pub fn equity_dividend_curve<I, S>(mut self, index: impl Into<String>, tenors: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.equity_div_curves.push(RequestedEquityDivCurve {
            index: index.into(),
            tenors: tenors.into_iter().map(Into::into).collect(),
            discrete_dividends: Vec::new(),
        });
        self
    }

    /// Adds a dividend-discount curve for `index` combining calibrated continuous dividend nodes
    /// (`"EQ.FWD:<INDEX>:<TENOR>"`) with an explicit schedule of discrete ex-dividends (`EQ02/AP05`).
    pub fn equity_dividend_curve_with_discrete<I, S>(
        mut self,
        index: impl Into<String>,
        tenors: I,
        discrete_dividends: Vec<DiscreteDividend>,
    ) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.equity_div_curves.push(RequestedEquityDivCurve {
            index: index.into(),
            tenors: tenors.into_iter().map(Into::into).collect(),
            discrete_dividends,
        });
        self
    }

    /// Adds an SSVI forward-volatility surface for a listed option `contract_id` (`"CBOE.SPX.OPT"`,
    /// `"HKEX.HSI.OPT"`, etc.) calibrated from `EQOPT:<CONTRACT>:<EXP>:<STRIKE>` implied-vol quotes,
    /// sequenced automatically after rate, equity spot, and dividend stages (`EQ04/AP05`).
    pub fn equity_ssvi_surface<IE, SE, IK>(
        mut self,
        contract_id: impl Into<String>,
        expiries: IE,
        strikes: IK,
    ) -> Self
    where
        IE: IntoIterator<Item = SE>,
        SE: Into<String>,
        IK: IntoIterator<Item = f64>,
    {
        self.equity_vol_surfaces.push(RequestedEquityVolSurface {
            contract_id: contract_id.into(),
            expiries: expiries.into_iter().map(Into::into).collect(),
            strikes: strikes.into_iter().collect(),
        });
        self
    }

    /// Adds a contract-month commodity futures/forward curve (`"CM.FWD:<INDEX>:<MONTH>"`) with
    /// optional 12-month multiplicative seasonality (`CM02` / `AP06`).
    pub fn commodity_forward_curve<I, S>(
        mut self,
        index: impl Into<String>,
        contract_months: I,
        seasonality: Option<[f64; 12]>,
    ) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.commodity_forward_curves
            .push(RequestedCommodityForwardCurve {
                index: index.into(),
                contract_months: contract_months.into_iter().map(Into::into).collect(),
                seasonality,
            });
        self
    }

    /// Adds a CPI forward inflation curve (`"ZCINF:<INDEX>:<TENOR>"`) sequenced after the nominal
    /// `currency` rate curve (`RT05` / `AP02`).
    pub fn cpi_curve<I, S>(
        mut self,
        index: impl Into<String>,
        currency: impl Into<String>,
        base_cpi: f64,
        observation_lag_months: u32,
        tenors: I,
        seasonality: Option<[f64; 12]>,
    ) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.cpi_curves.push(RequestedCpiCurve {
            index: index.into(),
            currency: currency.into(),
            base_cpi,
            observation_lag_months,
            tenors: tenors.into_iter().map(Into::into).collect(),
            seasonality,
        });
        self
    }

    /// Validates conventions, quotes, and topological dependencies, then solves the calibration chain.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] for convention, tenor, dependency, or missing-quote issues,
    /// or propagates solver non-convergence errors.
    pub fn build(self) -> Result<Market> {
        let base_ref = match self.conventions {
            Some(custom) => custom,
            None => standard_reference_data()?,
        };
        let mut validation = ValidationReport::new();
        let mut diagnostics = Diagnostics::new();
        let valuation = self.quotes.as_of_date();

        if self.rate_curves.is_empty()
            && self.direct_rate_curves.is_empty()
            && self.ibor_curves.is_empty()
            && self.fx_spots.is_empty()
            && self.xcs_curves.is_empty()
            && self.cds_curves.is_empty()
            && self.direct_credit_curves.is_empty()
            && self.swaption_cubes.is_empty()
            && self.caplet_surfaces.is_empty()
            && self.fx_vol_surfaces.is_empty()
            && self.fx_strike_vol_surfaces.is_empty()
            && self.equity_spots.is_empty()
            && self.equity_div_curves.is_empty()
            && self.equity_vol_surfaces.is_empty()
            && self.commodity_forward_curves.is_empty()
            && self.cpi_curves.is_empty()
        {
            validation.push(
                "market",
                "at least one rate_curve, direct_rate_curve, ibor_curve, fx_spot, equity_spot, xcs_curve, or cds_curve specification is required",
            );
            return Err(Error::Validation(validation));
        }

        let mut calibrated_currencies = BTreeSet::new();
        let mut calibrated_indices = BTreeSet::new();
        let mut validated_rates = Vec::new();
        for (idx, req) in self.rate_curves.iter().enumerate() {
            let path = format!("rate_curves[{idx}]");
            build_validated_rate_curve(
                req,
                &path,
                valuation,
                &base_ref,
                &self.quotes,
                self.allow_provisional,
                (
                    &mut validation,
                    &mut diagnostics,
                    &mut calibrated_currencies,
                    &mut calibrated_indices,
                    &mut validated_rates,
                ),
            );
        }

        let mut validated_direct_rates = Vec::new();
        for (idx, req) in self.direct_rate_curves.iter().enumerate() {
            let path = format!("direct_rate_curves[{idx}]");
            build_validated_direct_rate_curve(
                req,
                &path,
                valuation,
                &base_ref,
                &self.quotes,
                (
                    &mut validation,
                    &mut calibrated_currencies,
                    &mut calibrated_indices,
                    &mut validated_direct_rates,
                ),
            );
        }

        let mut validated_ibors = Vec::new();
        for (idx, req) in self.ibor_curves.iter().enumerate() {
            let path = format!("ibor_curves[{idx}]");
            build_validated_ibor_curve(
                req,
                &path,
                valuation,
                &base_ref,
                &self.quotes,
                self.allow_provisional,
                (
                    &mut validation,
                    &mut diagnostics,
                    &mut calibrated_currencies,
                    &mut calibrated_indices,
                    &mut validated_ibors,
                ),
            );
        }

        let mut ref_overlay = base_ref.overlay();
        let mut calibrated_fx = BTreeSet::new();
        let mut fx_pairs_vec = Vec::new();
        let mut validated_fx = Vec::new();
        for (idx, pair_raw) in self.fx_spots.iter().enumerate() {
            let path = format!("fx_spots[{idx}]");
            match parse_currency_pair(pair_raw) {
                Ok(pair) => {
                    match base_ref.currency_pair(&pair) {
                        Ok(conv) => {
                            enforce_convention_verification(
                                conv.status,
                                "FX pair convention",
                                &pair.code(),
                                &format!("{path}.pair"),
                                self.allow_provisional,
                                &mut validation,
                                &mut diagnostics,
                            );
                            if let Ok(joint) = fx_settlement_calendar(&base_ref, &pair)
                                && base_ref.calendar(joint.id()).is_err()
                            {
                                ref_overlay = ref_overlay.with_calendar(CalendarEntry {
                                    calendar: joint,
                                    provenance: conv.provenance.clone(),
                                })?;
                            }
                        }
                        Err(error) => {
                            validation.push(format!("{path}.pair"), error.to_string());
                        }
                    }
                    if !calibrated_fx.insert(pair) {
                        validation.push(
                            format!("{path}.pair"),
                            format!("duplicate FX spot pair {}", pair.code()),
                        );
                    } else {
                        fx_pairs_vec.push(pair);
                    }
                    let shorthand = format!("FX.SPOT:{}", pair.code());
                    if let Ok(key) = parse_shorthand_key(&shorthand) {
                        match self.quotes.snapshot().quote(&key) {
                            Some(q) if q.value > 0.0 => {
                                validated_fx.push(ValidatedFxSpot {
                                    pair,
                                    initial: q.value,
                                    instrument: FxSpotQuote {
                                        pair,
                                        quote_key: key,
                                    },
                                });
                            }
                            Some(q) => {
                                validation.push(
                                    format!("{path}.quote"),
                                    format!(
                                        "FX spot {} must be positive, found {}",
                                        shorthand, q.value
                                    ),
                                );
                            }
                            None => {
                                validation.push(
                                    format!("{path}.quote"),
                                    format!("missing required quote {shorthand}"),
                                );
                            }
                        }
                    }
                }
                Err(msg) => validation.push(format!("{path}.pair"), msg),
            }
        }

        let mut working_ref = ref_overlay.build()?;
        let mut validated_xcs = Vec::new();
        for (idx, req) in self.xcs_curves.iter().enumerate() {
            let path = format!("xcs_curves[{idx}]");
            working_ref = build_validated_xcs_curve(
                req,
                &path,
                valuation,
                working_ref,
                &self.quotes,
                self.allow_provisional,
                (
                    &calibrated_currencies,
                    &calibrated_fx,
                    &mut validation,
                    &mut diagnostics,
                    &mut validated_xcs,
                ),
            )?;
        }

        let mut validated_cds = Vec::new();
        for (idx, req) in self.cds_curves.iter().enumerate() {
            let path = format!("cds_curves[{idx}]");
            build_validated_cds_curve(
                req,
                &path,
                valuation,
                &working_ref,
                &self.quotes,
                self.allow_provisional,
                (
                    &calibrated_currencies,
                    &mut validation,
                    &mut diagnostics,
                    &mut validated_cds,
                ),
            );
        }

        let mut validated_direct_credits = Vec::new();
        for (idx, req) in self.direct_credit_curves.iter().enumerate() {
            let path = format!("direct_credit_curves[{idx}]");
            build_validated_direct_credit_curve(
                req,
                &path,
                valuation,
                &self.quotes,
                (&mut validation, &mut validated_direct_credits),
            );
        }

        let mut validated_swaptions = Vec::new();
        for (idx, req) in self.swaption_cubes.iter().enumerate() {
            let path = format!("swaption_cubes[{idx}]");
            build_validated_swaption_cube(
                req,
                &path,
                valuation,
                &working_ref,
                &self.quotes,
                self.allow_provisional,
                (
                    &calibrated_currencies,
                    &mut validation,
                    &mut diagnostics,
                    &mut validated_swaptions,
                ),
            );
        }

        let mut validated_caplets = Vec::new();
        for (idx, req) in self.caplet_surfaces.iter().enumerate() {
            let path = format!("caplet_surfaces[{idx}]");
            build_validated_caplet_surface(
                req,
                &path,
                valuation,
                &working_ref,
                &self.quotes,
                self.allow_provisional,
                (
                    &calibrated_currencies,
                    &mut validation,
                    &mut diagnostics,
                    &mut validated_caplets,
                ),
            );
        }

        let mut validated_fx_vols = Vec::new();
        for (idx, req) in self.fx_vol_surfaces.iter().enumerate() {
            let path = format!("fx_vol_surfaces[{idx}]");
            build_validated_fx_vol_surface(
                req,
                &path,
                valuation,
                &working_ref,
                &self.quotes,
                self.allow_provisional,
                (
                    &calibrated_currencies,
                    &calibrated_fx,
                    &mut validation,
                    &mut diagnostics,
                    &mut validated_fx_vols,
                ),
            );
        }

        let mut validated_fx_strike_vols = Vec::new();
        for (idx, req) in self.fx_strike_vol_surfaces.iter().enumerate() {
            let path = format!("fx_strike_vol_surfaces[{idx}]");
            build_validated_fx_strike_vol_surface(
                req,
                &path,
                valuation,
                &working_ref,
                &self.quotes,
                self.allow_provisional,
                (
                    &calibrated_currencies,
                    &calibrated_fx,
                    &mut validation,
                    &mut diagnostics,
                    &mut validated_fx_strike_vols,
                ),
            );
        }

        let mut calibrated_eq_spots = BTreeMap::new();
        let mut validated_eq_spots = Vec::new();
        for (idx, index_raw) in self.equity_spots.iter().enumerate() {
            let path = format!("equity_spots[{idx}]");
            build_validated_equity_spot(
                index_raw,
                &path,
                &working_ref,
                &self.quotes,
                self.allow_provisional,
                (
                    &mut calibrated_eq_spots,
                    &mut validation,
                    &mut diagnostics,
                    &mut validated_eq_spots,
                ),
            );
        }

        let mut validated_eq_divs = Vec::new();
        for (idx, req) in self.equity_div_curves.iter().enumerate() {
            let path = format!("equity_div_curves[{idx}]");
            build_validated_equity_div_curve(
                req,
                &path,
                valuation,
                &working_ref,
                &self.quotes,
                self.allow_provisional,
                (
                    &calibrated_currencies,
                    &calibrated_eq_spots,
                    &mut validation,
                    &mut diagnostics,
                    &mut validated_eq_divs,
                ),
            );
        }

        let mut validated_eq_vols = Vec::new();
        for (idx, req) in self.equity_vol_surfaces.iter().enumerate() {
            let path = format!("equity_vol_surfaces[{idx}]");
            build_validated_equity_vol_surface(
                req,
                &path,
                valuation,
                &working_ref,
                &self.quotes,
                self.allow_provisional,
                (
                    &calibrated_currencies,
                    &calibrated_eq_spots,
                    &mut validation,
                    &mut diagnostics,
                    &mut validated_eq_vols,
                ),
            );
        }

        let mut validated_commodity_forwards = Vec::new();
        for (idx, req) in self.commodity_forward_curves.iter().enumerate() {
            let path = format!("commodity_forward_curves[{idx}]");
            build_validated_commodity_forward_curve(
                req,
                &path,
                valuation,
                &working_ref,
                &self.quotes,
                self.allow_provisional,
                (
                    &mut validation,
                    &mut diagnostics,
                    &mut validated_commodity_forwards,
                ),
            );
        }

        let mut validated_cpis = Vec::new();
        for (idx, req) in self.cpi_curves.iter().enumerate() {
            let path = format!("cpi_curves[{idx}]");
            build_validated_cpi_curve(
                req,
                &path,
                valuation,
                &working_ref,
                &self.quotes,
                (&calibrated_currencies, &mut validation, &mut validated_cpis),
            );
        }

        if !validation.is_empty() {
            return Err(Error::Validation(validation));
        }

        // Align snapshot reference_data_version with working_ref if needed.
        let aligned_quotes = align_snapshot_version(&self.quotes, working_ref.version())?;
        let context = MarketContext::new(valuation, Arc::new(working_ref));
        let recipe = MarketRecipe {
            algorithm: self.algorithm,
            options: self.options,
            rate_curves: validated_rates,
            direct_rate_curves: validated_direct_rates,
            ibor_curves: validated_ibors,
            fx_spots: validated_fx,
            xcs_curves: validated_xcs,
            cds_curves: validated_cds,
            direct_credit_curves: validated_direct_credits,
            swaption_cubes: validated_swaptions,
            caplet_surfaces: validated_caplets,
            fx_vol_surfaces: validated_fx_vols,
            fx_strike_vol_surfaces: validated_fx_strike_vols,
            equity_spots: validated_eq_spots,
            equity_div_curves: validated_eq_divs,
            equity_vol_surfaces: validated_eq_vols,
            commodity_forward_curves: validated_commodity_forwards,
            cpi_curves: validated_cpis,
        };

        let dual_stages = recipe.instantiate_stages::<Dual>(aligned_quotes.snapshot(), None)?;
        let stage_names: Vec<String> = dual_stages.iter().map(|s| s.name.clone()).collect();
        let dual_chain = solve_chain(&dual_stages, &context)?;
        let stage_parameters: Vec<Vec<f64>> = dual_chain
            .stages
            .iter()
            .map(|stage| stage.parameters.clone())
            .collect();
        let market_f64 = recipe.build_scalar_market(
            &stage_parameters,
            aligned_quotes.snapshot().fixings().clone(),
            &context,
        )?;
        let stages = stage_names
            .into_iter()
            .zip(&dual_chain.stages)
            .map(|(name, solved)| StageSummary {
                name,
                diagnostics: solved.diagnostics.clone(),
                variable_count: solved.variables.len(),
                max_abs_residual: solved
                    .residuals
                    .iter()
                    .map(|r| r.abs())
                    .fold(0.0_f64, f64::max),
            })
            .collect();

        Ok(Market {
            inner: Arc::new(MarketInner {
                quotes: aligned_quotes,
                context,
                allow_provisional: self.allow_provisional,
                recipe,
                stage_parameters,
                market_f64,
                dual_chain,
                dual2_chain: OnceLock::new(),
                stages,
                diagnostics,
                fx_pairs: fx_pairs_vec,
            }),
        })
    }
}

type RateValidationAcc<'a> = (
    &'a mut ValidationReport,
    &'a mut Diagnostics,
    &'a mut BTreeSet<Currency>,
    &'a mut BTreeSet<IndexId>,
    &'a mut Vec<ValidatedRateCurve>,
);

fn build_validated_rate_curve(
    req: &RequestedRateCurve,
    path: &str,
    valuation: Date,
    reference: &ReferenceData,
    quotes: &Quotes,
    allow_provisional: bool,
    acc: RateValidationAcc<'_>,
) {
    let (validation, diagnostics, calibrated_currencies, calibrated_indices, out) = acc;
    if req.tenors.is_empty() {
        validation.push(format!("{path}.tenors"), "at least one tenor is required");
        return;
    }
    let Ok(conv_id) = req.convention.parse() else {
        validation.push(
            format!("{path}.convention"),
            format!("invalid convention identifier {:?}", req.convention),
        );
        return;
    };
    let Ok(convention) = reference.get::<InstrumentConventionCatalogue>(&conv_id) else {
        validation.push(
            format!("{path}.convention"),
            format!("unknown rates convention {}", req.convention),
        );
        return;
    };
    enforce_convention_verification(
        convention.status,
        "rates convention",
        convention.id.as_str(),
        &format!("{path}.convention"),
        allow_provisional,
        validation,
        diagnostics,
    );
    let Ok(currency) = currency_from_index(&convention.index) else {
        validation.push(
            format!("{path}.convention"),
            format!("cannot resolve currency from index {}", convention.index),
        );
        return;
    };
    if !calibrated_currencies.insert(currency) {
        validation.push(
            format!("{path}.convention"),
            format!("duplicate single-currency discount curve for {currency}"),
        );
    }

    let mut nodes = vec![valuation];
    let mut initial_values = Vec::new();
    let mut instruments = Vec::new();
    let mut seen_tenors = BTreeSet::new();

    for (t_idx, tenor_raw) in req.tenors.iter().enumerate() {
        let t_path = format!("{path}.tenors[{t_idx}]");
        let tenor: Tenor = match tenor_raw.parse() {
            Ok(val) => val,
            Err(error) => {
                validation.push(&t_path, error.to_string());
                continue;
            }
        };
        if !seen_tenors.insert(tenor) {
            validation.push(&t_path, format!("duplicate tenor {tenor}"));
            continue;
        }
        let shorthand = format!("{}:{tenor}", convention.id);
        let Ok(quote_key) = parse_shorthand_key(&shorthand) else {
            validation.push(&t_path, format!("invalid quote shorthand {shorthand}"));
            continue;
        };
        let quote_val = match quotes.snapshot().quote(&quote_key) {
            Some(q) => q.value,
            None => {
                validation.push(&t_path, format!("missing required quote {shorthand}"));
                continue;
            }
        };
        let ois = match Ois::from_convention(
            &convention,
            OisTrade {
                date: valuation,
                tenor,
                fixed_rate: 0.0,
                notional: 1_000_000.0,
                currency,
                pay_fixed: true,
            },
            reference,
        ) {
            Ok(swap) => swap.with_quote_key(quote_key),
            Err(error) => {
                validation.push(&t_path, error.to_string());
                continue;
            }
        };
        let Ok(schedule) = reference.make_schedule(&ois.fixed.schedule) else {
            validation.push(&t_path, "failed to build swap schedule");
            continue;
        };
        let Some(maturity) = schedule.periods().last().map(|p| p.payment) else {
            validation.push(&t_path, "swap schedule produced no periods");
            continue;
        };
        let years = DayCount::Act365F
            .year_fraction(valuation, maturity, DayCountContext::default())
            .unwrap_or(1.0);
        let init_df = (-quote_val.clamp(-0.02, 0.25) * years)
            .exp()
            .clamp(0.05, 1.05);
        nodes.push(maturity);
        initial_values.push(init_df);
        instruments.push(ois);
    }

    if instruments.len() == req.tenors.len() {
        // Ensure nodes are strictly increasing by sorting paired (node, initial, instrument).
        let mut zipped: Vec<(Date, f64, Ois)> = nodes
            .into_iter()
            .skip(1)
            .zip(initial_values)
            .zip(instruments)
            .map(|((d, v), i)| (d, v, i))
            .collect();
        zipped.sort_by_key(|(d, _, _)| *d);
        if zipped.windows(2).any(|w| w[0].0 >= w[1].0) {
            validation.push(
                format!("{path}.tenors"),
                "tenors map to duplicate or non-increasing maturity dates",
            );
            return;
        }
        let mut sorted_nodes = vec![valuation];
        let mut sorted_init = Vec::new();
        let mut sorted_inst = Vec::new();
        for (d, v, i) in zipped {
            sorted_nodes.push(d);
            sorted_init.push(v);
            sorted_inst.push(i);
        }
        if let Ok(curve_id) = CurveId::new(convention.index.as_str()) {
            calibrated_indices.insert(convention.index.clone());
            let curve_spec = CurveSpec {
                schema_version: 1,
                id: curve_id,
                currency: Some(currency),
                valuation_date: valuation,
                nodes: sorted_nodes,
                interpolation: req
                    .interpolation
                    .clone()
                    .unwrap_or(InterpolationMethod::LogLinear),
                extrapolation: Extrapolation::FlatForward,
                day_count: req.day_count.unwrap_or(DayCount::Act365F),
                kind: CurveValueKind::DiscountFactor,
            };
            out.push(ValidatedRateCurve {
                spec: RateCurveSpec::new(curve_spec, convention.index.clone()),
                initial_values: sorted_init,
                instruments: sorted_inst,
            });
        }
    }
}

pub(crate) fn default_rfr_index_for_currency(currency: Currency) -> Option<&'static str> {
    match currency.code().as_str() {
        "USD" => Some("USD.SOFR"),
        "EUR" => Some("EUR.ESTR"),
        "GBP" => Some("GBP.SONIA"),
        "JPY" => Some("JPY.TONA"),
        "CHF" => Some("CHF.SARON"),
        "CAD" => Some("CAD.CORRA"),
        "AUD" => Some("AUD.AONIA"),
        "NZD" => Some("NZD.NZIONA"),
        "SEK" => Some("SEK.SIOR"),
        "NOK" => Some("NOK.NOWA"),
        "HKD" => Some("HKD.HONIA"),
        "SGD" => Some("SGD.SORA"),
        "CNY" => Some("CNY.FR007"),
        "KRW" => Some("KRW.KOFR"),
        "THB" => Some("THB.THOR"),
        _ => None,
    }
}

fn resolve_pillar_date(
    valuation: Date,
    pillar_raw: &str,
    calendar: Option<&tenorquant_core::Calendar>,
) -> std::result::Result<Date, String> {
    let trimmed = pillar_raw.trim();
    if trimmed.len() == 10 && trimmed.as_bytes().get(4) == Some(&b'-') {
        return trimmed.parse::<Date>().map_err(|e| e.to_string());
    }
    let tenor: Tenor = trimmed
        .parse()
        .map_err(|e: tenorquant_core::Error| e.to_string())?;
    let unadjusted = tenor.add_to(valuation).map_err(|e| e.to_string())?;
    if let Some(cal) = calendar {
        cal.adjust(unadjusted, BusinessDayConvention::ModifiedFollowing)
            .map_err(|e| e.to_string())
    } else {
        Ok(unadjusted)
    }
}

type DirectRateValidationAcc<'a> = (
    &'a mut ValidationReport,
    &'a mut BTreeSet<Currency>,
    &'a mut BTreeSet<IndexId>,
    &'a mut Vec<ValidatedDirectRateCurve>,
);

fn build_validated_direct_rate_curve(
    req: &RequestedDirectRateCurve,
    path: &str,
    valuation: Date,
    reference: &ReferenceData,
    quotes: &Quotes,
    acc: DirectRateValidationAcc<'_>,
) {
    let (validation, calibrated_currencies, calibrated_indices, out) = acc;
    if req.pillars.is_empty() {
        validation.push(format!("{path}.pillars"), "at least one pillar is required");
        return;
    }
    let Ok(curve_id) = CurveId::new(req.curve_id.trim()) else {
        validation.push(
            format!("{path}.curve_id"),
            format!("invalid curve identifier {:?}", req.curve_id),
        );
        return;
    };
    let parsed_currency = match &req.currency {
        Some(ccy_raw) if !ccy_raw.trim().is_empty() => match Currency::new(ccy_raw.trim()) {
            Ok(c) => Some(c),
            Err(err) => {
                validation.push(format!("{path}.currency"), err.to_string());
                return;
            }
        },
        _ => None,
    };
    let mut route_indices = Vec::new();
    if let Some(idx_raw) = &req.route_index
        && !idx_raw.trim().is_empty()
    {
        match idx_raw.trim().parse::<IndexId>() {
            Ok(idx) => {
                calibrated_indices.insert(idx.clone());
                route_indices.push(idx);
            }
            Err(err) => {
                validation.push(format!("{path}.route_index"), err.to_string());
                return;
            }
        }
    } else if let Some(ccy) = parsed_currency
        && req.is_discount_default
        && let Some(default_rfr) = default_rfr_index_for_currency(ccy)
        && let Ok(idx) = default_rfr.parse::<IndexId>()
        && !calibrated_indices.contains(&idx)
    {
        calibrated_indices.insert(idx.clone());
        route_indices.push(idx);
    }

    let assign_discount_ccy = if let Some(ccy) = parsed_currency {
        if req.is_discount_default {
            if !calibrated_currencies.insert(ccy) {
                validation.push(
                    format!("{path}.currency"),
                    format!("duplicate default discount curve for {ccy}; set is_discount_default = false for secondary curves"),
                );
                return;
            }
            Some(ccy)
        } else {
            None
        }
    } else {
        None
    };

    let day_count = req.day_count.unwrap_or(DayCount::Act365F);
    let cal_opt = parsed_currency
        .and_then(|c| default_calendar_for_currency(c).parse::<CalendarId>().ok())
        .and_then(|cid| reference.calendar(&cid).ok());
    let prefix = match req.input_kind {
        DirectRateInputKind::ZeroRate => "ZERO",
        DirectRateInputKind::DiscountFactor => "DF",
    };

    let mut zipped = Vec::new();
    for (p_idx, pillar_raw) in req.pillars.iter().enumerate() {
        let p_path = format!("{path}.pillars[{p_idx}]");
        let node_date = match resolve_pillar_date(valuation, pillar_raw, cal_opt) {
            Ok(d) => d,
            Err(msg) => {
                validation.push(&p_path, msg);
                continue;
            }
        };
        if node_date <= valuation {
            validation.push(&p_path, "curve pillar date must strictly follow valuation");
            continue;
        }
        let Ok(yf) = day_count.year_fraction(valuation, node_date, DayCountContext::default())
        else {
            validation.push(&p_path, "failed to compute pillar year fraction");
            continue;
        };
        if yf <= 0.0 {
            validation.push(&p_path, "pillar year fraction must be positive");
            continue;
        }
        let shorthand = format!("{prefix}:{}:{}", curve_id, pillar_raw.trim());
        let Ok(q_key) = parse_shorthand_key(&shorthand) else {
            validation.push(&p_path, format!("invalid direct curve quote {shorthand}"));
            continue;
        };
        let Some(q) = quotes.snapshot().quote(&q_key) else {
            validation.push(&p_path, format!("missing required quote {shorthand}"));
            continue;
        };
        let init_df = match req.input_kind {
            DirectRateInputKind::DiscountFactor => {
                if !q.value.is_finite() || q.value <= 0.0 {
                    validation.push(
                        &p_path,
                        format!("discount factor {shorthand} must be positive"),
                    );
                    continue;
                }
                q.value
            }
            DirectRateInputKind::ZeroRate => match req.compounding {
                ZeroCompoundingKind::Continuous => (-q.value * yf).exp(),
                ZeroCompoundingKind::Annual => (1.0 + q.value).max(0.05).powf(-yf),
                ZeroCompoundingKind::SemiAnnual => (1.0 + 0.5 * q.value).max(0.05).powf(-2.0 * yf),
                ZeroCompoundingKind::Simple => 1.0 / (1.0 + q.value * yf).max(0.05),
            },
        }
        .clamp(1e-4, 2.0);
        let inst = DirectRatePillarInstrument {
            curve_id: curve_id.clone(),
            node_date,
            year_fraction: yf,
            input_kind: req.input_kind,
            compounding: req.compounding,
            quote_key: q_key,
        };
        zipped.push((node_date, init_df, inst));
    }

    if zipped.len() == req.pillars.len() {
        zipped.sort_by_key(|(d, _, _)| *d);
        if zipped.windows(2).any(|w| w[0].0 >= w[1].0) {
            validation.push(
                format!("{path}.pillars"),
                "direct curve pillars map to duplicate or non-increasing dates",
            );
            return;
        }
        let mut nodes = vec![valuation];
        let mut inits = Vec::with_capacity(zipped.len());
        let mut insts = Vec::with_capacity(zipped.len());
        for (d, v, inst) in zipped {
            nodes.push(d);
            inits.push(v);
            insts.push(inst);
        }
        let spec = CurveSpec {
            schema_version: 1,
            id: curve_id,
            currency: assign_discount_ccy,
            valuation_date: valuation,
            nodes,
            interpolation: req
                .interpolation
                .clone()
                .unwrap_or(InterpolationMethod::LogLinear),
            extrapolation: Extrapolation::FlatForward,
            day_count,
            kind: CurveValueKind::DiscountFactor,
        };
        out.push(ValidatedDirectRateCurve {
            spec,
            route_indices,
            initial_values: inits,
            instruments: insts,
        });
    }
}

type IborValidationAcc<'a> = (
    &'a mut ValidationReport,
    &'a mut Diagnostics,
    &'a mut BTreeSet<Currency>,
    &'a mut BTreeSet<IndexId>,
    &'a mut Vec<ValidatedIborCurve>,
);

fn build_validated_ibor_curve(
    req: &RequestedIborCurve,
    path: &str,
    valuation: Date,
    reference: &ReferenceData,
    quotes: &Quotes,
    allow_provisional: bool,
    acc: IborValidationAcc<'_>,
) {
    let (validation, diagnostics, calibrated_currencies, calibrated_indices, out) = acc;
    if req.tenors.is_empty() {
        validation.push(format!("{path}.tenors"), "at least one tenor is required");
        return;
    }
    let Ok(conv_id) = req.convention.parse() else {
        validation.push(
            format!("{path}.convention"),
            format!("invalid convention identifier {:?}", req.convention),
        );
        return;
    };
    let Ok(convention) = reference.get::<InstrumentConventionCatalogue>(&conv_id) else {
        validation.push(
            format!("{path}.convention"),
            format!("unknown rates convention {}", req.convention),
        );
        return;
    };
    enforce_convention_verification(
        convention.status,
        "rates convention",
        convention.id.as_str(),
        &format!("{path}.convention"),
        allow_provisional,
        validation,
        diagnostics,
    );
    let Ok(currency) = currency_from_index(&convention.index) else {
        validation.push(
            format!("{path}.convention"),
            format!("cannot resolve currency from index {}", convention.index),
        );
        return;
    };
    let discount_override = match &req.discount_curve {
        Some(raw) if !raw.trim().is_empty() => {
            let trimmed = raw.trim();
            let resolved_name = if let Ok(dc_conv_id) = trimmed.parse::<ConventionId>()
                && let Ok(dc_conv) = reference.get::<InstrumentConventionCatalogue>(&dc_conv_id)
            {
                dc_conv.index.as_str().to_owned()
            } else {
                trimmed.to_owned()
            };
            match CurveId::new(resolved_name) {
                Ok(cid) => Some(cid),
                Err(err) => {
                    validation.push(format!("{path}.discount_curve"), err.to_string());
                    return;
                }
            }
        }
        _ => None,
    };

    // When a domestic OIS discount curve already exists (or an explicit discount_curve is named),
    // `assign_currency = None` keeps OIS as domestic discounting (true Bi-Curve). When no domestic
    // discount curve exists for `currency`, this IBOR curve self-discounts (Mono-Curve cold start).
    let assign_currency =
        if discount_override.is_some() || calibrated_currencies.contains(&currency) {
            None
        } else {
            calibrated_currencies.insert(currency);
            Some(currency)
        };

    let mut zipped = Vec::new();
    let mut seen_tenors = BTreeSet::new();
    for (t_idx, tenor_raw) in req.tenors.iter().enumerate() {
        let t_path = format!("{path}.tenors[{t_idx}]");
        let tenor: Tenor = match tenor_raw.parse() {
            Ok(val) => val,
            Err(error) => {
                validation.push(&t_path, error.to_string());
                continue;
            }
        };
        if !seen_tenors.insert(tenor) {
            validation.push(&t_path, format!("duplicate tenor {tenor}"));
            continue;
        }
        let shorthand = format!("{}:{tenor}", convention.id);
        let Ok(quote_key) = parse_shorthand_key(&shorthand) else {
            validation.push(&t_path, format!("invalid quote shorthand {shorthand}"));
            continue;
        };
        let Some(q) = quotes.snapshot().quote(&quote_key) else {
            validation.push(&t_path, format!("missing required quote {shorthand}"));
            continue;
        };
        let swap = match FixedVsIborSwap::from_convention(
            &convention,
            OisTrade {
                date: valuation,
                tenor,
                fixed_rate: 0.0,
                notional: 1_000_000.0,
                currency,
                pay_fixed: true,
            },
            reference,
        ) {
            Ok(s) => s.with_quote_key(quote_key),
            Err(err) => {
                validation.push(&t_path, err.to_string());
                continue;
            }
        };
        let Ok(float_sched) = reference.make_schedule(&swap.floating.schedule) else {
            validation.push(&t_path, "failed to build IBOR swap floating schedule");
            continue;
        };
        let Some(maturity) = float_sched
            .periods()
            .last()
            .map(|p| p.accrual_end.max(p.payment))
        else {
            validation.push(&t_path, "IBOR swap schedule produced no periods");
            continue;
        };
        let years = DayCount::Act365F
            .year_fraction(valuation, maturity, DayCountContext::default())
            .unwrap_or(1.0);
        let init_df = (-q.value.clamp(-0.02, 0.25) * years)
            .exp()
            .clamp(0.05, 1.05);
        zipped.push((
            maturity,
            init_df,
            BenchmarkIborSwap {
                swap,
                discount_curve_override: discount_override.clone(),
            },
        ));
    }

    if zipped.len() == req.tenors.len() {
        zipped.sort_by_key(|(d, _, _)| *d);
        if zipped.windows(2).any(|w| w[0].0 >= w[1].0) {
            validation.push(
                format!("{path}.tenors"),
                "IBOR tenors map to duplicate or non-increasing maturity dates",
            );
            return;
        }
        let mut nodes = vec![valuation];
        let mut inits = Vec::with_capacity(zipped.len());
        let mut insts = Vec::with_capacity(zipped.len());
        for (d, v, inst) in zipped {
            nodes.push(d);
            inits.push(v);
            insts.push(inst);
        }
        if let Ok(curve_id) = CurveId::new(convention.index.as_str()) {
            calibrated_indices.insert(convention.index.clone());
            let curve_spec = CurveSpec {
                schema_version: 1,
                id: curve_id,
                currency: assign_currency,
                valuation_date: valuation,
                nodes,
                interpolation: req
                    .interpolation
                    .clone()
                    .unwrap_or(InterpolationMethod::LogLinear),
                extrapolation: Extrapolation::FlatForward,
                day_count: DayCount::Act365F,
                kind: CurveValueKind::DiscountFactor,
            };
            out.push(ValidatedIborCurve {
                spec: RateCurveSpec::new(curve_spec, convention.index.clone()),
                initial_values: inits,
                instruments: insts,
            });
        }
    }
}

type XcsValidationAcc<'a> = (
    &'a BTreeSet<Currency>,
    &'a BTreeSet<CurrencyPair>,
    &'a mut ValidationReport,
    &'a mut Diagnostics,
    &'a mut Vec<ValidatedXcsCurve>,
);

fn build_validated_xcs_curve(
    req: &RequestedXcsCurve,
    path: &str,
    valuation: Date,
    reference: ReferenceData,
    quotes: &Quotes,
    allow_provisional: bool,
    acc: XcsValidationAcc<'_>,
) -> Result<ReferenceData> {
    let (calibrated_currencies, calibrated_fx, validation, diagnostics, out) = acc;
    if req.tenors.is_empty() {
        validation.push(format!("{path}.tenors"), "at least one tenor is required");
        return Ok(reference);
    }
    let Ok(base_id) = req.base_ois_convention.parse() else {
        validation.push(format!("{path}.base"), "invalid base OIS convention ID");
        return Ok(reference);
    };
    let Ok(quote_id) = req.quote_ois_convention.parse() else {
        validation.push(format!("{path}.quote"), "invalid quote OIS convention ID");
        return Ok(reference);
    };
    let Ok(base_conv) = reference.get::<InstrumentConventionCatalogue>(&base_id) else {
        validation.push(
            format!("{path}.base"),
            format!("unknown base OIS convention {}", req.base_ois_convention),
        );
        return Ok(reference);
    };
    let Ok(quote_conv) = reference.get::<InstrumentConventionCatalogue>(&quote_id) else {
        validation.push(
            format!("{path}.quote"),
            format!("unknown quote OIS convention {}", req.quote_ois_convention),
        );
        return Ok(reference);
    };
    enforce_convention_verification(
        base_conv.status,
        "rates convention",
        base_conv.id.as_str(),
        &format!("{path}.base"),
        allow_provisional,
        validation,
        diagnostics,
    );
    enforce_convention_verification(
        quote_conv.status,
        "rates convention",
        quote_conv.id.as_str(),
        &format!("{path}.quote"),
        allow_provisional,
        validation,
        diagnostics,
    );
    let base_ccy = currency_from_index(&base_conv.index)?;
    let quote_ccy = currency_from_index(&quote_conv.index)?;
    let pair = match CurrencyPair::new(base_ccy, quote_ccy) {
        Ok(val) => val,
        Err(error) => {
            validation.push(path, error.to_string());
            return Ok(reference);
        }
    };
    if !calibrated_currencies.contains(&base_ccy) {
        validation.push(
            format!("{path}.base"),
            format!("missing parent domestic rate curve for {base_ccy}"),
        );
    }
    if !calibrated_currencies.contains(&quote_ccy) {
        validation.push(
            format!("{path}.quote"),
            format!("missing parent domestic rate curve for {quote_ccy}"),
        );
    }
    if !calibrated_fx.contains(&pair) {
        validation.push(
            format!("{path}.fx_spot"),
            format!("missing parent FX spot stage for {}", pair.code()),
        );
    }
    let profile = reference.get::<ClearingProfileCatalogue>(&"INTERDEALER.RFR.XCS.2D".parse()?)?;
    let spot_val = parse_shorthand_key(&format!("FX.SPOT:{}", pair.code()))
        .ok()
        .and_then(|k| quotes.snapshot().quote(&k))
        .map_or(1.0, |q| q.value);

    let mut current_ref = reference;
    let mut zipped = Vec::new();
    for (t_idx, tenor_raw) in req.tenors.iter().enumerate() {
        let t_path = format!("{path}.tenors[{t_idx}]");
        let tenor: Tenor = match tenor_raw.parse() {
            Ok(val) => val,
            Err(error) => {
                validation.push(&t_path, error.to_string());
                continue;
            }
        };
        let shorthand = format!("{}.XCS:{tenor}", pair.code());
        let Ok(q_key) = parse_shorthand_key(&shorthand) else {
            validation.push(&t_path, format!("invalid XCS quote key {shorthand}"));
            continue;
        };
        if quotes.snapshot().quote(&q_key).is_none() {
            validation.push(&t_path, format!("missing required quote {shorthand}"));
            continue;
        }
        let (mut swap, updated_ref) = CrossCurrencySwap::from_rfr_conventions(
            &base_conv,
            &quote_conv,
            RfrXcsTrade {
                date: valuation,
                tenor,
                frequency: Frequency::Quarterly,
                pair,
                base_notional: 1_000_000.0,
                initial_fx_rate: spot_val.max(1e-6),
                base_spread: 0.0,
                spread_handling: SpreadHandling::FlatCompounding,
                exchange_notionals: true,
                pay_base: false,
            },
            &profile,
            &current_ref,
        )?;
        current_ref = updated_ref;
        swap.quote_key = q_key;
        let sched = current_ref.make_schedule(&swap.base_leg.schedule)?;
        let Some(maturity) = sched.periods().last().map(|p| p.payment) else {
            validation.push(&t_path, "XCS schedule produced no periods");
            continue;
        };
        let years = DayCount::Act365F
            .year_fraction(valuation, maturity, DayCountContext::default())
            .unwrap_or(1.0);
        zipped.push((maturity, (-0.03 * years).exp(), swap));
    }

    if zipped.len() == req.tenors.len() {
        zipped.sort_by_key(|(d, _, _)| *d);
        let mut nodes = vec![valuation];
        let mut inits = Vec::new();
        let mut swaps = Vec::new();
        for (d, v, s) in zipped {
            nodes.push(d);
            inits.push(v);
            swaps.push(s);
        }
        let spec = CurveSpec {
            schema_version: 1,
            id: CurveId::new(format!("{}.XCS.DISC", pair.code()))?,
            currency: None,
            valuation_date: valuation,
            nodes,
            interpolation: req
                .interpolation
                .clone()
                .unwrap_or(InterpolationMethod::LogLinear),
            extrapolation: Extrapolation::FlatForward,
            day_count: DayCount::Act365F,
            kind: CurveValueKind::DiscountFactor,
        };
        out.push(ValidatedXcsCurve {
            spec,
            cashflow_currency: base_ccy,
            collateral_currency: quote_ccy,
            initial_values: inits,
            instruments: swaps,
        });
    }
    Ok(current_ref)
}

type CdsValidationAcc<'a> = (
    &'a BTreeSet<Currency>,
    &'a mut ValidationReport,
    &'a mut Diagnostics,
    &'a mut Vec<ValidatedCdsCurve>,
);

fn build_validated_cds_curve(
    req: &RequestedCdsCurve,
    path: &str,
    valuation: Date,
    reference: &ReferenceData,
    quotes: &Quotes,
    allow_provisional: bool,
    acc: CdsValidationAcc<'_>,
) {
    let (calibrated_currencies, validation, diagnostics, out) = acc;
    if req.terms.is_empty() {
        validation.push(format!("{path}.terms"), "at least one term is required");
        return;
    }
    if !req.coupon.is_finite() || req.coupon < 0.0 {
        validation.push(
            format!("{path}.coupon"),
            "running coupon must be non-negative",
        );
    }
    if !req.recovery_rate.is_finite() || !(0.0..1.0).contains(&req.recovery_rate) {
        validation.push(
            format!("{path}.recovery_rate"),
            "recovery rate must lie in [0, 1)",
        );
    }
    let key = match parse_credit_curve_key(&req.credit_id) {
        Ok(k) => k,
        Err(msg) => {
            validation.push(format!("{path}.credit_id"), msg);
            return;
        }
    };
    if !calibrated_currencies.contains(&key.currency) {
        validation.push(
            format!("{path}.currency"),
            format!("missing parent discount curve for {}", key.currency),
        );
    }
    let convention = if let Ok(fact) = entity_credit_fact(reference, &key.entity) {
        enforce_convention_verification(
            fact.status,
            "entity credit fact",
            fact.entity.as_str(),
            &format!("{path}.credit_id"),
            allow_provisional,
            validation,
            diagnostics,
        );
        match cds_legal_convention(reference, &fact.legal_convention) {
            Ok(legal) => {
                enforce_convention_verification(
                    legal.status,
                    "CDS legal convention",
                    legal.id.as_str(),
                    &format!("{path}.credit_id"),
                    allow_provisional,
                    validation,
                    diagnostics,
                );
                legal.to_standard_cds_convention()
            }
            Err(err) => {
                validation.push(format!("{path}.credit_id"), err.to_string());
                return;
            }
        }
    } else {
        let cal_id = default_calendar_for_currency(key.currency);
        let Ok(cal) = cal_id.parse::<CalendarId>() else {
            validation.push(format!("{path}.currency"), "invalid CDS calendar");
            return;
        };
        if reference.calendar(&cal).is_err() {
            validation.push(
                format!("{path}.currency"),
                format!("missing calendar {cal} in reference data"),
            );
            return;
        }
        StandardCdsConvention {
            calendar: cal,
            currency: key.currency,
            premium_day_count: DayCount::Act360,
            discount_day_count: DayCount::Act365F,
            cash_settlement_days: 3,
        }
    };

    let conv_str = credit_convention_id(&key);
    let mut zipped = Vec::new();
    for (t_idx, term_raw) in req.terms.iter().enumerate() {
        let t_path = format!("{path}.terms[{t_idx}]");
        let maturity = match resolve_cds_maturity(valuation, term_raw) {
            Ok(d) => d,
            Err(msg) => {
                validation.push(&t_path, msg);
                continue;
            }
        };
        let shorthand = if req.use_upfront {
            format!("{conv_str}:{term_raw}:{:.0}bp:upfront", req.coupon * 1e4)
        } else {
            format!("{conv_str}:{term_raw}")
        };
        let Ok(q_key) = parse_shorthand_key(&shorthand) else {
            validation.push(&t_path, format!("invalid CDS quote shorthand {shorthand}"));
            continue;
        };
        let years = DayCount::Act365F
            .year_fraction(valuation, maturity, DayCountContext::default())
            .unwrap_or(1.0);
        let lgd = (1.0 - req.recovery_rate).max(0.1);
        let spread_val = match quotes.snapshot().quote(&q_key) {
            Some(q) if req.use_upfront && q.value.is_finite() && q.value < lgd => {
                (req.coupon + q.value / (0.85 * years.max(0.25))).clamp(1e-4, 0.5)
            }
            Some(q) if !req.use_upfront && q.value > 0.0 => q.value,
            Some(q) => {
                validation.push(
                    &t_path,
                    format!("invalid CDS quote {shorthand} value {}", q.value),
                );
                continue;
            }
            None => {
                validation.push(&t_path, format!("missing required quote {shorthand}"));
                continue;
            }
        };
        let cds = StandardCds {
            credit: key.clone(),
            convention: convention.clone(),
            trade_date: valuation,
            maturity,
            notional: 10_000_000.0,
            coupon: req.coupon,
            recovery_rate: req.recovery_rate,
            side: ProtectionSide::Buyer,
            quote_key: q_key,
        };
        let approx_surv = (-(spread_val / lgd).clamp(1e-4, 0.5) * years).exp();
        zipped.push((maturity, approx_surv, cds));
    }

    if zipped.len() == req.terms.len() {
        zipped.sort_by_key(|(d, _, _)| *d);
        if zipped.windows(2).any(|w| w[0].0 >= w[1].0) {
            validation.push(
                format!("{path}.terms"),
                "CDS terms map to duplicate or non-increasing IMM maturities",
            );
            return;
        }
        // Guarantee strictly decreasing initial survival probabilities so SurvivalCurve::new accepts step 0.
        let mut nodes = vec![valuation];
        let mut inits = Vec::new();
        let mut insts = Vec::new();
        let mut prev = 0.9999_f64;
        for (d, raw_s, cds) in zipped {
            let clamped = raw_s.min(prev - 1e-4).max(0.05);
            prev = clamped;
            nodes.push(d);
            inits.push(clamped);
            insts.push(cds);
        }
        if let Ok(curve_id) = CurveId::new(conv_str) {
            let spec = CurveSpec {
                schema_version: 1,
                id: curve_id,
                currency: None,
                valuation_date: valuation,
                nodes,
                interpolation: InterpolationMethod::LogLinear,
                extrapolation: Extrapolation::FlatForward,
                day_count: DayCount::Act365F,
                kind: CurveValueKind::SurvivalProbability,
            };
            out.push(ValidatedCdsCurve {
                spec,
                key,
                initial_values: inits,
                instruments: insts,
            });
        }
    }
}

pub(crate) fn default_calendar_for_currency(currency: Currency) -> &'static str {
    match currency.code().as_str() {
        "EUR" => "EUR.TARGET",
        "GBP" => "GB.LONDON",
        "JPY" => "JP.TOKYO",
        "CHF" => "CH.ZURICH",
        "CAD" => "CANADA.SETTLEMENT",
        "AUD" => "AUSTRALIA.SETTLEMENT",
        "SGD" => "SG.SINGAPORE",
        "HKD" => "HK.HONGKONG",
        _ => "US.SETTLEMENT",
    }
}

fn align_snapshot_version(quotes: &Quotes, target_version: &str) -> Result<Quotes> {
    if quotes.snapshot().reference_data_version() == target_version {
        return Ok(quotes.clone());
    }
    let mut doc = quotes.snapshot().document();
    doc.reference_data_version = target_version.to_owned();
    doc.hash.clear();
    let json = serde_json::to_string(&doc)
        .map_err(|error| tenorquant_data::Error::Json(error.to_string()))?;
    Quotes::from_snapshot_json(&json)
}

type SwaptionValidationAcc<'a> = (
    &'a BTreeSet<Currency>,
    &'a mut ValidationReport,
    &'a mut Diagnostics,
    &'a mut Vec<ValidatedSwaptionCube>,
);

fn build_validated_swaption_cube(
    req: &RequestedSwaptionAtmCube,
    path: &str,
    valuation: Date,
    reference: &ReferenceData,
    quotes: &Quotes,
    allow_provisional: bool,
    acc: SwaptionValidationAcc<'_>,
) {
    let (calibrated_currencies, validation, diagnostics, out) = acc;
    if req.expiries.is_empty() || req.swap_tenors.is_empty() {
        validation.push(
            path,
            "swaption cube requires non-empty expiries and swap_tenors",
        );
        return;
    }
    let Ok(conv_id) = req.convention.parse() else {
        validation.push(format!("{path}.convention"), "invalid convention ID");
        return;
    };
    let Ok(convention) = reference.get::<InstrumentConventionCatalogue>(&conv_id) else {
        validation.push(
            format!("{path}.convention"),
            format!("unknown rates convention {}", req.convention),
        );
        return;
    };
    enforce_convention_verification(
        convention.status,
        "rates convention",
        convention.id.as_str(),
        &format!("{path}.convention"),
        allow_provisional,
        validation,
        diagnostics,
    );
    let Ok(currency) = currency_from_index(&convention.index) else {
        validation.push(format!("{path}.convention"), "cannot resolve currency");
        return;
    };
    if !calibrated_currencies.contains(&currency) {
        validation.push(
            format!("{path}.currency"),
            format!("missing parent rate curve for {currency}"),
        );
    }
    let measure_suffix = match req.model {
        VolatilityModel::Normal => "",
        VolatilityModel::Black76 | VolatilityModel::ShiftedBlack76 { .. } => ":lognormal_vol",
    };

    let mut parsed_exp = Vec::new();
    for (e_idx, e_raw) in req.expiries.iter().enumerate() {
        match e_raw.parse::<Tenor>() {
            Ok(t) => parsed_exp.push((e_raw.as_str(), t)),
            Err(err) => validation.push(format!("{path}.expiries[{e_idx}]"), err.to_string()),
        }
    }
    let mut parsed_ten = Vec::new();
    for (t_idx, t_raw) in req.swap_tenors.iter().enumerate() {
        match t_raw.parse::<Tenor>() {
            Ok(t) => parsed_ten.push((t_raw.as_str(), t)),
            Err(err) => validation.push(format!("{path}.swap_tenors[{t_idx}]"), err.to_string()),
        }
    }
    if parsed_exp.len() != req.expiries.len() || parsed_ten.len() != req.swap_tenors.len() {
        return;
    }

    let mut exp_years = Vec::with_capacity(parsed_exp.len());
    let mut ten_years = Vec::with_capacity(parsed_ten.len());
    let mut initial_values = Vec::new();
    let mut instruments = Vec::new();

    for (r_idx, (e_str, e_tenor)) in parsed_exp.iter().enumerate() {
        for (c_idx, (t_str, s_tenor)) in parsed_ten.iter().enumerate() {
            let shorthand = format!("SWAPTION:{}:{e_str}x{t_str}{measure_suffix}", convention.id);
            let Ok(q_key) = parse_shorthand_key(&shorthand) else {
                validation.push(path, format!("invalid swaption shorthand {shorthand}"));
                continue;
            };
            let Some(q) = quotes.snapshot().quote(&q_key) else {
                validation.push(path, format!("missing required quote {shorthand}"));
                continue;
            };
            if q.value <= 0.0 {
                validation.push(path, format!("swaption vol {shorthand} must be positive"));
                continue;
            }
            let Ok(swaption) = Swaption::from_convention(
                &convention,
                SwaptionTrade {
                    trade_date: valuation,
                    expiry_tenor: *e_tenor,
                    swap_tenor: *s_tenor,
                    notional: 1_000_000.0,
                    strike: SwaptionStrike::Atm,
                    payer: true,
                    long: true,
                    settlement: SwaptionSettlement::Physical,
                },
                currency,
                reference,
            ) else {
                validation.push(path, "failed to construct ATM calibration swaption");
                continue;
            };
            let Ok(e_yf) = DayCount::Act365F.year_fraction(
                valuation,
                swaption.exercise_date,
                DayCountContext::default(),
            ) else {
                validation.push(path, "failed to compute swaption expiry year fraction");
                continue;
            };
            if c_idx == 0 {
                exp_years.push(e_yf);
            }
            if r_idx == 0 {
                ten_years.push(swaption.swap_tenor_years);
            }
            initial_values.push(q.value);
            instruments.push(swaption.with_quote_key(q_key));
        }
    }

    if instruments.len() == parsed_exp.len() * parsed_ten.len() {
        if exp_years.windows(2).any(|w| w[0] >= w[1]) || ten_years.windows(2).any(|w| w[0] >= w[1])
        {
            validation.push(
                path,
                "swaption cube expiries and swap_tenors must be strictly ascending",
            );
            return;
        }
        out.push(ValidatedSwaptionCube {
            spec: SwaptionAtmCubeSpec {
                convention: convention.id.clone(),
                valuation,
                model: req.model,
                day_count: DayCount::Act365F,
                expiries: exp_years,
                swap_tenors: ten_years,
            },
            initial_values,
            instruments,
        });
    }
}

type CapletValidationAcc<'a> = (
    &'a BTreeSet<Currency>,
    &'a mut ValidationReport,
    &'a mut Diagnostics,
    &'a mut Vec<ValidatedCapletSurface>,
);

fn build_validated_caplet_surface(
    req: &RequestedCapletSurface,
    path: &str,
    valuation: Date,
    reference: &ReferenceData,
    quotes: &Quotes,
    allow_provisional: bool,
    acc: CapletValidationAcc<'_>,
) {
    let (calibrated_currencies, validation, diagnostics, out) = acc;
    if req.tenors.is_empty() || !req.strike.is_finite() {
        validation.push(
            path,
            "caplet surface requires non-empty tenors and a finite strike",
        );
        return;
    }
    let Ok(conv_id) = req.convention.parse() else {
        validation.push(format!("{path}.convention"), "invalid convention ID");
        return;
    };
    let Ok(convention) = reference.get::<InstrumentConventionCatalogue>(&conv_id) else {
        validation.push(
            format!("{path}.convention"),
            format!("unknown rates convention {}", req.convention),
        );
        return;
    };
    enforce_convention_verification(
        convention.status,
        "rates convention",
        convention.id.as_str(),
        &format!("{path}.convention"),
        allow_provisional,
        validation,
        diagnostics,
    );
    let Ok(currency) = currency_from_index(&convention.index) else {
        validation.push(format!("{path}.convention"), "cannot resolve currency");
        return;
    };
    if !calibrated_currencies.contains(&currency) {
        validation.push(
            format!("{path}.currency"),
            format!("missing parent rate curve for {currency}"),
        );
    }
    let measure_suffix = match req.model {
        VolatilityModel::Normal => "",
        VolatilityModel::Black76 | VolatilityModel::ShiftedBlack76 { .. } => ":lognormal_vol",
    };

    let mut expiries = Vec::new();
    let mut initial_values = Vec::new();
    let mut instruments = Vec::new();

    for (t_idx, t_raw) in req.tenors.iter().enumerate() {
        let t_path = format!("{path}.tenors[{t_idx}]");
        let tenor: Tenor = match t_raw.parse() {
            Ok(t) => t,
            Err(err) => {
                validation.push(&t_path, err.to_string());
                continue;
            }
        };
        let shorthand = format!(
            "CAP:{}:{tenor}:{}{measure_suffix}",
            convention.id, req.strike
        );
        let Ok(q_key) = parse_shorthand_key(&shorthand) else {
            validation.push(&t_path, format!("invalid cap shorthand {shorthand}"));
            continue;
        };
        let Some(q) = quotes.snapshot().quote(&q_key) else {
            validation.push(&t_path, format!("missing required quote {shorthand}"));
            continue;
        };
        if q.value <= 0.0 {
            validation.push(&t_path, format!("cap vol {shorthand} must be positive"));
            continue;
        }
        let Ok((cap, final_exp)) = build_convention_cap_floor(
            &convention,
            (valuation, tenor, 1_000_000.0, currency, true),
            CapFloorKind::Cap { strike: req.strike },
            q_key,
            reference,
        ) else {
            validation.push(&t_path, "failed to construct calibration cap");
            continue;
        };
        expiries.push(final_exp);
        initial_values.push(q.value);
        instruments.push(cap);
    }

    if instruments.len() == req.tenors.len() {
        if expiries.windows(2).any(|w| w[0] >= w[1]) {
            validation.push(path, "cap tenors must map to strictly ascending expiries");
            return;
        }
        out.push(ValidatedCapletSurface {
            spec: CapletSurfaceSpec {
                index: convention.index.clone(),
                valuation,
                model: req.model,
                day_count: DayCount::Act365F,
                expiries,
                strikes: None,
            },
            initial_values,
            instruments,
        });
    }
}

pub(crate) fn build_convention_cap_floor(
    convention: &InstrumentConvention,
    sizing: (Date, Tenor, f64, Currency, bool),
    kind: CapFloorKind,
    quote_key: QuoteKey,
    reference: &ReferenceData,
) -> tenorquant_market::Result<(CapFloor, f64)> {
    let (trade_date, tenor, notional, currency, long) = sizing;
    let cal = reference.calendar(&convention.accrual_calendar)?;
    let spot = cal.add_business_days(trade_date, convention.spot_lag)?;
    let termination = tenor.add_to(spot)?;
    let is_rfr = convention.rfr_fixing.is_some();
    let schedule_spec = ScheduleSpec {
        effective_date: spot,
        termination_date: termination,
        frequency: convention.floating_frequency,
        roll: convention.roll,
        business_day_convention: convention.business_day_convention,
        accrual_calendar: convention.accrual_calendar.clone(),
        payment_calendar: convention.payment_calendar.clone(),
        payment_lag: convention.payment_lag,
        fixing_offset: if is_rfr { 0 } else { -convention.spot_lag },
        generation: GenerationDirection::Backward,
        stub: StubConvention::Short,
    };
    let schedule = reference.make_schedule(&schedule_spec)?;
    let last = schedule.periods().last().ok_or_else(|| {
        tenorquant_market::Error::InvalidSpecification("empty cap schedule".into())
    })?;
    let (observation, final_exp) = match &convention.rfr_fixing {
        Some(fixing) => {
            let t_s = DayCount::Act365F.year_fraction(
                trade_date,
                last.accrual_start,
                DayCountContext::default(),
            )?;
            let tau = DayCount::Act365F.year_fraction(
                last.accrual_start,
                last.accrual_end,
                DayCountContext::default(),
            )?;
            (
                CapletObservation::InArrearsRfr {
                    fixing: fixing.clone(),
                },
                t_s + tau / 3.0,
            )
        }
        None => {
            let t_fix = DayCount::Act365F.year_fraction(
                trade_date,
                last.fixing,
                DayCountContext::default(),
            )?;
            (
                CapletObservation::InAdvance {
                    skip_first_period: true,
                },
                t_fix,
            )
        }
    };
    Ok((
        CapFloor {
            schedule: schedule_spec,
            notional,
            index: convention.index.clone(),
            calendar: convention.accrual_calendar.clone(),
            day_count: convention.floating_day_count,
            currency,
            kind,
            observation,
            long,
            quote_key,
        },
        final_exp,
    ))
}

type FxVolValidationAcc<'a> = (
    &'a BTreeSet<Currency>,
    &'a BTreeSet<CurrencyPair>,
    &'a mut ValidationReport,
    &'a mut Diagnostics,
    &'a mut Vec<ValidatedFxVolSurface>,
);

fn build_validated_fx_vol_surface(
    req: &RequestedFxVolSurface,
    path: &str,
    valuation: Date,
    reference: &ReferenceData,
    quotes: &Quotes,
    allow_provisional: bool,
    acc: FxVolValidationAcc<'_>,
) {
    let (calibrated_currencies, calibrated_fx, validation, diagnostics, out) = acc;
    if req.expiries.is_empty() {
        validation.push(
            format!("{path}.expiries"),
            "at least one expiry is required",
        );
        return;
    }
    let pair = match parse_currency_pair(&req.pair) {
        Ok(p) => p,
        Err(msg) => {
            validation.push(format!("{path}.pair"), msg);
            return;
        }
    };
    let Ok(conv_id) = format!("FX.{}.OPT", pair.code()).parse::<ConventionId>() else {
        validation.push(format!("{path}.pair"), "invalid FX option convention ID");
        return;
    };
    let Ok(convention) = reference.get::<FxOptionConventionCatalogue>(&conv_id) else {
        validation.push(
            format!("{path}.pair"),
            format!("missing FX option convention {conv_id} in reference data"),
        );
        return;
    };
    enforce_convention_verification(
        convention.status,
        "FX option convention",
        convention.id.as_str(),
        &format!("{path}.pair"),
        allow_provisional,
        validation,
        diagnostics,
    );
    if !calibrated_currencies.contains(&pair.base) {
        validation.push(
            format!("{path}.pair"),
            format!("missing parent rate curve for {}", pair.base),
        );
    }
    if !calibrated_currencies.contains(&pair.quote) {
        validation.push(
            format!("{path}.pair"),
            format!("missing parent rate curve for {}", pair.quote),
        );
    }
    if !calibrated_fx.contains(&pair) {
        validation.push(
            format!("{path}.pair"),
            format!("missing parent FX spot stage for {}", pair.code()),
        );
    }

    let mut slices = Vec::new();
    for (e_idx, exp_raw) in req.expiries.iter().enumerate() {
        let e_path = format!("{path}.expiries[{e_idx}]");
        let tenor: Tenor = match exp_raw.parse() {
            Ok(t) => t,
            Err(err) => {
                validation.push(&e_path, err.to_string());
                continue;
            }
        };
        let Ok((expiry, delivery)) = convention.dates_for_tenor(valuation, tenor, reference) else {
            validation.push(&e_path, "failed to resolve FX option expiry/delivery dates");
            continue;
        };
        let atm_s = format!("FXOPT:{}:{tenor}:ATM", pair.code());
        let rr_s = format!("FXOPT:{}:{tenor}:25RR", pair.code());
        let bf_s = format!("FXOPT:{}:{tenor}:25BF", pair.code());
        let (Ok(atm_k), Ok(rr_k), Ok(bf_k)) = (
            parse_shorthand_key(&atm_s),
            parse_shorthand_key(&rr_s),
            parse_shorthand_key(&bf_s),
        ) else {
            validation.push(&e_path, "invalid FX option smile shorthand");
            continue;
        };
        let mut slice_ok = true;
        let atm_val = match quotes.snapshot().quote(&atm_k) {
            Some(q) if q.value > 0.0 => q.value,
            Some(_) => {
                validation.push(&e_path, format!("FX ATM vol {atm_s} must be positive"));
                slice_ok = false;
                0.10
            }
            None => {
                validation.push(&e_path, format!("missing required quote {atm_s}"));
                slice_ok = false;
                0.10
            }
        };
        let rr_val = match quotes.snapshot().quote(&rr_k) {
            Some(q) if q.value.is_finite() => q.value,
            _ => {
                validation.push(&e_path, format!("missing required quote {rr_s}"));
                slice_ok = false;
                0.0
            }
        };
        let bf_val = match quotes.snapshot().quote(&bf_k) {
            Some(q) if q.value.is_finite() => q.value,
            _ => {
                validation.push(&e_path, format!("missing required quote {bf_s}"));
                slice_ok = false;
                0.002
            }
        };
        if !slice_ok {
            continue;
        }
        let time = convention
            .volatility_day_count
            .year_fraction(valuation, expiry, DayCountContext::default())
            .unwrap_or(0.25)
            .max(1e-3);
        let init_nu = (bf_val.abs().max(0.002) * 32.0 / (atm_val * time).max(0.02))
            .sqrt()
            .clamp(0.10, 1.50);
        let init_rho = (rr_val / (atm_val * init_nu * time.sqrt()).max(0.02)).clamp(-0.6, 0.6);
        let init_sabr = SabrParameters {
            alpha: atm_val,
            beta: 1.0,
            rho: init_rho,
            nu: init_nu,
        };
        let obs_atm = FxSmileObservable {
            convention_id: convention.id.clone(),
            expiry,
            delivery,
            quote_key: atm_k,
        };
        let obs_rr = FxSmileObservable {
            convention_id: convention.id.clone(),
            expiry,
            delivery,
            quote_key: rr_k,
        };
        let obs_bf = FxSmileObservable {
            convention_id: convention.id.clone(),
            expiry,
            delivery,
            quote_key: bf_k,
        };
        slices.push((expiry, delivery, init_sabr, [obs_atm, obs_rr, obs_bf]));
    }

    if slices.len() == req.expiries.len() {
        slices.sort_by_key(|(exp, _, _, _)| *exp);
        if slices.windows(2).any(|w| w[0].0 >= w[1].0) {
            validation.push(
                format!("{path}.expiries"),
                "FX option expiries must map to strictly ascending dates",
            );
            return;
        }
        let mut expiry_deliveries = Vec::with_capacity(slices.len());
        let mut initial_sabr = Vec::with_capacity(slices.len());
        let mut instruments = Vec::with_capacity(slices.len() * 3);
        for (exp, del, sabr, obs) in slices {
            expiry_deliveries.push((exp, del));
            initial_sabr.push(sabr);
            instruments.extend(obs);
        }
        if let Ok(vol_id) = VolatilityId::new(format!("FX.VOL.{}", pair.code())) {
            out.push(ValidatedFxVolSurface {
                id: vol_id,
                pair,
                valuation_date: valuation,
                day_count: convention.volatility_day_count,
                expiry_deliveries,
                initial_sabr,
                instruments,
            });
        }
    }
}

fn build_validated_direct_credit_curve(
    req: &RequestedDirectCreditCurve,
    path: &str,
    valuation: Date,
    quotes: &Quotes,
    acc: (&mut ValidationReport, &mut Vec<ValidatedDirectCreditCurve>),
) {
    let (validation, out) = acc;
    if req.pillars.is_empty() {
        validation.push(format!("{path}.pillars"), "at least one pillar is required");
        return;
    }
    if !req.recovery_rate.is_finite() || !(0.0..1.0).contains(&req.recovery_rate) {
        validation.push(
            format!("{path}.recovery_rate"),
            "recovery rate must lie in [0, 1)",
        );
        return;
    }
    let key = match parse_credit_curve_key(&req.credit_id) {
        Ok(k) => k,
        Err(msg) => {
            validation.push(format!("{path}.credit_id"), msg);
            return;
        }
    };
    let conv_str = credit_convention_id(&key);
    let Ok(curve_id) = CurveId::new(&conv_str) else {
        validation.push(format!("{path}.credit_id"), "invalid credit curve ID");
        return;
    };
    let credit_short = format!(
        "{}.{}.{}.{}",
        key.entity, key.tier, key.currency, key.doc_clause
    );
    let prefix = match req.input_kind {
        DirectCreditInputKind::HazardRate => "HAZARD",
        DirectCreditInputKind::SurvivalProbability => "SURV",
    };

    let mut zipped = Vec::new();
    for (p_idx, pillar_raw) in req.pillars.iter().enumerate() {
        let p_path = format!("{path}.pillars[{p_idx}]");
        let maturity = match resolve_cds_maturity(valuation, pillar_raw)
            .or_else(|_| resolve_pillar_date(valuation, pillar_raw, None))
        {
            Ok(d) => d,
            Err(msg) => {
                validation.push(&p_path, msg);
                continue;
            }
        };
        if maturity <= valuation {
            validation.push(&p_path, "credit pillar date must strictly follow valuation");
            continue;
        }
        let Ok(yf) =
            DayCount::Act365F.year_fraction(valuation, maturity, DayCountContext::default())
        else {
            validation.push(&p_path, "failed to compute credit pillar year fraction");
            continue;
        };
        let shorthand = format!("{prefix}:{credit_short}:{}", pillar_raw.trim());
        let Ok(q_key) = parse_shorthand_key(&shorthand) else {
            validation.push(&p_path, format!("invalid direct credit quote {shorthand}"));
            continue;
        };
        let Some(q) = quotes.snapshot().quote(&q_key) else {
            validation.push(&p_path, format!("missing required quote {shorthand}"));
            continue;
        };
        let raw_surv = match req.input_kind {
            DirectCreditInputKind::SurvivalProbability => {
                if !q.value.is_finite() || q.value <= 0.0 || q.value > 1.0 {
                    validation.push(
                        &p_path,
                        format!("survival probability {shorthand} must lie in (0, 1]"),
                    );
                    continue;
                }
                q.value
            }
            DirectCreditInputKind::HazardRate => {
                if !q.value.is_finite() || q.value < 0.0 {
                    validation.push(
                        &p_path,
                        format!("hazard rate {shorthand} must be non-negative"),
                    );
                    continue;
                }
                (-q.value * yf).exp()
            }
        };
        let inst = DirectCreditPillarInstrument {
            curve_id: curve_id.clone(),
            node_date: maturity,
            year_fraction: yf,
            input_kind: req.input_kind,
            quote_key: q_key,
        };
        zipped.push((maturity, raw_surv, inst));
    }

    if zipped.len() == req.pillars.len() {
        zipped.sort_by_key(|(d, _, _)| *d);
        if zipped.windows(2).any(|w| w[0].0 >= w[1].0) {
            validation.push(
                format!("{path}.pillars"),
                "direct credit pillars map to duplicate or non-increasing dates",
            );
            return;
        }
        let mut nodes = vec![valuation];
        let mut inits = Vec::with_capacity(zipped.len());
        let mut insts = Vec::with_capacity(zipped.len());
        let mut prev = 0.999999_f64;
        for (d, raw_s, inst) in zipped {
            let clamped = raw_s.min(prev).max(1e-4);
            prev = clamped;
            nodes.push(d);
            inits.push(clamped);
            insts.push(inst);
        }
        let spec = CurveSpec {
            schema_version: 1,
            id: curve_id,
            currency: None,
            valuation_date: valuation,
            nodes,
            interpolation: req
                .interpolation
                .clone()
                .unwrap_or(InterpolationMethod::LogLinear),
            extrapolation: Extrapolation::FlatForward,
            day_count: DayCount::Act365F,
            kind: CurveValueKind::SurvivalProbability,
        };
        out.push(ValidatedDirectCreditCurve {
            spec,
            key,
            recovery_rate: req.recovery_rate,
            initial_values: inits,
            instruments: insts,
        });
    }
}

type FxStrikeVolValidationAcc<'a> = (
    &'a BTreeSet<Currency>,
    &'a BTreeSet<CurrencyPair>,
    &'a mut ValidationReport,
    &'a mut Diagnostics,
    &'a mut Vec<ValidatedFxStrikeVolSurface>,
);

fn build_validated_fx_strike_vol_surface(
    req: &RequestedFxStrikeVolSurface,
    path: &str,
    valuation: Date,
    reference: &ReferenceData,
    quotes: &Quotes,
    allow_provisional: bool,
    acc: FxStrikeVolValidationAcc<'_>,
) {
    let (calibrated_currencies, calibrated_fx, validation, diagnostics, out) = acc;
    if req.expiries.is_empty() {
        validation.push(
            format!("{path}.expiries"),
            "at least one expiry is required",
        );
        return;
    }
    if req.strikes.len() < 3
        || req.strikes.iter().any(|k| !k.is_finite() || *k <= 0.0)
        || req.strikes.windows(2).any(|w| w[0] >= w[1])
    {
        validation.push(
            format!("{path}.strikes"),
            "FX strike vol surface requires >= 3 strictly ascending positive strikes",
        );
        return;
    }
    let pair = match parse_currency_pair(&req.pair) {
        Ok(p) => p,
        Err(msg) => {
            validation.push(format!("{path}.pair"), msg);
            return;
        }
    };
    let Ok(conv_id) = format!("FX.{}.OPT", pair.code()).parse::<ConventionId>() else {
        validation.push(format!("{path}.pair"), "invalid FX option convention ID");
        return;
    };
    let opt_conv = reference.get::<FxOptionConventionCatalogue>(&conv_id).ok();
    if let Some(oc) = &opt_conv {
        enforce_convention_verification(
            oc.status,
            "FX option convention",
            oc.id.as_str(),
            &format!("{path}.pair"),
            allow_provisional,
            validation,
            diagnostics,
        );
    }
    if !calibrated_currencies.contains(&pair.base) {
        validation.push(
            format!("{path}.pair"),
            format!("missing parent rate curve for {}", pair.base),
        );
    }
    if !calibrated_currencies.contains(&pair.quote) {
        validation.push(
            format!("{path}.pair"),
            format!("missing parent rate curve for {}", pair.quote),
        );
    }
    if !calibrated_fx.contains(&pair) {
        validation.push(
            format!("{path}.pair"),
            format!("missing parent FX spot stage for {}", pair.code()),
        );
    }
    let Ok(vol_id) = VolatilityId::new(format!("FX.VOL.{}", pair.code())) else {
        validation.push(format!("{path}.pair"), "invalid FX volatility surface ID");
        return;
    };
    let day_count = opt_conv
        .as_ref()
        .map_or(DayCount::Act365F, |oc| oc.volatility_day_count);

    let mut slices = Vec::new();
    for (e_idx, exp_raw) in req.expiries.iter().enumerate() {
        let e_path = format!("{path}.expiries[{e_idx}]");
        let (expiry, delivery) =
            if exp_raw.trim().len() == 10 && exp_raw.trim().as_bytes().get(4) == Some(&b'-') {
                match exp_raw.trim().parse::<Date>() {
                    Ok(exp) => match fx_settlement_date(reference, &pair, exp) {
                        Ok(del) => (exp, del),
                        Err(err) => {
                            validation.push(&e_path, err.to_string());
                            continue;
                        }
                    },
                    Err(err) => {
                        validation.push(&e_path, err.to_string());
                        continue;
                    }
                }
            } else {
                let tenor: Tenor = match exp_raw.parse() {
                    Ok(t) => t,
                    Err(err) => {
                        validation.push(&e_path, err.to_string());
                        continue;
                    }
                };
                if let Some(oc) = &opt_conv {
                    match oc.dates_for_tenor(valuation, tenor, reference) {
                        Ok(pair_dates) => pair_dates,
                        Err(err) => {
                            validation.push(&e_path, err.to_string());
                            continue;
                        }
                    }
                } else {
                    match resolve_pillar_date(valuation, exp_raw, None).and_then(|exp| {
                        fx_settlement_date(reference, &pair, exp)
                            .map(|del| (exp, del))
                            .map_err(|e| e.to_string())
                    }) {
                        Ok(pair_dates) => pair_dates,
                        Err(msg) => {
                            validation.push(&e_path, msg);
                            continue;
                        }
                    }
                }
            };

        let mut slice_obs = Vec::with_capacity(req.strikes.len());
        let mut mid_vol = 0.10_f64;
        let mid_idx = req.strikes.len() / 2;
        let mut slice_ok = true;
        for (k_idx, &strike) in req.strikes.iter().enumerate() {
            let shorthand = format!("FXSTRIKE:{}:{}:{strike}", pair.code(), exp_raw.trim());
            let Ok(q_key) = parse_shorthand_key(&shorthand) else {
                validation.push(&e_path, format!("invalid FXSTRIKE quote {shorthand}"));
                slice_ok = false;
                continue;
            };
            let Some(q) = quotes.snapshot().quote(&q_key) else {
                validation.push(&e_path, format!("missing required quote {shorthand}"));
                slice_ok = false;
                continue;
            };
            if !q.value.is_finite() || q.value <= 0.0 {
                validation.push(&e_path, format!("FX vol {shorthand} must be positive"));
                slice_ok = false;
                continue;
            }
            if k_idx == mid_idx {
                mid_vol = q.value;
            }
            slice_obs.push(FxStrikeVolObservable {
                surface_id: vol_id.clone(),
                pair,
                expiry,
                delivery,
                strike,
                quote_key: q_key,
            });
        }
        if !slice_ok {
            continue;
        }
        let init_sabr = SabrParameters {
            alpha: mid_vol.clamp(0.01, 2.0),
            beta: 1.0,
            rho: -0.10,
            nu: 0.30,
        };
        slices.push((expiry, delivery, init_sabr, slice_obs));
    }

    if slices.len() == req.expiries.len() {
        slices.sort_by_key(|(exp, _, _, _)| *exp);
        if slices.windows(2).any(|w| w[0].0 >= w[1].0) {
            validation.push(
                format!("{path}.expiries"),
                "FX option expiries must map to strictly ascending dates",
            );
            return;
        }
        let mut expiry_deliveries = Vec::with_capacity(slices.len());
        let mut initial_sabr = Vec::with_capacity(slices.len());
        let mut instruments = Vec::new();
        for (exp, del, sabr, obs) in slices {
            expiry_deliveries.push((exp, del));
            initial_sabr.push(sabr);
            instruments.extend(obs);
        }
        out.push(ValidatedFxStrikeVolSurface {
            id: vol_id,
            pair,
            valuation_date: valuation,
            day_count,
            expiry_deliveries,
            initial_sabr,
            instruments,
        });
    }
}

type EquitySpotValidationAcc<'a> = (
    &'a mut BTreeMap<IndexId, f64>,
    &'a mut ValidationReport,
    &'a mut Diagnostics,
    &'a mut Vec<ValidatedEquitySpot>,
);

fn build_validated_equity_spot(
    index_raw: &str,
    path: &str,
    reference: &ReferenceData,
    quotes: &Quotes,
    allow_provisional: bool,
    acc: EquitySpotValidationAcc<'_>,
) {
    let (calibrated_spots, validation, diagnostics, out) = acc;
    let Ok(index) = index_raw.trim().parse::<IndexId>() else {
        validation.push(
            format!("{path}.index"),
            format!("invalid equity index identifier {index_raw:?}"),
        );
        return;
    };
    match equity_index(reference, &index) {
        Ok(idx_meta) => {
            enforce_convention_verification(
                idx_meta.status,
                "equity index",
                idx_meta.id.as_str(),
                &format!("{path}.index"),
                allow_provisional,
                validation,
                diagnostics,
            );
        }
        Err(_) => match single_stock(reference, &index) {
            Ok(stk_meta) => {
                enforce_convention_verification(
                    stk_meta.status,
                    "single stock",
                    stk_meta.id.as_str(),
                    &format!("{path}.index"),
                    allow_provisional,
                    validation,
                    diagnostics,
                );
            }
            Err(err) => {
                validation.push(format!("{path}.index"), err.to_string());
                return;
            }
        },
    }
    if calibrated_spots.contains_key(&index) {
        validation.push(
            format!("{path}.index"),
            format!("duplicate equity spot index {index}"),
        );
        return;
    }
    let shorthand = format!("EQ.SPOT:{index}");
    let Ok(key) = parse_shorthand_key(&shorthand) else {
        validation.push(
            format!("{path}.quote"),
            format!("invalid quote {shorthand}"),
        );
        return;
    };
    match quotes.snapshot().quote(&key) {
        Some(q) if q.value > 0.0 => {
            calibrated_spots.insert(index.clone(), q.value);
            out.push(ValidatedEquitySpot {
                index: index.clone(),
                initial: q.value,
                instrument: EquitySpotQuote {
                    index,
                    quote_key: key,
                },
            });
        }
        Some(q) => {
            validation.push(
                format!("{path}.quote"),
                format!(
                    "equity spot {shorthand} must be positive, found {}",
                    q.value
                ),
            );
        }
        None => {
            validation.push(
                format!("{path}.quote"),
                format!("missing required quote {shorthand}"),
            );
        }
    }
}

type EquityDivValidationAcc<'a> = (
    &'a BTreeSet<Currency>,
    &'a BTreeMap<IndexId, f64>,
    &'a mut ValidationReport,
    &'a mut Diagnostics,
    &'a mut Vec<ValidatedEquityDivCurve>,
);

fn build_validated_equity_div_curve(
    req: &RequestedEquityDivCurve,
    path: &str,
    valuation: Date,
    reference: &ReferenceData,
    quotes: &Quotes,
    allow_provisional: bool,
    acc: EquityDivValidationAcc<'_>,
) {
    let (calibrated_currencies, calibrated_spots, validation, diagnostics, out) = acc;
    if req.tenors.is_empty() {
        validation.push(format!("{path}.tenors"), "at least one tenor is required");
        return;
    }
    let Ok(index) = req.index.trim().parse::<IndexId>() else {
        validation.push(
            format!("{path}.index"),
            format!("invalid equity index identifier {:?}", req.index),
        );
        return;
    };
    let (eq_currency, eq_calendar) = match equity_index(reference, &index) {
        Ok(idx_meta) => {
            enforce_convention_verification(
                idx_meta.status,
                "equity index",
                idx_meta.id.as_str(),
                &format!("{path}.index"),
                allow_provisional,
                validation,
                diagnostics,
            );
            (idx_meta.currency, idx_meta.calendar.clone())
        }
        Err(_) => match single_stock(reference, &index) {
            Ok(stk_meta) => {
                enforce_convention_verification(
                    stk_meta.status,
                    "single stock",
                    stk_meta.id.as_str(),
                    &format!("{path}.index"),
                    allow_provisional,
                    validation,
                    diagnostics,
                );
                (stk_meta.currency, stk_meta.calendar.clone())
            }
            Err(_) => {
                validation.push(
                    format!("{path}.index"),
                    format!("unknown equity index or single stock {}", req.index),
                );
                return;
            }
        },
    };
    if !calibrated_currencies.contains(&eq_currency) {
        validation.push(
            format!("{path}.currency"),
            format!("missing parent rate curve for {eq_currency}"),
        );
    }
    let spot_val = match calibrated_spots.get(&index) {
        Some(s) => *s,
        None => {
            validation.push(
                format!("{path}.index"),
                format!("missing parent equity_spot stage for {index}"),
            );
            1.0
        }
    };
    for (d_idx, div) in req.discrete_dividends.iter().enumerate() {
        if let Err(err) = div.validate() {
            validation.push(
                format!("{path}.discrete_dividends[{d_idx}]"),
                err.to_string(),
            );
        }
    }
    let Ok(cal) = reference.calendar(&eq_calendar) else {
        validation.push(
            format!("{path}.calendar"),
            format!("missing calendar {eq_calendar}"),
        );
        return;
    };

    let mut zipped = Vec::new();
    for (t_idx, tenor_raw) in req.tenors.iter().enumerate() {
        let t_path = format!("{path}.tenors[{t_idx}]");
        let tenor: Tenor = match tenor_raw.parse() {
            Ok(t) => t,
            Err(err) => {
                validation.push(&t_path, err.to_string());
                continue;
            }
        };
        let Ok(unadj) = tenor.add_to(valuation) else {
            validation.push(&t_path, "failed to advance valuation by tenor");
            continue;
        };
        let Ok(expiry) = cal.adjust(unadj, BusinessDayConvention::ModifiedFollowing) else {
            validation.push(&t_path, "failed to adjust equity forward expiry");
            continue;
        };
        let shorthand = format!("EQ.FWD:{index}:{tenor}");
        let Ok(q_key) = parse_shorthand_key(&shorthand) else {
            validation.push(
                &t_path,
                format!("invalid equity forward shorthand {shorthand}"),
            );
            continue;
        };
        let Some(q) = quotes.snapshot().quote(&q_key) else {
            validation.push(&t_path, format!("missing required quote {shorthand}"));
            continue;
        };
        if q.value <= 0.0 {
            validation.push(
                &t_path,
                format!("equity forward {shorthand} must be positive"),
            );
            continue;
        }
        let years = DayCount::Act365F
            .year_fraction(valuation, expiry, DayCountContext::default())
            .unwrap_or(1.0);
        let init_df_q = (q.value * (-0.03 * years).exp() / spot_val.max(1e-6)).clamp(0.2, 1.5);
        let fwd = IndexForward {
            index: index.clone(),
            currency: eq_currency,
            multiplier: 1.0,
            strike: 0.0,
            expiry,
            settlement: expiry,
            long: true,
            quote_key: q_key,
        };
        zipped.push((expiry, init_df_q, fwd));
    }

    if zipped.len() == req.tenors.len() {
        zipped.sort_by_key(|(d, _, _)| *d);
        if zipped.windows(2).any(|w| w[0].0 >= w[1].0) {
            validation.push(
                format!("{path}.tenors"),
                "equity forward tenors must map to strictly ascending dates",
            );
            return;
        }
        let mut nodes = vec![valuation];
        let mut inits = Vec::new();
        let mut insts = Vec::new();
        for (d, v, f) in zipped {
            nodes.push(d);
            inits.push(v);
            insts.push(f);
        }
        if let Ok(curve_id) = CurveId::new(format!("EQ.DIV.{index}")) {
            let spec = CurveSpec {
                schema_version: 1,
                id: curve_id,
                currency: None,
                valuation_date: valuation,
                nodes,
                interpolation: InterpolationMethod::LogLinear,
                extrapolation: Extrapolation::FlatForward,
                day_count: DayCount::Act365F,
                kind: CurveValueKind::DiscountFactor,
            };
            out.push(ValidatedEquityDivCurve {
                index,
                spec,
                initial_values: inits,
                discrete_dividends: req.discrete_dividends.clone(),
                instruments: insts,
            });
        }
    }
}

type EquityVolValidationAcc<'a> = (
    &'a BTreeSet<Currency>,
    &'a BTreeMap<IndexId, f64>,
    &'a mut ValidationReport,
    &'a mut Diagnostics,
    &'a mut Vec<ValidatedEquityVolSurface>,
);

fn build_validated_equity_vol_surface(
    req: &RequestedEquityVolSurface,
    path: &str,
    valuation: Date,
    reference: &ReferenceData,
    quotes: &Quotes,
    allow_provisional: bool,
    acc: EquityVolValidationAcc<'_>,
) {
    let (calibrated_currencies, calibrated_spots, validation, diagnostics, out) = acc;
    if req.expiries.is_empty() {
        validation.push(
            format!("{path}.expiries"),
            "at least one expiry is required",
        );
        return;
    }
    if req.strikes.len() < 3
        || req.strikes.iter().any(|k| !k.is_finite() || *k <= 0.0)
        || req.strikes.windows(2).any(|w| w[0] >= w[1])
    {
        validation.push(
            format!("{path}.strikes"),
            "SSVI surface requires >= 3 strictly ascending positive strikes",
        );
        return;
    }
    let Ok(contract_id) = req.contract_id.trim().parse::<ConventionId>() else {
        validation.push(format!("{path}.contract_id"), "invalid contract ID");
        return;
    };
    let Ok(contract) = listed_option_contract(reference, &contract_id) else {
        validation.push(
            format!("{path}.contract_id"),
            format!("unknown listed option contract {}", req.contract_id),
        );
        return;
    };
    enforce_convention_verification(
        contract.status,
        "listed option contract",
        contract.id.as_str(),
        &format!("{path}.contract_id"),
        allow_provisional,
        validation,
        diagnostics,
    );
    if let Ok(idx_meta) = equity_index(reference, &contract.underlying) {
        enforce_convention_verification(
            idx_meta.status,
            "equity index",
            idx_meta.id.as_str(),
            &format!("{path}.contract_id"),
            allow_provisional,
            validation,
            diagnostics,
        );
    }
    if !calibrated_currencies.contains(&contract.currency) {
        validation.push(
            format!("{path}.currency"),
            format!("missing parent rate curve for {}", contract.currency),
        );
    }
    if !calibrated_spots.contains_key(&contract.underlying) {
        validation.push(
            format!("{path}.underlying"),
            format!(
                "missing parent equity_spot stage for {}",
                contract.underlying
            ),
        );
    }

    let spot_guess = calibrated_spots
        .get(&contract.underlying)
        .copied()
        .unwrap_or_else(|| req.strikes[req.strikes.len() / 2]);
    let context = MarketContext::new(valuation, Arc::new(reference.clone()));
    let mut slices = Vec::new();
    for (e_idx, exp_raw) in req.expiries.iter().enumerate() {
        let e_path = format!("{path}.expiries[{e_idx}]");
        let expiry = match resolve_equity_contract_expiry(valuation, exp_raw, &contract, reference)
        {
            Ok(d) => d,
            Err(msg) => {
                validation.push(&e_path, msg);
                continue;
            }
        };
        let Ok(time) =
            DayCount::Act365F.year_fraction(valuation, expiry, DayCountContext::default())
        else {
            validation.push(&e_path, "failed to compute option expiry year fraction");
            continue;
        };
        if expiry <= valuation || time <= 0.0 {
            validation.push(
                &e_path,
                "equity option expiry must strictly follow valuation",
            );
            continue;
        }
        let mut slice_insts = Vec::with_capacity(req.strikes.len());
        let mut atm_iv = 0.20_f64;
        let mut best_dist = f64::INFINITY;
        let mut slice_ok = true;
        for &strike in &req.strikes {
            let strike_str = if (strike - strike.round()).abs() < 1e-9 {
                format!("{strike:.0}")
            } else {
                format!("{strike}")
            };
            let shorthand = format!("EQOPT:{}:{exp_raw}:{strike_str}", contract.id);
            let Ok(q_key) = parse_shorthand_key(&shorthand) else {
                validation.push(
                    &e_path,
                    format!("invalid equity option shorthand {shorthand}"),
                );
                slice_ok = false;
                continue;
            };
            let Some(q) = quotes.snapshot().quote(&q_key) else {
                validation.push(&e_path, format!("missing required quote {shorthand}"));
                slice_ok = false;
                continue;
            };
            if q.value <= 0.0 {
                validation.push(&e_path, format!("option vol {shorthand} must be positive"));
                slice_ok = false;
                continue;
            }
            let dist = (strike - spot_guess).abs();
            if dist < best_dist {
                best_dist = dist;
                atm_iv = q.value;
            }
            match ListedIndexOption::from_quote_key(q_key, &context) {
                Ok(opt) => slice_insts.push(opt),
                Err(err) => {
                    validation.push(&e_path, err.to_string());
                    slice_ok = false;
                }
            }
        }
        if slice_ok {
            let init_theta = (atm_iv * atm_iv * time).max(1e-5);
            slices.push((expiry, (expiry, init_theta, -0.35, 0.50), slice_insts));
        }
    }

    if slices.len() == req.expiries.len() {
        slices.sort_by_key(|(exp, _, _)| *exp);
        if slices.windows(2).any(|w| w[0].0 >= w[1].0) {
            validation.push(
                format!("{path}.expiries"),
                "equity option expiries must map to strictly ascending dates",
            );
            return;
        }
        let mut initial_slices = Vec::with_capacity(slices.len());
        let mut instruments = Vec::with_capacity(slices.len() * req.strikes.len());
        for (_, init_tuple, insts) in slices {
            initial_slices.push(init_tuple);
            instruments.extend(insts);
        }
        if let Ok(vol_id) = VolatilityId::new(format!("EQ.VOL.{}", contract.id)) {
            out.push(ValidatedEquityVolSurface {
                id: vol_id,
                contract_id: contract.id.clone(),
                underlying: contract.underlying.clone(),
                valuation_date: valuation,
                day_count: DayCount::Act365F,
                initial_slices,
                instruments,
            });
        }
    }
}

pub(crate) fn resolve_equity_contract_expiry(
    trade_date: Date,
    token: &str,
    contract: &tenorquant_equity::ListedOptionContract,
    reference: &ReferenceData,
) -> std::result::Result<Date, String> {
    let trimmed = token.trim();
    if trimmed.len() == 10 && trimmed.as_bytes().get(4) == Some(&b'-') {
        return trimmed.parse::<Date>().map_err(|e| e.to_string());
    }
    if let Ok((year, month)) = parse_contract_month_code(trimmed) {
        return contract
            .expiry_date_with_reference_data(year, month, reference)
            .map_err(|e| e.to_string());
    }
    let tenor: Tenor = trimmed
        .parse()
        .map_err(|e: tenorquant_core::Error| e.to_string())?;
    let cal = reference
        .calendar(&contract.calendar)
        .map_err(|e| e.to_string())?;
    let unadj = tenor.add_to(trade_date).map_err(|e| e.to_string())?;
    cal.adjust(unadj, BusinessDayConvention::ModifiedFollowing)
        .map_err(|e| e.to_string())
}

pub(crate) fn resolve_commodity_expiry(
    index: &IndexId,
    cm: ContractMonth,
    reference: &ReferenceData,
) -> std::result::Result<Date, tenorquant_core::Error> {
    if let Ok(doc) = tenorquant_commodity::CommodityDocument::from_json(include_str!(
        "../data/reference/commodity.json"
    )) {
        for fut in &doc.future_contracts {
            if &fut.underlying_index == index {
                if let Ok(reg) = reference.get::<CommodityFutureCatalogue>(&fut.id)
                    && let Ok(exp) = reg.expiry_date(cm, reference)
                {
                    return Ok(exp);
                }
                if let Ok(exp) = fut.expiry_date(cm, reference) {
                    return Ok(exp);
                }
            }
        }
    }
    Date::from_ymd(cm.year, u32::from(cm.month), 15)
}

fn build_validated_commodity_forward_curve(
    req: &RequestedCommodityForwardCurve,
    path: &str,
    valuation: Date,
    reference: &ReferenceData,
    quotes: &Quotes,
    allow_provisional: bool,
    acc: (
        &mut ValidationReport,
        &mut Diagnostics,
        &mut Vec<ValidatedCommodityForwardCurve>,
    ),
) {
    let (validation, diagnostics, out) = acc;
    if req.contract_months.is_empty() {
        validation.push(
            format!("{path}.contract_months"),
            "at least one contract month is required",
        );
        return;
    }
    let Ok(index) = req.index.trim().parse::<IndexId>() else {
        validation.push(format!("{path}.index"), "invalid commodity index ID");
        return;
    };
    if let Ok(meta) = commodity_index(reference, &index) {
        enforce_convention_verification(
            meta.verification,
            "commodity index",
            meta.id.as_str(),
            &format!("{path}.index"),
            allow_provisional,
            validation,
            diagnostics,
        );
    }
    let seasonality = match req.seasonality {
        Some(raw) => match MonthlySeasonalityProfile::normalized(raw) {
            Ok(s) => s,
            Err(e) => {
                validation.push(format!("{path}.seasonality"), e.to_string());
                return;
            }
        },
        None => MonthlySeasonalityProfile::default(),
    };
    let mut zipped = Vec::new();
    for (m_idx, cm_raw) in req.contract_months.iter().enumerate() {
        let m_path = format!("{path}.contract_months[{m_idx}]");
        let Ok(cm) = cm_raw.trim().parse::<ContractMonth>() else {
            validation.push(&m_path, format!("invalid contract month {cm_raw:?}"));
            continue;
        };
        let Ok(expiry) = resolve_commodity_expiry(&index, cm, reference) else {
            validation.push(&m_path, "failed to resolve contract month expiry date");
            continue;
        };
        if expiry <= valuation {
            validation.push(
                &m_path,
                format!("commodity contract month {cm} expires on or before valuation"),
            );
            continue;
        }
        let shorthand = format!("CM.FWD:{index}:{}", cm.code());
        let Ok(q_key) = parse_shorthand_key(&shorthand) else {
            validation.push(&m_path, format!("invalid shorthand {shorthand}"));
            continue;
        };
        let Some(q) = quotes.snapshot().quote(&q_key) else {
            validation.push(&m_path, format!("missing required quote {shorthand}"));
            continue;
        };
        if q.value <= 0.0 {
            validation.push(
                &m_path,
                format!("commodity quote {shorthand} must be positive"),
            );
            continue;
        }
        zipped.push((
            cm,
            expiry,
            q.value,
            CommodityForwardQuote {
                index: index.clone(),
                contract_month: cm,
                expiry_date: expiry,
                quote_key: q_key,
            },
        ));
    }
    if zipped.len() == req.contract_months.len() {
        zipped.sort_by_key(|(cm, _, _, _)| *cm);
        if zipped
            .windows(2)
            .any(|w| w[0].0 >= w[1].0 || w[0].1 >= w[1].1)
        {
            validation.push(
                format!("{path}.contract_months"),
                "commodity contract months and expiry dates must be strictly increasing",
            );
            return;
        }
        let mut pillars = Vec::with_capacity(zipped.len());
        let mut instruments = Vec::with_capacity(zipped.len());
        for (cm, exp, val, inst) in zipped {
            pillars.push((cm, exp, val));
            instruments.push(inst);
        }
        out.push(ValidatedCommodityForwardCurve {
            index,
            pillars,
            seasonality,
            instruments,
        });
    }
}

fn build_validated_cpi_curve(
    req: &RequestedCpiCurve,
    path: &str,
    valuation: Date,
    reference: &ReferenceData,
    quotes: &Quotes,
    acc: (
        &BTreeSet<Currency>,
        &mut ValidationReport,
        &mut Vec<ValidatedCpiCurve>,
    ),
) {
    let (calibrated_currencies, validation, out) = acc;
    if req.tenors.len() < 2 {
        validation.push(
            format!("{path}.tenors"),
            "CPI curve requires at least two tenors",
        );
        return;
    }
    if !req.base_cpi.is_finite() || req.base_cpi <= 0.0 {
        validation.push(format!("{path}.base_cpi"), "base_cpi must be positive");
        return;
    }
    let Ok(currency) = Currency::new(&req.currency) else {
        validation.push(format!("{path}.currency"), "invalid currency");
        return;
    };
    if !calibrated_currencies.contains(&currency) {
        validation.push(
            format!("{path}.currency"),
            format!("missing parent nominal rate curve for {currency}"),
        );
    }
    let Ok(index) = req.index.trim().parse::<IndexId>() else {
        validation.push(format!("{path}.index"), "invalid CPI index ID");
        return;
    };
    let Ok(curve_id) = CurveId::new(index.as_str()) else {
        validation.push(format!("{path}.index"), "invalid CPI CurveId");
        return;
    };
    let cal_id_str = default_calendar_for_currency(currency);
    let Ok(cal_id) = cal_id_str.parse::<CalendarId>() else {
        return;
    };
    let Ok(cal) = reference.calendar(&cal_id) else {
        return;
    };
    let lag_i32 = i32::try_from(req.observation_lag_months).unwrap_or(3);

    let mut zipped = Vec::new();
    for (t_idx, tenor_raw) in req.tenors.iter().enumerate() {
        let t_path = format!("{path}.tenors[{t_idx}]");
        let Ok(tenor) = tenor_raw.parse::<Tenor>() else {
            validation.push(&t_path, format!("invalid tenor {tenor_raw:?}"));
            continue;
        };
        let Ok(unadj) = tenor.add_to(valuation) else {
            validation.push(&t_path, "failed to advance valuation by tenor");
            continue;
        };
        let Ok(end_date) = cal.adjust(unadj, BusinessDayConvention::ModifiedFollowing) else {
            validation.push(&t_path, "failed to adjust inflation maturity");
            continue;
        };
        let Ok(ref_month) = ReferenceMonth::from_date(end_date).shift(-lag_i32) else {
            validation.push(&t_path, "failed to compute lagged CPI reference month");
            continue;
        };
        let shorthand = format!("ZCINF:{index}:{tenor}");
        let Ok(q_key) = parse_shorthand_key(&shorthand) else {
            validation.push(&t_path, format!("invalid shorthand {shorthand}"));
            continue;
        };
        let Some(q) = quotes.snapshot().quote(&q_key) else {
            validation.push(&t_path, format!("missing required quote {shorthand}"));
            continue;
        };
        let years = DayCount::Act365F
            .year_fraction(valuation, end_date, DayCountContext::default())
            .unwrap_or(1.0)
            .max(0.1);
        let init_cpi = (req.base_cpi * (1.0 + q.value.clamp(-0.20, 0.50)).powf(years)).max(1.0);
        let swap = ZeroCouponInflationSwap {
            start: valuation,
            end: end_date,
            payment: end_date,
            notional: 1_000_000.0,
            fixed_rate: 0.0,
            day_count: DayCount::Act365F,
            currency,
            observation: InflationObservation {
                cpi_curve: curve_id.clone(),
                observation_lag_months: req.observation_lag_months,
                interpolation: CpiInterpolation::ReferenceMonth,
            },
            base_cpi: req.base_cpi,
            quote_key: q_key,
        };
        zipped.push((ref_month, init_cpi, swap));
    }

    if zipped.len() == req.tenors.len() {
        zipped.sort_by_key(|(m, _, _)| *m);
        if zipped.windows(2).any(|w| w[0].0 >= w[1].0) {
            validation.push(
                format!("{path}.tenors"),
                "CPI tenors must map to strictly ascending reference months",
            );
            return;
        }
        let Ok(base_month) = ReferenceMonth::from_date(valuation).shift(-lag_i32) else {
            validation.push(
                format!("{path}.observation_lag_months"),
                "failed to compute base CPI reference month",
            );
            return;
        };
        if zipped
            .first()
            .is_some_and(|(first, _, _)| base_month >= *first)
        {
            validation.push(
                format!("{path}.tenors"),
                "CPI tenors must advance past the valuation reference month",
            );
            return;
        }
        let mut months = Vec::with_capacity(zipped.len());
        let mut inits = Vec::with_capacity(zipped.len());
        let mut insts = Vec::with_capacity(zipped.len());
        for (m, v, s) in zipped {
            months.push(m);
            inits.push(v);
            insts.push(s);
        }
        out.push(ValidatedCpiCurve {
            id: curve_id,
            valuation_date: valuation,
            base_anchor: (base_month, req.base_cpi),
            months,
            initial_values: inits,
            seasonality: req.seasonality,
            instruments: insts,
        });
    }
}

/// Current schema version for [`MarketSpec`].
pub const MARKET_SPEC_SCHEMA_VERSION: u32 = 1;

fn default_stage_true() -> bool {
    true
}

fn default_stage_recovery() -> f64 {
    0.40
}

fn deserialize_opt_interpolation<'de, D>(
    deserializer: D,
) -> std::result::Result<Option<InterpolationMethod>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::Deserialize;
    let opt_val = Option::<serde_json::Value>::deserialize(deserializer)?;
    let Some(val) = opt_val else {
        return Ok(None);
    };
    if let Some(s) = val.as_str() {
        let obj = serde_json::json!({ "method": s.trim().to_ascii_lowercase() });
        serde_json::from_value(obj)
            .map(Some)
            .map_err(serde::de::Error::custom)
    } else if let Some(ty) = val.get("type").and_then(serde_json::Value::as_str)
        && val.get("method").is_none()
    {
        let mut cloned = val.clone();
        if let Some(map) = cloned.as_object_mut() {
            map.insert("method".to_owned(), serde_json::json!(ty));
        }
        serde_json::from_value(cloned)
            .map(Some)
            .map_err(serde::de::Error::custom)
    } else {
        serde_json::from_value(val)
            .map(Some)
            .map_err(serde::de::Error::custom)
    }
}

/// One `"type"`-tagged calibration stage entry inside [`MarketSpec`] (`ADR-0021`).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum MarketStageSpec {
    /// Single-currency OIS discount/forecast curve (`"USD.SOFR.OIS"`).
    RateCurve {
        /// OIS convention ID.
        convention: String,
        /// Pillar tenors (`["1Y", "2Y", "5Y"]`).
        tenors: Vec<String>,
        /// Optional curve interpolation override (`log_linear` default).
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_opt_interpolation"
        )]
        interpolation: Option<InterpolationMethod>,
        /// Optional curve time day-count override (`act_365_f` default).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        day_count: Option<DayCount>,
    },
    /// Multi-curve IBOR / term-rate projection curve (`"EUR.EURIBOR.6M.IRS"`, `"EUR.EURIBOR.3M.IRS"`).
    IborCurve {
        /// IBOR swap convention ID.
        convention: String,
        /// Pillar tenors (`["6M", "1Y", "2Y", "5Y", "10Y"]`).
        tenors: Vec<String>,
        /// Optional explicit discount curve ID override; defaults to the currency's domestic OIS curve.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        discount_curve: Option<String>,
        /// Optional curve interpolation override (`log_linear` default).
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_opt_interpolation"
        )]
        interpolation: Option<InterpolationMethod>,
    },
    /// Pre-bootstrapped zero-rate or discount-factor curve (`ZERO:<ID>:<PILLAR>` or `DF:<ID>:<PILLAR>`).
    DirectRateCurve {
        /// Curve identifier (`"USD.CUSTOM.ZERO"`, `"USD.TREASURY.FUNDING"`).
        curve_id: String,
        /// Optional currency code.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        currency: Option<String>,
        /// Whether this curve registers as the default `(currency, currency)` discount route (`true` default).
        #[serde(default = "default_stage_true")]
        is_discount_default: bool,
        /// Optional rate index routed to this curve in `ForecastRouting`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        route_index: Option<String>,
        /// Pillar value convention (`zero_rate` or `discount_factor`).
        #[serde(default)]
        input_kind: DirectRateInputKind,
        /// Zero-rate compounding convention (`continuous` default).
        #[serde(default)]
        compounding: ZeroCompoundingKind,
        /// Optional curve time day-count override (`act_365_f` default).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        day_count: Option<DayCount>,
        /// Optional curve interpolation override (`log_linear` default).
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_opt_interpolation"
        )]
        interpolation: Option<InterpolationMethod>,
        /// Pillar tenors or ISO dates (`["1M", "6M", "1Y", "5Y", "10Y"]`).
        pillars: Vec<String>,
    },
    /// FX spot rate (`"EURUSD"`, `"USDJPY"`).
    FxSpot {
        /// Currency pair code.
        pair: String,
    },
    /// Cross-currency basis discount curve (`"GBP.SONIA.OIS"`, `"USD.SOFR.OIS"`).
    XcsCurve {
        /// Base OIS convention.
        base_ois_convention: String,
        /// Quote OIS convention.
        quote_ois_convention: String,
        /// Pillar tenors.
        tenors: Vec<String>,
        /// Optional curve interpolation override (`log_linear` default).
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_opt_interpolation"
        )]
        interpolation: Option<InterpolationMethod>,
    },
    /// ISDA standard-CDS survival curve (`"ACME.SNRFOR.USD.XR14"`).
    CdsCurve {
        /// Canonical credit curve ID.
        credit_id: String,
        /// Pillar terms (`["1Y", "3Y", "5Y"]`).
        terms: Vec<String>,
        /// Standard running coupon (`0.01` = 100bp).
        running_coupon: f64,
        /// Recovery rate in `[0, 1)`.
        recovery_rate: f64,
        /// Whether quotes are upfront fractions (`true`) or par spreads (`false`).
        #[serde(default)]
        use_upfront: bool,
    },
    /// Pre-bootstrapped credit hazard-rate or survival curve (`HAZARD:<ID>:<PILLAR>` or `SURV:<ID>:<PILLAR>`).
    DirectCreditCurve {
        /// Canonical 4-part credit curve ID (`"ACME.SNRFOR.USD.XR14"`).
        credit_id: String,
        /// Pillar value convention (`hazard_rate` or `survival_probability`).
        #[serde(default)]
        input_kind: DirectCreditInputKind,
        /// Default recovery rate metadata in `[0, 1)`.
        #[serde(default = "default_stage_recovery")]
        recovery_rate: f64,
        /// Optional curve interpolation override (`log_linear` default).
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_opt_interpolation"
        )]
        interpolation: Option<InterpolationMethod>,
        /// Pillar terms or ISO dates (`["1Y", "3Y", "5Y", "10Y"]`).
        pillars: Vec<String>,
    },
    /// ATM swaption volatility cube.
    SwaptionAtmCube {
        /// Underlying OIS convention.
        convention: String,
        /// Option expiries (`["1Y", "2Y"]`).
        expiries: Vec<String>,
        /// Underlying swap tenors (`["2Y", "5Y"]`).
        swap_tenors: Vec<String>,
        /// Quotation model (`lognormal`, `normal`, `shifted_lognormal`).
        model: VolatilityModel,
    },
    /// Stripped caplet volatility curve.
    CapletSurface {
        /// Underlying rate convention.
        convention: String,
        /// Term cap tenors.
        tenors: Vec<String>,
        /// Cap strike.
        strike: f64,
        /// Quotation model.
        model: VolatilityModel,
    },
    /// 3-pillar SABR FX volatility smile surface (`ATM`, `25RR`, `25BF`).
    FxVolSurface {
        /// Currency pair code.
        pair: String,
        /// Expiry tenors (`["3M", "6M", "1Y"]`).
        expiries: Vec<String>,
    },
    /// Strike-grid SABR FX implied volatility surface (`FXSTRIKE:<PAIR>:<EXP>:<STRIKE>`).
    FxStrikeVolSurface {
        /// Currency pair code.
        pair: String,
        /// Expiry tenors or ISO dates (`["3M", "6M", "1Y"]`).
        expiries: Vec<String>,
        /// Ascending positive strikes (`>= 3`).
        strikes: Vec<f64>,
    },
    /// Equity index or single-stock spot (`"SPX"`, `"AAPL"`).
    EquitySpot {
        /// Underlying identifier.
        index: String,
    },
    /// Continuous dividend-discount curve from forward quotes (`"EQ.FWD:<INDEX>:<TENOR>"`).
    EquityDividendCurve {
        /// Underlying identifier.
        index: String,
        /// Pillar tenors.
        tenors: Vec<String>,
    },
    /// Listed equity option SSVI surface (`"CBOE.SPX.OPT"`).
    EquitySsviSurface {
        /// Listed option contract ID.
        contract_id: String,
        /// Option expiries.
        expiries: Vec<String>,
        /// Ascending positive strikes (`>= 3`).
        strikes: Vec<f64>,
    },
    /// Contract-month commodity futures/forward curve (`"CM.FWD:<INDEX>:<MONTH>"`).
    CommodityForwardCurve {
        /// Commodity benchmark index (`"WTI"`, `"BRENT"`, `"HENRY_HUB"`, `"GOLD"`).
        index: String,
        /// Ascending contract months (`["H27", "M27", "U27", "Z27"]`).
        contract_months: Vec<String>,
        /// Optional 12-month multiplicative seasonality multipliers.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seasonality: Option<[f64; 12]>,
    },
    /// Forward CPI inflation curve (`"ZCINF:<INDEX>:<TENOR>"`).
    CpiCurve {
        /// CPI index identifier (`"US.CPI.U"`, `"EU.HICP.EX.TOBACCO"`, `"UK.RPI"`).
        index: String,
        /// Nominal discount currency (`"USD"`, `"EUR"`, `"GBP"`).
        currency: String,
        /// Base CPI fixing (`> 0`).
        base_cpi: f64,
        /// Observation lag in whole months (`3` US/EU, `2` UK).
        observation_lag_months: u32,
        /// Ascending zero-coupon inflation swap tenors (`>= 2`, e.g. `["1Y", "2Y", "5Y", "10Y"]`).
        tenors: Vec<String>,
        /// Optional 12-month multiplicative CPI seasonality factors.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seasonality: Option<[f64; 12]>,
    },
}

/// Versioned `"type"`-tagged market calibration recipe (`schema/market-spec.schema.json`, `ADR-0021`).
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[non_exhaustive]
pub struct MarketSpec {
    /// Schema version (`1`).
    pub schema_version: u32,
    /// Whether `Provisional` conventions are explicitly admitted (`default = false`).
    #[serde(default)]
    pub allow_provisional: bool,
    /// Ordered or unordered calibration stage requests (topologically staged by [`MarketCalibrator`]).
    pub stages: Vec<MarketStageSpec>,
}

impl MarketSpec {
    /// Creates a version-1 [`MarketSpec`].
    pub fn new(stages: Vec<MarketStageSpec>) -> Self {
        Self {
            schema_version: MARKET_SPEC_SCHEMA_VERSION,
            allow_provisional: false,
            stages,
        }
    }

    /// Parses and validates a [`MarketSpec`] from JSON text.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] on malformed JSON or unsupported `schema_version`.
    pub fn from_json(json: &str) -> Result<Self> {
        let parsed: Self = serde_json::from_str(json).map_err(|e| {
            let mut r = ValidationReport::new();
            r.push("market_spec", e.to_string());
            Error::Validation(r)
        })?;
        if parsed.schema_version != MARKET_SPEC_SCHEMA_VERSION {
            let mut r = ValidationReport::new();
            r.push(
                "schema_version",
                format!(
                    "unsupported MarketSpec schema_version {} (expected {})",
                    parsed.schema_version, MARKET_SPEC_SCHEMA_VERSION
                ),
            );
            return Err(Error::Validation(r));
        }
        Ok(parsed)
    }

    /// Serializes this [`MarketSpec`] to pretty JSON text.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] if serialization fails.
    pub fn to_json(&self) -> Result<String> {
        serde_json::to_string_pretty(self).map_err(|e| {
            let mut r = ValidationReport::new();
            r.push("market_spec", e.to_string());
            Error::Validation(r)
        })
    }

    /// Calibrates a [`Market`] over `quotes` from this recipe.
    ///
    /// # Errors
    ///
    /// Propagates schema-version or [`MarketCalibrator::build`] errors.
    pub fn calibrate(&self, quotes: &Quotes) -> Result<Market> {
        if self.schema_version != MARKET_SPEC_SCHEMA_VERSION {
            let mut r = ValidationReport::new();
            r.push(
                "schema_version",
                format!(
                    "unsupported MarketSpec schema_version {} (expected {})",
                    self.schema_version, MARKET_SPEC_SCHEMA_VERSION
                ),
            );
            return Err(Error::Validation(r));
        }
        let mut cal = Market::calibrate(quotes).allow_provisional(self.allow_provisional);
        for stage in &self.stages {
            cal = match stage {
                MarketStageSpec::RateCurve {
                    convention,
                    tenors,
                    interpolation,
                    day_count,
                } => cal.rate_curve_with_options(
                    convention,
                    tenors,
                    interpolation.clone(),
                    *day_count,
                ),
                MarketStageSpec::IborCurve {
                    convention,
                    tenors,
                    discount_curve,
                    interpolation,
                } => cal.ibor_curve(
                    convention,
                    tenors,
                    discount_curve.clone(),
                    interpolation.clone(),
                ),
                MarketStageSpec::DirectRateCurve {
                    curve_id,
                    currency,
                    is_discount_default,
                    route_index,
                    input_kind,
                    compounding,
                    day_count,
                    interpolation,
                    pillars,
                } => cal.direct_rate_curve(
                    curve_id,
                    currency.clone(),
                    *is_discount_default,
                    route_index.clone(),
                    *input_kind,
                    *compounding,
                    *day_count,
                    interpolation.clone(),
                    pillars,
                ),
                MarketStageSpec::FxSpot { pair } => cal.fx_spot(pair),
                MarketStageSpec::XcsCurve {
                    base_ois_convention,
                    quote_ois_convention,
                    tenors,
                    interpolation,
                } => cal.xcs_curve_with_options(
                    base_ois_convention,
                    quote_ois_convention,
                    tenors,
                    interpolation.clone(),
                ),
                MarketStageSpec::CdsCurve {
                    credit_id,
                    terms,
                    running_coupon,
                    recovery_rate,
                    use_upfront,
                } => {
                    if *use_upfront {
                        cal.cds_upfront_curve(credit_id, terms, *running_coupon, *recovery_rate)
                    } else {
                        cal.cds_curve(credit_id, terms, *running_coupon, *recovery_rate)
                    }
                }
                MarketStageSpec::DirectCreditCurve {
                    credit_id,
                    input_kind,
                    recovery_rate,
                    interpolation,
                    pillars,
                } => cal.direct_credit_curve(
                    credit_id,
                    *input_kind,
                    *recovery_rate,
                    interpolation.clone(),
                    pillars,
                ),
                MarketStageSpec::SwaptionAtmCube {
                    convention,
                    expiries,
                    swap_tenors,
                    model,
                } => cal.swaption_atm_cube(convention, expiries, swap_tenors, *model),
                MarketStageSpec::CapletSurface {
                    convention,
                    tenors,
                    strike,
                    model,
                } => cal.caplet_surface(convention, tenors, *strike, *model),
                MarketStageSpec::FxVolSurface { pair, expiries } => {
                    cal.fx_vol_surface(pair, expiries)
                }
                MarketStageSpec::FxStrikeVolSurface {
                    pair,
                    expiries,
                    strikes,
                } => cal.fx_strike_vol_surface(pair, expiries, strikes.iter().copied()),
                MarketStageSpec::EquitySpot { index } => cal.equity_spot(index),
                MarketStageSpec::EquityDividendCurve { index, tenors } => {
                    cal.equity_dividend_curve(index, tenors)
                }
                MarketStageSpec::EquitySsviSurface {
                    contract_id,
                    expiries,
                    strikes,
                } => cal.equity_ssvi_surface(contract_id, expiries, strikes.iter().copied()),
                MarketStageSpec::CommodityForwardCurve {
                    index,
                    contract_months,
                    seasonality,
                } => cal.commodity_forward_curve(index, contract_months, *seasonality),
                MarketStageSpec::CpiCurve {
                    index,
                    currency,
                    base_cpi,
                    observation_lag_months,
                    tenors,
                    seasonality,
                } => cal.cpi_curve(
                    index,
                    currency,
                    *base_cpi,
                    *observation_lag_months,
                    tenors,
                    *seasonality,
                ),
            };
        }
        cal.build()
    }
}

/// Ensures `BTreeMap` stays linked for doc references if needed.
const _: Option<BTreeMap<u8, u8>> = None;
