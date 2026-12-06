//! Independent multi-period MTM XCS reset and principal-exchange benchmarks.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Deserialize;
use tenorquant_core::{
    BusinessDayConvention, Currency, Date, DayCount, Dual, Frequency, GenerationDirection, Real,
    RollConvention, ScheduleSpec, StubConvention, VariableId,
};
use tenorquant_data::{CurrencyPair, Measure, ReferenceData, Side, template_key};
use tenorquant_fx::{CrossCurrencySwap, MtmReset};
use tenorquant_market::{
    ConstantCurve, Curve, CurveId, FxRates, FxRatesKind, Market, MarketContext, MarketObjectId,
    Result,
};
use tenorquant_rates::{
    CompoundingMethod, ForecastRouting, ForecastRoutingKind, RfrFixingMethod, RfrLeg,
    SpreadHandling,
};

#[derive(Debug, Deserialize)]
struct Fixture {
    source: String,
    valuation_date: String,
    maturity: String,
    spot_eurusd: f64,
    initial_eur_notional: f64,
    initial_usd_notional: f64,
    initial_fx_rate: f64,
    usd_projection_continuous_rate: f64,
    eur_projection_continuous_rate: f64,
    eur_collateral_continuous_rate: f64,
    usd_spread: f64,
    eur_spread: f64,
    reset_payment_dates: Vec<String>,
    reset_fixing_dates: Vec<String>,
    reset_notionals: Vec<f64>,
    npv_usd: f64,
}

#[derive(Debug, Deserialize)]
struct NativeFixture {
    source: String,
    npv_usd: f64,
}

fn fixture(name: &str) -> Result<Fixture> {
    let json = match name {
        "t0" => include_str!("data/mtm_cross_currency_cashflows_t0.json"),
        "t2" => include_str!("data/mtm_cross_currency_cashflows_t2.json"),
        _ => {
            return Err(tenorquant_market::Error::InvalidSpecification(
                "unknown MTM fixture".into(),
            ));
        }
    };
    serde_json::from_str(json)
        .map_err(|error| tenorquant_market::Error::InvalidSpecification(error.to_string()))
}

fn date(value: &str) -> Result<Date> {
    Ok(value.parse()?)
}

fn fixing() -> RfrFixingMethod {
    RfrFixingMethod {
        payment_delay_days: 0,
        lookback_days: 0,
        lockout_days: 0,
        observation_shift: false,
        method: CompoundingMethod::Compounding,
        spread_handling: SpreadHandling::FlatCompounding,
        daily_rounding: None,
        rate_rounding: None,
    }
}

fn schedule(fixture: &Fixture, calendar: &str) -> Result<ScheduleSpec> {
    Ok(ScheduleSpec {
        effective_date: date(&fixture.valuation_date)?,
        termination_date: date(&fixture.maturity)?,
        frequency: Frequency::SemiAnnual,
        roll: RollConvention::Day(1),
        business_day_convention: BusinessDayConvention::ModifiedFollowing,
        accrual_calendar: calendar.parse()?,
        payment_calendar: calendar.parse()?,
        payment_lag: 0,
        fixing_offset: 0,
        generation: GenerationDirection::Backward,
        stub: StubConvention::Short,
    })
}

fn floating(
    _fixture: &Fixture,
    currency: Currency,
    index: &str,
    notional: f64,
    schedule: ScheduleSpec,
    spread: f64,
) -> Result<RfrLeg> {
    Ok(RfrLeg {
        schedule: schedule.clone(),
        notional,
        notional_schedule: None,
        index: index.parse()?,
        calendar: schedule.accrual_calendar,
        spread,
        day_count: DayCount::Act360,
        currency,
        fixing: fixing(),
    })
}

fn market<T: Real>(fixture: &Fixture, spot: T) -> Result<Market<T>> {
    let valuation = date(&fixture.valuation_date)?;
    let eur = Currency::new("EUR")?;
    let usd = Currency::new("USD")?;
    let eur_projection: Arc<dyn Curve<T>> = Arc::new(ConstantCurve::new(
        valuation,
        T::from_f64(fixture.eur_projection_continuous_rate),
        DayCount::Act365F,
    ));
    let eur_collateral: Arc<dyn Curve<T>> = Arc::new(ConstantCurve::new(
        valuation,
        T::from_f64(fixture.eur_collateral_continuous_rate),
        DayCount::Act365F,
    ));
    let usd_curve: Arc<dyn Curve<T>> = Arc::new(ConstantCurve::new(
        valuation,
        T::from_f64(fixture.usd_projection_continuous_rate),
        DayCount::Act365F,
    ));
    let pair = CurrencyPair::new(eur, usd)?;
    let mut routing = ForecastRouting::new();
    routing.insert("EUR.ESTR".parse()?, CurveId::new("EUR.PROJECTION")?);
    routing.insert("USD.SOFR".parse()?, CurveId::new("USD.DISC")?);
    Market::builder()
        .with_curve(CurveId::new("EUR.PROJECTION")?, eur_projection)?
        .with_curve(CurveId::new("EUR.USD")?, eur_collateral)?
        .with_curve(CurveId::new("USD.DISC")?, usd_curve)?
        .with_discount_route(eur, eur, CurveId::new("EUR.PROJECTION")?)
        .with_discount_route(eur, usd, CurveId::new("EUR.USD")?)
        .with_discount_route(usd, usd, CurveId::new("USD.DISC")?)
        .with_object::<ForecastRoutingKind>(MarketObjectId::new("RATES.FORECAST_ROUTING")?, routing)
        .with_object::<FxRatesKind>(
            MarketObjectId::new("FX.RATES")?,
            FxRates::new(BTreeMap::from([(pair, spot)]), BTreeMap::new()),
        )
        .build()
}

