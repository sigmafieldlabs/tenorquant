//! Contract-month commodity futures curves, monthly multiplicative seasonality profiles, and
//! location/grade differential basis curves (`CM02`).

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tenorquant_core::{ContractMonth, Date, Real, VariableId};
use tenorquant_data::{IndexId, QuoteKey};
use tenorquant_market::{
    CalibrationInstrument, Error, Market, MarketBuilder, MarketContext, MarketObjectBuilder,
    MarketObjectId, MarketObjectKind, Result,
};

/// Market extension-object identifier for [`CommodityForwardStore`].
pub const COMMODITY_FORWARDS_ID: &str = "COMMODITY.FORWARDS";

/// Market extension-object identifier for [`CommodityBasisStore`].
pub const COMMODITY_BASIS_ID: &str = "COMMODITY.BASIS";

/// Multiplicative 12-month seasonal shaping factors (`CM02`, e.g. winter/summer natural gas or
/// driving-season RBOB gasoline).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MonthlySeasonalityProfile {
    /// Positive monthly multipliers `[Jan, Feb, ..., Dec]`.
    pub factors: [f64; 12],
}

impl Default for MonthlySeasonalityProfile {
    fn default() -> Self {
        Self { factors: [1.0; 12] }
    }
}

impl MonthlySeasonalityProfile {
    /// Creates a seasonality profile normalized to unit geometric mean so annual average forward
    /// levels are preserved across seasonal shaping.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if any factor is non-positive or non-finite.
    pub fn normalized(raw_factors: [f64; 12]) -> Result<Self> {
        let mut log_sum = 0.0;
        for f in raw_factors {
            if !f.is_finite() || f <= 0.0 {
                return Err(Error::InvalidSpecification(
                    "MonthlySeasonalityProfile factors must be positive and finite".into(),
                ));
            }
            log_sum += f.ln();
        }
        let geo_mean = (log_sum / 12.0).exp();
        let mut factors = [1.0; 12];
        for (dst, src) in factors.iter_mut().zip(raw_factors.iter()) {
            *dst = *src / geo_mean;
        }
        Ok(Self { factors })
    }

    /// Returns the seasonal multiplier for `month` (`1..=12`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `month` lies outside `1..=12`.
    pub fn factor(&self, month: u8) -> Result<f64> {
        if !(1..=12).contains(&month) {
            return Err(Error::InvalidSpecification(format!(
                "invalid month {month} in MonthlySeasonalityProfile::factor"
            )));
        }
        Ok(self.factors[usize::from(month - 1)])
    }
}

/// Discrete contract-month pillar on a [`CommodityForwardCurve`] (`CM02`).
#[derive(Debug, Clone, PartialEq)]
pub struct CommodityCurvePillar<T: Real> {
    /// Delivery contract month (`F27..Z30`).
    pub contract_month: ContractMonth,
    /// Contract prompt / expiration date resolved from exchange conventions.
    pub expiry_date: Date,
    /// Outright futures/forward price in index units (`$/unit`).
    pub price: T,
}

/// Discrete contract-month commodity forward curve with optional seasonal log-linear interpolation
/// between quoted months (`CM02`).
#[derive(Debug, Clone)]
pub struct CommodityForwardCurve<T: Real> {
    index: IndexId,
    pillars: Vec<CommodityCurvePillar<T>>,
    seasonality: MonthlySeasonalityProfile,
}

impl<T: Real> CommodityForwardCurve<T> {
    /// Constructs a validated [`CommodityForwardCurve`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `pillars` is empty, contract months or expiry
    /// dates are not strictly increasing, or any pillar price is non-positive.
    pub fn new(
        index: IndexId,
        mut pillars: Vec<CommodityCurvePillar<T>>,
        seasonality: MonthlySeasonalityProfile,
    ) -> Result<Self> {
        if pillars.is_empty() {
            return Err(Error::InvalidSpecification(format!(
                "CommodityForwardCurve for {index} requires at least one contract-month pillar"
            )));
        }
        for f in seasonality.factors {
            if !f.is_finite() || f <= 0.0 {
                return Err(Error::InvalidSpecification(
                    "seasonality factors must be positive and finite".into(),
                ));
            }
        }
        pillars.sort_by_key(|p| p.contract_month);
        for (i, p) in pillars.iter().enumerate() {
            if !p.price.value().is_finite() || p.price.value() <= 0.0 {
                return Err(Error::InvalidSpecification(format!(
                    "commodity pillar {} price for {index} must be positive and finite",
                    p.contract_month
                )));
            }
            if i > 0 {
                let prev = &pillars[i - 1];
                if p.contract_month == prev.contract_month || p.expiry_date <= prev.expiry_date {
                    return Err(Error::InvalidSpecification(format!(
                        "commodity pillars for {index} must have strictly increasing contract months and expiry dates"
                    )));
                }
            }
        }
        Ok(Self {
            index,
            pillars,
            seasonality,
        })
    }

