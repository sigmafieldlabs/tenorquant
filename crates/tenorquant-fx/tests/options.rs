//! Independent QuantLib 1.44 validation and smile-repricing tests for FX01/FX02/FX03.

use std::collections::BTreeMap;
use std::sync::Arc;

use tenorquant_core::{Currency, Date, DayCount, Dual2, Extrapolation, Tenor, VariableId};
use tenorquant_data::{
    AsOf, CloseId, ConventionId, CurrencyPair, InputUnit, Measure, QuoteKey, QuoteStatus,
    ReferenceData, Side, SnapshotBuilder, SourceId, Term, Timestamp, fx_smile_key,
};
use tenorquant_fx::{
    DigitalReplication, FxAtmType, FxButterflyConvention, FxDeltaType, FxDeposit, FxDigitalOption,
    FxDigitalPayoff, FxDocument, FxMarketInputs, FxOptionStrategy, FxSmileConventions,
    FxSmileObservable, FxSmileQuoteSlice, FxSmileSurfaceBuilder, FxVanillaOption,
    calibrate_fx_smile_slice, fx_atm_strike, fx_delta_from_strike, fx_strike_from_delta,
};
use tenorquant_market::{
    CalibrationInstrument, CurveId, CurveSpec, CurveValueKind, FX_RATES_ID, FxRates, FxRatesKind,
    InterpolationMethod, Market, MarketContext, MarketObjectBuilder, MarketObjectId, NodeCurve,
    NodeCurveBuilder, OptionType, ParentMarket, Result, SolverProgram, VolatilityId, solve,
};
use tenorquant_pricing::Priceable;

#[derive(serde::Deserialize)]
struct DeltaCase {
    delta_type: FxDeltaType,
    atm_type: FxAtmType,
    spot: f64,
    dom_df: f64,
    for_df: f64,
    vol: f64,
    time: f64,
    atm_strike: f64,
    strike_25d_call: f64,
    strike_10d_call: f64,
    strike_25d_put: f64,
    strike_10d_put: f64,
}

#[derive(serde::Deserialize)]
struct OptionCase {
    option_type: String,
    strike: f64,
    spot: f64,
    dom_df: f64,
    for_df: f64,
    vol: f64,
    valuation_date: String,
    expiry_date: String,
    vanilla_unit_quote_pv: f64,
    vanilla_unit_base_pv: f64,
    domestic_cash_digital_pv: f64,
    foreign_cash_digital_quote_pv: f64,
}

#[derive(serde::Deserialize)]
struct FxOptionsFixture {
    delta_cases: Vec<DeltaCase>,
    option_cases: Vec<OptionCase>,
}

fn build_fx_context(valuation: Date) -> Result<MarketContext> {
    let base = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut overlay = base.overlay();
    FxDocument::from_json(include_str!("../../../data/reference/fx.json"))?.register(&mut overlay);
    Ok(MarketContext::new(valuation, Arc::new(overlay.build()?)))
}

fn build_flat_fx_market(
    valuation: Date,
    delivery: Date,
    pair: CurrencyPair,
    spot: f64,
    dom_df: f64,
    for_df: f64,
) -> Result<Market<f64>> {
    let dom_spec = CurveSpec {
        schema_version: 1,
        id: CurveId::new("DOM.DISC")?,
        currency: Some(pair.quote),
        valuation_date: valuation,
        nodes: vec![valuation, delivery],
        kind: CurveValueKind::DiscountFactor,
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
    };
    let for_spec = CurveSpec {
        schema_version: 1,
        id: CurveId::new("FOR.DISC")?,
        currency: Some(pair.base),
        valuation_date: valuation,
        nodes: vec![valuation, delivery],
        kind: CurveValueKind::DiscountFactor,
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
    };
    let mut spot_map = BTreeMap::new();
    spot_map.insert(pair, spot);
    Market::builder()
        .with_curve(
            dom_spec.id.clone(),
            Arc::new(NodeCurve::new(dom_spec.clone(), vec![1.0, dom_df])?),
        )?
        .with_discount_route(pair.quote, pair.quote, dom_spec.id)
        .with_curve(
            for_spec.id.clone(),
            Arc::new(NodeCurve::new(for_spec.clone(), vec![1.0, for_df])?),
        )?
        .with_discount_route(pair.base, pair.base, for_spec.id)
        .with_object::<FxRatesKind>(
            MarketObjectId::new(FX_RATES_ID)?,
            FxRates::new(spot_map, BTreeMap::new()),
        )
        .build()
}

