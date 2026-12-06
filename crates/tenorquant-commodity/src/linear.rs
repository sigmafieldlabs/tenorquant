//! Listed commodity futures, OTC forwards, Calendar-Month Average Price Swaps (`APS` / `CMA`),
//! location/grade basis swaps, calendar spreads, and refinery crack spreads (`CM03` + `AN04`
//! `SaCcrDecomposable`).

use std::collections::BTreeMap;

use tenorquant_core::{ContractMonth, Date, DayCount, DayCountContext, Quantity, Real};
use tenorquant_data::{ConventionId, IndexId, QuoteKey};
use tenorquant_market::{CalibrationInstrument, Error, Market, MarketContext, Result};
use tenorquant_pricing::{
    AveragingKind, AveragingSchedule, Priceable, PricingResult, SaCcrAssetClass, SaCcrDecomposable,
    SaCcrTradeAttributes,
};

use crate::{
    COMMODITY_BASIS_ID, CommodityBasisStoreKind, commodity_forward_curve,
    commodity_future_contract, commodity_index, location_forward_price,
};

fn year_frac_365(start: Date, end: Date) -> Result<f64> {
    Ok(DayCount::Act365F.year_fraction(start, end, DayCountContext::default())?)
}

/// Listed commodity futures position (`CM03`).
#[derive(Debug, Clone)]
pub struct CommodityFuture {
    /// Listed futures contract convention (e.g. `"NYMEX.CL.FUT"`, `"ICE.BRN.FUT"`).
    pub contract_id: ConventionId,
    /// Delivery contract month (`F27..Z30`).
    pub contract_month: ContractMonth,
    /// Positive number of futures contracts.
    pub contracts: f64,
    /// Reference trade / previous-settlement price in index quotation units.
    pub trade_price: f64,
    /// `true` for long futures (`F - K`), `false` for short (`K - F`).
    pub long: bool,
    /// Calibration quote key (`Measure::Price`).
    pub quote_key: QuoteKey,
}

impl CommodityFuture {
    /// Evaluates the fair futures settlement price for `contract_month`.
    ///
    /// # Errors
    ///
    /// Propagates missing convention or forward-curve errors.
    pub fn fair_price<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        let fut = commodity_future_contract(&context.reference_data, &self.contract_id)?;
        let expiry = fut.expiry_date(self.contract_month, &context.reference_data)?;
        let curve = commodity_forward_curve(market, &fut.underlying_index)?;
        curve.price_for_month(self.contract_month, expiry)
    }

    /// Evaluates the daily-margined mark-to-market value of this futures position.
    ///
    /// # Errors
    ///
    /// Propagates validation, unit-conversion, or curve errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        if !self.contracts.is_finite() || self.contracts <= 0.0 || !self.trade_price.is_finite() {
            return Err(Error::InvalidSpecification(
                "CommodityFuture contracts must be positive and trade_price finite".into(),
            ));
        }
        let fut = commodity_future_contract(&context.reference_data, &self.contract_id)?;
        let idx = commodity_index(&context.reference_data, &fut.underlying_index)?;
        let lot = fut.lot_size_in_index_unit(&idx)?;
        let f = self.fair_price(market, context)?;
        let sign = if self.long { 1.0 } else { -1.0 };
        let pv = (f - T::from_f64(self.trade_price)) * T::from_f64(sign * self.contracts * lot);
        Ok(PricingResult::new(pv))
    }
}

impl<T: Real> CalibrationInstrument<T> for CommodityFuture {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        self.fair_price(market, context)
    }
}

impl Priceable for CommodityFuture {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        Self::price(self, market, context)
    }
}

impl SaCcrDecomposable for CommodityFuture {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let fut = commodity_future_contract(&context.reference_data, &self.contract_id)?;
        let idx = commodity_index(&context.reference_data, &fut.underlying_index)?;
        let expiry = fut.expiry_date(self.contract_month, &context.reference_data)?;
        let lot = fut.lot_size_in_index_unit(&idx)?;
        let f = self.fair_price(market, context)?;
        let mtm = *self.price(market, context)?.pv();
        let t_end = year_frac_365(context.valuation, expiry)?.max(1.0 / 365.0);
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_string(),
            asset_class: SaCcrAssetClass::Commodity,
            hedging_set: idx.sector.saccr_hedging_set().to_string(),
            entity_or_subtype: idx.sector.saccr_subtype(idx.id.as_str()),
            credit_quality: None,
            notional: self.contracts * lot * f,
            supervisory_delta: if self.long { 1.0 } else { -1.0 },
            start_years: 0.0,
            end_years: t_end,
            maturity_years: t_end,
            current_mtm: mtm,
        })
    }
}