    /// Underlying commodity index identifier.
    pub fn index(&self) -> &IndexId {
        &self.index
    }

    /// Quoted contract-month pillars in ascending order.
    pub fn pillars(&self) -> &[CommodityCurvePillar<T>] {
        &self.pillars
    }

    /// Attached monthly seasonality profile.
    pub fn seasonality(&self) -> &MonthlySeasonalityProfile {
        &self.seasonality
    }

    /// Evaluates the futures/forward price for `(contract_month, expiry_date)`:
    /// returns the exact pillar when `contract_month` is quoted, or de-seasonalized log-linear
    /// interpolation across neighbouring pillars multiplied by `seasonality.factor(month)`.
    ///
    /// # Errors
    ///
    /// Propagates math or month validation errors.
    pub fn price_for_month(&self, contract_month: ContractMonth, expiry_date: Date) -> Result<T> {
        if let Ok(idx) = self
            .pillars
            .binary_search_by_key(&contract_month, |p| p.contract_month)
        {
            return Ok(self.pillars[idx].price.clone());
        }
        let target_s = self.seasonality.factor(contract_month.month)?;
        if expiry_date <= self.pillars[0].expiry_date || self.pillars.len() == 1 {
            let p0 = &self.pillars[0];
            let s0 = self.seasonality.factor(p0.contract_month.month)?;
            return Ok(p0.price.clone() * T::from_f64(target_s / s0));
        }
        let last = &self.pillars[self.pillars.len() - 1];
        if expiry_date >= last.expiry_date {
            let s_last = self.seasonality.factor(last.contract_month.month)?;
            return Ok(last.price.clone() * T::from_f64(target_s / s_last));
        }
        let mut hi = 1usize;
        while hi + 1 < self.pillars.len() && self.pillars[hi].expiry_date < expiry_date {
            hi += 1;
        }
        let p_lo = &self.pillars[hi - 1];
        let p_hi = &self.pillars[hi];
        let s_lo = self.seasonality.factor(p_lo.contract_month.month)?;
        let s_hi = self.seasonality.factor(p_hi.contract_month.month)?;
        let deseason_lo = (p_lo.price.clone() * T::from_f64(1.0 / s_lo)).ln()?;
        let deseason_hi = (p_hi.price.clone() * T::from_f64(1.0 / s_hi)).ln()?;
        let span =
            f64::from(p_hi.expiry_date.days_since_epoch() - p_lo.expiry_date.days_since_epoch());
        let w =
            f64::from(expiry_date.days_since_epoch() - p_lo.expiry_date.days_since_epoch()) / span;
        let interp_log = deseason_lo * T::from_f64(1.0 - w) + deseason_hi * T::from_f64(w);
        Ok(interp_log.exp() * T::from_f64(target_s))
    }

    /// Resolves the prompt futures pillar active on `observation_date` (earliest pillar whose
    /// `expiry_date >= observation_date`), implementing the exchange Calendar-Month Average (`CMA`)
    /// prompt roll rule (`CM03`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `observation_date` lies strictly after the final
    /// pillar on the curve.
    pub fn prompt_for_observation_date(
        &self,
        observation_date: Date,
    ) -> Result<(ContractMonth, T)> {
        for p in &self.pillars {
            if p.expiry_date >= observation_date {
                return Ok((p.contract_month, p.price.clone()));
            }
        }
        Err(Error::InvalidSpecification(format!(
            "observation date {observation_date} exceeds final pillar {} on commodity curve {}",
            self.pillars[self.pillars.len() - 1].expiry_date,
            self.index
        )))
    }
}

/// Store of [`CommodityForwardCurve`]s keyed by [`IndexId`] (`CM02`).
#[derive(Debug, Clone)]
pub struct CommodityForwardStore<T: Real> {
    curves: BTreeMap<IndexId, Arc<CommodityForwardCurve<T>>>,
}

impl<T: Real> Default for CommodityForwardStore<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Real> CommodityForwardStore<T> {
    /// Creates an empty forward-curve store.
    pub fn new() -> Self {
        Self {
            curves: BTreeMap::new(),
        }
    }

    /// Inserts or replaces a [`CommodityForwardCurve`].
    pub fn insert(&mut self, curve: CommodityForwardCurve<T>) {
        self.curves.insert(curve.index().clone(), Arc::new(curve));
    }

