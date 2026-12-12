//! Rates forecast routing, forwards, turns, and meeting-date step curves.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tenorquant_core::{Calendar, Date, DayCount, DayCountContext, Real};
use tenorquant_data::IndexId;
use tenorquant_market::{
    Curve, CurveId, CurveSpec, Market, MarketBuilder, MarketContext, MarketObjectBuilder,
    MarketObjectId, MarketObjectKind, NodeCurveBuilder, Result,
};

/// Index-to-forecast-curve routing held as a market extension object.
#[derive(Debug, Clone, Default)]
pub struct ForecastRouting {
    routes: BTreeMap<IndexId, CurveId>,
}

impl ForecastRouting {
    /// Creates an empty routing table.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds or replaces an index route.
    pub fn insert(&mut self, index: IndexId, curve: CurveId) {
        self.routes.insert(index, curve);
    }

    /// Returns the curve ID for an index.
    ///
    /// # Errors
    ///
    /// Returns an error when the index has no route.
    pub fn curve_for(&self, index: &IndexId) -> Result<CurveId> {
        self.routes.get(index).cloned().ok_or_else(|| {
            tenorquant_market::Error::MissingData(format!("forecast route for {index}"))
        })
    }

    /// Returns all registered `IndexId -> CurveId` forecast routes.
    pub fn routes(&self) -> &BTreeMap<IndexId, CurveId> {
        &self.routes
    }
}

/// The extension kind for [`ForecastRouting`].
#[derive(Debug)]
pub struct ForecastRoutingKind;

impl MarketObjectKind for ForecastRoutingKind {
    type Object<T: Real> = ForecastRouting;
}

/// The standard ID of the rates forecast-routing object.
pub const FORECAST_ROUTING_ID: &str = "RATES.FORECAST_ROUTING";

/// Returns the forecast curve for `index`.
///
/// # Errors
///
/// Returns an error for a missing routing object, index route, or curve.
pub fn forecast_curve<T: Real>(market: &Market<T>, index: &IndexId) -> Result<Arc<dyn Curve<T>>> {
    let routing = market.get::<ForecastRoutingKind>(&MarketObjectId::new(FORECAST_ROUTING_ID)?)?;
    let curve = routing.curve_for(index)?;
    market.curve(&curve)
}

/// Returns a simply compounded forward rate over an accrual period.
///
/// # Errors
///
/// Returns an error for missing market data or a zero/negative accrual period.
pub fn forward_rate<T: Real>(
    market: &Market<T>,
    index: &IndexId,
    start: Date,
    end: Date,
    day_count: DayCount,
) -> Result<T> {
    let curve = forecast_curve(market, index)?;
    let fraction = day_count.year_fraction(start, end, DayCountContext::default())?;
    if fraction <= 0.0 {
        return Err(tenorquant_market::Error::InvalidSpecification(
            "forward-rate accrual period must be positive".into(),
        ));
    }
    Ok((curve.value(start)? / curve.value(end)? - T::from_f64(1.0)) / T::from_f64(fraction))
}

/// An additive overnight-forward bump applied on one date.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Turn {
    /// Turn date.
    pub date: Date,
    /// Forward-rate bump as a decimal.
    pub forward_bump: f64,
}

/// A curve with additive overnight-forward bumps over index-native accrual periods.
pub struct TurnCurve<T: Real> {
    base: Arc<dyn Curve<T>>,
    turns: Vec<Turn>,
    day_count: DayCount,
    calendar: Calendar,
}

impl<T: Real> TurnCurve<T> {
    /// Creates a turn-adjusted curve from the index day count and fixing calendar.
    ///
    /// Each turn starts on its date and ends on the next business day. The adjustment applies only
    /// once that accrual period has ended.
    pub fn new(
        base: Arc<dyn Curve<T>>,
        turns: Vec<Turn>,
        day_count: DayCount,
        calendar: Calendar,
    ) -> Self {
        Self {
            base,
            turns,
            day_count,
            calendar,
        }
    }
}

impl<T: Real> Curve<T> for TurnCurve<T> {
    fn valuation_date(&self) -> Date {
        self.base.valuation_date()
    }

    fn value_kind(&self) -> tenorquant_market::CurveValueKind {
        self.base.value_kind()
    }

    fn value(&self, date: Date) -> Result<T> {
        let mut value = self.base.value(date)?;
        for turn in &self.turns {
            let accrual_end = self.calendar.add_business_days(turn.date, 1)?;
            if date >= accrual_end && turn.date >= self.base.valuation_date() {
                let fraction = self.day_count.year_fraction(
                    turn.date,
                    accrual_end,
                    DayCountContext::default(),
                )?;
                let bump = T::from_f64(turn.forward_bump * fraction);
                value = value * (-bump).exp();
            }
        }
        Ok(value)
    }
}

/// A curve with flat continuously compounded overnight forwards between meeting dates.
pub struct MeetingCurve<T: Real> {
    valuation: Date,
    dates: Vec<Date>,
    forwards: Vec<T>,
    day_count: DayCount,
}