/// OTC physical or cash-settled commodity forward contract (`CM03`).
#[derive(Debug, Clone)]
pub struct CommodityForward {
    /// Underlying commodity benchmark index.
    pub index: IndexId,
    /// Optional location/grade basis curve added to `index`.
    pub basis_id: Option<IndexId>,
    /// Delivery contract month.
    pub contract_month: ContractMonth,
    /// Fixing / expiry date.
    pub expiry_date: Date,
    /// Cash settlement / payment date (`>= expiry_date`).
    pub payment_date: Date,
    /// Contracted physical volume (`Quantity`, converted automatically into `index.unit`).
    pub quantity: Quantity,
    /// Fixed forward strike per `index.unit`.
    pub strike: f64,
    /// `true` for long forward (`F - K`), `false` for short (`K - F`).
    pub long: bool,
}

impl CommodityForward {
    /// Evaluates the fair outright forward price in `index.unit`.
    ///
    /// # Errors
    ///
    /// Propagates missing curve or convention errors.
    pub fn fair_forward<T: Real>(&self, market: &Market<T>, _context: &MarketContext) -> Result<T> {
        if let Some(basis_id) = &self.basis_id {
            location_forward_price(market, basis_id, self.contract_month, self.expiry_date)
        } else {
            let curve = commodity_forward_curve(market, &self.index)?;
            curve.price_for_month(self.contract_month, self.expiry_date)
        }
    }

    /// Discounted present value of the OTC commodity forward.
    ///
    /// # Errors
    ///
    /// Propagates unit mismatch, date, or discount-curve errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        if self.quantity.amount <= 0.0
            || !self.strike.is_finite()
            || self.payment_date < self.expiry_date
            || self.payment_date < context.valuation
        {
            return Err(Error::InvalidSpecification(
                "CommodityForward quantity, strike, or dates are invalid".into(),
            ));
        }
        let idx = commodity_index(&context.reference_data, &self.index)?;
        let qty_in_idx = self
            .quantity
            .convert_to(idx.unit)
            .map_err(|e| Error::InvalidSpecification(e.to_string()))?
            .amount;
        let f = self.fair_forward(market, context)?;
        let df = market
            .discount(idx.currency, idx.currency)?
            .value(self.payment_date)?;
        let sign = if self.long { 1.0 } else { -1.0 };
        Ok(PricingResult::new(
            (f - T::from_f64(self.strike)) * df * T::from_f64(sign * qty_in_idx),
        ))
    }
}

impl Priceable for CommodityForward {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        Self::price(self, market, context)
    }
}

impl SaCcrDecomposable for CommodityForward {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let idx = commodity_index(&context.reference_data, &self.index)?;
        let qty = self
            .quantity
            .convert_to(idx.unit)
            .map_err(|e| Error::InvalidSpecification(e.to_string()))?
            .amount;
        let f = self.fair_forward(market, context)?;
        let mtm = *self.price(market, context)?.pv();
        let t_end = year_frac_365(context.valuation, self.payment_date)?.max(1.0 / 365.0);
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_string(),
            asset_class: SaCcrAssetClass::Commodity,
            hedging_set: idx.sector.saccr_hedging_set().to_string(),
            entity_or_subtype: idx.sector.saccr_subtype(idx.id.as_str()),
            credit_quality: None,
            notional: qty * f.abs(),
            supervisory_delta: if self.long { 1.0 } else { -1.0 },
            start_years: 0.0,
            end_years: t_end,
            maturity_years: t_end,
            current_mtm: mtm,
        })
    }
}

