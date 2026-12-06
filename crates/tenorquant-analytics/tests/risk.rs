//! AD quote-risk validation and synthetic truth round trips.

use std::sync::Arc;

use tenorquant_analytics::{
    TruthMarket, build_truth_market, bump_and_revalue_delta, bump_and_revalue_gamma, delta, gamma,
    synthesise,
};
use tenorquant_core::{Currency, Date, DayCount, Dual, Dual2, Extrapolation, Real, Tenor};
use tenorquant_data::{
    AsOf, MarketSnapshot, Quote, QuoteStatus, ReferenceData, SnapshotBuilder, SourceId, Timestamp,
};
use tenorquant_market::{
    CalibrationInstrument, CurveId, CurveSpec, CurveValueKind, InterpolationMethod, Market,
    MarketBuilder, MarketContext, MarketObjectBuilder, Result, SolverProgram, solve,
};
use tenorquant_rates::{
    InstrumentConventionCatalogue, Ois, OisTrade, RateCurveBuilder, RateCurveSpec, RatesDocument,
};

fn spec() -> Result<CurveSpec> {
    Ok(CurveSpec {
        schema_version: 1,
        id: CurveId::new("USD.SOFR")?,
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

fn context() -> Result<MarketContext> {
    let base = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut builder = base.overlay();
    RatesDocument::from_json(include_str!("../../../data/reference/rates.json"))
        .map_err(|error| tenorquant_market::Error::InvalidSpecification(error.to_string()))?
        .register(&mut builder);
    Ok(MarketContext::new(Date::EPOCH, Arc::new(builder.build()?)))
}

fn ois(tenor: Tenor) -> Result<Ois> {
    let context = context()?;
    let convention = context
        .reference_data
        .get::<InstrumentConventionCatalogue>(&"USD.SOFR.OIS".parse()?)?;
    Ois::from_convention(
        &convention,
        OisTrade {
            date: Date::EPOCH,
            tenor,
            fixed_rate: 0.04,
            notional: 1_000_000.0,
            currency: Currency::new("USD")?,
            pay_fixed: true,
        },
        &context.reference_data,
    )
}

fn truth() -> Result<Market<f64>> {
    let context = context()?;
    let mut builder = MarketBuilder::new();
    RateCurveBuilder::new(
        RateCurveSpec::new(spec()?, "USD.SOFR".parse()?),
        vec![1.0, 0.97, 0.94],
    )?
    .build(&[0.97, 0.94], &mut builder, &context)?;
    builder.build()
}

fn snapshot() -> Result<MarketSnapshot> {
    let context = context()?;
    let market = truth()?;
    let mut builder = SnapshotBuilder::new(AsOf {
        date: Date::EPOCH,
        close: "TEST".parse()?,
    });
    for tenor in [Tenor::Years(1), Tenor::Years(2)] {
        let product = ois(tenor)?;
        let value = product.par_rate(&market, &context)?;
        builder = builder.with_canonical_quote(
            product.quote_key.clone(),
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

fn program<T: Real>() -> Result<SolverProgram<T>> {
    let builders: Vec<Arc<dyn MarketObjectBuilder<T>>> = vec![Arc::new(RateCurveBuilder::new(
        RateCurveSpec::new(spec()?, "USD.SOFR".parse()?),
        vec![0.8, 0.8],
    )?)];
    let instruments: Vec<Arc<dyn CalibrationInstrument<T>>> = vec![
        Arc::new(ois(Tenor::Years(1))?),
        Arc::new(ois(Tenor::Years(2))?),
    ];
    SolverProgram::new(builders, instruments)
}

fn assert_relative_close(actual: f64, expected: f64, tolerance: f64) {
    let scale = expected.abs().max(1e-10);
    assert!(
        (actual - expected).abs() / scale < tolerance,
        "actual {actual}, expected {expected}, relative difference {}",
        (actual - expected).abs() / scale
    );
}

#[test]
fn delta_matches_full_resolve_bump_and_revalue() -> Result<()> {
    let context = context()?;
    let snapshot = snapshot()?;
    let program = program::<Dual>()?;
    let solved = solve(program.clone(), &snapshot, &context)?;
    let product = ois(Tenor::Years(2))?;
    let ad = delta(&product, &solved, &context)?;
    let independent = bump_and_revalue_delta(&product, &program, &snapshot, &context, 1e-4)?;
    for key in program.required_quotes() {
        assert_relative_close(ad.get(&key), independent.get(&key), 0.001);
    }
    Ok(())
}

#[test]
fn gamma_matches_full_resolve_second_differences() -> Result<()> {
    let context = context()?;
    let snapshot = snapshot()?;
    let program = program::<Dual2>()?;
    let solved = solve(program.clone(), &snapshot, &context)?;
    let product = ois(Tenor::Years(2))?;
    let ad = gamma(&product, &solved, &context)?;
    let independent = bump_and_revalue_gamma(&product, &program, &snapshot, &context, 1e-4)?;
    for first in program.required_quotes() {
        for second in program.required_quotes() {
            assert_relative_close(
                ad.get(&first, &second),
                independent.get(&first, &second),
                0.001,
            );
        }
    }
    Ok(())
}

#[test]
fn synthetic_truth_snapshot_recovers_the_same_curve() -> Result<()> {
    let context = context()?;
    let truth_market = build_truth_market(
        &[Arc::new(RateCurveBuilder::new(
            RateCurveSpec::new(spec()?, "USD.SOFR".parse()?),
            vec![1.0, 0.97, 0.94],
        )?)],
        &[0.97, 0.94],
        &context,
    )?;
    let instruments: Vec<Arc<dyn CalibrationInstrument<f64>>> = vec![
        Arc::new(ois(Tenor::Years(1))?),
        Arc::new(ois(Tenor::Years(2))?),
    ];
    let truth = TruthMarket {
        as_of: AsOf {
            date: Date::EPOCH,
            close: "TEST".parse()?,
        },
        observed: Timestamp::new("1970-01-01T00:00:00Z")?,
        source: SourceId::new("SYNTHETIC")?,
        reference_data_version: "2026.11.28".into(),
    };
    let snapshot = synthesise(&truth, &truth_market, &instruments, &context)?;
    assert!(
        snapshot
            .quotes()
            .all(|(_, quote)| quote.status == QuoteStatus::Synthetic)
    );
    let solved = solve(program::<Dual>()?, &snapshot, &context)?;
    assert!(solved.diagnostics.residual_norm < 1e-10);
    Ok(())
}
