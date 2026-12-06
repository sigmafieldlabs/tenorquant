//! Verification tests for RT09 initial rates strategy (switches, butterflies, turns, swap spreads).

use std::sync::Arc;

use tenorquant_core::{
    BusinessDayConvention, Currency, Date, DayCount, Extrapolation, Frequency, GenerationDirection,
    RollConvention, ScheduleSpec, StubConvention, Tenor,
};
use tenorquant_data::{InstrumentKey, Measure, QuoteKey, ReferenceData, Side, template_key};
use tenorquant_market::{
    CurveId, CurveSpec, CurveValueKind, InterpolationMethod, MarketBuilder, MarketContext,
    MarketObjectBuilder,
};
use tenorquant_rates::{
    ButterflyWeighting, CurveButterflySpec, CurveSwitchSpec, FixedRateBond,
    InstrumentConventionCatalogue, RateCurveBuilder, RateCurveSpec, RatesDocument, RatesRollRule,
    RatesStrategyEvalSpec, StirFuture, StirFutureKind, SwitchWeighting, Turn,
    build_curve_butterfly, build_curve_switch, evaluate_rates_strategy, evaluate_stir_ois_basis,
    evaluate_swap_spread,
};

fn build_rates_market(
    turns: Vec<Turn>,
) -> tenorquant_market::Result<(
    Arc<ReferenceData>,
    MarketContext,
    tenorquant_market::Market<f64>,
)> {
    let base_ref = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut builder = base_ref.overlay();
    RatesDocument::from_json(include_str!("../../../data/reference/rates.json"))
        .map_err(|e| tenorquant_market::Error::InvalidSpecification(e.to_string()))?
        .register(&mut builder);
    let reference = Arc::new(builder.build()?);
    let valuation = Date::from_ymd(2026, 11, 20)?;
    let context = MarketContext::new(valuation, Arc::clone(&reference));
    let usd = Currency::new("USD")?;

    let nodes = vec![
        valuation,
        Date::from_ymd(2027, 11, 20)?,
        Date::from_ymd(2028, 11, 20)?,
        Date::from_ymd(2031, 11, 20)?,
        Date::from_ymd(2036, 11, 20)?,
    ];
    let zero_rates = [0.0320, 0.0350, 0.0400, 0.0440];
    let mut dfs = Vec::new();
    for (node, &zr) in nodes.iter().skip(1).zip(&zero_rates) {
        let yrs = valuation.days_until(*node) as f64 / 365.0;
        dfs.push((-zr * yrs).exp());
    }
    let mut spec = RateCurveSpec::new(
        CurveSpec {
            schema_version: 1,
            id: CurveId::new("USD.SOFR")?,
            currency: Some(usd),
            valuation_date: valuation,
            nodes,
            interpolation: InterpolationMethod::LogLinear,
            extrapolation: Extrapolation::FlatForward,
            day_count: DayCount::Act365F,
            kind: CurveValueKind::DiscountFactor,
        },
        "USD.SOFR".parse()?,
    );
    spec.turns = turns;

    let mut mb = MarketBuilder::<f64>::new();
    RateCurveBuilder::new(spec, dfs.clone())?.build(&dfs, &mut mb, &context)?;
    Ok((reference, context, mb.build()?))
}