/// Commodity Calendar-Month or custom-schedule Average Price Swap (`APS` / `CMA`, `CM03`).
///
/// Supports both unseasoned and in-month seasoned valuation (`realised_fixings`) as well as
/// exchange prompt-contract rolling inside the averaging month (such as NYMEX WTI `CMA` rolling
/// from front contract `J27` on `2027-03-22` to second contract `K27` for the remainder of March).
#[derive(Debug, Clone)]
pub struct AveragePriceSwap {
    /// Underlying commodity index (e.g. `"WTI"`, `"BRENT"`).
    pub index: IndexId,
    /// Averaging observation schedule (`Arithmetic` required for standard linear APS).
    pub averaging_schedule: AveragingSchedule,
    /// Optional disrupted pricing dates adjusted according to `averaging_schedule.disrupted_policy`.
    pub disrupted_dates: Vec<Date>,
    /// Historical realised fixings `(observation_date, settled_price)` for dates `<= valuation`.
    pub realised_fixings: BTreeMap<Date, f64>,
    /// Cash payment date (`>= final observation date`).
    pub payment_date: Date,
    /// Total swap quantity across the averaging period (`Quantity`).
    pub quantity: Quantity,
    /// Fixed swap strike per `index.unit`.
    pub fixed_price: f64,
    /// `true` for payer of fixed (`receives floating average - fixed`), `false` for receiver of fixed.
    pub pay_fixed: bool,
}

impl AveragePriceSwap {
    /// Builds a standard Calendar-Month Average (`CMA`) swap observing every business day of
    /// `averaging_month` on the index's exchange pricing calendar.
    ///
    /// # Errors
    ///
    /// Propagates missing convention or calendar errors.
    pub fn calendar_month_cma(
        index: IndexId,
        averaging_month: ContractMonth,
        payment_date: Date,
        quantity: Quantity,
        fixed_price: f64,
        pay_fixed: bool,
        context: &MarketContext,
    ) -> Result<Self> {
        let idx = commodity_index(&context.reference_data, &index)?;
        let cal = context
            .reference_data
            .calendar(&idx.pricing_calendar)
            .map_err(|e| Error::InvalidSpecification(e.to_string()))?;
        let sched = AveragingSchedule::all_business_days(
            averaging_month.first_day()?,
            averaging_month.last_day()?,
            cal,
            AveragingKind::Arithmetic,
        )?;
        Ok(Self {
            index,
            averaging_schedule: sched,
            disrupted_dates: Vec::new(),
            realised_fixings: BTreeMap::new(),
            payment_date,
            quantity,
            fixed_price,
            pay_fixed,
        })
    }

    /// Evaluates the expected floating average price $\mathbb{E}^{\mathbb{Q}}[\bar{A}]$ combining
    /// realised fixings on dates `<= context.valuation` with prompt futures curve projections on
    /// future observation dates.
    ///
    /// # Errors
    ///
    /// Returns an error if a past observation date (`<= context.valuation`) has no realised fixing,
    /// or if a future observation date exceeds the forward curve.
    pub fn fair_average_price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        if self.averaging_schedule.kind != AveragingKind::Arithmetic {
            return Err(Error::InvalidSpecification(
                "AveragePriceSwap requires AveragingKind::Arithmetic".into(),
            ));
        }
        let idx = commodity_index(&context.reference_data, &self.index)?;
        let cal = context
            .reference_data
            .calendar(&idx.pricing_calendar)
            .map_err(|e| Error::InvalidSpecification(e.to_string()))?;
        let obs = self
            .averaging_schedule
            .resolve_observations(cal, &self.disrupted_dates)?;
        let curve = commodity_forward_curve(market, &self.index)?;
        let mut acc = T::from_f64(0.0);
        for (obs_date, weight) in obs {
            if let Some(&settled) = self.realised_fixings.get(&obs_date) {
                if !settled.is_finite() || settled <= 0.0 {
                    return Err(Error::InvalidSpecification(format!(
                        "invalid realised fixing on {obs_date}"
                    )));
                }
                acc = acc + T::from_f64(weight * settled);
            } else if obs_date < context.valuation {
                return Err(Error::MissingData(format!(
                    "missing realised commodity fixing for {} on {obs_date} (valuation {})",
                    self.index, context.valuation
                )));
            } else {
                let (_, prompt_f) = curve.prompt_for_observation_date(obs_date)?;
                acc = acc + prompt_f * T::from_f64(weight);
            }
        }
        Ok(acc)
    }

    /// Discounted present value of the Average Price Swap.
    ///
    /// # Errors
    ///
    /// Propagates unit, fixing, curve, or discounting errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        if self.quantity.amount <= 0.0
            || !self.fixed_price.is_finite()
            || self.payment_date < context.valuation
        {
            return Err(Error::InvalidSpecification(
                "AveragePriceSwap quantity, fixed_price, or payment_date invalid".into(),
            ));
        }
        let idx = commodity_index(&context.reference_data, &self.index)?;
        let qty = self
            .quantity
            .convert_to(idx.unit)
            .map_err(|e| Error::InvalidSpecification(e.to_string()))?
            .amount;
        let fair = self.fair_average_price(market, context)?;
        let df = market
            .discount(idx.currency, idx.currency)?
            .value(self.payment_date)?;
        let sign = if self.pay_fixed { 1.0 } else { -1.0 };
        Ok(PricingResult::new(
            (fair - T::from_f64(self.fixed_price)) * df * T::from_f64(sign * qty),
        ))
    }
}

