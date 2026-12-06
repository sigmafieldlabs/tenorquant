//! End-to-end FX spot to USD discount-curve solver-chain verification.

use std::sync::Arc;

use tenorquant_core::{Currency, Date, DayCount, Dual, Dual2, Extrapolation, Real, VariableId};
use tenorquant_data::{
    AsOf, MarketSnapshot, Measure, Quote, QuoteStatus, ReferenceData, Side, SnapshotBuilder,
    SourceId, Timestamp, template_key,
};
use tenorquant_fx::{FxForward, FxSpotQuote};
use tenorquant_market::{
    CalibrationInstrument, ConstantCurve, Curve, CurveId, CurveSpec, CurveValueKind, FxSpotBuilder,
    InterpolationMethod, MarketBuilder, MarketContext, MarketObjectBuilder, NodeCurveBuilder,
    Result, ShiftedCurve, SolverProgram, SolverStage, currency_pair, solve_chain,
};

struct EurCurveBuilder;

struct UsdShiftBuilder {
    variable: VariableId,
    initial: [f64; 1],
}

impl UsdShiftBuilder {
    fn new() -> Result<Self> {
        Ok(Self {
            variable: VariableId::new("USD.ZERO_SHIFT")?,
            initial: [0.0],
        })
    }
}

impl<T: Real> MarketObjectBuilder<T> for UsdShiftBuilder {
    fn variables(&self) -> &[VariableId] {
        std::slice::from_ref(&self.variable)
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
        if parameters.len() != 1 {
            return Err(tenorquant_market::Error::InvalidSpecification(
                "USD zero shift requires exactly one parameter".into(),
            ));
        }
        let shift = parameters.first().ok_or_else(|| {
            tenorquant_market::Error::InvalidSpecification("missing USD zero shift".into())
        })?;
        let curve_id = CurveId::new("USD.DISC")?;
        let base = market.curve(&curve_id)?;
        let curve: Arc<dyn Curve<T>> = Arc::new(ShiftedCurve::new(base, shift.clone()));
        *market = std::mem::take(market).replace_curve(curve_id, curve);
        Ok(())
    }
}

impl<T: Real> MarketObjectBuilder<T> for EurCurveBuilder {
    fn variables(&self) -> &[VariableId] {
        &[]
    }

    fn initial_values(&self) -> &[f64] {
        &[]
    }

    fn build(
        &self,
        parameters: &[T],
        market: &mut MarketBuilder<T>,
        _context: &MarketContext,
    ) -> Result<()> {
        if !parameters.is_empty() {
            return Err(tenorquant_market::Error::InvalidSpecification(
                "static EUR curve received parameters".into(),
            ));
        }
        let eur = Currency::new("EUR")?;
        let curve: Arc<dyn Curve<T>> = Arc::new(ConstantCurve::new(
            Date::EPOCH,
            T::from_f64(0.02),
            DayCount::Act365F,
        ));
        let replacement = std::mem::take(market);
        *market = replacement
            .with_curve(CurveId::new("EUR.DISC")?, curve)?
            .with_discount_route(eur, eur, CurveId::new("EUR.DISC")?);
        Ok(())
    }
}

fn context() -> Result<MarketContext> {
    Ok(MarketContext::new(
        Date::EPOCH,
        Arc::new(ReferenceData::from_json(include_str!(
            "../../../data/reference/initial.json"
        ))?),
    ))
}

fn pair() -> Result<tenorquant_data::CurrencyPair> {
    currency_pair("EUR", "USD")
}

fn spot_key() -> Result<tenorquant_data::QuoteKey> {
    Ok(template_key(
        "EURUSD.SPOT",
        "1D",
        Measure::FxRate,
        Side::Mid,
    )?)
}

fn forward(years: i32) -> Result<FxForward> {
    Ok(FxForward {
        pair: pair()?,
        base_notional: 1.0,
        fixed_forward: 1.2,
        settlement: Date::EPOCH.add_days(365 * years)?,
        quote_key: template_key(
            "EURUSD.FWD",
            &format!("{years}Y"),
            Measure::FxRate,
            Side::Mid,
        )?,
    })
}

