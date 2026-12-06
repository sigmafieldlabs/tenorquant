//! Equity spot stores, continuous/discrete dividend schedules, borrow curves, and spot–forward
//! parity (`EQ02`).

use std::collections::BTreeMap;
use std::sync::Arc;

use tenorquant_core::{Date, Real, VariableId};
use tenorquant_data::{IndexId, Measure, QuoteKey};
use tenorquant_market::{
    CalibrationInstrument, Curve, CurveSpec, Error, Market, MarketBuilder, MarketContext,
    MarketObjectBuilder, MarketObjectId, MarketObjectKind, NodeCurve, Result,
};

use crate::equity_underlying_currency_and_calendar;

/// Market extension-object identifier for [`EquitySpotStore`].
pub const EQUITY_SPOTS_ID: &str = "EQUITY.SPOTS";

/// Market extension-object identifier for [`DividendStore`].
pub const EQUITY_DIVIDENDS_ID: &str = "EQUITY.DIVIDENDS";

/// Market extension-object identifier for [`BorrowStore`].
pub const EQUITY_BORROW_ID: &str = "EQUITY.BORROW";

/// Typed store of equity index spot levels keyed by [`IndexId`].
#[derive(Debug, Clone)]
pub struct EquitySpotStore<T: Real> {
    spots: BTreeMap<IndexId, T>,
}

impl<T: Real> Default for EquitySpotStore<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Real> EquitySpotStore<T> {
    /// Creates an empty spot store.
    pub fn new() -> Self {
        Self {
            spots: BTreeMap::new(),
        }
    }

    /// Inserts or replaces the spot index level for `index`.
    ///
    /// # Errors
    ///
    /// Returns an error if `spot` is non-positive or non-finite.
    pub fn insert(&mut self, index: IndexId, spot: T) -> Result<()> {
        if !spot.value().is_finite() || spot.value() <= 0.0 {
            return Err(Error::InvalidSpecification(format!(
                "equity spot for {index} must be positive and finite"
            )));
        }
        self.spots.insert(index, spot);
        Ok(())
    }

    /// Looks up the spot index level for `index`.
    ///
    /// # Errors
    ///
    /// Returns an error if `index` is absent.
    pub fn get(&self, index: &IndexId) -> Result<T> {
        self.spots
            .get(index)
            .cloned()
            .ok_or_else(|| Error::MissingData(format!("equity spot {index}")))
    }
}

/// [`MarketObjectKind`] for [`EquitySpotStore`].
#[derive(Debug)]
pub struct EquitySpotStoreKind;

impl MarketObjectKind for EquitySpotStoreKind {
    type Object<T: Real> = EquitySpotStore<T>;
}

/// Looks up the calibrated equity spot level for `index` in `market`.
///
/// # Errors
///
/// Returns an error if [`EQUITY_SPOTS_ID`] or `index` is absent.
pub fn equity_spot<T: Real>(market: &Market<T>, index: &IndexId) -> Result<T> {
    let store = market.get::<EquitySpotStoreKind>(&MarketObjectId::new(EQUITY_SPOTS_ID)?)?;
    store.get(index)
}

/// Calibratable [`MarketObjectBuilder`] for a single equity index spot variable.
#[derive(Debug, Clone)]
pub struct EquitySpotBuilder {
    index: IndexId,
    variables: [VariableId; 1],
    initial: [f64; 1],
}

impl EquitySpotBuilder {
    /// Creates a spot builder with positive `initial_spot`.
    ///
    /// # Errors
    ///
    /// Returns an error for non-positive `initial_spot`.
    pub fn new(index: IndexId, initial_spot: f64) -> Result<Self> {
        if !initial_spot.is_finite() || initial_spot <= 0.0 {
            return Err(Error::InvalidSpecification(
                "EquitySpotBuilder initial_spot must be positive and finite".into(),
            ));
        }
        let var = VariableId::new(format!("EQ.SPOT|{index}"))?;
        Ok(Self {
            index,
            variables: [var],
            initial: [initial_spot],
        })
    }
}

impl<T: Real> MarketObjectBuilder<T> for EquitySpotBuilder {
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
        let spot = parameters
            .first()
            .cloned()
            .ok_or_else(|| Error::InvalidSpecification("missing equity spot parameter".into()))?;
        if !spot.value().is_finite() || spot.value() <= 0.0 {
            return Err(Error::InvalidSpecification(
                "calibrated equity spot must remain positive and finite".into(),
            ));
        }
        let store_id = MarketObjectId::<EquitySpotStoreKind>::new(EQUITY_SPOTS_ID)?;
        let index = self.index.clone();
        market.update_object(store_id, EquitySpotStore::new, |store| {
            let _ = store.insert(index, spot);
        });
        Ok(())
    }
}

