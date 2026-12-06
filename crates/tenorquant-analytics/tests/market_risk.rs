//! Independent market-risk references and deterministic scenario tests.

use std::sync::Arc;

use serde::Deserialize;
use tenorquant_analytics::{
    QuoteShock, Scenario, ScenarioOutcome, ShockType, apply_scenario, covariance_var,
    evaluate_scenarios, historical_var, parametric_var, run_scenario, scenario_pnl,
};
use tenorquant_core::{Date, Dual, Extrapolation, Real};
use tenorquant_data::{
    AsOf, Fixing, Measure, Quote, QuoteKey, QuoteStatus, ReferenceData, Side, SnapshotBuilder,
    SourceId, Timestamp, template_key,
};
use tenorquant_market::{
    CalibrationInstrument, CurveId, CurveSpec, CurveValueKind, InterpolationMethod, Market,
    MarketContext, MarketObjectBuilder, NodeCurveBuilder, Result, SolverProgram,
};
use tenorquant_pricing::{Priceable, PricingContext, PricingResult};

#[derive(Debug, Deserialize)]
struct Fixture {
    source: String,
    pnl: Vec<f64>,
    historical: Historical,
    parametric: Parametric,
    scenarios: ScenarioFixture,
}

#[derive(Debug, Deserialize)]
struct Historical {
    confidence: f64,
    tail_count: usize,
    value_at_risk: f64,
    expected_shortfall: f64,
}

#[derive(Debug, Deserialize)]
struct Parametric {
    means: Vec<f64>,
    covariance: Vec<Vec<f64>>,
    weights: Vec<f64>,
    confidence: f64,
    mean_pnl: f64,
    variance_pnl: f64,
    value_at_risk: f64,
    expected_shortfall: f64,
}

#[derive(Debug, Deserialize)]
struct ScenarioFixture {
    base_quote: f64,
    absolute_amount: f64,
    absolute_result: f64,
    relative_amount: f64,
    relative_result: f64,
    shifted_log_shift: f64,
    shifted_log_amount: f64,
    shifted_log_result: f64,
}

fn fixture() -> Result<Fixture> {
    serde_json::from_str(include_str!("data/market_risk.json"))
        .map_err(|error| tenorquant_market::Error::InvalidSpecification(error.to_string()))
}

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "actual {actual:.16e}, expected {expected:.16e}"
    );
}

#[test]
fn historical_tail_matches_numpy_and_preserves_profitable_tails() -> Result<()> {
    let fixture = fixture()?;
    assert!(fixture.source.contains("NumPy"));
    let result = historical_var(&fixture.pnl, fixture.historical.confidence)?;
    assert_eq!(result.observations, Some(fixture.pnl.len()));
    assert_eq!(fixture.historical.tail_count, 5);
    close(
        result.value_at_risk,
        fixture.historical.value_at_risk,
        1e-12,
    );
    close(
        result.expected_shortfall,
        fixture.historical.expected_shortfall,
        1e-12,
    );
    assert!(result.expected_shortfall >= result.value_at_risk);
    let profitable = historical_var(&[100.0, 200.0, 300.0, 400.0], 0.75)?;
    assert!(profitable.value_at_risk < 0.0);
    assert!(historical_var(&[], 0.95).is_err());
    assert!(historical_var(&fixture.pnl, 1.0).is_err());
    Ok(())
}

#[test]
fn historical_var_handles_minimal_samples_without_panicking() -> Result<()> {
    let one = historical_var(&[42.0], 0.95)?;
    close(one.value_at_risk, -42.0, 1e-12);
    close(one.expected_shortfall, -42.0, 1e-12);
    let two = historical_var(&[100.0, 0.0], 0.95)?;
    close(two.value_at_risk, 0.0, 1e-12);
    close(two.expected_shortfall, 0.0, 1e-12);
    Ok(())
}

#[test]
fn covariance_and_normal_tail_match_independent_values() -> Result<()> {
    let fixture = fixture()?;
    let covariance = tenorquant_core::Matrix::from_rows(fixture.parametric.covariance.clone())?;
    let result = covariance_var(
        &fixture.parametric.means,
        &covariance,
        &fixture.parametric.weights,
        fixture.parametric.confidence,
    )?;
    close(result.value_at_risk, fixture.parametric.value_at_risk, 1e-9);
    close(
        result.expected_shortfall,
        fixture.parametric.expected_shortfall,
        1e-9,
    );
    let direct = parametric_var(
        fixture.parametric.mean_pnl,
        fixture.parametric.variance_pnl,
        fixture.parametric.confidence,
    )?;
    close(direct.value_at_risk, result.value_at_risk, 1e-12);
    close(direct.expected_shortfall, result.expected_shortfall, 1e-12);
    close(
        parametric_var(0.0, 1.0, 0.975)?.value_at_risk,
        1.959963984540054,
        1e-9,
    );
    close(
        parametric_var(0.0, 1.0, 0.99)?.value_at_risk,
        2.3263478740408408,
        1e-9,
    );
    assert!(parametric_var(0.0, -1.0, 0.95).is_err());
    Ok(())
}

