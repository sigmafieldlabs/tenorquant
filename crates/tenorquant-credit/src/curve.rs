//! Validated survival curves, typed routing, and calibration builders.

use std::collections::BTreeMap;
use std::sync::Arc;

use tenorquant_core::{Currency, Date, DayCount, DayCountContext, Real, VariableId};
use tenorquant_data::{CreditTierId, DocClauseId, EntityId};
use tenorquant_market::{
    Curve, CurveId, CurveSpec, CurveValueKind, Error, InterpolationMethod, Market, MarketBuilder,
    MarketContext, MarketObjectBuilder, MarketObjectId, MarketObjectKind, NodeCurve, Result,
};

/// Identity of a reference obligation's survival curve.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CreditCurveKey {
    /// Reference legal entity.
    pub entity: EntityId,
    /// Debt seniority tier.
    pub tier: CreditTierId,
    /// Documentation clause, including restructuring treatment.
    pub doc_clause: DocClauseId,
    /// Contract and discounting currency.
    pub currency: Currency,
}

/// Log-linear survival probabilities with piecewise-constant hazard rates.
#[derive(Clone)]
pub struct SurvivalCurve<T: Real> {
    curve: Arc<NodeCurve<T>>,
}

impl<T: Real> SurvivalCurve<T> {
    /// Creates a survival curve with a unit-probability origin.
    ///
    /// Values must be positive, at most one, and non-increasing. Log-linear interpolation then
    /// preserves those properties between nodes. Flat-forward extrapolation extends the final
    /// hazard rate rather than silently extending survival at probability one.
    ///
    /// # Errors
    ///
    /// Returns an error for an unsupported curve specification, invalid probabilities, increasing
    /// survival, or an interpolation-domain failure.
    pub fn new(spec: CurveSpec, values: Vec<T>) -> Result<Self> {
        let allowed_interp = matches!(
            spec.interpolation,
            InterpolationMethod::LogLinear
                | InterpolationMethod::FlatForward
                | InterpolationMethod::LinearZeroRate
                | InterpolationMethod::MonotoneConvex
        );
        if spec.kind != CurveValueKind::SurvivalProbability
            || !allowed_interp
            || spec.nodes.first() != Some(&spec.valuation_date)
            || values.len() != spec.nodes.len()
            || values.len() < 2
            || values
                .first()
                .is_none_or(|value| (value.value() - 1.0).abs() > 1e-12)
            || values.iter().any(|value| {
                !value.value().is_finite() || value.value() <= 0.0 || value.value() > 1.0
            })
            || values.windows(2).any(|pair| {
                pair.first()
                    .is_none_or(|left| pair.last().is_none_or(|right| right.value() > left.value()))
            })
        {
            return Err(Error::InvalidSpecification(
                "survival curves require a unit origin and non-increasing survival probabilities"
                    .into(),
            ));
        }
        Ok(Self {
            curve: Arc::new(NodeCurve::new(spec, values)?),
        })
    }

    /// Returns the average continuously compounded hazard rate between two dates.
    ///
    /// # Errors
    ///
    /// Returns an error for a non-positive interval, an earlier date before curve valuation, or an
    /// interpolation/day-count failure.
    pub fn hazard_rate(&self, start: Date, end: Date) -> Result<T> {
        if start < self.curve.valuation_date() || end <= start {
            return Err(Error::InvalidSpecification(
                "hazard rates require valuation <= start < end".into(),
            ));
        }
        let fraction =
            self.curve
                .spec()
                .day_count
                .year_fraction(start, end, DayCountContext::default())?;
        if fraction <= 0.0 {
            return Err(Error::InvalidSpecification(
                "hazard-rate interval has a non-positive year fraction".into(),
            ));
        }
        Ok(-(self.curve.value(end)? / self.curve.value(start)?).ln()? / T::from_f64(fraction))
    }
}

impl<T: Real> Curve<T> for SurvivalCurve<T> {
    fn valuation_date(&self) -> Date {
        self.curve.valuation_date()
    }

    fn value_kind(&self) -> CurveValueKind {
        CurveValueKind::SurvivalProbability
    }

    fn node_dates(&self) -> Option<Vec<Date>> {
        self.curve.node_dates()
    }

    fn day_count(&self) -> Option<tenorquant_core::DayCount> {
        self.curve.day_count()
    }

    fn value(&self, date: Date) -> Result<T> {
        self.curve.value(date)
    }
}

/// Immutable routes from credit identifiers to survival curves.
#[derive(Debug, Clone, Default)]
pub struct SurvivalCurveRouting {
    routes: BTreeMap<CreditCurveKey, CurveId>,
}

impl SurvivalCurveRouting {
    /// Creates an empty routing table.
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts or replaces a credit curve route.
    pub fn insert(&mut self, key: CreditCurveKey, curve: CurveId) {
        self.routes.insert(key, curve);
    }

    /// Returns a curve identifier for a credit key.
    ///
    /// # Errors
    ///
    /// Returns an error when no curve is registered for the full key.
    pub fn curve_id(&self, key: &CreditCurveKey) -> Result<&CurveId> {
        self.routes
            .get(key)
            .ok_or_else(|| Error::MissingData(format!("survival route for {}", key.entity)))
    }