impl Priceable for AveragePriceSwap {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        Self::price(self, market, context)
    }
}

impl SaCcrDecomposable for AveragePriceSwap {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let idx = commodity_index(&context.reference_data, &self.index)?;
        let qty = self
            .quantity
            .convert_to(idx.unit)
            .map_err(|e| Error::InvalidSpecification(e.to_string()))?
            .amount;
        let fair = self.fair_average_price(market, context)?;
        let mtm = *self.price(market, context)?.pv();
        let t_end = year_frac_365(context.valuation, self.payment_date)?.max(1.0 / 365.0);
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_string(),
            asset_class: SaCcrAssetClass::Commodity,
            hedging_set: idx.sector.saccr_hedging_set().to_string(),
            entity_or_subtype: idx.sector.saccr_subtype(idx.id.as_str()),
            credit_quality: None,
            notional: qty * fair.abs(),
            supervisory_delta: if self.pay_fixed { 1.0 } else { -1.0 },
            start_years: 0.0,
            end_years: t_end,
            maturity_years: t_end,
            current_mtm: mtm,
        })
    }
}

/// Location / grade floating-vs-fixed differential basis swap (`CM03`).
#[derive(Debug, Clone)]
pub struct CommodityBasisSwap {
    /// Basis differential curve identifier (`F_loc - F_hub`).
    pub basis_id: IndexId,
    /// Delivery contract month.
    pub contract_month: ContractMonth,
    /// Expiry / fixing date.
    pub expiry_date: Date,
    /// Cash settlement date (`>= expiry_date`).
    pub payment_date: Date,
    /// Swap physical quantity (`Quantity`).
    pub quantity: Quantity,
    /// Fixed differential strike (`F_loc - F_hub`).
    pub fixed_differential: f64,
    /// `true` if paying fixed differential and receiving floating `Basis(cm)`.
    pub pay_fixed_differential: bool,
}

impl CommodityBasisSwap {
    /// Prices the basis differential swap.
    ///
    /// # Errors
    ///
    /// Propagates missing basis curve, hub convention, unit, or discount-curve errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        if self.quantity.amount <= 0.0
            || !self.fixed_differential.is_finite()
            || self.payment_date < self.expiry_date
            || self.payment_date < context.valuation
        {
            return Err(Error::InvalidSpecification(
                "CommodityBasisSwap parameters invalid".into(),
            ));
        }
        let store = market.get::<CommodityBasisStoreKind>(
            &tenorquant_market::MarketObjectId::new(COMMODITY_BASIS_ID)?,
        )?;
        let basis = store.get(&self.basis_id)?;
        let hub_idx = commodity_index(&context.reference_data, basis.hub_index())?;
        let qty = self
            .quantity
            .convert_to(hub_idx.unit)
            .map_err(|e| Error::InvalidSpecification(e.to_string()))?
            .amount;
        let diff = basis.differential(self.contract_month, self.expiry_date);
        let df = market
            .discount(hub_idx.currency, hub_idx.currency)?
            .value(self.payment_date)?;
        let sign = if self.pay_fixed_differential {
            1.0
        } else {
            -1.0
        };
        Ok(PricingResult::new(
            (diff - T::from_f64(self.fixed_differential)) * df * T::from_f64(sign * qty),
        ))
    }
}

impl Priceable for CommodityBasisSwap {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        Self::price(self, market, context)
    }
}

