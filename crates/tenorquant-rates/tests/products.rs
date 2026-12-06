//! Numerical checks for remaining P1 products and notional schedules.

use std::sync::Arc;

use tenorquant_core::{Currency, Date, DayCount, Real, Tenor};
use tenorquant_data::{Measure, ReferenceData, Side, template_key};
use tenorquant_market::{
    CurveId, CurveSpec, CurveValueKind, InterpolationMethod, Market, MarketBuilder, MarketContext,
    MarketObjectBuilder, Result,
};
use tenorquant_rates::{
    BasisSwap, Deposit, Fra, InstrumentConventionCatalogue, InstrumentPackage, Ois, OisTrade,
    RateCurveBuilder, RateCurveSpec, RatesDocument, RfrFixingMethod, StirFuture, StirFutureKind,
    ZeroCouponSwap,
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
        extrapolation: tenorquant_core::Extrapolation::FlatForward,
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

fn market() -> Result<Market<f64>> {
    let context = context()?;
    let mut builder = MarketBuilder::new();
    RateCurveBuilder::new(
        RateCurveSpec::new(spec()?, "USD.SOFR".parse()?),
        vec![1.0, 0.97, 0.94],
    )?
    .build(&[0.97, 0.94], &mut builder, &context)?;
    builder.build()
}

fn ois(tenor: Tenor, rate: f64) -> Result<tenorquant_rates::Ois> {
    let context = context()?;
    let convention = context
        .reference_data
        .get::<InstrumentConventionCatalogue>(&"USD.SOFR.OIS".parse()?)?;
    Ois::from_convention(
        &convention,
        OisTrade {
            date: Date::EPOCH,
            tenor,
            fixed_rate: rate,
            notional: 1_000_000.0,
            currency: Currency::new("USD")?,
            pay_fixed: true,
        },
        &context.reference_data,
    )
}

fn key() -> Result<tenorquant_data::QuoteKey> {
    Ok(template_key("TEST", "1Y", Measure::ParRate, Side::Mid)?)
}

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance * expected.abs().max(1.0),
        "actual {actual}, expected {expected}"
    );
}

#[test]
fn deposit_prices_and_par_rate_match_direct_formulas() -> Result<()> {
    let market = market()?;
    let context = context()?;
    let deposit = Deposit {
        start: Date::EPOCH,
        end: Date::EPOCH.add_days(365)?,
        payment: Date::EPOCH.add_days(365)?,
        notional: 1_000_000.0,
        rate: 0.04,
        day_count: DayCount::Act365F,
        currency: Currency::new("USD")?,
        quote_key: key()?,
    };
    let curve = tenorquant_rates::forecast_curve(&market, &"USD.SOFR".parse()?)?;
    let expected = 1_000_000.0 * 1.04 * curve.value(Date::EPOCH.add_days(365)?)?;
    close(
        deposit.price(&market, &context)?.pv().value(),
        expected,
        1e-12,
    );
    close(
        deposit.par_rate(&market, &context)?.value(),
        1.0 / curve.value(Date::EPOCH.add_days(365)?)? - 1.0,
        1e-12,
    );
    Ok(())
}

#[test]
fn fra_uses_settlement_discounting() -> Result<()> {
    let market = market()?;
    let context = context()?;
    let fra = Fra {
        accrual_start: Date::EPOCH,
        accrual_end: Date::EPOCH.add_days(365)?,
        payment: Date::EPOCH.add_days(365)?,
        notional: 1_000_000.0,
        fixed_rate: 0.04,
        index: "USD.SOFR".parse()?,
        calendar: "US.SETTLEMENT".parse()?,
        day_count: DayCount::Act365F,
        currency: Currency::new("USD")?,
        quote_key: key()?,
    };
    let forward = fra.forward(&market, &context)?.value();
    let curve = tenorquant_rates::forecast_curve(&market, &"USD.SOFR".parse()?)?;
    let expected = 1_000_000.0 * (forward - 0.04) / (1.0 + forward)
        * curve.value(Date::EPOCH.add_days(365)?)?;
    close(fra.price(&market, &context)?.pv().value(), expected, 1e-12);
    close(fra.par_rate(&market, &context)?.value(), forward, 1e-12);
    Ok(())
}

#[test]
fn stir_future_price_is_one_hundred_minus_rate() -> Result<()> {
    let market = market()?;
    let context = context()?;
    let fixing = RfrFixingMethod {
        payment_delay_days: 0,
        lookback_days: 0,
        lockout_days: 0,
        observation_shift: false,
        method: tenorquant_rates::CompoundingMethod::Compounding,
        spread_handling: tenorquant_rates::SpreadHandling::None,
        daily_rounding: None,
        rate_rounding: None,
    };
    let future = StirFuture {
        index: "USD.SOFR".parse()?,
        calendar: "US.SETTLEMENT".parse()?,
        accrual_start: Date::EPOCH,
        accrual_end: Date::EPOCH.add_days(365)?,
        day_count: DayCount::Act365F,
        kind: StirFutureKind::Rfr(fixing),
        convexity_adjustment: 0.0,
        quote_key: key()?,
    };
    let curve = tenorquant_rates::forecast_curve(&market, &"USD.SOFR".parse()?)?;
    let forward = curve.value(Date::EPOCH)? / curve.value(Date::EPOCH.add_days(365)?)? - 1.0;
    close(
        future.price(&market, &context)?.value(),
        100.0 - forward * 100.0,
        1e-12,
    );
    Ok(())
}

