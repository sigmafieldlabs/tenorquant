//! QuantLib 1.44 independent verification for EQ02/EQ03/EQ04 equity forwards, futures,
//! exchange calendars/settlement rules, and listed SSVI option-chain calibration.

use std::sync::Arc;

use serde::Deserialize;
use tenorquant_core::{Currency, Date, DayCount, Dual, Extrapolation};
use tenorquant_data::{
    AsOf, InstrumentKey, ListedOptionChain, ListedOptionObservation, ListedOptionRight, Measure,
    Provenance, Quote, QuoteKey, QuoteStatus, ReferenceData, SecurityId, Side, SnapshotBuilder,
    SourceId, Strike, StrikeKind, Template, Term, Timestamp,
};
use tenorquant_equity::{
    BorrowStore, BorrowStoreKind, ChainDataOrigin, ChainFitConfig, DiscreteDividend,
    DividendSchedule, DividendStore, DividendStoreKind, DividendYieldCurveBuilder,
    EQUITY_BORROW_ID, EQUITY_DIVIDENDS_ID, EQUITY_SPOTS_ID, EquityDocument, EquitySpotBuilder,
    EquitySpotStore, EquitySpotStoreKind, EquitySsviSurfaceBuilder, ExpirationSession,
    IndexForward, IndexFuture, ListedIndexOption, OptionType, SettlementPriceRule,
    calibrate_listed_option_chain, compute_eas_settlement_price, equity_forward_price,
    listed_future_contract, listed_option_contract,
};
use tenorquant_market::{
    CalibrationInstrument, ConstantCurve, CurveId, CurveSpec, CurveValueKind, InterpolationMethod,
    MarketBuilder, MarketContext, MarketObjectBuilder, MarketObjectId, SolverProgram, VolatilityId,
    solve,
};

#[derive(Deserialize)]
struct ExpiryFixture {
    spx_2025_04_good_friday_shifted: String,
    spx_2026_12: String,
    hsi_2026_12: String,
}

#[derive(Deserialize)]
struct ContinuousFwdCase {
    expiry: String,
    forward: f64,
    strike: f64,
    unit_forward_pv: f64,
    es_future_mtm_10_contracts: f64,
}

#[derive(Deserialize)]
struct ChainQuoteCase {
    strike: f64,
    vol: f64,
    call_pts: f64,
    put_pts: f64,
    call_contract_usd: f64,
    put_contract_usd: f64,
}

#[derive(Deserialize)]
struct ChainSliceCase {
    expiry: String,
    forward: f64,
    theta: f64,
    rho: f64,
    phi: f64,
    quotes: Vec<ChainQuoteCase>,
}

#[derive(Deserialize)]
struct EasFixture {
    prints: Vec<f64>,
    raw_mean: f64,
    rounded_whole_point: f64,
}

#[derive(Deserialize)]
struct EquityP3Fixture {
    valuation_date: String,
    spot: f64,
    r_rate: f64,
    q_rate: f64,
    b_rate: f64,
    expiries: ExpiryFixture,
    continuous_forwards: Vec<ContinuousFwdCase>,
    discrete_forward_jun: f64,
    chain_slices: Vec<ChainSliceCase>,
    eas: EasFixture,
}

fn load_reference() -> tenorquant_market::Result<Arc<ReferenceData>> {
    let base = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut builder = base.overlay();
    EquityDocument::from_json(include_str!("../../../data/reference/equity.json"))?
        .register(&mut builder);
    Ok(Arc::new(builder.build()?))
}

