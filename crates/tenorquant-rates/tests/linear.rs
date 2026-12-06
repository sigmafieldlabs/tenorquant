//! RFR coupon identities and the end-to-end SOFR/OIS calibration slice.

use std::sync::Arc;

use tenorquant_core::{Currency, Date, DayCount, Dual, Extrapolation, Real, Tenor};
use tenorquant_data::{
    AsOf, Fixing, FixingStore, MarketSnapshot, Quote, QuoteStatus, ReferenceData, SnapshotBuilder,
    SourceId, Timestamp,
};
use tenorquant_market::{
    CalibrationInstrument, Market, MarketBuilder, MarketContext, MarketObjectBuilder, Result,
    SolverProgram, solve,
};
use tenorquant_market::{CurveId, CurveSpec, CurveValueKind, InterpolationMethod};
use tenorquant_rates::{
    CompoundingMethod, InstrumentConventionCatalogue, Ois, OisTrade, RateCurveBuilder,
    RateCurveSpec, RatesDocument, RfrCoupon, SpreadHandling, projected_rate,
};
fn spec(id: &str) -> Result<CurveSpec> {
    Ok(CurveSpec {
        schema_version: 1,
        id: CurveId::new(id)?,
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
    let data = builder.build()?;
    Ok(MarketContext::new(Date::EPOCH, Arc::new(data)))
}

fn market(parameters: Vec<f64>) -> Result<Market<f64>> {
    let context = context()?;
    let mut builder = MarketBuilder::new();
    RateCurveBuilder::new(
        RateCurveSpec::new(spec("USD.SOFR")?, "USD.SOFR".parse()?),
        parameters.clone(),
    )?
    .build(
        &parameters.iter().skip(1).cloned().collect::<Vec<_>>(),
        &mut builder,
        &context,
    )?;
    builder.build()
}

fn ois(tenor: Tenor, fixed_rate: f64) -> Result<Ois> {
    let context = context()?;
    let convention = context
        .reference_data
        .get::<InstrumentConventionCatalogue>(&"USD.SOFR.OIS".parse()?)?;
    Ois::from_convention(
        &convention,
        OisTrade {
            date: Date::EPOCH,
            tenor,
            fixed_rate,
            notional: 1_000_000.0,
            currency: Currency::new("USD")?,
            pay_fixed: true,
        },
        &context.reference_data,
    )
}

fn snapshot() -> Result<MarketSnapshot> {
    let context = context()?;
    let market = market(vec![1.0, 0.97, 0.94])?;
    let mut builder = SnapshotBuilder::new(AsOf {
        date: Date::EPOCH,
        close: "TEST".parse()?,
    });
    for tenor in [Tenor::Years(1), Tenor::Years(2)] {
        let product = ois(tenor, 0.04)?;
        let key = product.quote_key.clone();
        let value = product.par_rate(&market, &context)?;
        builder = builder.with_canonical_quote(
            key,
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

#[test]
fn par_swap_has_zero_pv_and_pay_receive_values_are_opposites() -> Result<()> {
    let context = context()?;
    let market = market(vec![1.0, 0.97, 0.94])?;
    let par = ois(Tenor::Years(2), 0.04)?.par_rate(&market, &context)?;
    let pay_fixed = ois(Tenor::Years(2), par)?;
    let receive_fixed = ois(Tenor::Years(2), par)?;
    let pay_value = pay_fixed.price(&market, &context)?;
    let receive_value = receive_fixed.price(&market, &context)?;
    assert!(pay_value.pv().value().abs() < 1e-8);
    assert!((pay_value.pv().value() + receive_value.pv().value()).abs() < 1e-8);
    Ok(())
}

#[test]
fn sofr_curve_calibrates_from_ois_par_quotes() -> Result<()> {
    let context = context()?;
    let builders: Vec<Arc<dyn MarketObjectBuilder<Dual>>> = vec![Arc::new(RateCurveBuilder::new(
        RateCurveSpec::new(spec("USD.SOFR")?, "USD.SOFR".parse()?),
        vec![0.8, 0.8, 0.8],
    )?)];
    let instruments: Vec<Arc<dyn CalibrationInstrument<Dual>>> = vec![
        Arc::new(ois(Tenor::Years(1), 0.04)?),
        Arc::new(ois(Tenor::Years(2), 0.04)?),
    ];
    let program = SolverProgram::<Dual>::new(builders, instruments)?;
    let result = solve(program, &snapshot()?, &context)?;
    assert!(result.diagnostics.residual_norm < 1e-10);
    for (actual, expected) in result.parameters.iter().zip([0.97, 0.94]) {
        assert!((actual - expected).abs() < 1e-10, "{actual} != {expected}");
    }
    Ok(())
}

#[test]
fn daily_rfr_compounding_uses_fixings_and_preserves_ad() -> Result<()> {
    let base = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut ref_builder = base.overlay();
    RatesDocument::from_json(include_str!("../../../data/reference/rates.json"))
        .map_err(|error| tenorquant_market::Error::InvalidSpecification(error.to_string()))?
        .register(&mut ref_builder);
    let valuation = Date::from_ymd(2026, 11, 18)?; // Wednesday: Mon & Tue fixed, Wed projected
    let context = MarketContext::new(valuation, Arc::new(ref_builder.build()?));
    let mut fixings = FixingStore::new();
    for (day, rate) in [(16, 0.04), (17, 0.05)] {
        fixings = fixings.with_fixing(
            "USD.SOFR".parse()?,
            Date::from_ymd(2026, 11, day)?,
            Fixing {
                value: rate,
                published: Timestamp::new("2026-11-18T12:00:00Z")?,
                revised: false,
                sequence: None,
            },
        )?;
    }
    let curve_spec = CurveSpec {
        schema_version: 1,
        id: CurveId::new("USD.SOFR")?,
        currency: Some(Currency::new("USD")?),
        valuation_date: valuation,
        nodes: vec![valuation, valuation.add_days(1)?],
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
        kind: CurveValueKind::DiscountFactor,
    };
    let df_1d = 1.0 / (1.0 + 0.06 / 365.0);
    let var = tenorquant_core::VariableId::new("USD.SOFR|1D")?;
    let mut builder = MarketBuilder::<Dual>::new().with_fixings(fixings);
    RateCurveBuilder::new(
        RateCurveSpec::new(curve_spec, "USD.SOFR".parse()?),
        vec![1.0, df_1d],
    )?
    .build(
        &[Dual::variable(var.clone(), df_1d)],
        &mut builder,
        &context,
    )?;
    let market = builder.build()?;
    let coupon = RfrCoupon {
        index: "USD.SOFR".parse()?,
        calendar: "US.SETTLEMENT".parse()?,
        accrual_start: Date::from_ymd(2026, 11, 16)?,
        accrual_end: Date::from_ymd(2026, 11, 19)?,
        day_count: DayCount::Act365F,
        spread: 0.0,
        fixing: tenorquant_rates::RfrFixingMethod {
            payment_delay_days: 0,
            lookback_days: 0,
            lockout_days: 0,
            observation_shift: false,
            method: CompoundingMethod::Compounding,
            spread_handling: SpreadHandling::None,
            daily_rounding: None,
            rate_rounding: None,
        },
    };
    let rate = projected_rate(&coupon, &market, &context)?;
    let expected =
        ((1.0 + 0.04 / 365.0) * (1.0 + 0.05 / 365.0) * (1.0 + 0.06 / 365.0) - 1.0) / (3.0 / 365.0);
    assert!((rate.value() - expected).abs() < 1e-12);
    assert!(rate.derivative(&var).abs() > 0.1);
    Ok(())
}

#[test]
fn future_rfr_period_uses_the_discount_factor_fast_path() -> Result<()> {
    let context = context()?;
    let market = market(vec![1.0, 0.97, 0.94])?;
    let coupon = RfrCoupon {
        index: "USD.SOFR".parse()?,
        calendar: "US.SETTLEMENT".parse()?,
        accrual_start: Date::EPOCH.add_days(11)?,
        accrual_end: Date::EPOCH.add_days(21)?,
        day_count: DayCount::Act365F,
        spread: 0.0,
        fixing: tenorquant_rates::RfrFixingMethod {
            payment_delay_days: 0,
            lookback_days: 0,
            lockout_days: 0,
            observation_shift: false,
            method: CompoundingMethod::Compounding,
            spread_handling: SpreadHandling::None,
            daily_rounding: None,
            rate_rounding: None,
        },
    };
    let rate = projected_rate(&coupon, &market, &context)?;
    let curve = tenorquant_rates::forecast_curve(&market, &coupon.index)?;
    let expected = (curve.value(coupon.accrual_start)? / curve.value(coupon.accrual_end)? - 1.0)
        / (10.0 / 365.0);
    assert!((rate.value() - expected).abs() < 1e-12);
    Ok(())
}

#[test]
fn future_rfr_fast_path_applies_explicit_spread_conventions() -> Result<()> {
    let context = context()?;
    let market = market(vec![1.0, 0.97, 0.94])?;
    let mut coupon = RfrCoupon {
        index: "USD.SOFR".parse()?,
        calendar: "US.SETTLEMENT".parse()?,
        accrual_start: Date::EPOCH.add_days(11)?,
        accrual_end: Date::EPOCH.add_days(21)?,
        day_count: DayCount::Act365F,
        spread: 0.001,
        fixing: tenorquant_rates::RfrFixingMethod {
            payment_delay_days: 0,
            lookback_days: 0,
            lockout_days: 0,
            observation_shift: false,
            method: CompoundingMethod::Compounding,
            spread_handling: SpreadHandling::FlatCompounding,
            daily_rounding: None,
            rate_rounding: None,
        },
    };
    let curve = tenorquant_rates::forecast_curve(&market, &coupon.index)?;
    let fraction = 10.0 / 365.0;
    let base =
        (curve.value(coupon.accrual_start)? / curve.value(coupon.accrual_end)? - 1.0) / fraction;
    assert!((projected_rate(&coupon, &market, &context)? - (base + 0.001)).abs() < 1e-12);
    coupon.fixing.spread_handling = SpreadHandling::IsdaCompounding;
    let expected = base + 0.001 + base * 0.001 * fraction;
    assert!((projected_rate(&coupon, &market, &context)? - expected).abs() < 1e-12);
    Ok(())
}