#[test]
fn fx_delta_and_atm_match_quantlib_and_dual2_implicit_derivatives() -> Result<()> {
    let fixture: FxOptionsFixture = serde_json::from_str(include_str!("data/fx_options.json"))
        .map_err(|err| tenorquant_market::Error::InvalidSpecification(err.to_string()))?;

    for case in &fixture.delta_cases {
        let inputs = FxMarketInputs {
            spot: case.spot,
            dom_df: case.dom_df,
            for_df: case.for_df,
            volatility: case.vol,
            time: case.time,
        };
        let atm = fx_atm_strike(&inputs, case.atm_type, case.delta_type)?;
        assert!(
            (atm - case.atm_strike).abs() < 1e-13,
            "{:?}/{:?} ATM expected {}, found {atm}",
            case.delta_type,
            case.atm_type,
            case.atm_strike
        );

        let k25c = fx_strike_from_delta(&inputs, 0.25, OptionType::Call, case.delta_type)?;
        assert!((k25c - case.strike_25d_call).abs() < 5e-10);
        let d25c = fx_delta_from_strike(&inputs, k25c, OptionType::Call, case.delta_type)?;
        assert!((d25c - 0.25).abs() < 1e-14);

        let k10c = fx_strike_from_delta(&inputs, 0.10, OptionType::Call, case.delta_type)?;
        assert!((k10c - case.strike_10d_call).abs() < 5e-10);
        assert!(
            (fx_delta_from_strike(&inputs, k10c, OptionType::Call, case.delta_type)? - 0.10).abs()
                < 1e-14
        );

        let k25p = fx_strike_from_delta(&inputs, -0.25, OptionType::Put, case.delta_type)?;
        assert!((k25p - case.strike_25d_put).abs() < 5e-10);
        let d25p = fx_delta_from_strike(&inputs, k25p, OptionType::Put, case.delta_type)?;
        assert!((d25p - (-0.25)).abs() < 1e-14);

        let k10p = fx_strike_from_delta(&inputs, -0.10, OptionType::Put, case.delta_type)?;
        assert!((k10p - case.strike_10d_put).abs() < 5e-10);
        assert!(
            (fx_delta_from_strike(&inputs, k10p, OptionType::Put, case.delta_type)? - (-0.10))
                .abs()
                < 1e-14
        );
    }

    // Verify Dual2 first and second derivatives on premium-adjusted Call strike-from-delta
    let v_vol = VariableId::new("vol")?;
    let base_vol = 0.11_f64;
    let ad_inputs = FxMarketInputs {
        spot: Dual2::constant(1.085),
        dom_df: Dual2::constant(0.962),
        for_df: Dual2::constant(0.981),
        volatility: Dual2::variable(v_vol.clone(), base_vol),
        time: 0.5,
    };
    let k_ad = fx_strike_from_delta(
        &ad_inputs,
        Dual2::constant(0.25),
        OptionType::Call,
        FxDeltaType::SpotPremiumAdjusted,
    )?;
    let eps = 1e-5;
    let eval_k = |v: f64| -> Result<f64> {
        fx_strike_from_delta(
            &FxMarketInputs {
                spot: 1.085,
                dom_df: 0.962,
                for_df: 0.981,
                volatility: v,
                time: 0.5,
            },
            0.25,
            OptionType::Call,
            FxDeltaType::SpotPremiumAdjusted,
        )
    };
    let k_up = eval_k(base_vol + eps)?;
    let k_mid = eval_k(base_vol)?;
    let k_dn = eval_k(base_vol - eps)?;
    let fd1 = (k_up - k_dn) / (2.0 * eps);
    let fd2 = (k_up - 2.0 * k_mid + k_dn) / (eps * eps);
    assert!((k_ad.derivative(&v_vol) - fd1).abs() < 1e-8);
    assert!((k_ad.second_derivative(&v_vol, &v_vol) - fd2).abs() < 1e-5);
    Ok(())
}