fn snapshot(entries: &[(tenorquant_data::QuoteKey, f64)]) -> Result<MarketSnapshot> {
    let mut builder = SnapshotBuilder::new(AsOf {
        date: Date::EPOCH,
        close: "TEST".parse()?,
    });
    for (key, value) in entries {
        builder = builder.with_canonical_quote(
            key.clone(),
            Quote {
                value: *value,
                observed: Timestamp::new("1970-01-01T00:00:00Z")?,
                source: SourceId::new("SYNTHETIC")?,
                status: QuoteStatus::Synthetic,
            },
        )?;
    }
    Ok(builder.build("2026.11.28")?)
}

fn stages(spot: f64, first_forward: f64) -> Result<Vec<SolverStage<Dual>>> {
    scalar_stages(spot, first_forward)
}

fn usd_curve_spec() -> Result<CurveSpec> {
    Ok(CurveSpec {
        schema_version: 1,
        id: CurveId::new("USD.DISC")?,
        currency: Some(Currency::new("USD")?),
        valuation_date: Date::EPOCH,
        nodes: vec![
            Date::EPOCH,
            Date::EPOCH.add_days(365)?,
            Date::EPOCH.add_days(730)?,
        ],
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
        kind: CurveValueKind::DiscountFactor,
    })
}

fn scalar_stages<T: Real>(spot: f64, first_forward: f64) -> Result<Vec<SolverStage<T>>> {
    let spot_builders: Vec<Arc<dyn MarketObjectBuilder<T>>> = vec![
        Arc::new(EurCurveBuilder),
        Arc::new(FxSpotBuilder::new(pair()?, 1.0)?),
    ];
    let spot_instruments: Vec<Arc<dyn CalibrationInstrument<T>>> = vec![Arc::new(FxSpotQuote {
        pair: pair()?,
        quote_key: spot_key()?,
    })];
    let spot_program = SolverProgram::new(spot_builders, spot_instruments)?;
    let curve = usd_curve_spec()?;
    let usd_builders: Vec<Arc<dyn MarketObjectBuilder<T>>> =
        vec![Arc::new(NodeCurveBuilder::new(curve, vec![0.9, 0.9, 0.9])?)];
    let usd_instruments: Vec<Arc<dyn CalibrationInstrument<T>>> =
        vec![Arc::new(forward(1)?), Arc::new(forward(2)?)];
    let usd_program = SolverProgram::new(usd_builders, usd_instruments)?;
    let second_forward = spot * (-0.02_f64 * 2.0).exp() / 0.94;
    Ok(vec![
        SolverStage::new(
            "EUR curves and FX spot",
            spot_program,
            snapshot(&[(spot_key()?, spot)])?,
        ),
        SolverStage::new(
            "USD discount curve",
            usd_program,
            snapshot(&[
                (forward(1)?.quote_key.clone(), first_forward),
                (forward(2)?.quote_key.clone(), second_forward),
            ])?,
        ),
    ])
}

fn three_stages<T: Real>(spot: f64, first_forward: f64, shift: f64) -> Result<Vec<SolverStage<T>>> {
    let mut result = scalar_stages(spot, first_forward)?;
    let builders: Vec<Arc<dyn MarketObjectBuilder<T>>> = vec![Arc::new(UsdShiftBuilder::new()?)];
    let instruments: Vec<Arc<dyn CalibrationInstrument<T>>> = vec![Arc::new(forward(3)?)];
    let third_forward =
        spot * (-0.02_f64 * 3.0).exp() / (0.94_f64.powf(1.5) * (-shift * 3.0).exp());
    result.push(SolverStage::new(
        "USD shifted discount curve",
        SolverProgram::new(builders, instruments)?,
        snapshot(&[(forward(3)?.quote_key.clone(), third_forward)])?,
    ));
    Ok(result)
}