    /// Looks up a [`CommodityForwardCurve`] by `index`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::MissingData`] if `index` is absent.
    pub fn get(&self, index: &IndexId) -> Result<Arc<CommodityForwardCurve<T>>> {
        self.curves
            .get(index)
            .cloned()
            .ok_or_else(|| Error::MissingData(format!("commodity forward curve {index}")))
    }
}

/// [`MarketObjectKind`] for [`CommodityForwardStore`].
#[derive(Debug)]
pub struct CommodityForwardStoreKind;

impl MarketObjectKind for CommodityForwardStoreKind {
    type Object<T: Real> = CommodityForwardStore<T>;
}

/// Looks up the calibrated [`CommodityForwardCurve`] for `index` in `market`.
///
/// # Errors
///
/// Returns an error if [`COMMODITY_FORWARDS_ID`] or `index` is absent.
pub fn commodity_forward_curve<T: Real>(
    market: &Market<T>,
    index: &IndexId,
) -> Result<Arc<CommodityForwardCurve<T>>> {
    let store =
        market.get::<CommodityForwardStoreKind>(&MarketObjectId::new(COMMODITY_FORWARDS_ID)?)?;
    store.get(index)
}

/// Calibratable [`MarketObjectBuilder`] for a [`CommodityForwardCurve`] (`CM02`).
#[derive(Debug, Clone)]
pub struct CommodityForwardCurveBuilder {
    index: IndexId,
    months: Vec<(ContractMonth, Date)>,
    seasonality: MonthlySeasonalityProfile,
    variables: Vec<VariableId>,
    initial: Vec<f64>,
}

impl CommodityForwardCurveBuilder {
    /// Creates a builder from `(contract_month, expiry_date, initial_price)` pillars.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if pillars are empty, unordered, or non-positive.
    pub fn new(
        index: IndexId,
        pillars: Vec<(ContractMonth, Date, f64)>,
        seasonality: MonthlySeasonalityProfile,
    ) -> Result<Self> {
        let mut check_pillars = Vec::with_capacity(pillars.len());
        let mut months = Vec::with_capacity(pillars.len());
        let mut variables = Vec::with_capacity(pillars.len());
        let mut initial = Vec::with_capacity(pillars.len());
        for (cm, exp, p0) in pillars {
            check_pillars.push(CommodityCurvePillar {
                contract_month: cm,
                expiry_date: exp,
                price: p0,
            });
            months.push((cm, exp));
            variables.push(VariableId::new(format!(
                "COMMOD.FWD|{index}|{}",
                cm.code()
            ))?);
            initial.push(p0);
        }
        let _ = CommodityForwardCurve::new(index.clone(), check_pillars, seasonality)?;
        Ok(Self {
            index,
            months,
            seasonality,
            variables,
            initial,
        })
    }
}

impl<T: Real> MarketObjectBuilder<T> for CommodityForwardCurveBuilder {
    fn variables(&self) -> &[VariableId] {
        &self.variables
    }

    fn initial_values(&self) -> &[f64] {
        &self.initial
    }

    fn build(
        &self,
        parameters: &[T],
        market: &mut MarketBuilder<T>,
        _context: &MarketContext,
    ) -> Result<()> {
        if parameters.len() != self.months.len() {
            return Err(Error::InvalidSpecification(
                "CommodityForwardCurveBuilder parameter count mismatch".into(),
            ));
        }
        let mut pillars = Vec::with_capacity(self.months.len());
        for ((cm, exp), p) in self.months.iter().zip(parameters.iter()) {
            pillars.push(CommodityCurvePillar {
                contract_month: *cm,
                expiry_date: *exp,
                price: p.clone(),
            });
        }
        let curve = CommodityForwardCurve::new(self.index.clone(), pillars, self.seasonality)?;
        let store_id = MarketObjectId::<CommodityForwardStoreKind>::new(COMMODITY_FORWARDS_ID)?;
        market.update_object(store_id, CommodityForwardStore::new, |store| {
            store.insert(curve);
        });
        Ok(())
    }
}

/// Direct listed/OTC futures pillar quote used as a [`CalibrationInstrument`] (`CM02`).
#[derive(Debug, Clone)]
pub struct CommodityForwardQuote {
    /// Underlying commodity index.
    pub index: IndexId,
    /// Quoted contract month.
    pub contract_month: ContractMonth,
    /// Contract expiry date.
    pub expiry_date: Date,
    /// Snapshot quote key (`Measure::Price`).
    pub quote_key: QuoteKey,
}

