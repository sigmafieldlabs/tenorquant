//! QuantLib reference checks, SABR cube calibration, caplet stripping, CMS static replication,
//! listed futures options, Bartlett delta, and bucketed vega tests for `RT06`.

use std::sync::Arc;

use tenorquant_core::{
    BusinessDayConvention, Calendar, CalendarId, Currency, Date, DayCount, DayCountContext, Dual,
    Dual2, Extrapolation, Frequency, GenerationDirection, Real, RollConvention, ScheduleSpec,
    StubConvention, Tenor, VariableId,
};
use tenorquant_data::{
    AsOf, CalendarEntry, IndexId, InstrumentKey, Measure, Provenance, QuoteKey, QuoteStatus,
    ReferenceData, Side, SnapshotBuilder, SourceId, Strike, StrikeKind, Template, Term, Timestamp,
};
use tenorquant_market::{
    CurveId, CurveSpec, CurveValueKind, Error, InterpolationMethod, MarketBuilder, MarketContext,
    MarketObjectBuilder, MarketObjectId, OptionType, Result, SabrCalibrationOptions,
    SabrParameters, SolverAlgorithm, SolverOptions, SolverProgram, VOLATILITY_CUBE_ID,
    VolatilityCube, VolatilityCubeKind, VolatilityId, VolatilityModel, VolatilitySurface,
    bachelier_implied_volatility, bachelier_price, sabr_normal_volatility,
    shifted_black_implied_volatility, shifted_black_price, shifted_sabr_volatility, solve,
};
use tenorquant_rates::{
    BondFuture, BondFutureOption, CAPLET_SURFACES_ID, CapFloor, CapFloorKind, CapletObservation,
    CapletSurface, CapletSurfaceStore, CapletSurfaceStoreKind, CmsCapFloor, CmsCoupon,
    CmsFundingLeg, CmsLeg, CmsLegSpec, CmsPayoffKind, CmsReplicationConfig, CmsSwap,
    CompoundingMethod, FixedLeg, FixedRateBond, FuturesExerciseStyle, FuturesMarginStyle,
    InstrumentConventionCatalogue, Ois, RateCurveBuilder, RateCurveSpec, RatesDocument,
    RfrFixingMethod, RfrLeg, SWAPTION_CUBES_ID, SabrSwaptionSliceInput, SpreadHandling, StirFuture,
    StirFutureKind, StirFutureOption, Swaption, SwaptionBucketVega, SwaptionCube,
    SwaptionCubeStore, SwaptionCubeStoreKind, SwaptionSabrCubeBuilder, SwaptionSabrCubeSpec,
    SwaptionSettlement, SwaptionStrategy, SwaptionStrike, SwaptionTrade, TermCapQuote,
    calibrate_sabr_swaption_cube, sabr_parameter_risk, strip_caplet_volatilities,
    strip_smooth_caplet_volatilities, swaption_bucket_vega,
};

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "actual {actual:.12}, expected {expected:.12}, diff {:.3e} > tol {tolerance:.3e}",
        (actual - expected).abs()
    );
}

fn fixture() -> Result<serde_json::Value> {
    serde_json::from_str(include_str!("data/rates_options.json"))
        .map_err(|e| Error::InvalidSpecification(e.to_string()))
}

fn val_date() -> Result<Date> {
    "2026-11-20"
        .parse()
        .map_err(|e: tenorquant_core::Error| Error::InvalidSpecification(e.to_string()))
}

fn ql_null_context() -> Result<MarketContext> {
    let v = val_date()?;
    let base = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut overlay = base.overlay();
    RatesDocument::from_json(include_str!("../../../data/reference/rates.json"))
        .map_err(|e| Error::InvalidSpecification(e.to_string()))?
        .register(&mut overlay);
    let prov = Provenance {
        source: "QuantLib NullCalendar test fixture".into(),
        verified: v,
        notes: None,
    };
    overlay = overlay.with_calendar(CalendarEntry {
        calendar: Calendar::new("CAL.NULL".parse()?, [])?,
        provenance: prov,
    })?;
    let ref_data = overlay.build()?;
    Ok(MarketContext::new(v, Arc::new(ref_data)))
}

fn flat_market_builder<T: Real>(
    context: &MarketContext,
    rate: T,
    currency: Currency,
    indices: &[&str],
) -> Result<MarketBuilder<T>> {
    let v = context.valuation;
    let end = v.add_days(365 * 20)?;
    let years = DayCount::Act365F.year_fraction(v, end, DayCountContext::default())?;
    let df_end = (-rate * T::from_f64(years)).exp();
    let mut builder = MarketBuilder::<T>::new();
    for (pos, idx) in indices.iter().enumerate() {
        let spec = CurveSpec {
            schema_version: 1,
            id: CurveId::new(*idx)?,
            currency: if pos == 0 { Some(currency) } else { None },
            valuation_date: v,
            nodes: vec![v, end],
            interpolation: InterpolationMethod::LogLinear,
            extrapolation: Extrapolation::FlatForward,
            day_count: DayCount::Act365F,
            kind: CurveValueKind::DiscountFactor,
        };
        let r_builder = RateCurveBuilder::new(
            RateCurveSpec::new(spec, idx.parse()?),
            vec![1.0, df_end.value()],
        )?;
        r_builder.build(std::slice::from_ref(&df_end), &mut builder, context)?;
    }
    Ok(builder)
}