impl<T: Real> MeetingCurve<T> {
    /// Creates a meeting-date step curve.
    ///
    /// `dates[i]` ends the interval to which `forwards[i]` applies. The final forward also applies
    /// after the final meeting date.
    ///
    /// # Errors
    ///
    /// Returns an error for empty, unsorted, or mismatched inputs.
    pub fn new(
        valuation: Date,
        dates: Vec<Date>,
        forwards: Vec<T>,
        day_count: DayCount,
    ) -> Result<Self> {
        if dates.is_empty()
            || dates.len() != forwards.len()
            || dates.iter().any(|date| *date <= valuation)
            || dates.windows(2).any(|pair| pair.first() >= pair.last())
        {
            return Err(tenorquant_market::Error::InvalidSpecification(
                "meeting dates must be increasing and match forward values".into(),
            ));
        }
        Ok(Self {
            valuation,
            dates,
            forwards,
            day_count,
        })
    }
}

impl<T: Real> Curve<T> for MeetingCurve<T> {
    fn valuation_date(&self) -> Date {
        self.valuation
    }

    fn value(&self, date: Date) -> Result<T> {
        if date < self.valuation {
            return Err(tenorquant_market::Error::InvalidSpecification(format!(
                "query {date} precedes valuation {}",
                self.valuation
            )));
        }
        let mut previous = self.valuation;
        let mut integrated = T::from_f64(0.0);
        for (meeting, forward) in self.dates.iter().zip(&self.forwards) {
            let end = date.min(*meeting);
            if end > previous {
                let fraction =
                    self.day_count
                        .year_fraction(previous, end, DayCountContext::default())?;
                integrated = integrated + forward.clone() * T::from_f64(fraction);
            }
            if date <= *meeting {
                return Ok((-integrated).exp());
            }
            previous = *meeting;
        }
        if let Some(forward) = self.forwards.last() {
            let fraction =
                self.day_count
                    .year_fraction(previous, date, DayCountContext::default())?;
            integrated = integrated + forward.clone() * T::from_f64(fraction);
        }
        Ok((-integrated).exp())
    }
}

/// A rates curve specification with optional turn and meeting-step data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RateCurveSpec {
    /// Base curve specification.
    pub curve: CurveSpec,
    /// Index forecast route.
    pub index: IndexId,
    /// Optional turn bumps.
    pub turns: Vec<Turn>,
    /// Meeting dates for a step curve.
    pub meeting_dates: Vec<Date>,
}

impl RateCurveSpec {
    /// Creates a base rates curve specification without turns or meeting steps.
    pub fn new(curve: CurveSpec, index: IndexId) -> Self {
        Self {
            curve,
            index,
            turns: Vec::new(),
            meeting_dates: Vec::new(),
        }
    }
}

/// Builds a rates curve and registers its forecast route.
pub struct RateCurveBuilder {
    base: NodeCurveBuilder,
    spec: RateCurveSpec,
}

impl RateCurveBuilder {
    /// Creates a rates curve builder with matching initial node values.
    ///
    /// # Errors
    ///
    /// Propagates base-builder validation errors.
    pub fn new(spec: RateCurveSpec, initial_values: Vec<f64>) -> Result<Self> {
        let base = NodeCurveBuilder::new(spec.curve.clone(), initial_values)?;
        Ok(Self { base, spec })
    }
}

impl<T: Real> MarketObjectBuilder<T> for RateCurveBuilder {
    fn variables(&self) -> &[tenorquant_core::VariableId] {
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
    ) -> Result<()> {
        <NodeCurveBuilder as MarketObjectBuilder<T>>::build(
            &self.base, parameters, market, context,
        )?;
        if !self.spec.turns.is_empty() {
            let curve = market.curve(&self.spec.curve.id)?;
            let index = context
                .reference_data
                .get::<crate::RateIndexCatalogue>(&self.spec.index)?;
            let calendar = context.reference_data.calendar(&index.calendar)?.clone();
            let replacement = std::mem::take(market);
            *market = replacement.replace_curve(
                self.spec.curve.id.clone(),
                Arc::new(TurnCurve::new(
                    curve,
                    self.spec.turns.clone(),
                    index.day_count,
                    calendar,
                )),
            );
        }
        if !self.spec.meeting_dates.is_empty() {
            if self.spec.meeting_dates.len() != parameters.len() {
                return Err(tenorquant_market::Error::InvalidSpecification(
                    "meeting dates and forward parameters have different lengths".into(),
                ));
            }
            let curve = MeetingCurve::new(
                self.spec.curve.valuation_date,
                self.spec.meeting_dates.clone(),
                parameters.to_vec(),
                self.spec.curve.day_count,
            )?;
            let replacement = std::mem::take(market);
            *market = replacement.replace_curve(self.spec.curve.id.clone(), Arc::new(curve));
        }
        market.update_object::<ForecastRoutingKind>(
            MarketObjectId::new(FORECAST_ROUTING_ID)?,
            ForecastRouting::new,
            |routing| routing.insert(self.spec.index.clone(), self.spec.curve.id.clone()),
        );
        Ok(())
    }
}