impl<T: Real> CalibrationInstrument<T> for CommodityForwardQuote {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, _context: &MarketContext) -> Result<T> {
        let curve = commodity_forward_curve(market, &self.index)?;
        curve.price_for_month(self.contract_month, self.expiry_date)
    }
}

/// Additive differential pillar on a [`CommodityBasisCurve`] (`CM02`).
#[derive(Debug, Clone, PartialEq)]
pub struct CommodityBasisPillar<T: Real> {
    /// Contract month.
    pub contract_month: ContractMonth,
    /// Expiry / delivery reference date.
    pub expiry_date: Date,
    /// Differential `F_location(m) - F_hub(m)` in hub/location quotation units (may be negative).
    pub differential: T,
}

/// Additive location or grade differential curve $\Delta(m) = F_{\mathrm{loc}}(m) - F_{\mathrm{hub}}(m)$ (`CM02`).
#[derive(Debug, Clone)]
pub struct CommodityBasisCurve<T: Real> {
    basis_id: IndexId,
    hub_index: IndexId,
    pillars: Vec<CommodityBasisPillar<T>>,
}

impl<T: Real> CommodityBasisCurve<T> {
    /// Constructs a validated [`CommodityBasisCurve`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `pillars` is empty, unordered, or non-finite.
    pub fn new(
        basis_id: IndexId,
        hub_index: IndexId,
        mut pillars: Vec<CommodityBasisPillar<T>>,
    ) -> Result<Self> {
        if pillars.is_empty() {
            return Err(Error::InvalidSpecification(format!(
                "CommodityBasisCurve {basis_id} requires at least one pillar"
            )));
        }
        pillars.sort_by_key(|p| p.contract_month);
        for (i, p) in pillars.iter().enumerate() {
            if !p.differential.value().is_finite() {
                return Err(Error::InvalidSpecification(format!(
                    "basis differential for {basis_id} {} must be finite",
                    p.contract_month
                )));
            }
            if i > 0 {
                let prev = &pillars[i - 1];
                if p.contract_month == prev.contract_month || p.expiry_date <= prev.expiry_date {
                    return Err(Error::InvalidSpecification(format!(
                        "basis pillars for {basis_id} must be strictly increasing"
                    )));
                }
            }
        }
        Ok(Self {
            basis_id,
            hub_index,
            pillars,
        })
    }

    /// Basis curve identifier (e.g. `"MIDLAND_WTI_BASIS"`, `"WAHA_HH_BASIS"`).
    pub fn basis_id(&self) -> &IndexId {
        &self.basis_id
    }

    /// Reference hub index identifier.
    pub fn hub_index(&self) -> &IndexId {
        &self.hub_index
    }

    /// Pillars in ascending contract-month order.
    pub fn pillars(&self) -> &[CommodityBasisPillar<T>] {
        &self.pillars
    }

    /// Evaluates linear-interpolated differential $\Delta(m)$ for `(contract_month, expiry_date)`.
    pub fn differential(&self, contract_month: ContractMonth, expiry_date: Date) -> T {
        if let Ok(idx) = self
            .pillars
            .binary_search_by_key(&contract_month, |p| p.contract_month)
        {
            return self.pillars[idx].differential.clone();
        }
        if expiry_date <= self.pillars[0].expiry_date || self.pillars.len() == 1 {
            return self.pillars[0].differential.clone();
        }
        let last = &self.pillars[self.pillars.len() - 1];
        if expiry_date >= last.expiry_date {
            return last.differential.clone();
        }
        let mut hi = 1usize;
        while hi + 1 < self.pillars.len() && self.pillars[hi].expiry_date < expiry_date {
            hi += 1;
        }
        let p_lo = &self.pillars[hi - 1];
        let p_hi = &self.pillars[hi];
        let span =
            f64::from(p_hi.expiry_date.days_since_epoch() - p_lo.expiry_date.days_since_epoch());
        let w =
            f64::from(expiry_date.days_since_epoch() - p_lo.expiry_date.days_since_epoch()) / span;
        p_lo.differential.clone() * T::from_f64(1.0 - w)
            + p_hi.differential.clone() * T::from_f64(w)
    }
}

/// Store of [`CommodityBasisCurve`]s keyed by `basis_id` (`CM02`).
#[derive(Debug, Clone)]
pub struct CommodityBasisStore<T: Real> {
    curves: BTreeMap<IndexId, Arc<CommodityBasisCurve<T>>>,
}

impl<T: Real> Default for CommodityBasisStore<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Real> CommodityBasisStore<T> {
    /// Creates an empty basis store.
    pub fn new() -> Self {
        Self {
            curves: BTreeMap::new(),
        }
    }