#[test]
fn quantlib_bachelier_shifted_black_and_sabr_reference_check() -> Result<()> {
    let data = fixture()?;

    if let Some(cases) = data.get("bachelier").and_then(serde_json::Value::as_array) {
        assert_eq!(cases.len(), 6);
        for c in cases {
            let opt = if c["option_type"].as_str() == Some("call") {
                OptionType::Call
            } else {
                OptionType::Put
            };
            let fwd = c["forward"].as_f64().unwrap_or(0.0);
            let strike = c["strike"].as_f64().unwrap_or(0.0);
            let df = c["discount_factor"].as_f64().unwrap_or(1.0);
            let vol = c["normal_vol"].as_f64().unwrap_or(0.0);
            let t = c["time"].as_f64().unwrap_or(1.0);
            let expected_px = c["price"].as_f64().unwrap_or(0.0);
            let px = bachelier_price(fwd, strike, df, vol, t, opt)?;
            close(px, expected_px, 1e-15);
            let imp = bachelier_implied_volatility(px, fwd, strike, df, t, opt)?;
            close(imp, vol, 1e-12);
        }
    }

    if let Some(cases) = data
        .get("shifted_black")
        .and_then(serde_json::Value::as_array)
    {
        assert_eq!(cases.len(), 4);
        for c in cases {
            let opt = if c["option_type"].as_str() == Some("call") {
                OptionType::Call
            } else {
                OptionType::Put
            };
            let fwd = c["forward"].as_f64().unwrap_or(0.0);
            let strike = c["strike"].as_f64().unwrap_or(0.0);
            let shift = c["shift"].as_f64().unwrap_or(0.0);
            let df = c["discount_factor"].as_f64().unwrap_or(1.0);
            let vol = c["volatility"].as_f64().unwrap_or(0.0);
            let t = c["time"].as_f64().unwrap_or(1.0);
            let expected_px = c["price"].as_f64().unwrap_or(0.0);
            let px = shifted_black_price(fwd, strike, shift, df, vol, t, opt)?;
            close(px, expected_px, 1e-15);
            let imp = shifted_black_implied_volatility(px, fwd, strike, shift, df, t, opt)?;
            close(imp, vol, 1e-12);
        }
    }

    if let Some(cases) = data
        .get("normal_sabr")
        .and_then(serde_json::Value::as_array)
    {
        assert_eq!(cases.len(), 10);
        for c in cases {
            let params = SabrParameters {
                alpha: c["alpha"].as_f64().unwrap_or(0.01),
                beta: c["beta"].as_f64().unwrap_or(0.0),
                rho: c["rho"].as_f64().unwrap_or(0.0),
                nu: c["nu"].as_f64().unwrap_or(0.1),
            };
            let fwd = c["forward"].as_f64().unwrap_or(0.0);
            let strike = c["strike"].as_f64().unwrap_or(0.0);
            let shift = c["shift"].as_f64().unwrap_or(0.0);
            let t = c["time"].as_f64().unwrap_or(1.0);
            let expected = c["normal_vol"].as_f64().unwrap_or(0.0);
            let actual = sabr_normal_volatility(params.clone(), fwd, strike, shift, t)?;
            close(actual, expected, 1e-15);
            if params.beta == 0.0 {
                // Verify shift invariance for exact normal backbone beta == 0.
                let unshifted = sabr_normal_volatility(params, fwd, strike, 0.0, t)?;
                close(unshifted, expected, 1e-15);
            }
        }
    }

    if let Some(cases) = data
        .get("shifted_sabr")
        .and_then(serde_json::Value::as_array)
    {
        assert_eq!(cases.len(), 4);
        for c in cases {
            let params = SabrParameters {
                alpha: c["alpha"].as_f64().unwrap_or(0.01),
                beta: c["beta"].as_f64().unwrap_or(0.5),
                rho: c["rho"].as_f64().unwrap_or(0.0),
                nu: c["nu"].as_f64().unwrap_or(0.1),
            };
            let actual = shifted_sabr_volatility(
                params,
                c["forward"].as_f64().unwrap_or(0.0),
                c["strike"].as_f64().unwrap_or(0.0),
                c["shift"].as_f64().unwrap_or(0.0),
                c["time"].as_f64().unwrap_or(1.0),
            )?;
            close(actual, c["volatility"].as_f64().unwrap_or(0.0), 1e-12);
        }
    }
    Ok(())
}

#[test]
fn quantlib_swaptions_physical_collateralized_and_par_yield_check() -> Result<()> {
    let data = fixture()?;
    let ctx = ql_null_context()?;
    let usd = Currency::new("USD")?;
    let conv_id: tenorquant_data::ConventionId = "USD.SOFR.OIS".parse()?;
    let cal_null: CalendarId = "CAL.NULL".parse()?;
    let exercise: Date = "2027-11-20".parse()?;
    let swap_end: Date = "2032-11-20".parse()?;
    let sched = ScheduleSpec {
        effective_date: exercise,
        termination_date: swap_end,
        frequency: Frequency::Annual,
        roll: RollConvention::EffectiveDay,
        business_day_convention: BusinessDayConvention::Unadjusted,
        accrual_calendar: cal_null.clone(),
        payment_calendar: cal_null.clone(),
        payment_lag: 0,
        fixing_offset: 0,
        generation: GenerationDirection::Backward,
        stub: StubConvention::Short,
    };

    let cases = data["swaptions"]
        .as_array()
        .ok_or_else(|| Error::InvalidSpecification("missing swaptions array".into()))?;
    assert_eq!(cases.len(), 12);

    for c in cases {
        let payer = c["direction"].as_str() == Some("payer");
        let vol = c["vol"].as_f64().unwrap_or(0.0);
        let strike = c["strike"].as_f64().unwrap_or(0.04);
        let notional = c["notional"].as_f64().unwrap_or(1_000_000.0);
        let model = if c["model"].as_str() == Some("normal") {
            VolatilityModel::Normal
        } else {
            VolatilityModel::Black76
        };
        let settlement = match c["settlement"].as_str().unwrap_or("") {
            "physical" => SwaptionSettlement::Physical,
            "collateralized_cash_price" => SwaptionSettlement::CollateralizedCashPrice {
                settlement_lag_days: 0,
            },
            _ => SwaptionSettlement::ParYieldCurve {
                settlement_lag_days: 0,
            },
        };

        let mut mkt_b = flat_market_builder(&ctx, 0.038, usd, &["USD.SOFR"])?;
        let cube = Arc::new(SwaptionCube::new_atm(
            ctx.valuation,
            model,
            DayCount::Act365F,
            vec![1.0, 5.0],
            vec![5.0],
            vec![vec![vol], vec![vol]],
        )?);
        let store_id = MarketObjectId::<SwaptionCubeStoreKind>::new(SWAPTION_CUBES_ID)?;
        let cid = conv_id.clone();
        mkt_b.update_object(store_id, SwaptionCubeStore::new, |s| s.insert(cid, cube));
        let market = mkt_b.build()?;

        let ois = Ois {
            fixed: FixedLeg {
                schedule: sched.clone(),
                notional,
                notional_schedule: None,
                fixed_rate: strike,
                day_count: DayCount::Act360,
                currency: usd,
            },
            floating: RfrLeg {
                schedule: sched.clone(),
                notional,
                notional_schedule: None,
                index: "USD.SOFR".parse()?,
                calendar: cal_null.clone(),
                spread: 0.0,
                day_count: DayCount::Act360,
                currency: usd,
                fixing: RfrFixingMethod {
                    method: CompoundingMethod::Compounding,
                    lookback_days: 0,
                    observation_shift: false,
                    lockout_days: 0,
                    payment_delay_days: 0,
                    spread_handling: SpreadHandling::None,
                    daily_rounding: None,
                    rate_rounding: None,
                },
            },
            pay_fixed: payer,
            quote_key: QuoteKey {
                instrument: InstrumentKey::Template(Template {
                    convention: conv_id.clone(),
                    term: Term::Tenor(Tenor::Years(5)),
                    strike: None,
                }),
                measure: Measure::NormalVol,
                side: Side::Mid,
            },
        };
        let swaption = Swaption {
            underlying: ois,
            exercise_date: exercise,
            swap_tenor_years: 5.0,
            convention: conv_id.clone(),
            strike: SwaptionStrike::Absolute(strike),
            settlement,
            long: true,
            quote_key: QuoteKey {
                instrument: InstrumentKey::Template(Template {
                    convention: conv_id.clone(),
                    term: Term::ExpiryTenor(
                        Box::new(Term::Tenor(Tenor::Years(1))),
                        Box::new(Term::Tenor(Tenor::Years(5))),
                    ),
                    strike: None,
                }),
                measure: Measure::NormalVol,
                side: Side::Mid,
            },
        };
        let val = swaption.valuation(&market, &ctx)?;
        close(
            val.forward_rate,
            c["fair_rate"].as_f64().unwrap_or(0.0),
            1e-12,
        );
        close(val.pv, c["npv"].as_f64().unwrap_or(0.0), 1e-7);

        // Implied volatility round-trip.
        let imp = swaption.implied_volatility(val.pv, model, DayCount::Act365F, &market, &ctx)?;
        close(imp, vol, 1e-11);

        // Strategy put-call parity: Long Payer - Short Receiver (i.e. RiskReversal at equal strike) == Forward Swap PV.
        if payer && matches!(settlement, SwaptionSettlement::Physical) {
            let rr = SwaptionStrategy::risk_reversal(&swaption, strike, strike, true)?;
            let rr_pv = *rr.price(&market, &ctx)?.pv();
            let swap_pv = *swaption.underlying.price(&market, &ctx)?.pv();
            close(rr_pv, swap_pv, 1e-9);
            let straddle = SwaptionStrategy::straddle(&swaption, true);
            assert!(*straddle.price(&market, &ctx)?.pv() > val.pv);
            let strangle =
                SwaptionStrategy::strangle(&swaption, strike - 0.005, strike + 0.005, true)?;
            assert!(*strangle.price(&market, &ctx)?.pv() > 0.0);
        }
    }
    Ok(())
}