#[test]
fn chain_recovers_truth_and_composes_upstream_spot_sensitivity() -> Result<()> {
    let spot = 1.2;
    let first_forward = spot * (-0.02_f64).exp() / 0.97;
    let result = solve_chain(&stages(spot, first_forward)?, &context()?)?;
    assert_eq!(result.parameters.len(), 3);
    for (actual, expected) in result.parameters.iter().zip([spot, 0.97, 0.94]) {
        assert!((actual - expected).abs() < 1e-10, "{actual} != {expected}");
    }
    assert_eq!(result.parameter_sensitivity.rows(), 3);
    assert_eq!(result.parameter_sensitivity.columns(), 3);
    for (row, expected) in [(1, 0.97 / spot), (2, 0.94 / spot)] {
        let actual = result.parameter_sensitivity.get(row, 0)?;
        assert!((actual - expected).abs() < 1e-8, "{actual} != {expected}");
    }
    Ok(())
}

#[test]
fn chain_forward_quote_sensitivity_matches_full_resolve() -> Result<()> {
    let spot = 1.2;
    let first_forward = spot * (-0.02_f64).exp() / 0.97;
    let result = solve_chain(&stages(spot, first_forward)?, &context()?)?;
    let analytic = result.parameter_sensitivity.get(1, 1)?;
    let expected = -0.97 / first_forward;
    assert!(
        (analytic - expected).abs() < 1e-8,
        "{analytic} != {expected}"
    );
    let bump = 1e-6;
    let up = solve_chain(&stages(spot, first_forward + bump)?, &context()?)?;
    let down = solve_chain(&stages(spot, first_forward - bump)?, &context()?)?;
    let up_parameter = up.parameters.get(1).ok_or_else(|| {
        tenorquant_market::Error::InvalidSpecification("missing bumped parameter".into())
    })?;
    let down_parameter = down.parameters.get(1).ok_or_else(|| {
        tenorquant_market::Error::InvalidSpecification("missing bumped parameter".into())
    })?;
    let finite_difference = (up_parameter - down_parameter) / (2.0 * bump);
    assert!((analytic - finite_difference).abs() < 1e-7);
    Ok(())
}

#[test]
fn chain_quote_delta_matches_independent_full_revaluation() -> Result<()> {
    let spot = 1.2;
    let first_forward = spot * (-0.02_f64).exp() / 0.97;
    let stages = stages(spot, first_forward)?;
    let context = context()?;
    let result = solve_chain(&stages, &context)?;
    let product = FxForward {
        pair: pair()?,
        base_notional: 1_000_000.0,
        fixed_forward: 1.2,
        settlement: Date::EPOCH.add_days(730)?,
        quote_key: forward(2)?.quote_key.clone(),
    };
    let analytic = tenorquant_analytics::chain_delta(&product, &result, &context)?;
    let independent =
        tenorquant_analytics::bump_and_revalue_chain_delta(&product, &stages, &context, 1e-4)?;
    for (key, expected) in &independent.values {
        let actual = analytic.get(key);
        let tolerance = 1e-6_f64.max(expected.abs() * 0.001);
        assert!(
            (actual - expected).abs() <= tolerance,
            "{key}: analytic {actual}, independent {expected}"
        );
    }
    Ok(())
}

fn add_upstream_fixing(snapshot: &MarketSnapshot) -> Result<MarketSnapshot> {
    let mut builder = SnapshotBuilder::new(snapshot.as_of().clone());
    for (key, quote) in snapshot.quotes() {
        builder = builder.with_canonical_quote(key.clone(), quote.clone())?;
    }
    builder = builder.with_fixing(
        "USD.SOFR".parse()?,
        Date::EPOCH,
        tenorquant_data::Fixing {
            value: 0.04,
            published: Timestamp::new("1970-01-01T00:00:00Z")?,
            revised: false,
            sequence: None,
        },
    )?;
    builder = builder.with_fixing(
        "USD.SOFR".parse()?,
        Date::EPOCH,
        tenorquant_data::Fixing {
            value: 0.041,
            published: Timestamp::new("1970-01-02T00:00:00Z")?,
            revised: true,
            sequence: None,
        },
    )?;
    Ok(builder.build(snapshot.reference_data_version())?)
}