#[test]
fn switches_butterflies_swap_spreads_stir_basis_and_turn_preserving_roll()
-> tenorquant_market::Result<()> {
    let yearend_turn = Turn {
        date: Date::from_ymd(2026, 12, 31)?,
        forward_bump: 0.0150,
    };
    let q1_turn = Turn {
        date: Date::from_ymd(2027, 3, 31)?,
        forward_bump: 0.0080,
    };
    let (reference, context, market) =
        build_rates_market(vec![yearend_turn.clone(), q1_turn.clone()])?;
    let sofr = reference
        .get::<InstrumentConventionCatalogue>(&"USD.SOFR.OIS".parse()?)
        .map_err(tenorquant_market::Error::from)?;
    let usd = Currency::new("USD")?;

    // 1. 2s10s DV01-neutral steepener switch: initial PV == 0 and net parallel DV01 == 0
    let sw = build_curve_switch(
        &sofr,
        &CurveSwitchSpec {
            short_tenor: Tenor::Years(2),
            long_tenor: Tenor::Years(10),
            target_long_dv01: 10_000.0,
            steepener: true,
            weighting: SwitchWeighting::Dv01Neutral,
        },
        &market,
        &context,
    )?;
    assert!(*sw.package.price(&market, &context)?.pv() < 1e-8);
    assert!(sw.net_parallel_dv01.abs() < 1e-8);
    assert!(sw.spread_bp > 50.0);

    // 2. 2s5s10s butterfly: FiftyFiftyDv01, DurationSlopeNeutral, and PcaLevelSlopeNeutral
    let fly_5050 = build_curve_butterfly(
        &sofr,
        &CurveButterflySpec {
            tenors: [Tenor::Years(2), Tenor::Years(5), Tenor::Years(10)],
            target_belly_dv01: 10_000.0,
            receive_belly: true,
            weighting: ButterflyWeighting::FiftyFiftyDv01,
        },
        &market,
        &context,
    )?;
    assert!(fly_5050.net_parallel_dv01.abs() < 1e-8);
    assert!((fly_5050.leg_dv01s[0] - fly_5050.leg_dv01s[2]).abs() < 1e-8);

    let fly_dur = build_curve_butterfly(
        &sofr,
        &CurveButterflySpec {
            tenors: [Tenor::Years(2), Tenor::Years(5), Tenor::Years(10)],
            target_belly_dv01: 10_000.0,
            receive_belly: true,
            weighting: ButterflyWeighting::DurationSlopeNeutral,
        },
        &market,
        &context,
    )?;
    assert!(fly_dur.net_parallel_dv01.abs() < 1e-8);
    // 5Y is closer to 2Y (3y gap) than 10Y (5y gap), so short wing gets larger DV01 magnitude (5/8 vs 3/8)
    assert!(fly_dur.leg_dv01s[0].abs() > fly_dur.leg_dv01s[2].abs());

    let pc1 = [0.55, 0.59, 0.59];
    let pc2 = [-0.72, 0.05, 0.69];
    let fly_pca = build_curve_butterfly(
        &sofr,
        &CurveButterflySpec {
            tenors: [Tenor::Years(2), Tenor::Years(5), Tenor::Years(10)],
            target_belly_dv01: 10_000.0,
            receive_belly: true,
            weighting: ButterflyWeighting::PcaLevelSlopeNeutral { pc1, pc2 },
        },
        &market,
        &context,
    )?;
    let res_pc1: f64 = fly_pca.leg_dv01s.iter().zip(pc1).map(|(d, v)| d * v).sum();
    let res_pc2: f64 = fly_pca.leg_dv01s.iter().zip(pc2).map(|(d, v)| d * v).sum();
    assert!(res_pc1.abs() < 1e-8);
    assert!(res_pc2.abs() < 1e-8);

    // 3. Swap-spread package (5Y Treasury vs 5Y SOFR OIS)
    let ust_5y = FixedRateBond {
        schedule: ScheduleSpec {
            effective_date: Date::from_ymd(2026, 11, 15)?,
            termination_date: Date::from_ymd(2031, 11, 15)?,
            frequency: Frequency::SemiAnnual,
            roll: RollConvention::EffectiveDay,
            business_day_convention: BusinessDayConvention::Following,
            accrual_calendar: "US.SETTLEMENT".parse()?,
            payment_calendar: "US.SETTLEMENT".parse()?,
            payment_lag: 0,
            fixing_offset: 0,
            generation: GenerationDirection::Backward,
            stub: StubConvention::Short,
        },
        notional: 10_000_000.0,
        coupon_rate: 0.0425,
        day_count: DayCount::ActActIcma,
        currency: usd,
        settlement: context.valuation,
        redemption: 1.0,
        quote_key: QuoteKey {
            instrument: InstrumentKey::Security("UST.5Y".parse()?),
            measure: Measure::Price,
            side: Side::Mid,
        },
    };
    let ss = evaluate_swap_spread(&ust_5y, 99.25, &sofr, Tenor::Years(5), &market, &context)?;
    assert!(ss.net_parallel_dv01.abs() < 1e-6);
    assert!(ss.matched_swap_notional > 8_000_000.0 && ss.matched_swap_notional < 12_000_000.0);

    // 4. STIR futures vs forward OIS basis
    let rfr_fixing = sofr
        .rfr_fixing
        .clone()
        .ok_or_else(|| tenorquant_market::Error::MissingData("SOFR RFR fixing".into()))?;
    let sr3 = StirFuture {
        index: sofr.index.clone(),
        calendar: sofr.accrual_calendar.clone(),
        accrual_start: Date::from_ymd(2027, 3, 17)?,
        accrual_end: Date::from_ymd(2027, 6, 16)?,
        day_count: DayCount::Act360,
        kind: StirFutureKind::Rfr(rfr_fixing.clone()),
        convexity_adjustment: 0.04,
        quote_key: template_key("CME.SR3", "6M", Measure::Price, Side::Mid)
            .map_err(tenorquant_market::Error::from)?,
    };
    let stir_basis = evaluate_stir_ois_basis(&sr3, &rfr_fixing, &market, &context)?;
    assert!((stir_basis.basis_bp - 4.0).abs() < 1e-8);

    // 5. Turn-preserving horizon strategy report across year-end (2026-11-20 -> 2027-02-20)
    let horizon = Date::from_ymd(2027, 2, 20)?;
    let strat_report = evaluate_rates_strategy(
        &fly_dur.package,
        &sofr,
        &RatesStrategyEvalSpec {
            horizon_date: horizon,
            roll_rule: RatesRollRule::SlidePreservingTurns {
                index: sofr.index.clone(),
                turns: vec![yearend_turn, q1_turn],
            },
            reference_dv01: 10_000.0,
            benchmark_hedge_tenors: vec![Tenor::Years(2), Tenor::Years(5), Tenor::Years(10)],
        },
        &market,
        &context,
    )?;
    assert!(
        (strat_report.carry + strat_report.roll_down - strat_report.total_expected_pnl).abs()
            < 1e-9
    );
    assert_eq!(strat_report.benchmark_hedge_notionals.len(), 3);
    Ok(())
}