    /// Inserts or replaces a [`CommodityBasisCurve`].
    pub fn insert(&mut self, curve: CommodityBasisCurve<T>) {
        self.curves
            .insert(curve.basis_id().clone(), Arc::new(curve));
    }

    /// Looks up a [`CommodityBasisCurve`] by `basis_id`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::MissingData`] if `basis_id` is absent.
    pub fn get(&self, basis_id: &IndexId) -> Result<Arc<CommodityBasisCurve<T>>> {
        self.curves
            .get(basis_id)
            .cloned()
            .ok_or_else(|| Error::MissingData(format!("commodity basis curve {basis_id}")))
    }
}

/// [`MarketObjectKind`] for [`CommodityBasisStore`].
#[derive(Debug)]
pub struct CommodityBasisStoreKind;

impl MarketObjectKind for CommodityBasisStoreKind {
    type Object<T: Real> = CommodityBasisStore<T>;
}

/// Calibratable [`MarketObjectBuilder`] for a [`CommodityBasisCurve`] (`CM02`).
#[derive(Debug, Clone)]
pub struct CommodityBasisCurveBuilder {
    basis_id: IndexId,
    hub_index: IndexId,
    months: Vec<(ContractMonth, Date)>,
    variables: Vec<VariableId>,
    initial: Vec<f64>,
}

impl CommodityBasisCurveBuilder {
    /// Creates a basis-curve builder from `(contract_month, expiry_date, initial_differential)` pillars.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if pillars are empty, unordered, or non-finite.
    pub fn new(
        basis_id: IndexId,
        hub_index: IndexId,
        pillars: Vec<(ContractMonth, Date, f64)>,
    ) -> Result<Self> {
        let mut check = Vec::with_capacity(pillars.len());
        let mut months = Vec::with_capacity(pillars.len());
        let mut variables = Vec::with_capacity(pillars.len());
        let mut initial = Vec::with_capacity(pillars.len());
        for (cm, exp, diff) in pillars {
            check.push(CommodityBasisPillar {
                contract_month: cm,
                expiry_date: exp,
                differential: diff,
            });
            months.push((cm, exp));
            variables.push(VariableId::new(format!(
                "COMMOD.BASIS|{basis_id}|{}",
                cm.code()
            ))?);
            initial.push(diff);
        }
        let _ = CommodityBasisCurve::new(basis_id.clone(), hub_index.clone(), check)?;
        Ok(Self {
            basis_id,
            hub_index,
            months,
            variables,
            initial,
        })
    }
}

impl<T: Real> MarketObjectBuilder<T> for CommodityBasisCurveBuilder {
    fn variables(&self) -> &[VariableId] {
        &self.variables
    }

    fn initial_values(&self) -> &[f64] {
        &self.initial
    }

    fn build(
        &self,
        parameters: &[T],
        market: &mut MarketBuilder<T>,
        _context: &MarketContext,
    ) -> Result<()> {
        if parameters.len() != self.months.len() {
            return Err(Error::InvalidSpecification(
                "CommodityBasisCurveBuilder parameter count mismatch".into(),
            ));
        }
        let mut pillars = Vec::with_capacity(self.months.len());
        for ((cm, exp), d) in self.months.iter().zip(parameters.iter()) {
            pillars.push(CommodityBasisPillar {
                contract_month: *cm,
                expiry_date: *exp,
                differential: d.clone(),
            });
        }
        let curve =
            CommodityBasisCurve::new(self.basis_id.clone(), self.hub_index.clone(), pillars)?;
        let store_id = MarketObjectId::<CommodityBasisStoreKind>::new(COMMODITY_BASIS_ID)?;
        market.update_object(store_id, CommodityBasisStore::new, |store| {
            store.insert(curve);
        });
        Ok(())
    }
}

/// Evaluates the outright forward price at a basis location (`F_hub(cm) + Delta(cm)`).
///
/// # Errors
///
/// Propagates missing hub or basis curve errors.
pub fn location_forward_price<T: Real>(
    market: &Market<T>,
    basis_id: &IndexId,
    contract_month: ContractMonth,
    expiry_date: Date,
) -> Result<T> {
    let basis_store =
        market.get::<CommodityBasisStoreKind>(&MarketObjectId::new(COMMODITY_BASIS_ID)?)?;
    let basis = basis_store.get(basis_id)?;
    let hub = commodity_forward_curve(market, basis.hub_index())?;
    let f_hub = hub.price_for_month(contract_month, expiry_date)?;
    Ok(f_hub + basis.differential(contract_month, expiry_date))
}