/// Time / calendar spread (`F(near_month) - F(far_month) - fixed_spread`, `CM03`).
#[derive(Debug, Clone)]
pub struct CommodityCalendarSpread {
    /// Underlying commodity index.
    pub index: IndexId,
    /// Near contract month (`long` leg when `long_near_short_far == true`).
    pub near_month: ContractMonth,
    /// Near expiry date.
    pub near_expiry: Date,
    /// Far contract month (`short` leg when `long_near_short_far == true`).
    pub far_month: ContractMonth,
    /// Far expiry date (`> near_expiry`).
    pub far_expiry: Date,
    /// Settlement date (`>= near_expiry`).
    pub payment_date: Date,
    /// Leg quantity (`Quantity`).
    pub quantity: Quantity,
    /// Contracted spread `F_near - F_far`.
    pub fixed_spread: f64,
    /// `true` for long time spread (`long near, short far` — profits when backwardation steepens).
    pub long_near_short_far: bool,
}

impl CommodityCalendarSpread {
    /// Evaluates `F(near_month) - F(far_month)`.
    ///
    /// # Errors
    ///
    /// Propagates missing curve errors.
    pub fn fair_spread<T: Real>(&self, market: &Market<T>) -> Result<T> {
        let curve = commodity_forward_curve(market, &self.index)?;
        let f_near = curve.price_for_month(self.near_month, self.near_expiry)?;
        let f_far = curve.price_for_month(self.far_month, self.far_expiry)?;
        Ok(f_near - f_far)
    }

    /// Discounted PV of the calendar spread.
    ///
    /// # Errors
    ///
    /// Propagates validation, unit, or curve errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        if self.quantity.amount <= 0.0
            || self.far_month <= self.near_month
            || self.far_expiry <= self.near_expiry
            || self.payment_date < context.valuation
        {
            return Err(Error::InvalidSpecification(
                "CommodityCalendarSpread dates or quantity invalid".into(),
            ));
        }
        let idx = commodity_index(&context.reference_data, &self.index)?;
        let qty = self
            .quantity
            .convert_to(idx.unit)
            .map_err(|e| Error::InvalidSpecification(e.to_string()))?
            .amount;
        let spd = self.fair_spread(market)?;
        let df = market
            .discount(idx.currency, idx.currency)?
            .value(self.payment_date)?;
        let sign = if self.long_near_short_far { 1.0 } else { -1.0 };
        Ok(PricingResult::new(
            (spd - T::from_f64(self.fixed_spread)) * df * T::from_f64(sign * qty),
        ))
    }
}

impl Priceable for CommodityCalendarSpread {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        Self::price(self, market, context)
    }
}

/// Refinery crack spread (`(w_gas * F_gas + w_dist * F_dist) / (w_crude) - F_crude - K`, `CM03`).
///
/// For a standard `3:2:1` NYMEX crack spread (`crude_barrels = 3.0`, `gasoline_barrels = 2.0`,
/// `distillate_barrels = 1.0`), per-barrel refinery gross margin is
/// $\frac{2}{3} F_{\mathrm{RBOB}} + \frac{1}{3} F_{\mathrm{ULSD}} - F_{\mathrm{WTI}}$, with all
/// refined product curves converted automatically into `Barrel` units (`42 Gallon = 1 Barrel`).
#[derive(Debug, Clone)]
pub struct CrackSpread {
    /// Crude oil feedstock index (e.g. `"WTI"` or `"BRENT"`).
    pub crude_index: IndexId,
    /// Motor gasoline product index (e.g. `"RBOB"`).
    pub gasoline_index: IndexId,
    /// Middle distillate product index (e.g. `"ULSD"`).
    pub distillate_index: IndexId,
    /// Contract month across the crack legs.
    pub contract_month: ContractMonth,
    /// Reference expiry date.
    pub expiry_date: Date,
    /// Cash settlement date (`>= expiry_date`).
    pub payment_date: Date,
    /// Crude input ratio weight (`3.0` in a `3:2:1` crack).
    pub crude_ratio: f64,
    /// Gasoline output ratio weight (`2.0` in a `3:2:1` crack).
    pub gasoline_ratio: f64,
    /// Distillate output ratio weight (`1.0` in a `3:2:1` crack).
    pub distillate_ratio: f64,
    /// Total crude oil volume hedged (`Quantity`, converted to `crude_index.unit`).
    pub crude_quantity: Quantity,
    /// Fixed crack margin strike per barrel of crude.
    pub fixed_crack_margin: f64,
    /// `true` for long refinery margin (`receives products - crude - K`), `false` for short.
    pub long_margin: bool,
}