#[test]
fn quantlib_caps_floors_stripping_and_rfr_in_arrears_check() -> Result<()> {
    let data = fixture()?;
    let ctx = ql_null_context()?;
    let usd = Currency::new("USD")?;
    let cal_null: CalendarId = "CAL.NULL".parse()?;
    let idx_3m: IndexId = "USD.SOFR.3M".parse()?;

    let mut mkt_b = flat_market_builder(&ctx, 0.038, usd, &["USD.SOFR", "USD.SOFR.3M"])?;
    let surf = Arc::new(CapletSurface::from_term_volatilities(
        ctx.valuation,
        VolatilityModel::Normal,
        DayCount::Act365F,
        vec![0.25, 10.0],
        vec![0.0080, 0.0080],
    )?);
    let store_id = MarketObjectId::<CapletSurfaceStoreKind>::new(CAPLET_SURFACES_ID)?;
    let idx_clone = idx_3m.clone();
    mkt_b.update_object(store_id, CapletSurfaceStore::new, |s| {
        s.insert(idx_clone, surf)
    });
    let market = mkt_b.build()?;

    let make_ib_cap = |years: i32, is_cap: bool, strike: f64| -> Result<CapFloor> {
        let end: Date = format!("{}-11-20", 2026 + years)
            .parse()
            .map_err(|e: tenorquant_core::Error| Error::InvalidSpecification(e.to_string()))?;
        Ok(CapFloor {
            schedule: ScheduleSpec {
                effective_date: ctx.valuation,
                termination_date: end,
                frequency: Frequency::Quarterly,
                roll: RollConvention::EffectiveDay,
                business_day_convention: BusinessDayConvention::Unadjusted,
                accrual_calendar: cal_null.clone(),
                payment_calendar: cal_null.clone(),
                payment_lag: 0,
                fixing_offset: 0,
                generation: GenerationDirection::Backward,
                stub: StubConvention::Short,
            },
            notional: 1_000_000.0,
            index: idx_3m.clone(),
            calendar: cal_null.clone(),
            day_count: DayCount::Act360,
            currency: usd,
            kind: if is_cap {
                CapFloorKind::Cap { strike }
            } else {
                CapFloorKind::Floor { strike }
            },
            observation: CapletObservation::InAdvance {
                skip_first_period: true,
            },
            long: true,
            quote_key: QuoteKey {
                instrument: InstrumentKey::Template(Template {
                    convention: "USD.SOFR.OIS".parse()?,
                    term: Term::Tenor(Tenor::Years(years)),
                    strike: Some(
                        Strike::new(StrikeKind::Absolute, strike)
                            .map_err(|e| Error::InvalidSpecification(e.to_string()))?,
                    ),
                }),
                measure: Measure::NormalVol,
                side: Side::Mid,
            },
        })
    };

    let cases = data["caps_floors"]
        .as_array()
        .ok_or_else(|| Error::InvalidSpecification("missing caps_floors".into()))?;
    assert_eq!(cases.len(), 6);
    for c in cases {
        let years = i32::try_from(c["tenor_years"].as_i64().unwrap_or(2)).unwrap_or(2);
        let is_cap = c["kind"].as_str() == Some("cap");
        let cf = make_ib_cap(years, is_cap, 0.039)?;
        let pv = *cf.price(&market, &ctx)?.pv();
        close(pv, c["npv"].as_f64().unwrap_or(0.0), 1e-7);
        let imp = cf.implied_volatility(
            pv,
            VolatilityModel::Normal,
            DayCount::Act365F,
            &market,
            &ctx,
        )?;
        close(imp, 0.0080, 1e-11);
    }

    // Sequential & smooth caplet stripping across upward-sloping term cap volatilities.
    let term_quotes = vec![
        TermCapQuote {
            instrument: make_ib_cap(1, true, 0.038)?,
            flat_volatility: 0.0070,
        },
        TermCapQuote {
            instrument: make_ib_cap(2, true, 0.038)?,
            flat_volatility: 0.0078,
        },
        TermCapQuote {
            instrument: make_ib_cap(3, true, 0.038)?,
            flat_volatility: 0.0084,
        },
        TermCapQuote {
            instrument: make_ib_cap(5, true, 0.038)?,
            flat_volatility: 0.0091,
        },
    ];
    let stripped = strip_caplet_volatilities(
        &term_quotes,
        VolatilityModel::Normal,
        DayCount::Act365F,
        &market,
        &ctx,
    )?;
    for q in &term_quotes {
        let repriced_pv: f64 = q
            .instrument
            .caplet_pvs_with_surface(&stripped, &market, &ctx)?
            .into_iter()
            .sum();
        let imp = q.instrument.implied_volatility(
            repriced_pv,
            VolatilityModel::Normal,
            DayCount::Act365F,
            &market,
            &ctx,
        )?;
        close(imp, q.flat_volatility, 1e-11);
    }
    let smoothed = strip_smooth_caplet_volatilities(
        &term_quotes,
        VolatilityModel::Normal,
        DayCount::Act365F,
        1e-2,
        &market,
        &ctx,
    )?;
    assert_eq!(smoothed.expiries().len(), 4);

    // Lyashenko & Mercurio (2019) RFR in-arrears caplet variance timing:
    // A single 1Y RFR caplet starting at valuation has T_eff = 0 + 1/3 * tau > 0, whereas an
    // in-advance caplet fixing on valuation has T_eff = 0 (intrinsic value only).
    let rfr_1y = CapFloor {
        schedule: ScheduleSpec {
            effective_date: ctx.valuation,
            termination_date: "2027-11-20".parse()?,
            frequency: Frequency::Annual,
            roll: RollConvention::EffectiveDay,
            business_day_convention: BusinessDayConvention::Unadjusted,
            accrual_calendar: cal_null.clone(),
            payment_calendar: cal_null,
            payment_lag: 0,
            fixing_offset: 0,
            generation: GenerationDirection::Backward,
            stub: StubConvention::Short,
        },
        notional: 1_000_000.0,
        index: "USD.SOFR".parse()?,
        calendar: "CAL.NULL".parse()?,
        day_count: DayCount::Act360,
        currency: usd,
        kind: CapFloorKind::Cap { strike: 0.045 },
        observation: CapletObservation::InArrearsRfr {
            fixing: RfrFixingMethod {
                method: CompoundingMethod::Compounding,
                lookback_days: 0,
                observation_shift: false,
                lockout_days: 0,
                payment_delay_days: 0,
                spread_handling: SpreadHandling::None,
                daily_rounding: None,
                rate_rounding: None,
            },
        },
        long: true,
        quote_key: term_quotes[0].instrument.quote_key.clone(),
    };
    let rfr_surf = CapletSurface::from_term_volatilities(
        ctx.valuation,
        VolatilityModel::Normal,
        DayCount::Act365F,
        vec![0.1, 2.0],
        vec![0.0090, 0.0090],
    )?;
    let rfr_pvs = rfr_1y.caplet_pvs_with_surface(&rfr_surf, &market, &ctx)?;
    assert_eq!(rfr_pvs.len(), 1);
    // Exact Lyashenko & Mercurio (2019) check: T_eff = 0 + (1/3) * 1.0 = 1/3 yr at valuation.
    let end_1y: Date = "2027-11-20".parse()?;
    let df_1y = (-0.038_f64).exp();
    let alpha_1y = 365.0 / 360.0;
    let fwd_1y = (1.0 / df_1y - 1.0) / alpha_1y;
    let exact_rfr_caplet = 1_000_000.0
        * alpha_1y
        * bachelier_price(fwd_1y, 0.045, df_1y, 0.0090, 1.0 / 3.0, OptionType::Call)?;
    close(rfr_pvs[0], exact_rfr_caplet, 1e-9);
    assert!(end_1y > ctx.valuation);
    Ok(())
}