#[test]
fn chain_final_market_preserves_upstream_fixings() -> Result<()> {
    let spot = 1.2;
    let first_forward = spot * (-0.02_f64).exp() / 0.97;
    let mut stages = stages(spot, first_forward)?;
    let first = stages.get_mut(0).ok_or_else(|| {
        tenorquant_market::Error::InvalidSpecification("missing first chain stage".into())
    })?;
    first.snapshot = add_upstream_fixing(&first.snapshot)?;
    let result = solve_chain(&stages, &context()?)?;
    let index: tenorquant_data::IndexId = "USD.SOFR".parse()?;
    let fixing = result
        .market
        .fixings()
        .get(&index, Date::EPOCH)
        .ok_or_else(|| tenorquant_market::Error::MissingData("upstream fixing".into()))?;
    assert_eq!(fixing.value, 0.041);
    assert_eq!(result.market.fixings().publications().len(), 2);
    let cutoff = Timestamp::new("1970-01-01T23:59:59Z")?;
    assert_eq!(
        result
            .market
            .fixings()
            .get_known_at(&index, Date::EPOCH, &cutoff)
            .map(|fixing| fixing.value),
        Some(0.04)
    );
    Ok(())
}

#[test]
fn three_stage_parameter_hessians_include_cross_stage_curvature() -> Result<()> {
    let spot = 1.2;
    let first_forward = spot * (-0.02_f64).exp() / 0.97;
    let result = solve_chain(
        &three_stages::<Dual2>(spot, first_forward, 0.001)?,
        &context()?,
    )?;
    let hessians = result.parameter_hessians.as_ref().ok_or_else(|| {
        tenorquant_market::Error::InvalidSpecification("missing chain parameter Hessians".into())
    })?;
    assert_eq!(hessians.len(), 4);
    for hessian in hessians {
        assert_eq!(hessian.rows(), 4);
        assert_eq!(hessian.columns(), 4);
        for first in 0..4 {
            for second in 0..4 {
                let difference = (hessian.get(first, second)? - hessian.get(second, first)?).abs();
                assert!(difference <= 1e-10, "asymmetry {difference}");
            }
        }
    }
    let upstream = hessians.get(2).ok_or_else(|| {
        tenorquant_market::Error::InvalidSpecification("missing upstream Hessian".into())
    })?;
    assert!(upstream.get(0, 2)?.abs() > 1e-8);
    let downstream = hessians.get(3).ok_or_else(|| {
        tenorquant_market::Error::InvalidSpecification("missing downstream Hessian".into())
    })?;
    let first_forward_diagonal = downstream.get(1, 1)?;
    let second_forward_diagonal = downstream.get(2, 2)?;
    assert!(first_forward_diagonal.abs() > 1e-8);
    assert!(second_forward_diagonal.abs() > 1e-8);
    Ok(())
}

#[test]
fn three_stage_chain_gamma_matches_independent_full_re_solves() -> Result<()> {
    let spot = 1.2;
    let first_forward = spot * (-0.02_f64).exp() / 0.97;
    let stages = three_stages::<Dual2>(spot, first_forward, 0.001)?;
    let context = context()?;
    let solved = solve_chain(&stages, &context)?;
    let product = FxForward {
        pair: pair()?,
        base_notional: 1_000_000.0,
        fixed_forward: 1.2,
        settlement: Date::EPOCH.add_days(1095)?,
        quote_key: forward(3)?.quote_key.clone(),
    };
    let analytic = tenorquant_analytics::chain_gamma(&product, &solved, &context)?;
    let independent =
        tenorquant_analytics::bump_and_revalue_chain_gamma(&product, &stages, &context, 1e-4)?;
    for first in &solved.quote_keys {
        for second in &solved.quote_keys {
            let actual = analytic.get(first, second);
            let expected = independent.get(first, second);
            let tolerance = 1e-9_f64.max(expected.abs() * 0.001);
            assert!(
                (actual - expected).abs() <= tolerance,
                "{first}/{second}: analytic {actual}, independent {expected}"
            );
        }
    }
    let cross = analytic.get(&spot_key()?, &forward(3)?.quote_key);
    assert!(cross.abs() > 1e-12, "expected cross-stage gamma");
    Ok(())
}

