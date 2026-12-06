//! Synthetic curve calibration, sensitivity, bootstrap, and registry tests.

use std::sync::Arc;

use tenorquant_core::{Currency, Date, DayCount, Dual, Dual2, Extrapolation, Real, ResidualScalar};
use tenorquant_data::{
    AsOf, InstrumentKey, MarketSnapshot, Measure, Quote, QuoteKey, QuoteStatus, ReferenceData,
    SnapshotBuilder, SourceId, Template, Term, Timestamp,
};
use tenorquant_market::{
    CalibrationInstrument, CalibrationRegistry, CurveId, CurveSpec, CurveValueKind, InitialGuess,
    InstrumentFactory, InstrumentSpec, InterpolationMethod, Market, MarketContext,
    MarketObjectBuilder, NodeCurve, NodeCurveBuilder, Result, SolverAlgorithm, SolverOptions,
    SolverProgram, SolverSpec, solve,
};

#[derive(Debug)]
struct TestInstrument {
    key: QuoteKey,
    curve: CurveId,
    date: Date,
}

impl<T: Real> CalibrationInstrument<T> for TestInstrument {
    fn key(&self) -> &QuoteKey {
        &self.key
    }

    fn value(&self, market: &Market<T>, _context: &MarketContext) -> Result<T> {
        market.curve(&self.curve)?.value(self.date)
    }
}

fn dates() -> Result<Vec<Date>> {
    Ok(vec![
        Date::EPOCH,
        Date::EPOCH.add_days(365)?,
        Date::EPOCH.add_days(730)?,
    ])
}

fn spec() -> Result<CurveSpec> {
    Ok(CurveSpec {
        schema_version: 1,
        id: CurveId::new("USD.SOFR")?,
        currency: Some(Currency::new("USD")?),
        valuation_date: Date::EPOCH,
        nodes: dates()?,
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
        kind: CurveValueKind::DiscountFactor,
    })
}

fn key(date: Date) -> Result<QuoteKey> {
    let term = match date.days_since_epoch() {
        0 => Term::Tenor("0D".parse()?),
        365 => Term::Tenor("1Y".parse()?),
        _ => Term::Tenor("2Y".parse()?),
    };
    Ok(QuoteKey {
        instrument: InstrumentKey::Template(Template {
            convention: "TEST.CURVE".parse()?,
            term,
            strike: None,
        }),
        measure: Measure::Price,
        side: tenorquant_data::Side::Mid,
    })
}

fn instruments() -> Result<Vec<TestInstrument>> {
    dates()?
        .into_iter()
        .filter(|date| *date != Date::EPOCH)
        .map(|date| {
            Ok(TestInstrument {
                key: key(date)?,
                curve: CurveId::new("USD.SOFR")?,
                date,
            })
        })
        .collect()
}

fn truth_market(parameters: Vec<f64>) -> Result<Market<f64>> {
    let curve = NodeCurve::new(spec()?, parameters)?;
    Market::builder()
        .with_curve(CurveId::new("USD.SOFR")?, Arc::new(curve))
        .and_then(|builder| {
            builder
                .with_discount_route(
                    Currency::new("USD")?,
                    Currency::new("USD")?,
                    CurveId::new("USD.SOFR")?,
                )
                .build()
        })
}

fn snapshot(parameters: Vec<f64>) -> Result<MarketSnapshot> {
    let market = truth_market(parameters)?;
    let mut builder = SnapshotBuilder::new(AsOf {
        date: Date::EPOCH,
        close: "TEST".parse()?,
    });
    for instrument in instruments()? {
        let value = market.curve(&instrument.curve)?.value(instrument.date)?;
        builder = builder.with_canonical_quote(
            instrument.key.clone(),
            Quote {
                value,
                observed: Timestamp::new("1970-01-01T00:00:00Z")?,
                source: SourceId::new("SYNTHETIC")?,
                status: QuoteStatus::Synthetic,
            },
        )?;
    }
    Ok(builder.build("2026.11.28")?)
}

fn context() -> Result<MarketContext> {
    let data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    Ok(MarketContext::new(Date::EPOCH, Arc::new(data)))
}

fn program<T: ResidualScalar>(initial: Vec<f64>) -> Result<SolverProgram<T>> {
    let builders: Vec<Arc<dyn MarketObjectBuilder<T>>> =
        vec![Arc::new(NodeCurveBuilder::new(spec()?, initial)?)];
    let instruments: Vec<Arc<dyn CalibrationInstrument<T>>> = instruments()?
        .into_iter()
        .map(|instrument| Arc::new(instrument) as Arc<dyn CalibrationInstrument<T>>)
        .collect();
    SolverProgram::new(builders, instruments)
}

fn assert_close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "expected {expected:.16e}, found {actual:.16e}"
    );
}

