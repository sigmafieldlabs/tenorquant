//! P&L identity, quote attribution, cash, and chain equivalence checks.

use std::sync::Arc;

use tenorquant_analytics::{
    PnlMarket, Portfolio, ScheduledCashflow, Trade, explain, explain_chain,
};
use tenorquant_core::{Currency, Date, DayCount, Dual, Extrapolation};
use tenorquant_data::{
    AsOf, MarketSnapshot, Measure, Quote, QuoteKey, QuoteStatus, ReferenceData, Side,
    SnapshotBuilder, SourceId, Timestamp, template_key,
};
use tenorquant_market::{
    CalibrationInstrument, CurveId, CurveSpec, CurveValueKind, InterpolationMethod, Market,
    MarketContext, MarketObjectBuilder, NodeCurve, NodeCurveBuilder, Result, SolverProgram,
    SolverStage,
};
use tenorquant_pricing::Instrument;
use tenorquant_rates::Deposit;

fn context(valuation: Date) -> Result<MarketContext> {
    Ok(MarketContext::new(
        valuation,
        Arc::new(ReferenceData::from_json(include_str!(
            "../../../data/reference/initial.json"
        ))?),
    ))
}

fn deposit() -> Result<Deposit> {
    Ok(Deposit {
        start: Date::EPOCH,
        end: Date::EPOCH.add_days(365)?,
        payment: Date::EPOCH.add_days(365)?,
        notional: 1_000_000.0,
        rate: 0.04,
        day_count: DayCount::Act365F,
        currency: Currency::new("USD")?,
        quote_key: template_key("TEST.DEPOSIT", "1Y", Measure::ParRate, Side::Mid)?,
    })
}

fn spec(valuation: Date) -> Result<CurveSpec> {
    Ok(CurveSpec {
        schema_version: 1,
        id: CurveId::new("USD.DISC")?,
        currency: Some(Currency::new("USD")?),
        valuation_date: valuation,
        nodes: vec![valuation, Date::EPOCH.add_days(365)?],
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
        kind: CurveValueKind::DiscountFactor,
    })
}

fn market(valuation: Date, discount: f64) -> Result<Market<f64>> {
    let curve = NodeCurve::new(spec(valuation)?, vec![1.0, discount])?;
    Market::builder()
        .with_curve(CurveId::new("USD.DISC")?, Arc::new(curve))?
        .with_discount_route(
            Currency::new("USD")?,
            Currency::new("USD")?,
            CurveId::new("USD.DISC")?,
        )
        .build()
}

fn snapshot(date: Date, key: &QuoteKey, value: f64) -> Result<MarketSnapshot> {
    Ok(SnapshotBuilder::new(AsOf {
        date,
        close: "TEST".parse()?,
    })
    .with_canonical_quote(
        key.clone(),
        Quote {
            value,
            observed: Timestamp::new("1970-01-01T00:00:00Z")?,
            source: SourceId::new("SYNTHETIC")?,
            status: QuoteStatus::Synthetic,
        },
    )?
    .build("2026.11.28")?)
}

fn portfolio() -> Result<Portfolio> {
    let usd = Currency::new("USD")?;
    Portfolio::new(vec![
        Trade::new("DEPOSIT-1", Instrument::new(deposit()?), 1.0, usd)?.with_cashflows(vec![
            ScheduledCashflow {
                payment: Date::EPOCH.add_days(1)?,
                currency: usd,
                amount: 100.0,
            },
        ]),
    ])
}

struct Fixture {
    program: SolverProgram<Dual>,
    previous_snapshot: MarketSnapshot,
    previous_context: MarketContext,
    current_snapshot: MarketSnapshot,
    current_market: Market<f64>,
    current_context: MarketContext,
}

fn fixture() -> Result<Fixture> {
    let previous_context = context(Date::EPOCH)?;
    let current_date = Date::EPOCH.add_days(1)?;
    let current_context = context(current_date)?;
    let previous_market = market(Date::EPOCH, 0.97)?;
    let current_market = market(current_date, 0.96)?;
    let product = deposit()?;
    let previous_snapshot = snapshot(
        Date::EPOCH,
        &product.quote_key,
        product.par_rate(&previous_market, &previous_context)?,
    )?;
    let current_snapshot = snapshot(
        current_date,
        &product.quote_key,
        product.par_rate(&current_market, &current_context)?,
    )?;
    let builders: Vec<Arc<dyn MarketObjectBuilder<Dual>>> = vec![Arc::new(NodeCurveBuilder::new(
        spec(Date::EPOCH)?,
        vec![1.0, 0.98],
    )?)];
    let instruments: Vec<Arc<dyn CalibrationInstrument<Dual>>> = vec![Arc::new(product)];
    Ok(Fixture {
        program: SolverProgram::new(builders, instruments)?,
        previous_snapshot,
        previous_context,
        current_snapshot,
        current_market,
        current_context,
    })
}

#[test]
fn pnl_explain_meets_identity_and_first_order_budget() -> Result<()> {
    let fixture = fixture()?;
    let result = explain(
        &portfolio()?,
        &fixture.program,
        &fixture.previous_snapshot,
        &fixture.previous_context,
        PnlMarket {
            snapshot: &fixture.current_snapshot,
            market: &fixture.current_market,
            context: &fixture.current_context,
        },
        Currency::new("USD")?,
    )?;
    assert!((result.total_pnl - result.carry - result.market_move - result.cashflows).abs() < 1e-8);
    assert_eq!(result.cashflows, 100.0);
    assert_eq!(result.settled_cashflows.len(), 1);
    assert_eq!(result.contributions.len(), 1);
    let budget = 1e-6_f64.max(result.market_move.abs() * 0.02);
    assert!(
        result.unexplained.abs() <= budget,
        "unexplained {} exceeds {budget}; market move {}",
        result.unexplained,
        result.market_move
    );
    Ok(())
}

#[test]
fn single_stage_chain_explain_matches_direct_explain() -> Result<()> {
    let fixture = fixture()?;
    let portfolio = portfolio()?;
    let previous_stages = vec![SolverStage::new(
        "USD",
        fixture.program.clone(),
        fixture.previous_snapshot.clone(),
    )];
    let current_stages = vec![SolverStage::new(
        "USD",
        fixture.program.clone(),
        fixture.current_snapshot.clone(),
    )];
    let chained = explain_chain(
        &portfolio,
        &previous_stages,
        &current_stages,
        &fixture.previous_context,
        &fixture.current_market,
        &fixture.current_context,
        Currency::new("USD")?,
    )?;
    let direct = explain(
        &portfolio,
        &fixture.program,
        &fixture.previous_snapshot,
        &fixture.previous_context,
        PnlMarket {
            snapshot: &fixture.current_snapshot,
            market: &fixture.current_market,
            context: &fixture.current_context,
        },
        Currency::new("USD")?,
    )?;
    assert!((chained.total_pnl - direct.total_pnl).abs() < 1e-8);
    assert!((chained.risk_explained - direct.risk_explained).abs() < 1e-8);
    Ok(())
}