impl CrackSpread {
    /// Constructs a standard `3:2:1` crack spread.
    pub fn standard_3_2_1(
        crude_index: IndexId,
        gasoline_index: IndexId,
        distillate_index: IndexId,
        contract_month: ContractMonth,
        expiry_date: Date,
        payment_date: Date,
        crude_quantity: Quantity,
    ) -> Self {
        Self {
            crude_index,
            gasoline_index,
            distillate_index,
            contract_month,
            expiry_date,
            payment_date,
            crude_ratio: 3.0,
            gasoline_ratio: 2.0,
            distillate_ratio: 1.0,
            crude_quantity,
            fixed_crack_margin: 0.0,
            long_margin: true,
        }
    }

    /// Evaluates the fair per-crude-unit crack margin.
    ///
    /// # Errors
    ///
    /// Propagates missing convention, dimensional conversion, or curve errors.
    pub fn fair_margin_per_crude_unit<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        if self.crude_ratio <= 0.0 || self.gasoline_ratio < 0.0 || self.distillate_ratio < 0.0 {
            return Err(Error::InvalidSpecification(
                "CrackSpread ratios must have crude_ratio > 0 and non-negative product ratios"
                    .into(),
            ));
        }
        let crude_idx = commodity_index(&context.reference_data, &self.crude_index)?;
        let gas_idx = commodity_index(&context.reference_data, &self.gasoline_index)?;
        let dist_idx = commodity_index(&context.reference_data, &self.distillate_index)?;
        if crude_idx.currency != gas_idx.currency || crude_idx.currency != dist_idx.currency {
            return Err(Error::InvalidSpecification(
                "CrackSpread legs must share quotation currency".into(),
            ));
        }
        // Price quoted per `gas_idx.unit` converted to price per `crude_idx.unit`:
        // e.g. if gas is quoted in $/Gallon (`1 Gallon = 1/42 Barrel`), $/Barrel = $/Gallon / (1/42) = 42 * $/Gallon!
        let gas_price_scale = 1.0
            / gas_idx
                .unit
                .conversion_factor_to(crude_idx.unit)
                .map_err(|e| Error::InvalidSpecification(e.to_string()))?;
        let dist_price_scale = 1.0
            / dist_idx
                .unit
                .conversion_factor_to(crude_idx.unit)
                .map_err(|e| Error::InvalidSpecification(e.to_string()))?;

        let f_crude = commodity_forward_curve(market, &self.crude_index)?
            .price_for_month(self.contract_month, self.expiry_date)?;
        let f_gas = commodity_forward_curve(market, &self.gasoline_index)?
            .price_for_month(self.contract_month, self.expiry_date)?
            * T::from_f64(gas_price_scale);
        let f_dist = commodity_forward_curve(market, &self.distillate_index)?
            .price_for_month(self.contract_month, self.expiry_date)?
            * T::from_f64(dist_price_scale);

        let w_gas = self.gasoline_ratio / self.crude_ratio;
        let w_dist = self.distillate_ratio / self.crude_ratio;
        Ok(f_gas * T::from_f64(w_gas) + f_dist * T::from_f64(w_dist) - f_crude)
    }

    /// Discounted PV of the refinery crack spread.
    ///
    /// # Errors
    ///
    /// Propagates validation, unit, curve, or discounting errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        if self.crude_quantity.amount <= 0.0 || self.payment_date < context.valuation {
            return Err(Error::InvalidSpecification(
                "CrackSpread crude_quantity or payment_date invalid".into(),
            ));
        }
        let crude_idx = commodity_index(&context.reference_data, &self.crude_index)?;
        let qty = self
            .crude_quantity
            .convert_to(crude_idx.unit)
            .map_err(|e| Error::InvalidSpecification(e.to_string()))?
            .amount;
        let margin = self.fair_margin_per_crude_unit(market, context)?;
        let df = market
            .discount(crude_idx.currency, crude_idx.currency)?
            .value(self.payment_date)?;
        let sign = if self.long_margin { 1.0 } else { -1.0 };
        Ok(PricingResult::new(
            (margin - T::from_f64(self.fixed_crack_margin)) * df * T::from_f64(sign * qty),
        ))
    }
}

impl Priceable for CrackSpread {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        Self::price(self, market, context)
    }
}