fn quote_key() -> Result<QuoteKey> {
    Ok(template_key("TEST.CURVE", "1Y", Measure::Price, Side::Mid)?)
}

fn snapshot(value: f64) -> Result<tenorquant_data::MarketSnapshot> {
    let mut builder = SnapshotBuilder::new(AsOf {
        date: Date::EPOCH,
        close: "TEST".parse()?,
    });
    builder = builder.with_canonical_quote(
        quote_key()?,
        Quote {
            value,
            observed: Timestamp::new("1970-01-01T00:00:00Z")?,
            source: SourceId::new("SYNTHETIC")?,
            status: QuoteStatus::Synthetic,
        },
    )?;
    Ok(builder.build("2026.11.28")?)
}

fn context() -> Result<MarketContext> {
    let data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    Ok(MarketContext::new(Date::EPOCH, Arc::new(data)))
}

#[test]
fn scenarios_transform_and_reverse_without_losing_metadata() -> Result<()> {
    let fixture = fixture()?;
    let base = snapshot(fixture.scenarios.base_quote)?;
    for (kind, amount, expected) in [
        (
            ShockType::Absolute,
            fixture.scenarios.absolute_amount,
            fixture.scenarios.absolute_result,
        ),
        (
            ShockType::Relative,
            fixture.scenarios.relative_amount,
            fixture.scenarios.relative_result,
        ),
        (
            ShockType::ShiftedLog {
                shift: fixture.scenarios.shifted_log_shift,
            },
            fixture.scenarios.shifted_log_amount,
            fixture.scenarios.shifted_log_result,
        ),
    ] {
        let scenario = Scenario {
            name: "test".into(),
            shocks: vec![QuoteShock {
                key: quote_key()?,
                shock_type: kind,
                amount,
            }],
        };
        let shocked = apply_scenario(&base, &scenario)?;
        close(
            shocked
                .quote(&quote_key()?)
                .map(|quote| quote.value)
                .unwrap_or(f64::NAN),
            expected,
            1e-14,
        );
        let restored = apply_scenario(&shocked, &scenario.inverse()?)?;
        assert_eq!(restored.hash(), base.hash());
        assert_eq!(
            restored.quote(&quote_key()?).map(|quote| quote.status),
            base.quote(&quote_key()?).map(|quote| quote.status)
        );
    }
    let missing = Scenario {
        name: "missing".into(),
        shocks: vec![QuoteShock {
            key: template_key("MISSING", "1Y", Measure::Price, Side::Mid)?,
            shock_type: ShockType::Absolute,
            amount: 1.0,
        }],
    };
    assert!(apply_scenario(&base, &missing).is_err());
    Ok(())
}

#[derive(Debug)]
struct CurveQuote {
    key: QuoteKey,
    curve: CurveId,
    date: Date,
}

impl<T: Real> CalibrationInstrument<T> for CurveQuote {
    fn key(&self) -> &QuoteKey {
        &self.key
    }

    fn value(&self, market: &Market<T>, _context: &MarketContext) -> Result<T> {
        market.curve(&self.curve)?.value(self.date)
    }
}

#[derive(Debug)]
struct CurvePrice {
    curve: CurveId,
    date: Date,
}

impl Priceable for CurvePrice {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        _context: &PricingContext,
    ) -> Result<PricingResult<T>> {
        Ok(PricingResult::new(
            market.curve(&self.curve)?.value(self.date)?,
        ))
    }
}