#[test]
fn basis_spread_uses_spread_annuity() -> Result<()> {
    let market = market()?;
    let context = context()?;
    let first = ois(Tenor::Years(1), 0.04)?.floating;
    let second = ois(Tenor::Years(1), 0.05)?.floating;
    let swap = BasisSwap {
        first: first.clone(),
        second: second.clone(),
        spread_on_first: true,
        spread: 0.001,
        quote_key: key()?,
    };
    let expected = (second.pv(&market, &context)? - first.pv(&market, &context)?)
        / first.annuity(&market, &context)?;
    close(
        swap.par_spread(&market, &context)?.value(),
        expected.value(),
        1e-12,
    );
    close(
        swap.price(&market, &context)?.pv().value(),
        (first.pv(&market, &context)? - second.pv(&market, &context)?).value(),
        1e-12,
    );
    Ok(())
}

#[test]
fn zero_coupon_swap_compounds_fixed_bullet() -> Result<()> {
    let market = market()?;
    let context = context()?;
    let swap = ZeroCouponSwap {
        start: Date::EPOCH,
        end: Date::EPOCH.add_days(365)?,
        payment: Date::EPOCH.add_days(365)?,
        notional: 1_000_000.0,
        fixed_rate: 0.04,
        day_count: DayCount::Act365F,
        currency: Currency::new("USD")?,
        quote_key: key()?,
    };
    let curve = tenorquant_rates::forecast_curve(&market, &"USD.SOFR".parse()?)?;
    let expected = 1_000_000.0
        * (1.04 - curve.value(Date::EPOCH)? / curve.value(Date::EPOCH.add_days(365)?)?)
        * curve.value(Date::EPOCH.add_days(365)?)?;
    close(swap.price(&market, &context)?.pv().value(), expected, 1e-12);
    close(
        swap.par_rate(&market, &context)?.value(),
        curve.value(Date::EPOCH)? / curve.value(Date::EPOCH.add_days(365)?)? - 1.0,
        1e-12,
    );
    Ok(())
}

#[test]
fn packages_use_explicit_weights() -> Result<()> {
    let market = market()?;
    let context = context()?;
    let package = InstrumentPackage::new(vec![
        (1.0, ois(Tenor::Years(1), 0.04)?),
        (-0.5, ois(Tenor::Years(1), 0.05)?),
    ]);
    let first = ois(Tenor::Years(1), 0.04)?;
    let second = ois(Tenor::Years(1), 0.05)?;
    let expected = first.price(&market, &context)?.pv().value()
        - 0.5 * second.price(&market, &context)?.pv().value();
    close(
        package.price(&market, &context)?.pv().value(),
        expected,
        1e-12,
    );
    close(
        package.par_rate(&market, &context)?.value(),
        first.par_rate(&market, &context)?.value()
            - 0.5 * second.par_rate(&market, &context)?.value(),
        1e-12,
    );
    Ok(())
}

#[test]
fn notional_schedule_changes_the_expected_period_amount() -> Result<()> {
    let product = ois(Tenor::Years(2), 0.04)?.with_notional_schedule(vec![
        (Date::EPOCH, 1_000_000.0),
        (Date::EPOCH.add_days(365)?, 500_000.0),
    ])?;
    assert_eq!(product.fixed.notional_on(Date::EPOCH), 1_000_000.0);
    assert_eq!(
        product.fixed.notional_on(Date::EPOCH.add_days(365)?),
        500_000.0
    );
    Ok(())
}

#[test]
fn clearing_profile_overrides_only_the_ois_payment_lag() -> Result<()> {
    let context = context()?;
    let convention = context
        .reference_data
        .get::<InstrumentConventionCatalogue>(&"USD.SOFR.OIS".parse()?)?;
    let trade = OisTrade {
        date: Date::EPOCH,
        tenor: Tenor::Years(1),
        fixed_rate: 0.04,
        notional: 1_000_000.0,
        currency: Currency::new("USD")?,
        pay_fixed: true,
    };
    let default = Ois::from_convention(&convention, trade.clone(), &context.reference_data)?;
    let profile = tenorquant_rates::ClearingProfile {
        id: "TEST.CLEARING".parse()?,
        venue: Some("Test Venue".into()),
        spot_lag: Some(1),
        payment_lag: 0,
        status: tenorquant_data::ConventionVerification::Verified,
        provenance: tenorquant_data::Provenance {
            source: "synthetic clearing-profile test".into(),
            verified: Date::EPOCH,
            notes: None,
        },
    };
    let custom = Ois::from_convention_with_profile(
        &convention,
        trade.clone(),
        &context.reference_data,
        &profile,
    )?;
    assert_eq!(default.fixed.schedule.payment_lag, 2);
    assert_eq!(custom.fixed.schedule.payment_lag, 0);
    assert_eq!(custom.floating.schedule.payment_lag, 0);
    assert_eq!(custom.floating.fixing.payment_delay_days, 0);
    assert_eq!(
        custom.fixed.schedule.effective_date,
        Date::from_ymd(1970, 1, 2)?
    );
    assert_eq!(default.floating.schedule.payment_lag, 2);
    assert_eq!(default.floating.fixing.payment_delay_days, 2);
    let invalid = tenorquant_rates::ClearingProfile {
        payment_lag: -1,
        ..profile.clone()
    };
    assert!(
        Ois::from_convention_with_profile(
            &convention,
            trade.clone(),
            &context.reference_data,
            &invalid
        )
        .is_err()
    );
    let invalid_spot = tenorquant_rates::ClearingProfile {
        spot_lag: Some(-1),
        ..profile
    };
    assert!(
        Ois::from_convention_with_profile(
            &convention,
            trade,
            &context.reference_data,
            &invalid_spot
        )
        .is_err()
    );
    Ok(())
}
