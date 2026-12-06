//! Ordered portfolio, conversion, lifecycle, EOD, and theta checks.

use std::collections::BTreeMap;
use std::sync::Arc;

use tenorquant_analytics::{Portfolio, ScheduledCashflow, Trade, end_of_day};
use tenorquant_core::{Currency, Date, DayCount};
use tenorquant_data::{
    AsOf, CurrencyPair, Fixing, FixingStore, MarketSnapshot, Measure, ReferenceData, Side,
    SnapshotBuilder, Timestamp, template_key,
};
use tenorquant_market::{
    ConstantCurve, Curve, CurveId, FxRates, FxRatesKind, Market, MarketContext, MarketObjectId,
    Result,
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

fn deposit(currency: Currency) -> Result<Deposit> {
    Ok(Deposit {
        start: Date::EPOCH,
        end: Date::EPOCH.add_days(365)?,
        payment: Date::EPOCH.add_days(365)?,
        notional: 1_000_000.0,
        rate: 0.04,
        day_count: DayCount::Act365F,
        currency,
        quote_key: template_key("TEST.DEPOSIT", "1Y", Measure::ParRate, Side::Mid)?,
    })
}

fn market() -> Result<Market<f64>> {
    let usd = Currency::new("USD")?;
    let eur = Currency::new("EUR")?;
    let pair = CurrencyPair::new(eur, usd)?;
    let usd_curve: Arc<dyn Curve<f64>> =
        Arc::new(ConstantCurve::new(Date::EPOCH, 0.03, DayCount::Act365F));
    let eur_curve: Arc<dyn Curve<f64>> =
        Arc::new(ConstantCurve::new(Date::EPOCH, 0.02, DayCount::Act365F));
    Market::builder()
        .with_curve(CurveId::new("USD.DISC")?, usd_curve)?
        .with_curve(CurveId::new("EUR.DISC")?, eur_curve)?
        .with_discount_route(usd, usd, CurveId::new("USD.DISC")?)
        .with_discount_route(eur, eur, CurveId::new("EUR.DISC")?)
        .with_object::<FxRatesKind>(
            MarketObjectId::new("FX.RATES")?,
            FxRates::new(BTreeMap::from([(pair, 1.2)]), BTreeMap::new()),
        )
        .build()
}

fn portfolio() -> Result<Portfolio> {
    let usd = Currency::new("USD")?;
    let eur = Currency::new("EUR")?;
    let pair = CurrencyPair::new(eur, usd)?;
    let first =
        Trade::new("USD-2", Instrument::new(deposit(usd)?), 2.0, usd)?.with_cashflows(vec![
            ScheduledCashflow {
                payment: Date::EPOCH.add_days(1)?,
                currency: usd,
                amount: 1_000.0,
            },
        ]);
    let second =
        Trade::new("EUR-1", Instrument::new(deposit(eur)?), -1.0, eur)?.with_conversion(pair);
    Portfolio::new(vec![first, second])
}

#[test]
fn portfolio_preserves_order_and_converts_each_position() -> Result<()> {
    let market = market()?;
    let context = context(Date::EPOCH)?;
    let usd = Currency::new("USD")?;
    let value = portfolio()?.pv(&market, &context, usd)?;
    assert_eq!(value.positions.len(), 2);
    assert_eq!(
        value
            .positions
            .first()
            .map(|position| position.trade_id.as_str()),
        Some("USD-2")
    );
    assert_eq!(
        value
            .positions
            .get(1)
            .map(|position| position.trade_id.as_str()),
        Some("EUR-1")
    );
    let usd_df = (-0.03_f64).exp();
    let eur_df = (-0.02_f64).exp();
    let expected = 2.0 * 1_040_000.0 * usd_df - 1_040_000.0 * eur_df * 1.2;
    assert!((value.total - expected).abs() < 1e-8);
    Ok(())
}

#[test]
fn theta_matches_an_explicit_immutable_market_roll() -> Result<()> {
    let market = market()?;
    let current_context = context(Date::EPOCH)?;
    let usd = Currency::new("USD")?;
    let portfolio = portfolio()?;
    let next = Date::EPOCH.add_days(1)?;
    let theta = portfolio.theta(&market, &current_context, next, usd)?;
    let current = portfolio.pv(&market, &current_context, usd)?.total;
    let rolled_market = market.rolled(next)?;
    let rolled = portfolio.pv(&rolled_market, &context(next)?, usd)?.total;
    assert!((theta - (rolled - current)).abs() < 1e-10);
    assert!(theta.abs() > 1.0);
    assert!(
        (market
            .discount(usd, usd)?
            .value(Date::EPOCH.add_days(365)?)?
            - (-0.03_f64).exp())
        .abs()
            < 1e-12
    );
    Ok(())
}

fn snapshot(date: Date, fixings: FixingStore) -> Result<MarketSnapshot> {
    let mut builder = SnapshotBuilder::new(AsOf {
        date,
        close: "TEST".parse()?,
    });
    for (index, entries) in fixings.entries() {
        for (date, fixing) in entries {
            builder = builder.with_fixing(index.clone(), *date, fixing.clone())?;
        }
    }
    Ok(builder.build("2026.11.28")?)
}

#[test]
fn eod_reports_realised_cash_and_new_fixings() -> Result<()> {
    let previous = snapshot(Date::EPOCH, FixingStore::new())?;
    let next = Date::EPOCH.add_days(1)?;
    let fixings = FixingStore::new().with_fixing(
        "USD.SOFR".parse()?,
        Date::EPOCH,
        Fixing {
            value: 0.04,
            published: Timestamp::new("1970-01-02T00:00:00Z")?,
            revised: false,
            sequence: Some(7),
        },
    )?;
    let current = snapshot(next, fixings.clone())?;
    let market = market()?.to_builder().with_fixings(fixings).build()?;
    let report = end_of_day(
        &portfolio()?,
        &previous,
        &current,
        &market,
        &context(next)?,
        Currency::new("USD")?,
    )?;
    assert_eq!(report.cashflows.len(), 1);
    assert_eq!(report.cash_total, 2_000.0);
    assert_eq!(report.applied_fixings.len(), 1);
    assert_eq!(
        report.applied_fixings.first().map(|fixing| fixing.value),
        Some(0.04)
    );
    assert_eq!(
        report
            .applied_fixings
            .first()
            .and_then(|fixing| fixing.sequence),
        Some(7)
    );
    Ok(())
}