#[test]
fn quantlib_cms_swaplet_caplet_floorlet_and_swap_check() -> Result<()> {
    let data = fixture()?;
    let ctx = ql_null_context()?;
    let usd = Currency::new("USD")?;
    let conv_id: tenorquant_data::ConventionId = "USD.SOFR.OIS".parse()?;
    let cal_null: tenorquant_core::CalendarId = "CAL.NULL".parse()?;

    let mut mkt_b = flat_market_builder(&ctx, 0.038, usd, &["USD.SOFR", "USD.SOFR.3M"])?;
    let cube = Arc::new(SwaptionCube::new_atm(
        ctx.valuation,
        VolatilityModel::Normal,
        DayCount::Act365F,
        vec![1.0, 5.0],
        vec![10.0],
        vec![vec![0.0090], vec![0.0090]],
    )?);
    let store_id = MarketObjectId::<SwaptionCubeStoreKind>::new(SWAPTION_CUBES_ID)?;
    let cid = conv_id.clone();
    mkt_b.update_object(store_id, SwaptionCubeStore::new, |s| s.insert(cid, cube));
    let market = mkt_b.build()?;

    let cms_start: Date = "2028-11-20".parse()?;
    let cms_end: Date = "2029-11-20".parse()?;
    let ref_end: Date = "2038-11-20".parse()?;
    let ref_sched = ScheduleSpec {
        effective_date: cms_start,
        termination_date: ref_end,
        frequency: Frequency::Annual,
        roll: RollConvention::EffectiveDay,
        business_day_convention: BusinessDayConvention::Unadjusted,
        accrual_calendar: cal_null.clone(),
        payment_calendar: cal_null.clone(),
        payment_lag: 0,
        fixing_offset: 0,
        generation: GenerationDirection::Backward,
        stub: StubConvention::Short,
    };
    let ref_swap = Ois {
        fixed: FixedLeg {
            schedule: ref_sched.clone(),
            notional: 1_000_000.0,
            notional_schedule: None,
            fixed_rate: 0.0,
            day_count: DayCount::Act360,
            currency: usd,
        },
        floating: RfrLeg {
            schedule: ref_sched,
            notional: 1_000_000.0,
            notional_schedule: None,
            index: "USD.SOFR".parse()?,
            calendar: cal_null,
            spread: 0.0,
            day_count: DayCount::Act360,
            currency: usd,
            fixing: RfrFixingMethod {
                method: CompoundingMethod::Compounding,
                lookback_days: 0,
                observation_shift: false,
                lockout_days: 0,
                payment_delay_days: 0,
                spread_handling: SpreadHandling::None,
                daily_rounding: None,
                rate_rounding: None,
            },
        },
        pay_fixed: true,
        quote_key: QuoteKey {
            instrument: InstrumentKey::Template(Template {
                convention: conv_id.clone(),
                term: Term::Tenor(Tenor::Years(10)),
                strike: None,
            }),
            measure: Measure::ParRate,
            side: Side::Mid,
        },
    };

    let cases = data["cms"]
        .as_array()
        .ok_or_else(|| Error::InvalidSpecification("missing cms cases".into()))?;
    assert_eq!(cases.len(), 6);

    for c in cases {
        let pay_date = if c["payment_timing"].as_str() == Some("in_advance") {
            cms_start
        } else {
            cms_end
        };
        let payoff = match c["kind"].as_str().unwrap_or("") {
            "swaplet" => CmsPayoffKind::Swaplet,
            "caplet" => CmsPayoffKind::Caplet {
                strike: c["strike"].as_f64().unwrap_or(0.04),
            },
            _ => CmsPayoffKind::Floorlet {
                strike: c["strike"].as_f64().unwrap_or(0.04),
            },
        };
        let coupon = CmsCoupon {
            fixing_date: cms_start,
            accrual_start: cms_start,
            accrual_end: cms_end,
            payment_date: pay_date,
            day_count: DayCount::Act360,
            notional: 1_000_000.0,
            currency: usd,
            gearing: 1.0,
            spread: 0.0,
            underlying_swap: ref_swap.clone(),
            swap_tenor_years: 10.0,
            convention: conv_id.clone(),
            payoff,
            replication: CmsReplicationConfig {
                lower_strike: -0.02,
                upper_strike: 0.20,
                quadrature_intervals: 200,
            },
        };
        let pv = coupon.pv(&market, &ctx)?;
        close(pv, c["pv"].as_f64().unwrap_or(0.0), 5e-4);
        if matches!(payoff, CmsPayoffKind::Swaplet) {
            let adj_rate = coupon.convexity_adjusted_rate(&market, &ctx)?;
            close(adj_rate, c["adjusted_rate"].as_f64().unwrap_or(0.0), 1e-9);
            assert!(coupon.convexity_adjustment(&market, &ctx)? > 0.0);
        }
    }

    // Verify exact ITM/OTM CMS put-call parity across strikes below, at, and above ATM forward!
    for strike in [0.025, 0.034, 0.0382, 0.042, 0.050] {
        let mk_cms = |payoff: CmsPayoffKind| CmsCoupon {
            fixing_date: cms_start,
            accrual_start: cms_start,
            accrual_end: cms_end,
            payment_date: cms_end,
            day_count: DayCount::Act360,
            notional: 1_000_000.0,
            currency: usd,
            gearing: 1.0,
            spread: 0.0,
            underlying_swap: ref_swap.clone(),
            swap_tenor_years: 10.0,
            convention: conv_id.clone(),
            payoff,
            replication: CmsReplicationConfig::default_normal(),
        };
        let cap_pv = mk_cms(CmsPayoffKind::Caplet { strike }).pv(&market, &ctx)?;
        let flr_pv = mk_cms(CmsPayoffKind::Floorlet { strike }).pv(&market, &ctx)?;
        let sw_with_neg_k = CmsCoupon {
            spread: -strike,
            ..mk_cms(CmsPayoffKind::Swaplet)
        }
        .pv(&market, &ctx)?;
        close(cap_pv - flr_pv, sw_with_neg_k, 1e-10);
    }

    // Verify Dual2 second derivative of CMS convexity_adjusted_rate wrt flat rate matches finite differences!
    let r_var = VariableId::new("FLAT.R")?;
    let make_cms_rate = |r: Dual2| -> Result<Dual2> {
        let mut mb = flat_market_builder(&ctx, r, usd, &["USD.SOFR"])?;
        let cb = Arc::new(SwaptionCube::new_atm(
            ctx.valuation,
            VolatilityModel::Normal,
            DayCount::Act365F,
            vec![1.0, 5.0],
            vec![10.0],
            vec![vec![Dual2::from_f64(0.0090)], vec![Dual2::from_f64(0.0090)]],
        )?);
        let sid = MarketObjectId::<SwaptionCubeStoreKind>::new(SWAPTION_CUBES_ID)?;
        let cid2 = conv_id.clone();
        mb.update_object(sid, SwaptionCubeStore::new, |s| s.insert(cid2, cb));
        let mkt = mb.build()?;
        let cpn = CmsCoupon {
            fixing_date: cms_start,
            accrual_start: cms_start,
            accrual_end: cms_end,
            payment_date: cms_end,
            day_count: DayCount::Act360,
            notional: 1_000_000.0,
            currency: usd,
            gearing: 1.0,
            spread: 0.0,
            underlying_swap: ref_swap.clone(),
            swap_tenor_years: 10.0,
            convention: conv_id.clone(),
            payoff: CmsPayoffKind::Swaplet,
            replication: CmsReplicationConfig::default_normal(),
        };
        cpn.convexity_adjusted_rate(&mkt, &ctx)
    };
    let r_d2 = make_cms_rate(Dual2::variable(r_var.clone(), 0.038))?;
    let eps = 1e-5;
    let r_up = make_cms_rate(Dual2::from_f64(0.038 + eps))?.value();
    let r_dn = make_cms_rate(Dual2::from_f64(0.038 - eps))?.value();
    close(r_d2.derivative(&r_var), (r_up - r_dn) / (2.0 * eps), 1e-7);
    close(
        r_d2.second_derivative(&r_var, &r_var),
        (r_up - 2.0 * r_d2.value() + r_dn) / (eps * eps),
        1e-4,
    );

    // Multi-period CmsSwap & CmsCapFloor check.
    let conv = ctx
        .reference_data
        .get::<InstrumentConventionCatalogue>(&conv_id)?;
    let leg_sched = ScheduleSpec {
        effective_date: ctx.valuation,
        termination_date: "2029-11-20".parse()?,
        frequency: Frequency::Annual,
        roll: RollConvention::EffectiveDay,
        business_day_convention: BusinessDayConvention::Unadjusted,
        accrual_calendar: "CAL.NULL".parse()?,
        payment_calendar: "CAL.NULL".parse()?,
        payment_lag: 0,
        fixing_offset: 0,
        generation: GenerationDirection::Backward,
        stub: StubConvention::Short,
    };
    let cms_leg = CmsLeg::from_schedule(
        CmsLegSpec {
            schedule: leg_sched.clone(),
            cms_swap_tenor: Tenor::Years(10),
            notional: 1_000_000.0,
            day_count: DayCount::Act360,
            currency: usd,
            gearing: 1.0,
            spread: 0.0,
            payoff: CmsPayoffKind::Swaplet,
            replication: CmsReplicationConfig::default_normal(),
        },
        &conv,
        &ctx.reference_data,
    )?;
    // Update cube to use US.SETTLEMENT-built USD.SOFR.OIS reference swap tenors (~10Y).
    let mut swap = CmsSwap {
        cms_leg,
        funding_leg: CmsFundingLeg::Fixed(FixedLeg {
            schedule: leg_sched.clone(),
            notional: 1_000_000.0,
            notional_schedule: None,
            fixed_rate: 0.0,
            day_count: DayCount::Act360,
            currency: usd,
        }),
        pay_cms: false,
    };
    let par_fix = swap.fair_funding_rate_or_spread(&market, &ctx)?;
    swap.funding_leg = CmsFundingLeg::Fixed(FixedLeg {
        schedule: leg_sched.clone(),
        notional: 1_000_000.0,
        notional_schedule: None,
        fixed_rate: par_fix,
        day_count: DayCount::Act360,
        currency: usd,
    });
    close(*swap.price(&market, &ctx)?.pv(), 0.0, 1e-9);

    let cms_cap = CmsCapFloor {
        leg: CmsLeg::from_schedule(
            CmsLegSpec {
                schedule: leg_sched,
                cms_swap_tenor: Tenor::Years(10),
                notional: 1_000_000.0,
                day_count: DayCount::Act360,
                currency: usd,
                gearing: 1.0,
                spread: 0.0,
                payoff: CmsPayoffKind::Caplet { strike: 0.04 },
                replication: CmsReplicationConfig::default_normal(),
            },
            &conv,
            &ctx.reference_data,
        )?,
        long: true,
    };
    assert!(*cms_cap.price(&market, &ctx)?.pv() > 0.0);
    Ok(())
}