fn context(fixture: &Fixture) -> Result<MarketContext> {
    Ok(MarketContext::new(
        date(&fixture.valuation_date)?,
        Arc::new(ReferenceData::from_json(include_str!(
            "../../../data/reference/initial.json"
        ))?),
    ))
}

fn swap(fixture: &Fixture) -> Result<CrossCurrencySwap> {
    let eur = Currency::new("EUR")?;
    let usd = Currency::new("USD")?;
    let resets = fixture
        .reset_payment_dates
        .iter()
        .zip(&fixture.reset_fixing_dates)
        .map(|(payment, fixing)| {
            Ok(MtmReset {
                payment_date: date(payment)?,
                fixing_date: date(fixing)?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(CrossCurrencySwap {
        base_leg: floating(
            fixture,
            eur,
            "EUR.ESTR",
            fixture.initial_eur_notional,
            schedule(fixture, "EUR.TARGET")?,
            fixture.eur_spread,
        )?,
        quote_leg: floating(
            fixture,
            usd,
            "USD.SOFR",
            fixture.initial_usd_notional,
            schedule(fixture, "US.SETTLEMENT")?,
            fixture.usd_spread,
        )?,
        pair: CurrencyPair::new(eur, usd)?,
        initial_fx_rate: fixture.initial_fx_rate,
        exchange_notionals: true,
        mtm_resets: resets,
        reset_fixing_index: Some("WMR.EURUSD.1600.LDN".parse()?),
        pay_base: false,
        quote_key: template_key("EURUSD.XCS.MTM", "2Y", Measure::Spread, Side::Mid)?,
    })
}

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "actual {actual:.16e}, expected {expected:.16e}"
    );
}

fn check_reset_notionals<T: Real>(
    swap: &CrossCurrencySwap,
    fixture: &Fixture,
    market: &Market<T>,
    context: &MarketContext,
) -> Result<()> {
    for (reset, expected) in swap
        .mtm_resets
        .iter()
        .zip(fixture.reset_notionals.iter().skip(1))
    {
        let actual = swap.quote_notional_on(reset.payment_date, market, context)?;
        close(actual.value(), *expected, 1e-8);
    }
    Ok(())
}

#[test]
fn native_and_custom_t0_references_match_multiperiod_pv() -> Result<()> {
    let fixture = fixture("t0")?;
    let native: NativeFixture =
        serde_json::from_str(include_str!("data/mtm_cross_currency_resets_t0.json"))
            .map_err(|error| tenorquant_market::Error::InvalidSpecification(error.to_string()))?;
    assert!(fixture.source.contains("explicit IborLeg"));
    assert!(native.source.contains("MtMCrossCurrencyBasisSwap"));
    close(native.npv_usd, fixture.npv_usd, 1e-8);
    let swap = swap(&fixture)?;
    let market = market(&fixture, fixture.spot_eurusd)?;
    let context = context(&fixture)?;
    check_reset_notionals(&swap, &fixture, &market, &context)?;
    close(
        swap.price(&market, &context)?.pv().value(),
        fixture.npv_usd,
        1e-6,
    );
    Ok(())
}

#[test]
fn t2_fixing_dates_reset_notionals_pv_and_ad_match_reference() -> Result<()> {
    let fixture = fixture("t2")?;
    let swap = swap(&fixture)?;
    assert!(
        swap.mtm_resets
            .iter()
            .all(|reset| reset.fixing_date < reset.payment_date)
    );
    let id = VariableId::new("FX.EURUSD.SPOT")?;
    let market = market(&fixture, Dual::variable(id.clone(), fixture.spot_eurusd))?;
    let context = context(&fixture)?;
    check_reset_notionals(&swap, &fixture, &market, &context)?;
    for reset in &swap.mtm_resets {
        let notional = swap.quote_notional_on(reset.payment_date, &market, &context)?;
        close(
            notional.derivative(&id),
            notional.value() / fixture.spot_eurusd,
            1e-8,
        );
    }
    close(
        swap.price(&market, &context)?.pv().value(),
        fixture.npv_usd,
        1e-6,
    );
    let mut par = swap;
    par.base_leg.spread = par.par_spread(&market, &context)?.value();
    close(par.price(&market, &context)?.pv().value(), 0.0, 1e-8);
    Ok(())
}

#[test]
fn initial_fx_and_reset_chronology_are_validated() -> Result<()> {
    let fixture = fixture("t2")?;
    let market = market(&fixture, fixture.spot_eurusd)?;
    let context = context(&fixture)?;
    let mut inconsistent = swap(&fixture)?;
    inconsistent.quote_leg.notional += 1.0;
    assert!(inconsistent.price(&market, &context).is_err());
    let mut invalid = swap(&fixture)?;
    let first = invalid.mtm_resets.get_mut(0).ok_or_else(|| {
        tenorquant_market::Error::InvalidSpecification("missing first MTM reset".into())
    })?;
    first.fixing_date = first.payment_date.add_days(1)?;
    assert!(invalid.price(&market, &context).is_err());
    Ok(())
}
