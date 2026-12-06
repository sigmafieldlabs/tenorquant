//! Cross-currency MTM and non-deliverable swap identities.

use std::collections::BTreeMap;
use std::sync::Arc;

use tenorquant_core::{
    BusinessDayConvention, Currency, Date, DayCount, Frequency, GenerationDirection, Real,
    RollConvention, ScheduleSpec, StubConvention, Tenor,
};
use tenorquant_data::{
    CurrencyPair, Fixing, FixingStore, Measure, ReferenceData, Side, Timestamp, template_key,
};
use tenorquant_fx::{CrossCurrencySwap, MtmReset, NonDeliverableSwap, RfrXcsTrade};
use tenorquant_market::{
    ConstantCurve, Curve, CurveId, FxRates, FxRatesKind, Market, MarketContext, MarketObjectId,
    Result,
};
use tenorquant_rates::{
    ClearingProfile, ClearingProfileCatalogue, CompoundingMethod, FixedLeg, ForecastRouting,
    ForecastRoutingKind, InstrumentConventionCatalogue, Ois, OisTrade, RatesDocument,
    RfrFixingMethod, RfrLeg, SpreadHandling,
};

fn context() -> Result<MarketContext> {
    Ok(MarketContext::new(
        Date::EPOCH,
        Arc::new(ReferenceData::from_json(include_str!(
            "../../../data/reference/initial.json"
        ))?),
    ))
}