fn curve_program() -> Result<(SolverProgram<Dual>, CurvePrice)> {
    let maturity = Date::EPOCH.add_days(365)?;
    let curve = CurveId::new("TEST.DISC")?;
    let spec = CurveSpec {
        schema_version: 1,
        id: curve.clone(),
        currency: None,
        valuation_date: Date::EPOCH,
        nodes: vec![Date::EPOCH, maturity],
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: tenorquant_core::DayCount::Act365F,
        kind: CurveValueKind::DiscountFactor,
    };
    let builder = NodeCurveBuilder::new(spec, vec![1.0, 0.96])?;
    let instrument = CurveQuote {
        key: quote_key()?,
        curve: curve.clone(),
        date: maturity,
    };
    let builders: Vec<Arc<dyn MarketObjectBuilder<Dual>>> = vec![Arc::new(builder)];
    let instruments: Vec<Arc<dyn CalibrationInstrument<Dual>>> = vec![Arc::new(instrument)];
    Ok((
        SolverProgram::new(builders, instruments)?,
        CurvePrice {
            curve,
            date: maturity,
        },
    ))
}

#[test]
fn full_revaluation_scenario_re_solves_and_reports_pnl() -> Result<()> {
    let (program, instrument) = curve_program()?;
    let scenario = Scenario {
        name: "parallel up".into(),
        shocks: vec![QuoteShock {
            key: quote_key()?,
            shock_type: ShockType::Absolute,
            amount: 0.001,
        }],
    };
    let result = run_scenario(
        &instrument,
        &program,
        &snapshot(0.97)?,
        &scenario,
        &context()?,
    )?;
    close(result.base_pv, 0.97, 1e-12);
    close(result.shocked_pv, 0.971, 1e-12);
    close(result.pnl, 0.001, 1e-12);
    let invalid = Scenario {
        name: "bad".into(),
        shocks: vec![QuoteShock {
            key: quote_key()?,
            shock_type: ShockType::ShiftedLog { shift: -1.0 },
            amount: 0.1,
        }],
    };
    assert!(
        run_scenario(
            &instrument,
            &program,
            &snapshot(0.97)?,
            &invalid,
            &context()?
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn scenario_batch_retains_successes_and_explicit_rejections() -> Result<()> {
    let (program, instrument) = curve_program()?;
    let valid = Scenario {
        name: "valid".into(),
        shocks: vec![QuoteShock {
            key: quote_key()?,
            shock_type: ShockType::Absolute,
            amount: 0.001,
        }],
    };
    let invalid = Scenario {
        name: "invalid".into(),
        shocks: vec![QuoteShock {
            key: quote_key()?,
            shock_type: ShockType::ShiftedLog { shift: -1.0 },
            amount: 0.1,
        }],
    };
    let scenarios = vec![valid, invalid];
    let batch = evaluate_scenarios(
        &instrument,
        &program,
        &snapshot(0.97)?,
        &scenarios,
        &context()?,
    );
    assert_eq!(batch.outcomes.len(), 2);
    assert!(!batch.is_complete());
    let pnl = batch.pnl();
    assert_eq!(pnl.len(), 2);
    close(
        pnl.first().copied().flatten().unwrap_or(f64::NAN),
        0.001,
        1e-12,
    );
    assert_eq!(pnl.get(1), Some(&None));
    assert!(matches!(
        batch.outcomes.get(1),
        Some(ScenarioOutcome::Rejected(_))
    ));
    assert!(
        scenario_pnl(
            &instrument,
            &program,
            &snapshot(0.97)?,
            &scenarios,
            &context()?
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn scenarios_preserve_all_fixing_vintages() -> Result<()> {
    let index: tenorquant_data::IndexId = "US.CPI".parse()?;
    let base = SnapshotBuilder::new(AsOf {
        date: Date::EPOCH,
        close: "TEST".parse()?,
    })
    .with_fixing(
        index.clone(),
        Date::EPOCH,
        Fixing {
            value: 100.0,
            published: Timestamp::new("1970-01-01T12:00:00Z")?,
            revised: false,
            sequence: None,
        },
    )?
    .with_fixing(
        index.clone(),
        Date::EPOCH,
        Fixing {
            value: 101.0,
            published: Timestamp::new("1970-01-02T12:00:00Z")?,
            revised: true,
            sequence: None,
        },
    )?
    .build("1970.01")?;
    let scenario = Scenario {
        name: "unchanged".into(),
        shocks: Vec::new(),
    };
    let shocked = apply_scenario(&base, &scenario)?;
    assert_eq!(shocked.hash(), base.hash());
    assert_eq!(shocked.fixings().publications().len(), 2);
    let cutoff = Timestamp::new("1970-01-01T23:59:59Z")?;
    assert_eq!(
        shocked
            .fixings()
            .get_known_at(&index, Date::EPOCH, &cutoff)
            .map(|fixing| fixing.value),
        Some(100.0)
    );
    Ok(())
}