    /// Returns all registered `CreditCurveKey -> CurveId` survival routes.
    pub fn routes(&self) -> &BTreeMap<CreditCurveKey, CurveId> {
        &self.routes
    }
}

/// Extension kind for credit-curve routing.
#[derive(Debug)]
pub struct SurvivalRoutingKind;

impl MarketObjectKind for SurvivalRoutingKind {
    type Object<T: Real> = SurvivalCurveRouting;
}

/// Standard extension-object identifier for credit-curve routing.
pub const SURVIVAL_ROUTING_ID: &str = "CREDIT.SURVIVAL.ROUTING";

/// Resolves a validated survival curve from the shared market.
///
/// # Errors
///
/// Returns an error for missing routing, a missing curve, or a curve of the wrong value kind.
pub fn survival_curve<T: Real>(
    market: &Market<T>,
    key: &CreditCurveKey,
) -> Result<Arc<dyn Curve<T>>> {
    let id = MarketObjectId::<SurvivalRoutingKind>::new(SURVIVAL_ROUTING_ID)?;
    let curve_id = market.get(&id)?.curve_id(key)?.clone();
    let curve = market.curve(&curve_id)?;
    if curve.value_kind() != CurveValueKind::SurvivalProbability {
        return Err(Error::TypeMismatch(format!(
            "curve {curve_id} is not a survival-probability curve"
        )));
    }
    Ok(curve)
}

/// A scalar-generic survival-curve builder for the shared calibration solver.
pub struct SurvivalCurveBuilder {
    spec: CurveSpec,
    key: CreditCurveKey,
    initial_values: Vec<f64>,
    variables: Vec<VariableId>,
}

impl SurvivalCurveBuilder {
    /// Creates a builder from non-origin initial probabilities.
    ///
    /// # Errors
    ///
    /// Returns an error for inconsistent node/parameter counts or invalid variable identifiers.
    pub fn new(spec: CurveSpec, key: CreditCurveKey, initial_values: Vec<f64>) -> Result<Self> {
        if spec.nodes.first() != Some(&spec.valuation_date)
            || initial_values.len() + 1 != spec.nodes.len()
        {
            return Err(Error::InvalidSpecification(
                "survival calibration needs a curve origin and one value per remaining node".into(),
            ));
        }
        let variables = spec
            .nodes
            .iter()
            .skip(1)
            .map(|date| VariableId::new(format!("{}|{date}", spec.id)))
            .collect::<tenorquant_core::Result<Vec<_>>>()?;
        Ok(Self {
            spec,
            key,
            initial_values,
            variables,
        })
    }
}

impl<T: Real> MarketObjectBuilder<T> for SurvivalCurveBuilder {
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
        let mut values = vec![T::from_f64(1.0)];
        values.extend_from_slice(parameters);
        let curve = SurvivalCurve::new(self.spec.clone(), values)?;
        let replacement = std::mem::take(market);
        *market = replacement.with_curve(self.spec.id.clone(), Arc::new(curve))?;
        let id = MarketObjectId::<SurvivalRoutingKind>::new(SURVIVAL_ROUTING_ID)?;
        let key = self.key.clone();
        let curve_id = self.spec.id.clone();
        market.update_object(id, SurvivalCurveRouting::new, |routing| {
            routing.insert(key, curve_id);
        });
        Ok(())
    }
}

/// A survival curve shifted by a parallel continuously compounded hazard rate.
pub struct HazardShiftedCurve<T: Real> {
    base: Arc<dyn Curve<T>>,
    shift: f64,
}

impl<T: Real> HazardShiftedCurve<T> {
    /// Creates a hazard-shifted survival curve with `Q_shifted(t)=Q(t)exp(-shift*y(t))`.
    ///
    /// # Errors
    ///
    /// Returns an error for a non-finite shift or a base curve that is not survival-probability
    /// valued.
    pub fn new(base: Arc<dyn Curve<T>>, shift: f64) -> Result<Self> {
        if !shift.is_finite() || base.value_kind() != CurveValueKind::SurvivalProbability {
            return Err(Error::InvalidSpecification(
                "hazard shifts require a finite shift and a survival-probability curve".into(),
            ));
        }
        Ok(Self { base, shift })
    }
}

impl<T: Real> Curve<T> for HazardShiftedCurve<T> {
    fn valuation_date(&self) -> Date {
        self.base.valuation_date()
    }

    fn value_kind(&self) -> CurveValueKind {
        CurveValueKind::SurvivalProbability
    }

    fn node_dates(&self) -> Option<Vec<Date>> {
        self.base.node_dates()
    }

    fn day_count(&self) -> Option<DayCount> {
        self.base.day_count()
    }

    fn value(&self, date: Date) -> Result<T> {
        let fraction = DayCount::Act365F.year_fraction(
            self.base.valuation_date(),
            date,
            DayCountContext::default(),
        )?;
        Ok(self.base.value(date)? * T::from_f64(-self.shift * fraction).exp())
    }
}