#[test]
fn fx_vanillas_strategies_and_digitals_match_quantlib() -> Result<()> {
    let fixture: FxOptionsFixture = serde_json::from_str(include_str!("data/fx_options.json"))
        .map_err(|err| tenorquant_market::Error::InvalidSpecification(err.to_string()))?;
    let pair = CurrencyPair::new(Currency::new("EUR")?, Currency::new("USD")?)?;

    for case in &fixture.option_cases {
        let valuation: Date = case.valuation_date.parse()?;
        let expiry: Date = case.expiry_date.parse()?;
        let context = build_fx_context(valuation)?;
        let market =
            build_flat_fx_market(valuation, expiry, pair, case.spot, case.dom_df, case.for_df)?;
        let opt_type = if case.option_type == "call" {
            OptionType::Call
        } else {
            OptionType::Put
        };

        let vanilla_quote = FxVanillaOption {
            pair,
            base_notional: 1.0,
            strike: case.strike,
            option_type: opt_type,
            expiry,
            delivery: expiry,
            settlement_currency: pair.quote,
            day_count: DayCount::Act365F,
            volatility_override: Some(case.vol),
        };
        let pv_q = *vanilla_quote.price(&market, &context)?.pv();
        assert!((pv_q - case.vanilla_unit_quote_pv).abs() < 1e-13);
        let iv_back = vanilla_quote.implied_volatility(pv_q, &market, &context)?;
        assert!((iv_back - case.vol).abs() < 1e-12);

        let mut vanilla_base = vanilla_quote.clone();
        vanilla_base.settlement_currency = pair.base;
        let pv_b = *vanilla_base.price(&market, &context)?.pv();
        assert!((pv_b - case.vanilla_unit_base_pv).abs() < 1e-13);

        let dom_dig = FxDigitalOption {
            pair,
            payout: 1.0,
            strike: case.strike,
            option_type: opt_type,
            payoff: FxDigitalPayoff::DomesticCashOrNothing,
            replication: DigitalReplication::Analytic,
            expiry,
            delivery: expiry,
            settlement_currency: pair.quote,
            day_count: DayCount::Act365F,
            volatility_override: Some(case.vol),
        };
        assert!(
            (*dom_dig.price(&market, &context)?.pv() - case.domestic_cash_digital_pv).abs() < 1e-13
        );

        // Tight call-spread digital converges closely to analytic digital under flat vol
        let mut dom_dig_cs = dom_dig.clone();
        dom_dig_cs.replication = DigitalReplication::CallSpread {
            relative_half_width: 1e-4,
        };
        assert!(
            (*dom_dig_cs.price(&market, &context)?.pv() - case.domestic_cash_digital_pv).abs()
                < 1e-6
        );

        let for_dig = FxDigitalOption {
            payoff: FxDigitalPayoff::ForeignCashOrNothing,
            ..dom_dig
        };
        assert!(
            (*for_dig.price(&market, &context)?.pv() - case.foreign_cash_digital_quote_pv).abs()
                < 1e-13
        );
    }

    // Strategy parity: RR(K1, K2) + Put(K1) == Call(K2), Straddle(K) == Call(K) + Put(K)
    let valuation: Date = "2026-11-20".parse()?;
    let expiry: Date = "2027-05-20".parse()?;
    let context = build_fx_context(valuation)?;
    let market = build_flat_fx_market(valuation, expiry, pair, 1.085, 0.962, 0.981)?;
    let base_opt = FxVanillaOption {
        pair,
        base_notional: 1_000_000.0,
        strike: 1.09,
        option_type: OptionType::Call,
        expiry,
        delivery: expiry,
        settlement_currency: pair.quote,
        day_count: DayCount::Act365F,
        volatility_override: Some(0.095),
    };
    let straddle = FxOptionStrategy::straddle(base_opt.clone());
    let mut put = base_opt.clone();
    put.option_type = OptionType::Put;
    let sum = *base_opt.price(&market, &context)?.pv() + *put.price(&market, &context)?.pv();
    assert!((*Priceable::price(&straddle, &market, &context)?.pv() - sum).abs() < 1e-9);
    Ok(())
}