/// Directly quoted equity index spot level used as a [`CalibrationInstrument`].
#[derive(Debug, Clone)]
pub struct EquitySpotQuote {
    /// Index identifier.
    pub index: IndexId,
    /// Canonical quote key (`Measure::Price`).
    pub quote_key: QuoteKey,
}

impl<T: Real> CalibrationInstrument<T> for EquitySpotQuote {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, _context: &MarketContext) -> Result<T> {
        if self.quote_key.measure != Measure::Price {
            return Err(Error::InvalidSpecification(
                "EquitySpotQuote requires Measure::Price".into(),
            ));
        }
        equity_spot(market, &self.index)
    }
}

/// Discrete ex-dividend event combining a proportional fraction `proportional_yield` in `[0, 1)`
/// and/or a fixed cash index-point amount `cash_amount >= 0.0` paid on `payment_date >= ex_date`.
#[derive(Debug, Clone, PartialEq)]
pub struct DiscreteDividend {
    /// Ex-dividend date on which the index drops.
    pub ex_date: Date,
    /// Cash dividend payment date (`>= ex_date`) used to discount escrowed cash amounts.
    pub payment_date: Date,
    /// Fixed cash dividend in index points (`>= 0.0`).
    pub cash_amount: f64,
    /// Proportional dividend fraction of spot (`in [0.0, 1.0)`).
    pub proportional_yield: f64,
}

impl DiscreteDividend {
    /// Validates dividend dates, cash amount, and proportional yield bounds.
    ///
    /// # Errors
    ///
    /// Returns an error if `payment_date < ex_date`, `cash_amount < 0`, or `proportional_yield`
    /// lies outside `[0, 1)`.
    pub fn validate(&self) -> Result<()> {
        if self.payment_date < self.ex_date
            || !self.cash_amount.is_finite()
            || self.cash_amount < 0.0
            || !self.proportional_yield.is_finite()
            || !(0.0..1.0).contains(&self.proportional_yield)
        {
            return Err(Error::InvalidSpecification(format!(
                "invalid discrete dividend on {}",
                self.ex_date
            )));
        }
        Ok(())
    }
}

/// Combined continuous dividend-discount curve `DF_q(t) = exp(-int_0^t q(s) ds)` and discrete
/// ex-dividend schedule for an equity index (`EQ02`).
#[derive(Clone)]
pub struct DividendSchedule<T: Real> {
    /// Optional continuous dividend-yield discount curve (`None` means `DF_q(t) == 1.0`).
    pub continuous_curve: Option<Arc<dyn Curve<T>>>,
    /// Chronologically ordered discrete dividends.
    pub discrete_dividends: Vec<DiscreteDividend>,
}

impl<T: Real> DividendSchedule<T> {
    /// Creates a schedule from an optional continuous curve and discrete ex-dividend events.
    ///
    /// # Errors
    ///
    /// Propagates discrete-dividend validation errors.
    pub fn new(
        continuous_curve: Option<Arc<dyn Curve<T>>>,
        mut discrete_dividends: Vec<DiscreteDividend>,
    ) -> Result<Self> {
        for div in &discrete_dividends {
            div.validate()?;
        }
        discrete_dividends.sort_by_key(|d| d.ex_date);
        Ok(Self {
            continuous_curve,
            discrete_dividends,
        })
    }
}

/// Typed store of [`DividendSchedule`]s keyed by [`IndexId`].
#[derive(Clone)]
pub struct DividendStore<T: Real> {
    schedules: BTreeMap<IndexId, DividendSchedule<T>>,
}

impl<T: Real> Default for DividendStore<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Real> DividendStore<T> {
    /// Creates an empty dividend store.
    pub fn new() -> Self {
        Self {
            schedules: BTreeMap::new(),
        }
    }

    /// Inserts or replaces the dividend schedule for `index`.
    pub fn insert(&mut self, index: IndexId, schedule: DividendSchedule<T>) {
        self.schedules.insert(index, schedule);
    }

    /// Looks up the dividend schedule for `index`.
    pub fn get(&self, index: &IndexId) -> Option<&DividendSchedule<T>> {
        self.schedules.get(index)
    }
}