#[test]
fn usd_and_eur_sabr_swaption_cubes_calibrate_reprice_and_arbitrage_checks() -> Result<()> {
    let ctx = ql_null_context()?;

    for (conv_str, ccy_str, index_str, base_rate) in [
        ("USD.SOFR.OIS", "USD", "USD.SOFR", 0.038),
        ("EUR.ESTR.OIS", "EUR", "EUR.ESTR", 0.024),
    ] {
        let ccy = Currency::new(ccy_str)?;
        let conv_id: tenorquant_data::ConventionId = conv_str.parse()?;
        let conv = ctx
            .reference_data
            .get::<InstrumentConventionCatalogue>(&conv_id)?;
        let mkt_base = flat_market_builder(&ctx, base_rate, ccy, &[index_str])?.build()?;

        let exp_tenors = [Tenor::Years(1), Tenor::Years(2)];
        let swp_tenors = [Tenor::Years(2), Tenor::Years(5)];
        let offsets = [-0.0100, -0.0050, 0.0, 0.0050, 0.0100];

        let mut exp_years = Vec::new();
        let mut swp_years = Vec::new();
        let mut slice_inputs = Vec::new();
        let mut forwards_grid = Vec::new();
        let mut cal_instruments: Vec<Arc<dyn tenorquant_market::CalibrationInstrument<Dual>>> =
            Vec::new();
        let mut snap = SnapshotBuilder::new(AsOf {
            date: ctx.valuation,
            close: "EOD".parse()?,
        });
        let obs = Timestamp::new("2026-11-20T17:00:00Z")?;
        let src = SourceId::new("TEST")?;

        for (r_idx, e_t) in exp_tenors.iter().enumerate() {
            let mut in_row = Vec::new();
            let mut fwd_row = Vec::new();
            for (c_idx, s_t) in swp_tenors.iter().enumerate() {
                let atm_sw = Swaption::from_convention(
                    &conv,
                    SwaptionTrade {
                        trade_date: ctx.valuation,
                        expiry_tenor: *e_t,
                        swap_tenor: *s_t,
                        notional: 1_000_000.0,
                        strike: SwaptionStrike::Atm,
                        payer: true,
                        long: true,
                        settlement: SwaptionSettlement::Physical,
                    },
                    ccy,
                    &ctx.reference_data,
                )?;
                let fwd = atm_sw.underlying.par_rate(&mkt_base, &ctx)?;
                let e_yf = DayCount::Act365F.year_fraction(
                    ctx.valuation,
                    atm_sw.exercise_date,
                    DayCountContext::default(),
                )?;
                if c_idx == 0 {
                    exp_years.push(e_yf);
                }
                if r_idx == 0 {
                    swp_years.push(atm_sw.swap_tenor_years);
                }
                let true_sabr = SabrParameters {
                    alpha: 0.0075 + 0.0005 * (r_idx as f64) + 0.0003 * (c_idx as f64),
                    beta: 0.0,
                    rho: -0.22,
                    nu: 0.35,
                };
                let strikes: Vec<f64> = offsets.iter().map(|dk| fwd + *dk).collect();
                let vols: Vec<f64> = strikes
                    .iter()
                    .map(|k| sabr_normal_volatility(true_sabr.clone(), fwd, *k, 0.0, e_yf))
                    .collect::<tenorquant_core::Result<_>>()?;
                for (dk, v) in offsets.iter().zip(&vols) {
                    let sw_i = Swaption::from_convention(
                        &conv,
                        SwaptionTrade {
                            trade_date: ctx.valuation,
                            expiry_tenor: *e_t,
                            swap_tenor: *s_t,
                            notional: 1_000_000.0,
                            strike: SwaptionStrike::RelativeToAtm(*dk),
                            payer: *dk >= 0.0,
                            long: true,
                            settlement: SwaptionSettlement::Physical,
                        },
                        ccy,
                        &ctx.reference_data,
                    )?;
                    snap = snap.with_quote(
                        sw_i.quote_key.clone(),
                        *v,
                        tenorquant_data::InputUnit::Decimal,
                        obs.clone(),
                        src.clone(),
                        QuoteStatus::Live,
                    )?;
                    cal_instruments.push(Arc::new(sw_i));
                }
                in_row.push(SabrSwaptionSliceInput {
                    forward: fwd,
                    strikes,
                    normal_volatilities: vols,
                    initial: SabrParameters {
                        alpha: 0.0060,
                        beta: 0.0,
                        rho: 0.0,
                        nu: 0.25,
                    },
                });
                fwd_row.push(fwd);
            }
            slice_inputs.push(in_row);
            forwards_grid.push(fwd_row);
        }

        let (cube, fits) = calibrate_sabr_swaption_cube(
            ctx.valuation,
            DayCount::Act365F,
            exp_years.clone(),
            swp_years.clone(),
            0.0,
            &slice_inputs,
            SabrCalibrationOptions::default(),
        )?;
        for row in &fits {
            for f in row {
                assert!(f.objective < 1e-18);
            }
        }
        cube.validate_arbitrage(&forwards_grid, &offsets)?;

        // Also calibrate end-to-end inside MK02 SolverProgram via SwaptionSabrCubeBuilder!
        let r_spec = CurveSpec {
            schema_version: 1,
            id: CurveId::new(index_str)?,
            currency: Some(ccy),
            valuation_date: ctx.valuation,
            nodes: vec![ctx.valuation, ctx.valuation.add_days(365 * 10)?],
            interpolation: InterpolationMethod::LogLinear,
            extrapolation: Extrapolation::FlatForward,
            day_count: DayCount::Act365F,
            kind: CurveValueKind::DiscountFactor,
        };
        let parent_r = Arc::new(RateCurveBuilder::new(
            RateCurveSpec::new(r_spec, index_str.parse()?),
            vec![1.0, (-base_rate * 10.0_f64).exp()],
        )?);
        let init_slices: Vec<Vec<SabrParameters>> = (0..2)
            .map(|_| {
                (0..2)
                    .map(|_| SabrParameters {
                        alpha: 0.0065,
                        beta: 0.0,
                        rho: -0.05,
                        nu: 0.25,
                    })
                    .collect()
            })
            .collect();
        let sabr_builder = Arc::new(SwaptionSabrCubeBuilder::new(
            SwaptionSabrCubeSpec {
                convention: conv_id,
                valuation: ctx.valuation,
                model: VolatilityModel::Normal,
                day_count: DayCount::Act365F,
                expiries: exp_years,
                swap_tenors: swp_years,
                beta: 0.0,
                shift: 0.0,
                rho_limit: 0.999,
            },
            &init_slices,
        )?);
        let parent_vars = MarketObjectBuilder::<Dual>::variables(parent_r.as_ref()).to_vec();
        let parent_vals = MarketObjectBuilder::<Dual>::initial_values(parent_r.as_ref()).to_vec();
        let parent =
            tenorquant_market::ParentMarket::new(vec![parent_r], parent_vars, parent_vals)?;
        let program = SolverProgram::new(vec![sabr_builder], cal_instruments)?
            .with_options(
                SolverAlgorithm::LevenbergMarquardt,
                SolverOptions::default(),
            )
            .with_parent(parent);
        let snapshot = snap.build(ctx.reference_data.version())?;
        let solved = solve(program, &snapshot, &ctx)?;
        assert!(solved.diagnostics.residual_norm < 1e-10);
    }

    // Extreme vol-of-vol long-expiry low-strike Hagan wing produces negative density and is rejected!
    let bad_cube = SwaptionCube::new_sabr(
        ctx.valuation,
        VolatilityModel::Normal,
        DayCount::Act365F,
        vec![20.0],
        vec![10.0],
        0.0,
        vec![vec![SabrParameters {
            alpha: 0.012,
            beta: 0.5,
            rho: -0.75,
            nu: 1.80,
        }]],
    )?;
    assert!(
        bad_cube
            .validate_arbitrage(&[vec![0.025]], &[-0.022, -0.020, -0.018, -0.016, 0.0])
            .is_err()
    );
    Ok(())
}