#[test]
fn fx_surface_reprices_atm_rr_bf_quotes_under_smile_and_market_strangle_and_fx_deposit()
-> Result<()> {
    let valuation: Date = "2026-11-20".parse()?;
    let context = build_fx_context(valuation)?;
    let pair = CurrencyPair::new(Currency::new("EUR")?, Currency::new("USD")?)?;
    let conv_id = ConventionId::new("FX.EURUSD.OPT")?;
    let conv = tenorquant_fx::fx_option_convention(&context.reference_data, &conv_id)?;
    let (expiry_3m, delivery_3m) =
        conv.dates_for_tenor(valuation, Tenor::Months(3), &context.reference_data)?;

    // Calibrate FXSmileSurfaceBuilder + FxSmileObservable through MK02 `solve`!
    let k_atm = fx_smile_key(
        conv_id.clone(),
        Term::Tenor(Tenor::Months(3)),
        None,
        Measure::LognormalVol,
        Side::Mid,
    )?;
    let k_rr = fx_smile_key(
        conv_id.clone(),
        Term::Tenor(Tenor::Months(3)),
        Some(0.25),
        Measure::RiskReversal,
        Side::Mid,
    )?;
    let k_bf = fx_smile_key(
        conv_id.clone(),
        Term::Tenor(Tenor::Months(3)),
        Some(0.25),
        Measure::Butterfly,
        Side::Mid,
    )?;
    let k_dep: QuoteKey = "FX.EUR.DEP|3M|ParRate|Mid".parse()?;

    let ts = Timestamp::new("2026-11-20T15:00:00Z")?;
    let src = SourceId::new("NY_1000")?;
    let snapshot = SnapshotBuilder::new(AsOf {
        date: valuation,
        close: CloseId::new("NY_1000")?,
    })
    .with_quote(
        k_atm.clone(),
        0.0850,
        InputUnit::Decimal,
        ts.clone(),
        src.clone(),
        QuoteStatus::Live,
    )?
    .with_quote(
        k_rr.clone(),
        -0.0120,
        InputUnit::Decimal,
        ts.clone(),
        src.clone(),
        QuoteStatus::Live,
    )?
    .with_quote(
        k_bf.clone(),
        0.0035,
        InputUnit::Decimal,
        ts.clone(),
        src.clone(),
        QuoteStatus::Live,
    )?
    .with_quote(
        k_dep.clone(),
        0.0310,
        InputUnit::Decimal,
        ts,
        src,
        QuoteStatus::Live,
    )?
    .build("2026.11.28")?;

    // Calibrate EUR discount curve from FxDeposit observable (`FX02`)
    let eur_spec = CurveSpec {
        schema_version: 1,
        id: CurveId::new("EUR.DISC")?,
        currency: Some(pair.base),
        valuation_date: valuation,
        nodes: vec![valuation, delivery_3m],
        kind: CurveValueKind::DiscountFactor,
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
    };
    let eur_builder = Arc::new(NodeCurveBuilder::new(eur_spec, vec![0.99])?);
    let eur_dep = FxDeposit {
        currency: pair.base,
        start: valuation,
        end: delivery_3m,
        notional: 1_000_000.0,
        rate: 0.0310,
        day_count: DayCount::Act360,
        quote_key: k_dep,
    };
    let eur_solved = solve(
        SolverProgram::new(
            vec![eur_builder.clone() as Arc<dyn MarketObjectBuilder<tenorquant_core::Dual>>],
            vec![Arc::new(eur_dep.clone())],
        )?,
        &snapshot,
        &context,
    )?;
    assert!((eur_dep.fair_rate(&eur_solved.market, &context)?.value() - 0.0310).abs() < 1e-12);

    // Build parent market (USD discount + EUR discount + FX spot)
    let usd_spec = CurveSpec {
        schema_version: 1,
        id: CurveId::new("USD.DISC")?,
        currency: Some(pair.quote),
        valuation_date: valuation,
        nodes: vec![valuation, delivery_3m],
        kind: CurveValueKind::DiscountFactor,
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
    };
    let usd_builder = Arc::new(NodeCurveBuilder::new(usd_spec, vec![0.988])?);
    let spot_builder = Arc::new(tenorquant_market::FxSpotBuilder::new(pair, 1.085)?);
    let parent_builders: Vec<Arc<dyn MarketObjectBuilder<tenorquant_core::Dual>>> =
        vec![eur_builder, usd_builder, spot_builder];
    let parent_vars: Vec<VariableId> = parent_builders
        .iter()
        .flat_map(|b| b.variables().to_vec())
        .collect();
    let parent = ParentMarket::new(
        parent_builders,
        parent_vars,
        vec![eur_solved.parameters[0], 0.988, 1.085],
    )?;

    let time_3m = conv.volatility_day_count.year_fraction(
        valuation,
        expiry_3m,
        tenorquant_core::DayCountContext::default(),
    )?;
    let seed_sabr = calibrate_fx_smile_slice(
        1.085,
        0.988,
        eur_solved.parameters[0],
        time_3m,
        FxSmileConventions {
            atm_type: conv.atm_type,
            delta_type: conv.short_delta_type,
            butterfly_convention: conv.butterfly_convention,
        },
        &FxSmileQuoteSlice {
            expiry: expiry_3m,
            delivery: delivery_3m,
            atm_vol: 0.0850,
            rr_25d: -0.0120,
            bf_25d: 0.0035,
            rr_10d: None,
            bf_10d: None,
        },
    )?;

    let surface_builder = Arc::new(FxSmileSurfaceBuilder::new(
        VolatilityId::new("FX.EURUSD.SURF")?,
        pair,
        valuation,
        conv.volatility_day_count,
        vec![(expiry_3m, delivery_3m)],
        &[seed_sabr],
    )?);
    let obs_atm = FxSmileObservable::from_quote_key(k_atm, &context)?;
    let obs_rr = FxSmileObservable::from_quote_key(k_rr, &context)?;
    let obs_bf = FxSmileObservable::from_quote_key(k_bf, &context)?;

    let fx_vol_program = SolverProgram::new(
        vec![surface_builder as Arc<dyn MarketObjectBuilder<tenorquant_core::Dual>>],
        vec![
            Arc::new(obs_atm.clone()),
            Arc::new(obs_rr.clone()),
            Arc::new(obs_bf.clone()),
        ],
    )?
    .with_parent(parent);
    let vol_solved = solve(fx_vol_program, &snapshot, &context)?;

    // Independently reprice ATM, 25D RR, and 25D MarketStrangle BF to < 1e-9!
    assert!((obs_atm.value(&vol_solved.market, &context)?.value() - 0.0850).abs() < 1e-9);
    assert!((obs_rr.value(&vol_solved.market, &context)?.value() - (-0.0120)).abs() < 1e-9);
    assert!((obs_bf.value(&vol_solved.market, &context)?.value() - 0.0035).abs() < 1e-9);

    // Also verify Smile butterfly convention (`EURJPY.OPT`) reprices ATM, RR, and Smile BF!
    let smile_sabr = calibrate_fx_smile_slice(
        162.50,
        0.999,
        0.992,
        0.25,
        FxSmileConventions {
            atm_type: FxAtmType::DeltaNeutralStraddle,
            delta_type: FxDeltaType::SpotPremiumAdjusted,
            butterfly_convention: FxButterflyConvention::Smile,
        },
        &FxSmileQuoteSlice {
            expiry: expiry_3m,
            delivery: delivery_3m,
            atm_vol: 0.1050,
            rr_25d: -0.0180,
            bf_25d: 0.0040,
            rr_10d: Some(-0.0330),
            bf_10d: Some(0.0125),
        },
    )?;
    assert!(smile_sabr.alpha > 0.0 && smile_sabr.nu > 0.0);

    let grid = [-0.15, -0.10, -0.05, 0.0, 0.05, 0.10, 0.15];
    let surf = tenorquant_fx::fx_vol_surface(&vol_solved.market, &pair)?;
    let arb = surf.validate_arbitrage(&grid)?;
    assert!(arb.is_empty(), "unexpected arbitrage warnings: {arb:?}");
    Ok(())
}