/// [`MarketObjectKind`] for [`DividendStore`].
#[derive(Debug)]
pub struct DividendStoreKind;

impl MarketObjectKind for DividendStoreKind {
    type Object<T: Real> = DividendStore<T>;
}

/// Typed store of equity repo / borrow-cost discount curves `DF_b(t) = exp(-int_0^t b(s) ds)`.
#[derive(Clone)]
pub struct BorrowStore<T: Real> {
    curves: BTreeMap<IndexId, Arc<dyn Curve<T>>>,
}

impl<T: Real> Default for BorrowStore<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Real> BorrowStore<T> {
    /// Creates an empty borrow-curve store.
    pub fn new() -> Self {
        Self {
            curves: BTreeMap::new(),
        }
    }

    /// Inserts or replaces the borrow curve for `index`.
    pub fn insert(&mut self, index: IndexId, curve: Arc<dyn Curve<T>>) {
        self.curves.insert(index, curve);
    }

    /// Looks up the borrow curve for `index`.
    pub fn get(&self, index: &IndexId) -> Option<&Arc<dyn Curve<T>>> {
        self.curves.get(index)
    }
}

/// [`MarketObjectKind`] for [`BorrowStore`].
#[derive(Debug)]
pub struct BorrowStoreKind;

impl MarketObjectKind for BorrowStoreKind {
    type Object<T: Real> = BorrowStore<T>;
}

/// Calibratable [`MarketObjectBuilder`] constructing a continuous dividend-discount [`NodeCurve`]
/// (plus optional discrete ex-dividends) in [`DividendStore`] from forward/futures quotes (`EQ02`).
#[derive(Debug, Clone)]
pub struct DividendYieldCurveBuilder {
    index: IndexId,
    spec: CurveSpec,
    discrete_dividends: Vec<DiscreteDividend>,
    variables: Vec<VariableId>,
    initial_values: Vec<f64>,
}

impl DividendYieldCurveBuilder {
    /// Creates a dividend-curve builder whose nodes `spec.nodes[1..]` are calibrated dividend
    /// discount factors `DF_q(t_i)`.
    ///
    /// # Errors
    ///
    /// Returns an error if `spec.nodes.len() < 2`, `initial_values` mismatches `spec.nodes.len() - 1`,
    /// or any discrete dividend is invalid.
    pub fn new(
        index: IndexId,
        spec: CurveSpec,
        initial_values: Vec<f64>,
        discrete_dividends: Vec<DiscreteDividend>,
    ) -> Result<Self> {
        if spec.nodes.len() < 2 || initial_values.len() + 1 != spec.nodes.len() {
            return Err(Error::InvalidSpecification(
                "DividendYieldCurveBuilder requires >= 2 nodes and matching initial_values".into(),
            ));
        }
        for div in &discrete_dividends {
            div.validate()?;
        }
        let variables = spec
            .nodes
            .iter()
            .skip(1)
            .map(|date| VariableId::new(format!("{}|{date}", spec.id)))
            .collect::<tenorquant_core::Result<Vec<_>>>()?;
        Ok(Self {
            index,
            spec,
            discrete_dividends,
            variables,
            initial_values,
        })
    }
}

impl<T: Real> MarketObjectBuilder<T> for DividendYieldCurveBuilder {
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
    ) -> Result<()> {
        let mut values = Vec::with_capacity(parameters.len() + 1);
        values.push(T::from_f64(1.0));
        values.extend_from_slice(parameters);
        let curve = Arc::new(NodeCurve::new(self.spec.clone(), values)?);
        let schedule = DividendSchedule::new(Some(curve), self.discrete_dividends.clone())?;
        let store_id = MarketObjectId::<DividendStoreKind>::new(EQUITY_DIVIDENDS_ID)?;
        let idx = self.index.clone();
        market.update_object(store_id, DividendStore::new, |store| {
            store.insert(idx, schedule);
        });
        Ok(())
    }
}