#[test]
fn certified_exchange_calendars_am_pm_variants_and_eas_averaging_match_quantlib()
-> tenorquant_market::Result<()> {
    let fixture: EquityP3Fixture = serde_json::from_str(include_str!("data/equity_p3.json"))
        .map_err(|e| tenorquant_market::Error::InvalidSpecification(e.to_string()))?;
    let reference = load_reference()?;

    let spx_am = listed_option_contract(&reference, &"CBOE.SPX.OPT".parse()?)?;
    let spxw_pm = listed_option_contract(&reference, &"CBOE.SPXW.PM.OPT".parse()?)?;
    let hsi = listed_option_contract(&reference, &"HKEX.HSI.OPT".parse()?)?;

    assert_eq!(spx_am.session, ExpirationSession::AmOpen);
    assert_eq!(
        spx_am.settlement_price_rule,
        SettlementPriceRule::SpecialOpeningQuotation
    );
    assert_eq!(spxw_pm.session, ExpirationSession::PmClose);
    assert_eq!(
        spxw_pm.settlement_price_rule,
        SettlementPriceRule::SinglePrintClose
    );
    assert_eq!(hsi.session, ExpirationSession::PmClose);

    // Good Friday April 18, 2025 shifts NYSE 3rd Friday to Thursday April 17, 2025!
    assert_eq!(
        spx_am
            .expiry_date_with_reference_data(2025, 4, &reference)?
            .to_string(),
        fixture.expiries.spx_2025_04_shifted_or_exact()
    );
    assert_eq!(
        spx_am
            .expiry_date_with_reference_data(2026, 12, &reference)?
            .to_string(),
        fixture.expiries.spx_2026_12
    );
    assert_eq!(
        hsi.expiry_date_with_reference_data(2026, 12, &reference)?
            .to_string(),
        fixture.expiries.hsi_2026_12
    );

    let raw_eas = compute_eas_settlement_price(&fixture.eas.prints, None)?;
    let rounded_eas = compute_eas_settlement_price(&fixture.eas.prints, Some(1.0))?;
    assert!((raw_eas - fixture.eas.raw_mean).abs() < 1e-10);
    assert!((rounded_eas - fixture.eas.rounded_whole_point).abs() < 1e-12);
    Ok(())
}

impl ExpiryFixture {
    fn spx_2025_04_shifted_or_exact(&self) -> &str {
        &self.spx_2025_04_good_friday_shifted
    }
}