#[test]
fn global_solve_recovers_truth_and_sensitivity_sign() -> Result<()> {
    let result = solve(
        program::<Dual>(vec![0.8, 0.8, 0.8])?,
        &snapshot(vec![1.0, 0.97, 0.94])?,
        &context()?,
    )?;
    assert!(result.diagnostics.residual_norm < 1e-10);
    for (actual, expected) in result.parameters.iter().zip([0.97, 0.94]) {
        assert_close(*actual, expected, 1e-10);
    }
    let identity = result
        .parameter_sensitivity
        .try_mul(&result.model_jacobian)?;
    for row in 0..2 {
        for column in 0..2 {
            let expected = if row == column { 1.0 } else { 0.0 };
            assert_close(identity.get(row, column)?, expected, 1e-7);
        }
    }
    assert!(result.model_hessians.is_none());
    Ok(())
}

#[test]
fn dual2_solve_returns_symmetric_instrument_hessians() -> Result<()> {
    let result = solve(
        program::<Dual2>(vec![0.8, 0.8, 0.8])?,
        &snapshot(vec![1.0, 0.97, 0.94])?,
        &context()?,
    )?;
    let hessians = result
        .model_hessians
        .as_ref()
        .ok_or_else(|| tenorquant_core::Error::InvalidInput("missing Hessians".into()))?;
    assert_eq!(hessians.len(), 2);
    for hessian in hessians {
        for row in 0..2 {
            for column in 0..2 {
                assert_close(hessian.get(row, column)?, hessian.get(column, row)?, 1e-12);
            }
        }
    }
    Ok(())
}

#[test]
fn bootstrap_matches_global_solve() -> Result<()> {
    let snapshot = snapshot(vec![1.0, 0.97, 0.94])?;
    let global = solve(
        program::<Dual>(vec![0.8, 0.8, 0.8])?,
        &snapshot,
        &context()?,
    )?;
    let bootstrap = solve(
        program::<Dual>(vec![0.8, 0.8, 0.8])?
            .with_options(SolverAlgorithm::Bootstrap, SolverOptions::default()),
        &snapshot,
        &context()?,
    )?;
    for (actual, expected) in bootstrap.parameters.iter().zip(&global.parameters) {
        assert_close(*actual, *expected, 1e-8);
    }
    let warm = solve(
        program::<Dual>(vec![0.8, 0.8, 0.8])?.warm_start(&global.parameters)?,
        &snapshot,
        &context()?,
    )?;
    assert_eq!(warm.diagnostics.initial_guess, InitialGuess::WarmStart);
    Ok(())
}

#[test]
fn non_convergence_returns_an_error() -> Result<()> {
    let result = solve(
        program::<Dual>(vec![0.2, 0.2, 0.2])?.with_options(
            SolverAlgorithm::LevenbergMarquardt,
            SolverOptions {
                max_iterations: 1,
                tolerance: 1e-14,
                initial_damping: 1e-6,
            },
        ),
        &snapshot(vec![1.0, 0.97, 0.94])?,
        &context()?,
    );
    assert!(result.is_err());
    Ok(())
}

struct TestFactory;

impl<T: Real> InstrumentFactory<T> for TestFactory {
    fn build(
        &self,
        spec: &InstrumentSpec,
        context: &MarketContext,
    ) -> Result<Arc<dyn CalibrationInstrument<T>>> {
        let base = context.valuation;
        let date = match spec.key.instrument.clone() {
            InstrumentKey::Template(template) => match template.term {
                Term::Tenor(tenor) => match tenor.to_string().as_str() {
                    "0D" => base,
                    "1Y" => base.add_days(365)?,
                    "2Y" => base.add_days(730)?,
                    _ => base,
                },
                _ => base,
            },
            InstrumentKey::Security(_) => base,
        };
        Ok(Arc::new(TestInstrument {
            key: spec.key.clone(),
            curve: CurveId::new("USD.SOFR")?,
            date,
        }))
    }
}

#[test]
fn registry_builds_a_program_from_versioned_specification() -> Result<()> {
    let context = context()?;
    let registry =
        CalibrationRegistry::<Dual>::new().register("TEST.CURVE".parse()?, Arc::new(TestFactory));
    let specification = SolverSpec {
        schema_version: 1,
        curves: vec![spec()?],
        initial_node_values: vec![vec![0.8, 0.8, 0.8]],
        instruments: instruments()?
            .into_iter()
            .map(|instrument| InstrumentSpec {
                key: instrument.key,
                weight: 1.0,
            })
            .collect(),
        algorithm: SolverAlgorithm::LevenbergMarquardt,
        options: SolverOptions::default(),
    };
    let result = solve(
        registry.build(&specification, &context)?,
        &snapshot(vec![1.0, 0.97, 0.94])?,
        &context,
    )?;
    assert!(result.diagnostics.residual_norm < 1e-10);
    let text = serde_json::to_string(&specification)
        .map_err(|error| tenorquant_core::Error::InvalidInput(error.to_string()))?;
    let found: SolverSpec = serde_json::from_str(&text)
        .map_err(|error| tenorquant_core::Error::InvalidInput(error.to_string()))?;
    assert_eq!(specification, found);
    Ok(())
}
