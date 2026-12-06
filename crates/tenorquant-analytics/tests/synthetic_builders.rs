//! Multi-builder synthetic truth parameter slicing.

use std::sync::Arc;

use tenorquant_analytics::build_truth_market;
use tenorquant_core::{Date, DayCount, Dual, Real, VariableId};
use tenorquant_data::ReferenceData;
use tenorquant_market::{
    ConstantCurve, Curve, CurveId, MarketBuilder, MarketContext, MarketObjectBuilder, Result,
};

struct TestCurveBuilder {
    id: CurveId,
    variable: VariableId,
    initial: f64,
}

impl TestCurveBuilder {
    fn new(id: &str, initial: f64) -> Result<Self> {
        Ok(Self {
            id: CurveId::new(id)?,
            variable: VariableId::new(id)?,
            initial,
        })
    }
}

impl<T: Real> MarketObjectBuilder<T> for TestCurveBuilder {
    fn variables(&self) -> &[VariableId] {
        std::slice::from_ref(&self.variable)
    }

    fn initial_values(&self) -> &[f64] {
        std::slice::from_ref(&self.initial)
    }

    fn build(
        &self,
        parameters: &[T],
        market: &mut MarketBuilder<T>,
        _context: &MarketContext,
    ) -> Result<()> {
        if parameters.len() != 1 {
            return Err(tenorquant_market::Error::InvalidSpecification(
                "test curve received the wrong parameter slice".into(),
            ));
        }
        let rate = parameters.first().cloned().ok_or_else(|| {
            tenorquant_market::Error::InvalidSpecification("missing test curve rate".into())
        })?;
        let curve: Arc<dyn Curve<T>> =
            Arc::new(ConstantCurve::new(Date::EPOCH, rate, DayCount::Act365F));
        let replacement = std::mem::take(market);
        *market = replacement.with_curve(self.id.clone(), curve)?;
        Ok(())
    }
}

#[test]
fn truth_market_gives_each_builder_only_its_own_parameters() -> Result<()> {
    let context = MarketContext::new(
        Date::EPOCH,
        Arc::new(ReferenceData::from_json(include_str!(
            "../../../data/reference/initial.json"
        ))?),
    );
    let builders: Vec<Arc<dyn MarketObjectBuilder<Dual>>> = vec![
        Arc::new(TestCurveBuilder::new("CURVE.A", 0.01)?),
        Arc::new(TestCurveBuilder::new("CURVE.B", 0.02)?),
    ];
    let parameters = vec![
        Dual::variable(VariableId::new("CURVE.A")?, 0.04),
        Dual::variable(VariableId::new("CURVE.B")?, 0.05),
    ];
    let market = build_truth_market(&builders, &parameters, &context)?;
    let date = Date::EPOCH.add_days(365)?;
    let first = market.curve(&CurveId::new("CURVE.A")?)?.value(date)?;
    let second = market.curve(&CurveId::new("CURVE.B")?)?.value(date)?;
    assert!((first.value() - (-0.04_f64).exp()).abs() < 1e-12);
    assert!((second.value() - (-0.05_f64).exp()).abs() < 1e-12);
    assert_eq!(
        first.derivative(&VariableId::new("CURVE.A")?),
        -first.value()
    );
    assert_eq!(
        second.derivative(&VariableId::new("CURVE.B")?),
        -second.value()
    );
    Ok(())
}