#[test]
fn continuous_and_discrete_dividend_forwards_futures_and_calibration_match_quantlib()
-> tenorquant_market::Result<()> {
    let fixture: EquityP3Fixture = serde_json::from_str(include_str!("data/equity_p3.json"))
        .map_err(|e| tenorquant_market::Error::InvalidSpecification(e.to_string()))?;
    let reference = load_reference()?;
    let valuation: Date = fixture.valuation_date.parse()?;
    let context = MarketContext::new(valuation, Arc::clone(&reference));
    let usd = Currency::new("USD")?;
    let spx_id: tenorquant_data::IndexId = "SPX".parse()?;

    let r_curve = Arc::new(ConstantCurve::new(
        valuation,
        fixture.r_rate,
        DayCount::Act365F,
    ));
    let q_curve = Arc::new(ConstantCurve::new(
        valuation,
        fixture.q_rate,
        DayCount::Act365F,
    ));
    let b_curve = Arc::new(ConstantCurve::new(
        valuation,
        fixture.b_rate,
        DayCount::Act365F,
    ));

    let mut spots = EquitySpotStore::new();
    spots.insert(spx_id.clone(), fixture.spot)?;
    let mut divs = DividendStore::new();
    divs.insert(
        spx_id.clone(),
        DividendSchedule::new(Some(q_curve), Vec::new())?,
    );
    let mut borrows = BorrowStore::new();
    borrows.insert(spx_id.clone(), b_curve);

    let r_id = CurveId::new("USD.DISC")?;
    let market = MarketBuilder::<f64>::new()
        .with_curve(r_id.clone(), r_curve.clone())?
        .with_discount_route(usd, usd, r_id.clone())
        .with_object::<EquitySpotStoreKind>(MarketObjectId::new(EQUITY_SPOTS_ID)?, spots.clone())
        .with_object::<DividendStoreKind>(MarketObjectId::new(EQUITY_DIVIDENDS_ID)?, divs)
        .with_object::<BorrowStoreKind>(MarketObjectId::new(EQUITY_BORROW_ID)?, borrows)
        .build()?;

    let es_spec = listed_future_contract(&reference, &"CME.ES.FUT".parse()?)?;
    assert_eq!(es_spec.multiplier, 50.0);

    for case in &fixture.continuous_forwards {
        let exp: Date = case.expiry.parse()?;
        let fwd = equity_forward_price(&market, &context, &spx_id, exp)?;
        assert!((fwd - case.forward).abs() < 1e-10);

        let dummy_key = QuoteKey {
            instrument: InstrumentKey::Security("EQ.FWD.SPX".parse()?),
            measure: Measure::Price,
            side: Side::Mid,
        };
        let otc_fwd = IndexForward {
            index: spx_id.clone(),
            currency: usd,
            multiplier: 1.0,
            strike: case.strike,
            expiry: exp,
            settlement: exp,
            long: true,
            quote_key: dummy_key.clone(),
        };
        assert!((*otc_fwd.price(&market, &context)?.pv() - case.unit_forward_pv).abs() < 1e-10);

        let es_fut = IndexFuture {
            contract_id: "CME.ES.FUT".parse()?,
            expiry: exp,
            quoted_price: case.strike,
            contracts: 10.0,
            long: true,
            quote_key: dummy_key,
        };
        assert!(
            (*es_fut.price(&market, &context)?.pv() - case.es_future_mtm_10_contracts).abs() < 1e-8
        );
    }

    // Discrete cash + proportional escrowed dividends check
    let mut disc_divs = DividendStore::new();
    disc_divs.insert(
        spx_id.clone(),
        DividendSchedule::new(
            None,
            vec![
                DiscreteDividend {
                    ex_date: Date::from_ymd(2027, 1, 15)?,
                    payment_date: Date::from_ymd(2027, 1, 22)?,
                    cash_amount: 18.50,
                    proportional_yield: 0.002,
                },
                DiscreteDividend {
                    ex_date: Date::from_ymd(2027, 4, 16)?,
                    payment_date: Date::from_ymd(2027, 4, 23)?,
                    cash_amount: 19.25,
                    proportional_yield: 0.0,
                },
            ],
        )?,
    );
    let disc_market = MarketBuilder::<f64>::new()
        .with_curve(r_id.clone(), r_curve)?
        .with_discount_route(usd, usd, r_id)
        .with_object::<EquitySpotStoreKind>(MarketObjectId::new(EQUITY_SPOTS_ID)?, spots)
        .with_object::<DividendStoreKind>(MarketObjectId::new(EQUITY_DIVIDENDS_ID)?, disc_divs)
        .build()?;
    let jun_fwd = equity_forward_price(
        &disc_market,
        &context,
        &spx_id,
        Date::from_ymd(2027, 6, 18)?,
    )?;
    assert!((jun_fwd - fixture.discrete_forward_jun).abs() < 1e-10);

    // Calibrate DividendYieldCurveBuilder from the 3 forward quotes via MK02 solve!
    let mut snap = SnapshotBuilder::new(AsOf {
        date: valuation,
        close: "EOD".parse()?,
    });
    let spot_key = QuoteKey {
        instrument: InstrumentKey::Template(Template {
            convention: "EQ.SPOT.SPX".parse()?,
            term: Term::Date(valuation),
            strike: None,
        }),
        measure: Measure::Price,
        side: Side::Mid,
    };
    snap = snap.with_canonical_quote(
        spot_key.clone(),
        Quote {
            value: fixture.spot,
            observed: Timestamp::new("2026-11-20T21:00:00Z")?,
            source: SourceId::new("LIVE")?,
            status: QuoteStatus::Live,
        },
    )?;
    let mut div_nodes = vec![valuation];
    let mut cal_insts: Vec<Arc<dyn CalibrationInstrument<Dual>>> =
        vec![Arc::new(tenorquant_equity::EquitySpotQuote {
            index: spx_id.clone(),
            quote_key: spot_key,
        })];
    for case in &fixture.continuous_forwards {
        let exp: Date = case.expiry.parse()?;
        div_nodes.push(exp);
        let fk = QuoteKey {
            instrument: InstrumentKey::Template(Template {
                convention: "EQ.FWD.SPX".parse()?,
                term: Term::Date(exp),
                strike: None,
            }),
            measure: Measure::Price,
            side: Side::Mid,
        };
        snap = snap.with_canonical_quote(
            fk.clone(),
            Quote {
                value: case.forward,
                observed: Timestamp::new("2026-11-20T21:00:00Z")?,
                source: SourceId::new("LIVE")?,
                status: QuoteStatus::Live,
            },
        )?;
        cal_insts.push(Arc::new(IndexForward {
            index: spx_id.clone(),
            currency: usd,
            multiplier: 1.0,
            strike: case.forward,
            expiry: exp,
            settlement: exp,
            long: true,
            quote_key: fk,
        }));
    }
    let snapshot = snap.build(reference.version())?;

    // Build Dual discount curve as fixed parent stage via a 0-var wrapper or RateCurveBuilder
    struct FixedDiscountBuilder {
        currency: Currency,
        rate: f64,
        valuation: Date,
    }
    impl<T: tenorquant_core::Real> MarketObjectBuilder<T> for FixedDiscountBuilder {
        fn variables(&self) -> &[tenorquant_core::VariableId] {
            &[]
        }
        fn initial_values(&self) -> &[f64] {
            &[]
        }
        fn build(
            &self,
            _params: &[T],
            mb: &mut MarketBuilder<T>,
            _ctx: &MarketContext,
        ) -> tenorquant_market::Result<()> {
            let cid = CurveId::new("USD.DISC")?;
            let c = Arc::new(ConstantCurve::new(
                self.valuation,
                T::from_f64(self.rate),
                DayCount::Act365F,
            ));
            let rep = std::mem::take(mb);
            *mb = rep.with_curve(cid.clone(), c)?.with_discount_route(
                self.currency,
                self.currency,
                cid,
            );
            Ok(())
        }
    }

    let div_spec = CurveSpec {
        schema_version: 1,
        id: CurveId::new("EQ.DIV.SPX")?,
        currency: None,
        valuation_date: valuation,
        nodes: div_nodes,
        interpolation: InterpolationMethod::LogLinear,
        extrapolation: Extrapolation::FlatForward,
        day_count: DayCount::Act365F,
        kind: CurveValueKind::DiscountFactor,
    };
    let builders: Vec<Arc<dyn MarketObjectBuilder<Dual>>> = vec![
        Arc::new(FixedDiscountBuilder {
            currency: usd,
            rate: fixture.r_rate,
            valuation,
        }),
        Arc::new(EquitySpotBuilder::new(spx_id.clone(), 5900.0)?),
        Arc::new(DividendYieldCurveBuilder::new(
            spx_id.clone(),
            div_spec,
            vec![0.995, 0.990, 0.985],
            Vec::new(),
        )?),
    ];
    let solved = solve(
        SolverProgram::new(builders, cal_insts)?,
        &snapshot,
        &context,
    )?;
    for case in &fixture.continuous_forwards {
        let exp: Date = case.expiry.parse()?;
        let rec = equity_forward_price(&solved.market, &context, &spx_id, exp)?.value();
        assert!((rec - case.forward).abs() < 1e-9);
    }
    Ok(())
}