fn schedule() -> Result<ScheduleSpec> {
    Ok(ScheduleSpec {
        effective_date: Date::EPOCH,
        termination_date: Date::EPOCH.add_days(365)?,
        frequency: Frequency::Annual,
        roll: RollConvention::Day(1),
        business_day_convention: BusinessDayConvention::Following,
        accrual_calendar: "US.SETTLEMENT".parse()?,
        payment_calendar: "US.SETTLEMENT".parse()?,
        payment_lag: 0,
        fixing_offset: 0,
        generation: GenerationDirection::Backward,
        stub: StubConvention::Short,
    })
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

fn floating(currency: Currency, index: &str, notional: f64) -> Result<RfrLeg> {
    Ok(RfrLeg {
        schedule: schedule()?,
        notional,
        notional_schedule: None,
        index: index.parse()?,
        calendar: "US.SETTLEMENT".parse()?,
        spread: 0.0,
        day_count: DayCount::Act365F,
        currency,
        fixing: fixing(),
    })
}

fn xcs_market<T: Real>(spot: T) -> Result<Market<T>> {
    let eur = Currency::new("EUR")?;
    let usd = Currency::new("USD")?;
    let eur_projection: Arc<dyn Curve<T>> = Arc::new(ConstantCurve::new(
        Date::EPOCH,
        T::from_f64(0.02),
        DayCount::Act365F,
    ));
    let eur_discount: Arc<dyn Curve<T>> = Arc::new(ConstantCurve::new(
        Date::EPOCH,
        T::from_f64(0.025),
        DayCount::Act365F,
    ));
    let usd_curve: Arc<dyn Curve<T>> = Arc::new(ConstantCurve::new(
        Date::EPOCH,
        T::from_f64(0.05),
        DayCount::Act365F,
    ));
    let pair = CurrencyPair::new(eur, usd)?;
    let mut routing = ForecastRouting::new();
    routing.insert("EUR.ESTR".parse()?, CurveId::new("EUR.PROJECTION")?);
    routing.insert("USD.SOFR".parse()?, CurveId::new("USD.DISC")?);
    Market::builder()
        .with_curve(CurveId::new("EUR.PROJECTION")?, eur_projection)?
        .with_curve(CurveId::new("EUR.USD")?, eur_discount)?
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

fn xcs(exchange_notionals: bool) -> Result<CrossCurrencySwap> {
    let eur = Currency::new("EUR")?;
    let usd = Currency::new("USD")?;
    Ok(CrossCurrencySwap {
        base_leg: floating(eur, "EUR.ESTR", 1_000_000.0)?,
        quote_leg: floating(usd, "USD.SOFR", 1_200_000.0)?,
        pair: CurrencyPair::new(eur, usd)?,
        initial_fx_rate: 1.2,
        exchange_notionals,
        mtm_resets: Vec::new(),
        reset_fixing_index: Some("WMR.EURUSD.1600.LDN".parse()?),
        pay_base: false,
        quote_key: template_key("EURUSD.XCS", "1Y", Measure::Spread, Side::Mid)?,
    })
}

#[test]
fn cross_currency_par_spread_makes_swap_zero() -> Result<()> {
    let context = context()?;
    let market = xcs_market(1.2_f64)?;
    let mut swap = xcs(false)?;
    let spread = swap.par_spread(&market, &context)?;
    swap.base_leg.spread = spread;
    assert!(swap.price(&market, &context)?.pv().abs() < 1e-8);
    swap.pay_base = true;
    assert!(swap.price(&market, &context)?.pv().abs() < 1e-8);
    Ok(())
}

#[test]
fn mtm_reset_uses_forward_fx_and_principal_exchange_remains_par() -> Result<()> {
    let context = context()?;
    let market = xcs_market(1.2_f64)?;
    let reset = Date::EPOCH.add_days(182)?;
    let mut swap = xcs(true)?;
    swap.mtm_resets = vec![MtmReset {
        payment_date: reset,
        fixing_date: reset,
    }];
    let reset_notional = swap.quote_notional_on(reset, &market, &context)?;
    let forward = 1.2 * (0.025_f64 * 182.0 / 365.0).exp();
    assert!((reset_notional - 1_000_000.0 * forward).abs() < 1e-8);
    let spread = swap.par_spread(&market, &context)?;
    swap.base_leg.spread = spread;
    assert!(swap.price(&market, &context)?.pv().abs() < 1e-8);
    Ok(())
}

fn nds_market<T: Real>(spot: T) -> Result<Market<T>> {
    let usd = Currency::new("USD")?;
    let brl = Currency::new("BRL")?;
    let usd_curve: Arc<dyn Curve<T>> = Arc::new(ConstantCurve::new(
        Date::EPOCH,
        T::from_f64(0.05),
        DayCount::Act365F,
    ));
    let brl_curve: Arc<dyn Curve<T>> = Arc::new(ConstantCurve::new(
        Date::EPOCH,
        T::from_f64(0.10),
        DayCount::Act365F,
    ));
    let mut routing = ForecastRouting::new();
    routing.insert("USD.SOFR".parse()?, CurveId::new("USD.DISC")?);
    Market::builder()
        .with_curve(CurveId::new("USD.DISC")?, usd_curve)?
        .with_curve(CurveId::new("BRL.DISC")?, brl_curve)?
        .with_discount_route(usd, usd, CurveId::new("USD.DISC")?)
        .with_discount_route(brl, brl, CurveId::new("BRL.DISC")?)
        .with_object::<ForecastRoutingKind>(MarketObjectId::new("RATES.FORECAST_ROUTING")?, routing)
        .with_object::<FxRatesKind>(
            MarketObjectId::new("FX.RATES")?,
            FxRates::new(
                BTreeMap::from([(CurrencyPair::new(usd, brl)?, spot)]),
                BTreeMap::new(),
            ),
        )
        .build()
}

fn nds(fixed_rate: f64) -> Result<NonDeliverableSwap> {
    let usd = Currency::new("USD")?;
    let brl = Currency::new("BRL")?;
    Ok(NonDeliverableSwap {
        fixed: FixedLeg {
            schedule: schedule()?,
            notional: 1_000_000.0,
            notional_schedule: None,
            fixed_rate,
            day_count: DayCount::Act365F,
            currency: usd,
        },
        floating: floating(usd, "USD.SOFR", 1_000_000.0)?,
        pair: CurrencyPair::new(usd, brl)?,
        fixing_index: "PTAX.USDBRL.1600.SAO".parse()?,
        pay_fixed: true,
        quote_key: template_key("USD.BRL.NDS", "1Y", Measure::ParRate, Side::Mid)?,
    })
}

#[test]
fn nds_par_rate_makes_swap_zero_even_from_zero_placeholder() -> Result<()> {
    let context = context()?;
    let market = nds_market(5.0_f64)?;
    let mut swap = nds(0.0)?;
    let rate = swap.par_rate(&market, &context)?;
    swap.fixed.fixed_rate = rate;
    assert!(swap.price(&market, &context)?.pv().abs() < 1e-8);
    Ok(())
}

#[test]
fn nds_historical_fx_fixing_converts_the_net_settlement() -> Result<()> {
    let context = context()?;
    let fixings = FixingStore::new().with_fixing(
        "PTAX.USDBRL.1600.SAO".parse()?,
        Date::EPOCH,
        Fixing {
            value: 6.0,
            published: Timestamp::new("1970-01-01T20:00:00Z")?,
            revised: false,
            sequence: None,
        },
    )?;
    let market = nds_market(5.0_f64)?
        .to_builder()
        .with_fixings(fixings)
        .build()?;
    let swap = nds(0.04)?;
    let floating_rate = 0.05_f64.exp() - 1.0;
    let expected = 1_000_000.0 * (floating_rate - 0.04) * 6.0 * (-0.10_f64).exp();
    assert!((swap.price(&market, &context)?.pv() - expected).abs() < 1e-8);
    Ok(())
}

fn schedule_at(start: Date, end: Date, calendar: &str) -> Result<ScheduleSpec> {
    Ok(ScheduleSpec {
        effective_date: start,
        termination_date: end,
        frequency: Frequency::Annual,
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

fn floating_at(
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

fn xcs_market_at<T: Real>(valuation: Date, spot: T) -> Result<Market<T>> {
    let eur = Currency::new("EUR")?;
    let usd = Currency::new("USD")?;
    let eur_projection: Arc<dyn Curve<T>> = Arc::new(ConstantCurve::new(
        valuation,
        T::from_f64(0.02),
        DayCount::Act365F,
    ));
    let eur_discount: Arc<dyn Curve<T>> = Arc::new(ConstantCurve::new(
        valuation,
        T::from_f64(0.025),
        DayCount::Act365F,
    ));
    let usd_curve: Arc<dyn Curve<T>> = Arc::new(ConstantCurve::new(
        valuation,
        T::from_f64(0.05),
        DayCount::Act365F,
    ));
    let pair = CurrencyPair::new(eur, usd)?;
    let mut routing = ForecastRouting::new();
    routing.insert("EUR.ESTR".parse()?, CurveId::new("EUR.PROJECTION")?);
    routing.insert("USD.SOFR".parse()?, CurveId::new("USD.DISC")?);
    Market::builder()
        .with_curve(CurveId::new("EUR.PROJECTION")?, eur_projection)?
        .with_curve(CurveId::new("EUR.USD")?, eur_discount)?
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

#[test]
fn quantlib_mtm_cross_currency_benchmark_matches_full_pv() -> Result<()> {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("data/mtm_cross_currency.json"))
            .map_err(|error| tenorquant_market::Error::InvalidSpecification(error.to_string()))?;
    let expected = fixture
        .get("npv_usd")
        .and_then(serde_json::Value::as_f64)
        .ok_or_else(|| tenorquant_market::Error::MissingData("QuantLib NPV".into()))?;
    let valuation = Date::from_ymd(2026, 1, 1)?;
    let context = MarketContext::new(
        valuation,
        Arc::new(ReferenceData::from_json(include_str!(
            "../../../data/reference/initial.json"
        ))?),
    );
    let market = xcs_market_at(valuation, 1.2_f64)?;
    let eur = Currency::new("EUR")?;
    let usd = Currency::new("USD")?;
    let swap = CrossCurrencySwap {
        base_leg: floating_at(
            eur,
            "EUR.ESTR",
            1_000_000.0,
            schedule_at(valuation, Date::from_ymd(2027, 1, 1)?, "EUR.TARGET")?,
            0.0,
        )?,
        quote_leg: floating_at(
            usd,
            "USD.SOFR",
            1_200_000.0,
            schedule_at(valuation, Date::from_ymd(2027, 1, 1)?, "US.SETTLEMENT")?,
            0.001,
        )?,
        pair: CurrencyPair::new(eur, usd)?,
        initial_fx_rate: 1.2,
        exchange_notionals: true,
        mtm_resets: Vec::new(),
        reset_fixing_index: Some("WMR.EURUSD.1600.LDN".parse()?),
        pay_base: false,
        quote_key: template_key("EURUSD.XCS", "1Y", Measure::Spread, Side::Mid)?,
    };
    let actual = swap.price(&market, &context)?.pv().value();
    // QuantLib's reported reset notional differs by 82.1946 USD from the original input,
    // leaving an 0.0797 USD initialization residual in this fixture.
    assert!(
        (actual - expected).abs() < 0.1,
        "TenorQuant {actual}, QuantLib {expected}"
    );
    let expected_spread = fixture
        .get("fair_fx_quote_spread")
        .and_then(serde_json::Value::as_f64)
        .ok_or_else(|| tenorquant_market::Error::MissingData("QuantLib fair spread".into()))?;
    let actual_spread = swap.par_spread(&market, &context)?.value();
    assert!(
        (actual_spread - expected_spread).abs() < 1e-6,
        "TenorQuant spread {actual_spread}, QuantLib {expected_spread}"
    );
    Ok(())
}

#[derive(serde::Deserialize)]
struct XcsPeriodFixture {
    accrual_start: Date,
    accrual_end: Date,
    payment: Date,
}

#[derive(serde::Deserialize)]
struct GbpusdXcsFixture {
    effective_date: Date,
    unadjusted_termination: Date,
    periods: Vec<XcsPeriodFixture>,
}

#[derive(serde::Deserialize)]
struct ClearingFixtureRoot {
    trade_date: Date,
    gbpusd_xcs: GbpusdXcsFixture,
}

#[test]
fn rfr_xcs_clearing_profile_aligns_asymmetric_domestic_ois_schedules() -> Result<()> {
    let fixture: ClearingFixtureRoot = serde_json::from_str(include_str!(
        "../../tenorquant-rates/tests/data/clearing_schedules.json"
    ))
    .map_err(|error| tenorquant_market::Error::InvalidSpecification(error.to_string()))?;

    let base_ref = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut builder = base_ref.overlay();
    RatesDocument::from_json(include_str!("../../../data/reference/rates.json"))
        .map_err(|error| tenorquant_market::Error::InvalidSpecification(error.to_string()))?
        .register(&mut builder);
    let reference = builder.build()?;

    let gbp = Currency::new("GBP")?;
    let eur = Currency::new("EUR")?;
    let usd = Currency::new("USD")?;
    let cad = Currency::new("CAD")?;

    let sonia_conv = reference.get::<InstrumentConventionCatalogue>(&"GBP.SONIA.OIS".parse()?)?;
    let estr_conv = reference.get::<InstrumentConventionCatalogue>(&"EUR.ESTR.OIS".parse()?)?;
    let sofr_conv = reference.get::<InstrumentConventionCatalogue>(&"USD.SOFR.OIS".parse()?)?;
    let corra_conv = reference.get::<InstrumentConventionCatalogue>(&"CAD.CORRA.OIS".parse()?)?;
    let xcs_profile =
        reference.get::<ClearingProfileCatalogue>(&"INTERDEALER.RFR.XCS.2D".parse()?)?;

    // Domestic GBP SONIA OIS is T+0/0D while USD SOFR OIS is T+2/2D: naive legs desynchronise.
    let domestic_gbp = Ois::from_convention(
        &sonia_conv,
        OisTrade {
            date: fixture.trade_date,
            tenor: Tenor::Years(1),
            fixed_rate: 0.04,
            notional: 1_000_000.0,
            currency: gbp,
            pay_fixed: true,
        },
        &reference,
    )?;
    let domestic_usd = Ois::from_convention(
        &sofr_conv,
        OisTrade {
            date: fixture.trade_date,
            tenor: Tenor::Years(1),
            fixed_rate: 0.04,
            notional: 1_250_000.0,
            currency: usd,
            pay_fixed: true,
        },
        &reference,
    )?;
    let dom_gbp_sched = reference.make_schedule(&domestic_gbp.floating.schedule)?;
    let dom_usd_sched = reference.make_schedule(&domestic_usd.floating.schedule)?;
    assert_ne!(
        dom_gbp_sched.periods().first().map(|p| p.accrual_start),
        dom_usd_sched.periods().first().map(|p| p.accrual_start)
    );
    assert_ne!(
        dom_gbp_sched.periods().last().map(|p| p.payment),
        dom_usd_sched.periods().last().map(|p| p.payment)
    );

    // Interdealer RFR XCS aligns both legs onto FX.GBPUSD.SETTLEMENT with T+2 spot and 2D payment,
    // matching QuantLib's JointCalendar schedule including US Thanksgiving 2027-11-25.
    let gbpusd = CurrencyPair::new(gbp, usd)?;
    let (mut gbpusd_xcs, xcs_ref) = CrossCurrencySwap::from_rfr_conventions(
        &sonia_conv,
        &sofr_conv,
        RfrXcsTrade {
            date: fixture.trade_date,
            tenor: Tenor::Years(1),
            frequency: Frequency::Quarterly,
            pair: gbpusd,
            base_notional: 1_000_000.0,
            initial_fx_rate: 1.25,
            base_spread: 0.0,
            spread_handling: SpreadHandling::FlatCompounding,
            exchange_notionals: true,
            pay_base: false,
        },
        &xcs_profile,
        &reference,
    )?;
    assert_eq!(gbpusd_xcs.base_leg.calendar.as_str(), "GB.LONDON");
    assert_eq!(gbpusd_xcs.quote_leg.calendar.as_str(), "US.SETTLEMENT");
    assert_eq!(gbpusd_xcs.base_leg.fixing.payment_delay_days, 2);
    assert_eq!(gbpusd_xcs.quote_leg.fixing.payment_delay_days, 2);
    assert_eq!(
        gbpusd_xcs.base_leg.schedule.effective_date,
        fixture.gbpusd_xcs.effective_date
    );
    assert_eq!(
        gbpusd_xcs.base_leg.schedule.termination_date,
        fixture.gbpusd_xcs.unadjusted_termination
    );
    let base_sched = xcs_ref.make_schedule(&gbpusd_xcs.base_leg.schedule)?;
    let quote_sched = xcs_ref.make_schedule(&gbpusd_xcs.quote_leg.schedule)?;
    assert_eq!(base_sched.periods(), quote_sched.periods());
    assert_eq!(base_sched.periods().len(), fixture.gbpusd_xcs.periods.len());
    for (actual, expected) in base_sched.periods().iter().zip(&fixture.gbpusd_xcs.periods) {
        assert_eq!(actual.accrual_start, expected.accrual_start);
        assert_eq!(actual.accrual_end, expected.accrual_end);
        assert_eq!(actual.payment, expected.payment);
    }

    // Price and verify par-spread zero-NPV identity on GBP/USD.
    let gbp_proj: Arc<dyn Curve<f64>> = Arc::new(ConstantCurve::new(
        fixture.trade_date,
        0.045,
        DayCount::Act365F,
    ));
    let gbp_usd_disc: Arc<dyn Curve<f64>> = Arc::new(ConstantCurve::new(
        fixture.trade_date,
        0.046,
        DayCount::Act365F,
    ));
    let usd_disc: Arc<dyn Curve<f64>> = Arc::new(ConstantCurve::new(
        fixture.trade_date,
        0.05,
        DayCount::Act365F,
    ));
    let mut routing = ForecastRouting::new();
    routing.insert("GBP.SONIA".parse()?, CurveId::new("GBP.PROJ")?);
    routing.insert("USD.SOFR".parse()?, CurveId::new("USD.DISC")?);
    let market = Market::builder()
        .with_curve(CurveId::new("GBP.PROJ")?, gbp_proj)?
        .with_curve(CurveId::new("GBP.USD")?, gbp_usd_disc)?
        .with_curve(CurveId::new("USD.DISC")?, usd_disc)?
        .with_discount_route(gbp, gbp, CurveId::new("GBP.PROJ")?)
        .with_discount_route(gbp, usd, CurveId::new("GBP.USD")?)
        .with_discount_route(usd, usd, CurveId::new("USD.DISC")?)
        .with_object::<ForecastRoutingKind>(MarketObjectId::new("RATES.FORECAST_ROUTING")?, routing)
        .with_object::<FxRatesKind>(
            MarketObjectId::new("FX.RATES")?,
            FxRates::new(BTreeMap::from([(gbpusd, 1.25)]), BTreeMap::new()),
        )
        .build()?;
    let xcs_context = MarketContext::new(fixture.trade_date, Arc::new(xcs_ref.clone()));
    let par_spread = gbpusd_xcs.par_spread(&market, &xcs_context)?;
    gbpusd_xcs.base_leg.spread = par_spread;
    assert!(gbpusd_xcs.price(&market, &xcs_context)?.pv().abs() < 1e-8);

    // EUR/USD (1D domestic ESTR vs 2D SOFR) and USD/CAD (T+1 pair spot vs T+2 interdealer override).
    let eurusd = CurrencyPair::new(eur, usd)?;
    let (eurusd_xcs, eur_ref) = CrossCurrencySwap::from_rfr_conventions(
        &estr_conv,
        &sofr_conv,
        RfrXcsTrade {
            date: fixture.trade_date,
            tenor: Tenor::Years(1),
            frequency: Frequency::Quarterly,
            pair: eurusd,
            base_notional: 1_000_000.0,
            initial_fx_rate: 1.08,
            base_spread: 0.0,
            spread_handling: SpreadHandling::FlatCompounding,
            exchange_notionals: true,
            pay_base: false,
        },
        &xcs_profile,
        &xcs_ref,
    )?;
    let eur_sched = eur_ref.make_schedule(&eurusd_xcs.base_leg.schedule)?;
    assert_eq!(
        eur_sched.periods().last().map(|p| p.payment),
        Some(Date::from_ymd(2027, 11, 29)?)
    );

    let usdcad = CurrencyPair::new(usd, cad)?;
    let pair_spot_profile = ClearingProfile {
        spot_lag: None,
        ..(*xcs_profile).clone()
    };
    let (usdcad_t1, _) = CrossCurrencySwap::from_rfr_conventions(
        &sofr_conv,
        &corra_conv,
        RfrXcsTrade {
            date: fixture.trade_date,
            tenor: Tenor::Years(1),
            frequency: Frequency::Quarterly,
            pair: usdcad,
            base_notional: 1_000_000.0,
            initial_fx_rate: 1.38,
            base_spread: 0.0,
            spread_handling: SpreadHandling::FlatCompounding,
            exchange_notionals: true,
            pay_base: false,
        },
        &pair_spot_profile,
        &eur_ref,
    )?;
    assert_eq!(
        usdcad_t1.base_leg.schedule.effective_date,
        Date::from_ymd(2026, 11, 23)?
    );

    // Mismatched convention currencies and negative lags are rejected.
    assert!(
        CrossCurrencySwap::from_rfr_conventions(
            &estr_conv,
            &sofr_conv,
            RfrXcsTrade {
                date: fixture.trade_date,
                tenor: Tenor::Years(1),
                frequency: Frequency::Quarterly,
                pair: gbpusd,
                base_notional: 1_000_000.0,
                initial_fx_rate: 1.25,
                base_spread: 0.0,
                spread_handling: SpreadHandling::FlatCompounding,
                exchange_notionals: true,
                pay_base: false,
            },
            &xcs_profile,
            &eur_ref,
        )
        .is_err()
    );
    Ok(())
}