/// Evaluates the arbitrage-free spot–forward parity equity index forward level `F(0, delivery)`
/// combining index spot, settlement-currency discount curve, continuous dividend yield, discrete
/// cash/proportional ex-dividend schedule, and optional repo/borrow curve (`EQ02`):
///
/// `F(0, T) = ((S_0 * prod_{t_i <= T}(1 - alpha_i) - sum_{t_i <= T} d_i * D_r(t_pay,i)) * D_q(T) * D_b(T)) / D_r(T)`
///
/// # Errors
///
/// Returns an error if `delivery < context.valuation`, spot/discount curves are absent, or
/// escrowed cash dividends exceed the adjusted spot level.
pub fn equity_forward_price<T: Real>(
    market: &Market<T>,
    context: &MarketContext,
    index: &IndexId,
    delivery: Date,
) -> Result<T> {
    if delivery < context.valuation {
        return Err(Error::InvalidSpecification(format!(
            "equity forward delivery {delivery} precedes valuation {}",
            context.valuation
        )));
    }
    let (ccy, _, _) = equity_underlying_currency_and_calendar(&context.reference_data, index)?;
    let spot = equity_spot(market, index)?;
    if delivery == context.valuation {
        return Ok(spot);
    }
    let disc = market.discount(ccy, ccy)?;
    let df_r = disc.value(delivery)?;

    let mut prop_factor = 1.0_f64;
    let mut cash_pv = T::from_f64(0.0);
    let mut df_q = T::from_f64(1.0);

    if let Ok(div_store) =
        market.get::<DividendStoreKind>(&MarketObjectId::new(EQUITY_DIVIDENDS_ID)?)
        && let Some(sched) = div_store.get(index)
    {
        if let Some(q_curve) = &sched.continuous_curve {
            df_q = q_curve.value(delivery)?;
        }
        for div in &sched.discrete_dividends {
            if div.ex_date > context.valuation && div.ex_date <= delivery {
                prop_factor *= 1.0 - div.proportional_yield;
                if div.cash_amount > 0.0 {
                    cash_pv =
                        cash_pv + T::from_f64(div.cash_amount) * disc.value(div.payment_date)?;
                }
            }
        }
    }

    let df_b = if let Ok(borrow_store) =
        market.get::<BorrowStoreKind>(&MarketObjectId::new(EQUITY_BORROW_ID)?)
        && let Some(b_curve) = borrow_store.get(index)
    {
        b_curve.value(delivery)?
    } else {
        T::from_f64(1.0)
    };

    let prepaid_spot = spot * T::from_f64(prop_factor) - cash_pv;
    if prepaid_spot.value() <= 0.0 {
        return Err(Error::InvalidSpecification(format!(
            "escrowed discrete dividends exceed spot for {index} on {delivery}"
        )));
    }
    Ok(prepaid_spot * df_q * df_b / df_r)
}

/// Calibratable [`MarketObjectBuilder`] constructing an equity repo / stock-borrow discount
/// [`NodeCurve`] in [`BorrowStore`] (`EQ02`).
#[derive(Debug, Clone)]
pub struct BorrowCurveBuilder {
    underlying: IndexId,
    spec: CurveSpec,
    variables: Vec<VariableId>,
    initial_values: Vec<f64>,
}

impl BorrowCurveBuilder {
    /// Creates a borrow-curve builder whose calibrated nodes `spec.nodes[1..]` are borrow discount
    /// factors `DF_b(t_i) = exp(-int_0^{t_i} b(s) ds)`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `spec.nodes.len() < 2` or `initial_values` length mismatches.
    pub fn new(underlying: IndexId, spec: CurveSpec, initial_values: Vec<f64>) -> Result<Self> {
        if spec.nodes.len() < 2 || initial_values.len() + 1 != spec.nodes.len() {
            return Err(Error::InvalidSpecification(
                "BorrowCurveBuilder requires >= 2 nodes and matching initial_values".into(),
            ));
        }
        let variables = spec
            .nodes
            .iter()
            .skip(1)
            .map(|date| VariableId::new(format!("{}|{date}", spec.id)))
            .collect::<tenorquant_core::Result<Vec<_>>>()?;
        Ok(Self {
            underlying,
            spec,
            variables,
            initial_values,
        })
    }
}

impl<T: Real> MarketObjectBuilder<T> for BorrowCurveBuilder {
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
    ) -> Result<()> {
        let mut values = Vec::with_capacity(parameters.len() + 1);
        values.push(T::from_f64(1.0));
        values.extend_from_slice(parameters);
        let curve = Arc::new(NodeCurve::new(self.spec.clone(), values)?);
        let store_id = MarketObjectId::<BorrowStoreKind>::new(EQUITY_BORROW_ID)?;
        let und = self.underlying.clone();
        market.update_object(store_id, BorrowStore::new, |store| {
            store.insert(und, curve);
        });
        Ok(())
    }
}