#[test]
fn bucketed_vega_sabr_parameter_risk_and_bartlett_delta_match_bump_and_revalue() -> Result<()> {
    let ctx = ql_null_context()?;
    let usd = Currency::new("USD")?;
    let conv_id: tenorquant_data::ConventionId = "USD.SOFR.OIS".parse()?;
    let conv = ctx
        .reference_data
        .get::<InstrumentConventionCatalogue>(&conv_id)?;

    // 1. Bucketed ATM vega on a 2-leg swaption strategy at intermediate (1.5Y x 3.5Y) point.
    let exps = vec![1.0, 2.0];
    let tens = vec![2.0, 5.0];
    let base_vols = [vec![0.0080, 0.0085], vec![0.0090, 0.0095]];

    let mut dual_b = flat_market_builder(&ctx, Dual::from_f64(0.038), usd, &["USD.SOFR"])?;
    let dual_cube = Arc::new(SwaptionCube::new_atm(
        ctx.valuation,
        VolatilityModel::Normal,
        DayCount::Act365F,
        exps.clone(),
        tens.clone(),
        base_vols
            .iter()
            .map(|r| r.iter().map(|v| Dual::from_f64(*v)).collect())
            .collect(),
    )?);
    let sid = MarketObjectId::<SwaptionCubeStoreKind>::new(SWAPTION_CUBES_ID)?;
    let cid = conv_id.clone();
    dual_b.update_object(sid, SwaptionCubeStore::new, |s| s.insert(cid, dual_cube));
    let dual_mkt = dual_b.build()?;

    let sw = Swaption::from_convention(
        &conv,
        SwaptionTrade {
            trade_date: ctx.valuation,
            expiry_tenor: Tenor::Months(18),
            swap_tenor: Tenor::Months(42),
            notional: 5_000_000.0,
            strike: SwaptionStrike::Absolute(0.039),
            payer: true,
            long: true,
            settlement: SwaptionSettlement::Physical,
        },
        usd,
        &ctx.reference_data,
    )?;
    let straddle = SwaptionStrategy::straddle(&sw, true);
    let buckets: Vec<SwaptionBucketVega> =
        swaption_bucket_vega(&straddle, &conv_id, &dual_mkt, &ctx)?;
    assert_eq!(buckets.len(), 4);

    let bump = 1e-6;
    for (idx, b) in buckets.iter().enumerate() {
        let r_i = idx / 2;
        let c_i = idx % 2;
        let eval_bumped = |delta_v: f64| -> Result<f64> {
            let mut grid = base_vols.clone();
            grid[r_i][c_i] += delta_v;
            let mut mb = flat_market_builder(&ctx, 0.038, usd, &["USD.SOFR"])?;
            let cb = Arc::new(SwaptionCube::new_atm(
                ctx.valuation,
                VolatilityModel::Normal,
                DayCount::Act365F,
                exps.clone(),
                tens.clone(),
                grid.to_vec(),
            )?);
            let id = MarketObjectId::<SwaptionCubeStoreKind>::new(SWAPTION_CUBES_ID)?;
            let c2 = conv_id.clone();
            mb.update_object(id, SwaptionCubeStore::new, |s| s.insert(c2, cb));
            Ok(*straddle.price(&mb.build()?, &ctx)?.pv())
        };
        let fd_per_bp = (eval_bumped(bump)? - eval_bumped(-bump)?) / (2.0 * bump) * 1e-4;
        close(b.vega_per_bp, fd_per_bp, 1e-6);
    }

    // 2. SABR parameter risk & Bartlett delta verification.
    let sabr_slice = SabrParameters {
        alpha: 0.030,
        beta: 0.5,
        rho: -0.35,
        nu: 0.45,
    };
    let mut sabr_dual_b = flat_market_builder(&ctx, Dual::from_f64(0.038), usd, &["USD.SOFR"])?;
    let sabr_dual_cube = Arc::new(SwaptionCube::new_sabr(
        ctx.valuation,
        VolatilityModel::Normal,
        DayCount::Act365F,
        vec![1.5],
        vec![3.5],
        0.02,
        vec![vec![SabrParameters {
            alpha: Dual::from_f64(sabr_slice.alpha),
            beta: sabr_slice.beta,
            rho: Dual::from_f64(sabr_slice.rho),
            nu: Dual::from_f64(sabr_slice.nu),
        }]],
    )?);
    let sid2 = MarketObjectId::<SwaptionCubeStoreKind>::new(SWAPTION_CUBES_ID)?;
    let cid2 = conv_id.clone();
    sabr_dual_b.update_object(sid2, SwaptionCubeStore::new, |s| {
        s.insert(cid2, sabr_dual_cube)
    });
    let sabr_dual_mkt = sabr_dual_b.build()?;
    let sabr_risks = sabr_parameter_risk(&sw, &conv_id, &sabr_dual_mkt, &ctx)?;
    assert_eq!(sabr_risks.len(), 1);
    assert!(sabr_risks[0].d_alpha_per_bp > 0.0);

    let mkt_f64 = flat_market_builder(&ctx, 0.038, usd, &["USD.SOFR"])?.build()?;
    let bd = sw.bartlett_delta(
        &sabr_slice,
        0.02,
        VolatilityModel::Normal,
        DayCount::Act365F,
        &mkt_f64,
        &ctx,
    )?;
    // Verify Bartlett delta directly against simultaneous (F + eps, alpha + (rho*nu/(F+s)^beta)*eps) central FD!
    let f0 = sw.underlying.par_rate(&mkt_f64, &ctx)?;
    let a0 = sw.settlement_annuity(&f0, &mkt_f64, &ctx)?;
    let t_exp = DayCount::Act365F.year_fraction(
        ctx.valuation,
        sw.exercise_date,
        DayCountContext::default(),
    )?;
    let d_alpha_df = sabr_slice.rho * sabr_slice.nu / (f0 + 0.02).powf(sabr_slice.beta);
    let eval_bartlett = |df: f64| -> Result<f64> {
        let f_new = f0 + df;
        let p_new = SabrParameters {
            alpha: sabr_slice.alpha + d_alpha_df * df,
            ..sabr_slice.clone()
        };
        let v_new = sabr_normal_volatility(p_new, f_new, 0.039, 0.02, t_exp)?;
        Ok(bachelier_price(
            f_new,
            0.039,
            a0,
            v_new,
            t_exp,
            OptionType::Call,
        )?)
    };
    let fd_bartlett = (eval_bartlett(1e-6)? - eval_bartlett(-1e-6)?) / 2e-6;
    close(bd.bartlett_delta, fd_bartlett, 1e-2);
    assert!((bd.bartlett_delta - bd.sticky_strike_delta).abs() > 1.0);
    Ok(())
}

