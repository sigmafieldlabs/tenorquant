//! Second-order P&L Taylor contributions and independent quote-gamma agreement.

use std::sync::Arc;

use tenorquant_analytics::{PnlMarket, Portfolio, Trade, explain, explain_second_order, gamma};
use tenorquant_core::{Currency, Date, DayCount, Dual, Dual2, Extrapolation, Real, Tenor};
use tenorquant_data::{
    AsOf, MarketSnapshot, Quote, QuoteStatus, ReferenceData, SnapshotBuilder, SourceId, Timestamp,
};
use tenorquant_market::{
    CalibrationInstrument, CurveId, CurveSpec, CurveValueKind, InterpolationMethod, Market,
    MarketBuilder, MarketContext, MarketObjectBuilder, Result, SolverProgram, solve,
};
use tenorquant_pricing::Instrument;
use tenorquant_rates::{
    InstrumentConventionCatalogue, Ois, OisTrade, RateCurveBuilder, RateCurveSpec, RatesDocument,
};

fn context(valuation: Date) -> Result<MarketContext> {
    let base = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut builder = base.overlay();
    RatesDocument::from_json(include_str!("../../../data/reference/rates.json"))
        .map_err(|error| tenorquant_market::Error::InvalidSpecification(error.to_string()))?
        .register(&mut builder);
    Ok(MarketContext::new(valuation, Arc::new(builder.build()?)))
}

fn spec(valuation: Date) -> Result<CurveSpec> {
    Ok(CurveSpec {
        schema_version: 1,
        id: CurveId::new("USD.SOFR")?,
        currency: Some(Currency::new("USD")?),
        valuation_date: valuation,
        nodes: vec![
            valuation,
            Date::EPOCH.add_days(365)?,
            Date::EPOCH.add_days(730)?,
        ],
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
        kind: CurveValueKind::DiscountFactor,
    })
}

fn ois(tenor: Tenor) -> Result<Ois> {
    let context = context(Date::EPOCH)?;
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

fn market(valuation: Date, parameters: Vec<f64>) -> Result<Market<f64>> {
    let mut builder = MarketBuilder::new();
    RateCurveBuilder::new(
        RateCurveSpec::new(spec(valuation)?, "USD.SOFR".parse()?),
        parameters.clone(),
    )?
    .build(
        &parameters.iter().skip(1).copied().collect::<Vec<_>>(),
        &mut builder,
        &context(valuation)?,
    )?;
    builder.build()
}

fn snapshot(date: Date, market: &Market<f64>) -> Result<MarketSnapshot> {
    let context = context(date)?;
    let mut builder = SnapshotBuilder::new(AsOf {
        date,
        close: "TEST".parse()?,
    });
    for tenor in [Tenor::Years(1), Tenor::Years(2)] {
        let product = ois(tenor)?;
        builder = builder.with_canonical_quote(
            product.quote_key.clone(),
            Quote {
                value: product.par_rate(market, &context)?,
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
        RateCurveSpec::new(spec(Date::EPOCH)?, "USD.SOFR".parse()?),
        vec![0.9, 0.9, 0.9],
    )?)];
    let instruments: Vec<Arc<dyn CalibrationInstrument<T>>> = vec![
        Arc::new(ois(Tenor::Years(1))?),
        Arc::new(ois(Tenor::Years(2))?),
    ];
    SolverProgram::new(builders, instruments)
}

fn portfolio() -> Result<Portfolio> {
    Portfolio::new(vec![Trade::new(
        "OIS-2Y",
        Instrument::new(ois(Tenor::Years(2))?),
        1.0,
        Currency::new("USD")?,
    )?])
}

#[test]
fn second_order_pnl_matches_gamma_and_reduces_unexplained() -> Result<()> {
    let previous_context = context(Date::EPOCH)?;
    let current_date = Date::EPOCH.add_days(1)?;
    let current_context = context(current_date)?;
    let previous_market = market(Date::EPOCH, vec![1.0, 0.97, 0.94])?;
    let current_market = market(current_date, vec![1.0, 0.96, 0.92])?;
    let previous_snapshot = snapshot(Date::EPOCH, &previous_market)?;
    let current_snapshot = snapshot(current_date, &current_market)?;
    let portfolio = portfolio()?;
    let first = explain(
        &portfolio,
        &program::<Dual>()?,
        &previous_snapshot,
        &previous_context,
        PnlMarket {
            snapshot: &current_snapshot,
            market: &current_market,
            context: &current_context,
        },
        Currency::new("USD")?,
    )?;
    let second = explain_second_order(
        &portfolio,
        &program::<Dual2>()?,
        &previous_snapshot,
        &previous_context,
        PnlMarket {
            snapshot: &current_snapshot,
            market: &current_market,
            context: &current_context,
        },
        Currency::new("USD")?,
    )?;
    assert!(second.unexplained.abs() < first.unexplained.abs());
    let budget = 1e-6_f64.max(second.base.market_move.abs() * 0.005);
    assert!(
        second.unexplained.abs() <= budget,
        "second-order unexplained {} exceeds {budget}; first-order was {}",
        second.unexplained,
        first.unexplained
    );
    assert!(
        (second.risk_explained - second.base.risk_explained - second.second_order_risk).abs()
            < 1e-8
    );
    assert!((second.unexplained - (second.base.market_move - second.risk_explained)).abs() < 1e-8);

    let solved = solve(program::<Dual2>()?, &previous_snapshot, &previous_context)?;
    let product = ois(Tenor::Years(2))?;
    let gamma = gamma(&product, &solved, &previous_context)?;
    let changes = previous_snapshot.diff(&current_snapshot).changes;
    for first_key in solved.quote_keys.iter() {
        let first_change = changes
            .get(first_key)
            .and_then(|change| change.to.as_ref().zip(change.from.as_ref()))
            .map(|(to, from)| (to.value - from.value) * 1e4)
            .unwrap_or(0.0);
        for second_key in solved.quote_keys.iter() {
            let second_change = changes
                .get(second_key)
                .and_then(|change| change.to.as_ref().zip(change.from.as_ref()))
                .map(|(to, from)| (to.value - from.value) * 1e4)
                .unwrap_or(0.0);
            let expected = 0.5 * gamma.get(first_key, second_key) * first_change * second_change;
            let actual = second
                .second_order_contributions
                .get(&(first_key.clone(), second_key.clone()))
                .copied()
                .ok_or_else(|| {
                    tenorquant_market::Error::MissingData("second-order P&L pair".into())
                })?;
            assert!(
                (actual - expected).abs() <= 1e-6_f64.max(expected.abs() * 1e-8),
                "{first_key}/{second_key}: {actual} != {expected}"
            );
        }
    }
    let first_key = solved
        .quote_keys
        .first()
        .ok_or_else(|| tenorquant_market::Error::MissingData("first OIS quote".into()))?;
    let second_key = solved
        .quote_keys
        .get(1)
        .ok_or_else(|| tenorquant_market::Error::MissingData("second OIS quote".into()))?;
    let cross = second
        .second_order_contributions
        .get(&(first_key.clone(), second_key.clone()))
        .copied()
        .unwrap_or(0.0);
    assert!(
        cross.abs() > 1e-6,
        "expected nonzero cross-gamma contribution"
    );
    Ok(())
}