#[test]
fn listed_option_chain_ssvi_calibration_pcp_and_sourced_origin_gating()
-> tenorquant_market::Result<()> {
    let fixture: EquityP3Fixture = serde_json::from_str(include_str!("data/equity_p3.json"))
        .map_err(|e| tenorquant_market::Error::InvalidSpecification(e.to_string()))?;
    let reference = load_reference()?;
    let valuation: Date = fixture.valuation_date.parse()?;
    let context = MarketContext::new(valuation, Arc::clone(&reference));
    let usd = Currency::new("USD")?;
    let spx_id: tenorquant_data::IndexId = "SPX".parse()?;
    let spx_opt = listed_option_contract(&reference, &"CBOE.SPX.OPT".parse()?)?;

    let r_id = CurveId::new("USD.DISC")?;
    let r_curve = Arc::new(ConstantCurve::new(
        valuation,
        fixture.r_rate,
        DayCount::Act365F,
    ));
    let q_curve = Arc::new(ConstantCurve::new(
        valuation,
        fixture.q_rate + fixture.b_rate,
        DayCount::Act365F,
    ));
    let mut spots = EquitySpotStore::new();
    spots.insert(spx_id.clone(), fixture.spot)?;
    let mut divs = DividendStore::new();
    divs.insert(
        spx_id.clone(),
        DividendSchedule::new(Some(q_curve), Vec::new())?,
    );
    let market = MarketBuilder::<f64>::new()
        .with_curve(r_id.clone(), r_curve)?
        .with_discount_route(usd, usd, r_id)
        .with_object::<EquitySpotStoreKind>(MarketObjectId::new(EQUITY_SPOTS_ID)?, spots)
        .with_object::<DividendStoreKind>(MarketObjectId::new(EQUITY_DIVIDENDS_ID)?, divs)
        .build()?;

    let build_chain = |status: QuoteStatus| -> tenorquant_market::Result<ListedOptionChain> {
        let mut obs = Vec::new();
        for sc in &fixture.chain_slices {
            let exp: Date = sc.expiry.parse()?;
            for q in &sc.quotes {
                for (right, px, code) in [
                    (ListedOptionRight::Call, q.call_pts, "C"),
                    (ListedOptionRight::Put, q.put_pts, "P"),
                ] {
                    obs.push(ListedOptionObservation {
                        security: SecurityId::new(format!("SPX-{exp}-{code}-{:.0}", q.strike))?,
                        underlying: spx_id.clone(),
                        expiry: exp,
                        strike: q.strike,
                        right,
                        bid_price: Some((px - 0.15).max(0.0)),
                        ask_price: Some(px + 0.15),
                        mid_price: Some(px),
                        settlement_price: Some(px),
                        implied_volatility: Some(q.vol),
                        volume: Some(1_200),
                        open_interest: Some(15_000),
                        observed: Timestamp::new("2026-11-20T21:15:00Z")?,
                        source: SourceId::new("CBOE.CLOSE")?,
                        status,
                    });
                }
            }
        }
        Ok(ListedOptionChain::new(
            AsOf {
                date: valuation,
                close: "EOD".parse()?,
            },
            spx_id.clone(),
            Some(fixture.spot),
            reference.version(),
            Provenance {
                source: "https://www.cboe.com/".into(),
                verified: valuation,
                notes: Some("Closing chain fixture".into()),
            },
            obs,
        )?)
    };

    // 1. Sourced closing chain (`QuoteStatus::Live`) passes `require_sourced_market = true`
    let live_chain = build_chain(QuoteStatus::Live)?;
    let cfg_live = ChainFitConfig {
        require_sourced_market: true,
        ..ChainFitConfig::default()
    };
    let fit = calibrate_listed_option_chain(&live_chain, &spx_opt, &cfg_live, &market, &context)?;
    assert_eq!(fit.data_origin, ChainDataOrigin::SourcedMarket);
    assert!(fit.max_abs_iv_error < 2e-4);
    assert!(fit.diagnostics.is_empty());
    assert_eq!(fit.parity_slices.len(), 2);
    for (pcp, sc) in fit.parity_slices.iter().zip(&fixture.chain_slices) {
        assert!((pcp.implied_forward - sc.forward).abs() < 1e-8);
        assert!(pcp.parity_rmse_points < 1e-8);
        let imp_q = pcp.implied_dividend_yield.unwrap_or(0.0);
        assert!((imp_q - (fixture.q_rate + fixture.b_rate)).abs() < 1e-8);
    }

    // 2. Synthetic chain (`QuoteStatus::Synthetic`) is rejected when `require_sourced_market = true`!
    let syn_chain = build_chain(QuoteStatus::Synthetic)?;
    assert!(
        calibrate_listed_option_chain(&syn_chain, &spx_opt, &cfg_live, &market, &context).is_err()
    );
    let fit_syn = calibrate_listed_option_chain(
        &syn_chain,
        &spx_opt,
        &ChainFitConfig::default(),
        &market,
        &context,
    )?;
    assert_eq!(fit_syn.data_origin, ChainDataOrigin::SyntheticFixture);

    // 3. Price `ListedIndexOption` against `EquitySsviSurfaceBuilder` and verify exact QuantLib USD contract prices!
    let mut init_slices = Vec::new();
    let mut flat_params = Vec::new();
    for sc in &fixture.chain_slices {
        let exp: Date = sc.expiry.parse()?;
        init_slices.push((exp, sc.theta, sc.rho, sc.phi));
        let r_c = (sc.rho / 0.999).clamp(-0.99, 0.99);
        flat_params.push(sc.theta.ln());
        flat_params.push(0.5 * ((1.0 + r_c) / (1.0 - r_c)).ln());
        flat_params.push(sc.phi.ln());
    }
    let mut full_mb = market.to_builder();
    EquitySsviSurfaceBuilder::new(
        VolatilityId::new("EQ.VOL.CBOE.SPX.OPT")?,
        "CBOE.SPX.OPT".parse()?,
        spx_id,
        valuation,
        DayCount::Act365F,
        &init_slices,
    )?
    .build(&flat_params, &mut full_mb, &context)?;
    let full_market = full_mb.build()?;

    for sc in &fixture.chain_slices {
        let exp: Date = sc.expiry.parse()?;
        for q in &sc.quotes {
            let q_key = QuoteKey {
                instrument: InstrumentKey::Template(Template {
                    convention: "CBOE.SPX.OPT".parse()?,
                    term: Term::Date(exp),
                    strike: Some(Strike::new(StrikeKind::Absolute, q.strike)?),
                }),
                measure: Measure::LognormalVol,
                side: Side::Mid,
            };
            let call_opt = ListedIndexOption {
                contract_id: "CBOE.SPX.OPT".parse()?,
                expiry: exp,
                strike: q.strike,
                option_type: OptionType::Call,
                contracts: 1.0,
                long: true,
                day_count: DayCount::Act365F,
                volatility_override: None,
                quote_key: q_key.clone(),
            };
            let put_opt = ListedIndexOption {
                option_type: OptionType::Put,
                ..call_opt.clone()
            };
            assert!(
                (*call_opt.price(&full_market, &context)?.pv() - q.call_contract_usd).abs() < 1e-8
            );
            assert!(
                (*put_opt.price(&full_market, &context)?.pv() - q.put_contract_usd).abs() < 1e-8
            );
        }
    }
    Ok(())
}