#[test]
fn stir_and_bond_futures_options_european_and_american() -> Result<()> {
    let ctx = ql_null_context()?;
    let usd = Currency::new("USD")?;

    // 1. STIR future option: Call on futures price P > 96.00 equals Put (floorlet) on implied rate R < 4.00%.
    let mut mkt_b = flat_market_builder(&ctx, 0.038, usd, &["USD.SOFR"])?;
    let cap_surf = Arc::new(CapletSurface::from_term_volatilities(
        ctx.valuation,
        VolatilityModel::Normal,
        DayCount::Act365F,
        vec![0.25, 2.0],
        vec![0.0085, 0.0085],
    )?);
    let cap_id = MarketObjectId::<CapletSurfaceStoreKind>::new(CAPLET_SURFACES_ID)?;
    let sofr_idx: IndexId = "USD.SOFR".parse()?;
    mkt_b.update_object(cap_id, CapletSurfaceStore::new, |s| {
        s.insert(sofr_idx, cap_surf)
    });
    // Also insert a lognormal bond-future volatility surface into VOLATILITY_CUBE_ID.
    let mut bf_cube = VolatilityCube::new();
    let vol_id: VolatilityId = "CME.ZN".parse()?;
    bf_cube.insert(
        vol_id.clone(),
        VolatilitySurface::new(
            ctx.valuation,
            vec![0.25, 2.0],
            vec![80.0, 140.0],
            vec![vec![0.08, 0.08], vec![0.08, 0.08]],
        )?,
    );
    mkt_b = mkt_b.with_object(
        MarketObjectId::<VolatilityCubeKind>::new(VOLATILITY_CUBE_ID)?,
        bf_cube,
    );
    let market = mkt_b.build()?;

    let stir = StirFuture {
        accrual_start: "2027-06-16".parse()?,
        accrual_end: "2027-09-15".parse()?,
        index: "USD.SOFR".parse()?,
        calendar: "US.SETTLEMENT".parse()?,
        day_count: DayCount::Act360,
        convexity_adjustment: 0.0,
        kind: StirFutureKind::Rfr(RfrFixingMethod {
            method: CompoundingMethod::Compounding,
            lookback_days: 0,
            observation_shift: false,
            lockout_days: 0,
            payment_delay_days: 0,
            spread_handling: SpreadHandling::None,
            daily_rounding: None,
            rate_rounding: None,
        }),
        quote_key: QuoteKey {
            instrument: InstrumentKey::Template(Template {
                convention: "CME.SR3".parse()?,
                term: Term::contract_month("M27")
                    .map_err(|e| Error::InvalidSpecification(e.to_string()))?,
                strike: None,
            }),
            measure: Measure::Price,
            side: Side::Mid,
        },
    };
    let stir_call = StirFutureOption {
        future: stir.clone(),
        expiry_date: "2027-06-16".parse()?,
        price_strike: 96.00,
        option_type: OptionType::Call,
        currency: usd,
        point_value: 2500.0,
        margin_style: FuturesMarginStyle::FuturesMargined,
        long: true,
    };
    let stir_put = StirFutureOption {
        option_type: OptionType::Put,
        ..stir_call.clone()
    };
    let c_pv = *stir_call.price(&market, &ctx)?.pv();
    let p_pv = *stir_put.price(&market, &ctx)?.pv();
    let fut_px = stir.price(&market, &ctx)?;
    close(c_pv - p_pv, (fut_px - 96.00) * 2500.0, 1e-9);
    let stir_imp = stir_call.implied_volatility(
        c_pv,
        VolatilityModel::Normal,
        DayCount::Act365F,
        &market,
        &ctx,
    )?;
    close(stir_imp, 0.0085, 1e-12);

    // 2. BondFutureOption: European vs American under DiscountedUpfront vs FuturesMargined.
    let bond = FixedRateBond {
        schedule: ScheduleSpec {
            effective_date: "2026-11-20".parse()?,
            termination_date: "2036-11-20".parse()?,
            frequency: Frequency::SemiAnnual,
            roll: RollConvention::EffectiveDay,
            business_day_convention: BusinessDayConvention::Unadjusted,
            accrual_calendar: "CAL.NULL".parse()?,
            payment_calendar: "CAL.NULL".parse()?,
            payment_lag: 0,
            fixing_offset: 0,
            generation: GenerationDirection::Backward,
            stub: StubConvention::Short,
        },
        notional: 100_000.0,
        coupon_rate: 0.04,
        day_count: DayCount::ActActIcma,
        currency: usd,
        settlement: ctx.valuation,
        redemption: 1.0,
        quote_key: QuoteKey {
            instrument: InstrumentKey::Security("UST.10Y".parse()?),
            measure: Measure::Price,
            side: Side::Mid,
        },
    };
    let bf = BondFuture {
        bond,
        conversion_factor: 0.92,
        futures_price: 108.0,
        delivery_date: "2027-06-20".parse()?,
        notional: 100_000.0,
    };
    let fair_f = bf.fair_futures_price(&market, &ctx)?;
    let bf_eur = BondFutureOption {
        future: bf.clone(),
        volatility_id: vol_id.clone(),
        expiry_date: "2027-05-20".parse()?,
        price_strike: fair_f - 4.0, // ITM call so discounted early exercise has positive value!
        option_type: OptionType::Call,
        vol_day_count: DayCount::Act365F,
        exercise_style: FuturesExerciseStyle::European,
        margin_style: FuturesMarginStyle::DiscountedUpfront,
        long: true,
    };
    let bf_amer = BondFutureOption {
        exercise_style: FuturesExerciseStyle::American { tree_steps: 120 },
        ..bf_eur.clone()
    };
    let eur_pv = *bf_eur.price(&market, &ctx)?.pv();
    let amer_pv = *bf_amer.price(&market, &ctx)?.pv();
    assert!(amer_pv > eur_pv + 1.0);
    close(
        bf_eur.implied_volatility(eur_pv, &market, &ctx)?,
        0.08,
        1e-11,
    );

    // Under FuturesMargined (DF = 1, zero drift), American futures option has NO early-exercise premium!
    let bf_eur_m = BondFutureOption {
        margin_style: FuturesMarginStyle::FuturesMargined,
        ..bf_eur
    };
    let bf_amer_m = BondFutureOption {
        margin_style: FuturesMarginStyle::FuturesMargined,
        ..bf_amer
    };
    let eur_m_pv = *bf_eur_m.price(&market, &ctx)?.pv();
    let amer_m_pv = *bf_amer_m.price(&market, &ctx)?.pv();
    close(amer_m_pv, eur_m_pv, 5.0); // CRR tree converges to Black-76 with zero early-exercise premium
    Ok(())
}