fn moved_chain<T: Real>(stages: &[SolverStage<T>], date: Date) -> Result<Vec<SolverStage<T>>> {
    let mut result = stages.to_vec();
    let spot = spot_key()?;
    let first = forward(1)?.quote_key;
    let second = forward(2)?.quote_key;
    let third = forward(3)?.quote_key;
    for stage in &mut result {
        let mut document = stage.snapshot.document();
        document.as_of.date = date;
        for entry in &mut document.quotes {
            let change = if entry.key == spot {
                0.002
            } else if entry.key == first {
                0.0003
            } else if entry.key == second {
                0.001
            } else if entry.key == third {
                -0.0005
            } else {
                0.0
            };
            entry.quote.value += change;
        }
        document.hash.clear();
        let text = serde_json::to_string(&document)
            .map_err(|error| tenorquant_market::Error::InvalidSpecification(error.to_string()))?;
        stage.snapshot = MarketSnapshot::from_json(&text)?;
    }
    Ok(result)
}

#[test]
fn three_stage_second_order_pnl_matches_chain_gamma() -> Result<()> {
    let spot = 1.2;
    let first_forward = spot * (-0.02_f64).exp() / 0.97;
    let previous_stages = three_stages::<Dual2>(spot, first_forward, 0.001)?;
    let previous_context = context()?;
    let previous = solve_chain(&previous_stages, &previous_context)?;
    let product = FxForward {
        pair: pair()?,
        base_notional: 1_000_000.0,
        fixed_forward: 1.2,
        settlement: Date::EPOCH.add_days(1095)?,
        quote_key: forward(3)?.quote_key.clone(),
    };
    let gamma = tenorquant_analytics::chain_gamma(&product, &previous, &previous_context)?;
    let current_date = Date::EPOCH.add_days(1)?;
    let current_stages = moved_chain(&previous_stages, current_date)?;
    let current_context = MarketContext::new(current_date, previous_context.reference_data.clone());
    let current = solve_chain(&current_stages, &current_context)?;
    let value_builders: Vec<Arc<dyn MarketObjectBuilder<f64>>> = vec![
        Arc::new(EurCurveBuilder),
        Arc::new(FxSpotBuilder::new(pair()?, 1.0)?),
        Arc::new(NodeCurveBuilder::new(
            usd_curve_spec()?,
            vec![0.9, 0.9, 0.9],
        )?),
        Arc::new(UsdShiftBuilder::new()?),
    ];
    let current_market = tenorquant_analytics::build_truth_market(
        &value_builders,
        &current.parameters,
        &current_context,
    )?;
    let portfolio = tenorquant_analytics::Portfolio::new(vec![tenorquant_analytics::Trade::new(
        "FX-3Y",
        tenorquant_pricing::Instrument::new(product),
        1.0,
        Currency::new("USD")?,
    )?])?;
    let report = tenorquant_analytics::explain_chain_second_order(
        &portfolio,
        &previous_stages,
        &current_stages,
        &previous_context,
        &current_market,
        &current_context,
        Currency::new("USD")?,
    )?;
    let mut changes = std::collections::BTreeMap::new();
    for (before, after) in previous_stages.iter().zip(&current_stages) {
        changes.extend(before.snapshot.diff(&after.snapshot).changes);
    }
    for first in &previous.quote_keys {
        let first_change = changes
            .get(first)
            .and_then(|change| change.to.as_ref().zip(change.from.as_ref()))
            .map(|(to, from)| (to.value - from.value) * 1e4)
            .unwrap_or(0.0);
        for second in &previous.quote_keys {
            let second_change = changes
                .get(second)
                .and_then(|change| change.to.as_ref().zip(change.from.as_ref()))
                .map(|(to, from)| (to.value - from.value) * 1e4)
                .unwrap_or(0.0);
            let expected = 0.5 * gamma.get(first, second) * first_change * second_change;
            let actual = report
                .second_order_contributions
                .get(&(first.clone(), second.clone()))
                .copied()
                .ok_or_else(|| {
                    tenorquant_market::Error::MissingData("chain second-order P&L pair".into())
                })?;
            assert!(
                (actual - expected).abs() <= 1e-7_f64.max(expected.abs() * 1e-8),
                "{first}/{second}: {actual} != {expected}"
            );
        }
    }
    assert!(
        (report.risk_explained - report.base.risk_explained - report.second_order_risk).abs()
            < 1e-8
    );
    assert!((report.unexplained - (report.base.market_move - report.risk_explained)).abs() < 1e-8);
    Ok(())
}
