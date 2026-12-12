//! End-to-end Phase P5 integration tests across the root facade and asset-class packs:
//! - `FX06`: `evaluate_fx_carry` (including `EmFxRouteStore` onshore/offshore/NDF venues),
//!   `evaluate_fx_vol_relative_value`, `build_fx_vanilla_hedge_set` (`SpotPremiumAdjusted` vs
//!   unadjusted delta), `build_fx_carry_basket`, and `AN07` `HestonModel` vs `LocalStochasticVol`
//!   6M EURUSD knock-out dynamic hedge dispersion;
//! - `RT01`/`RT09`: verified EM OIS conventions (`HKD.HONIA.OIS`, `CNY.FR007.OIS`, `KRW.KOFR.OIS`),
//!   `CachedSwapBookRepricer` incremental e-trading book repricing, and `quote_ois_electronic`;
//! - `AP04` & `AN02`: structured credit `Trade::structured` (`CreditLinkedNote`, `NthToDefaultBasket`,
//!   `CdsIndexTranche`) with calibrated quote risk, lossless `TradeEnvelope` / `BookEnvelope` JSON
//!   round-trips, ISDA/FINOS CDM JSON import (`import_cdm_trade_json`), and FpML 5.x XML import
//!   (`import_fpml_trade_xml`).

use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::Arc;

use tenorquant::data::{
    AsOf, CloseId, ConventionId, CurrencyPair, InputUnit, MarketHistory, Provenance, QuoteStatus,
    SnapshotBuilder, SourceId, Timestamp,
};
use tenorquant::fx::{
    DupireLocalVol, FxDeltaType, FxForwardRollRule, HestonModel, HestonParams, LocalStochasticVol,
    build_fx_carry_basket, build_fx_vanilla_hedge_set, evaluate_fx_carry,
    evaluate_fx_vol_relative_value, fx_vol_surface,
};
use tenorquant::market::{
    ConstantCurve, Curve, CurveId, EM_FX_ROUTES_ID, EmFxRoute, EmFxRouteStore, EmFxRouteStoreKind,
    EmSettlementVenue, FX_RATES_ID, FxRates, FxRatesKind, MarketObjectId,
};
use tenorquant::pricing::{EngineSpec, ModelId, PricingSetup, ProductModelAssignment};
use tenorquant::rates::{
    CachedSwapBookRepricer, ElectronicSwapQuoteSpec, InstrumentConventionCatalogue, Ois, OisTrade,
    quote_ois_electronic,
};
use tenorquant::{
    Book, CopulaConstituentSpec, CreditKeyTemplateSpec, Currency, Date, Market, Quotes,
    RiskOptions, StructuredTemplate, StructuredTemplateSpec, Tenor, Trade, datasets,
    export_book_json, export_trade_json, import_book_json, import_cdm_trade_json,
    import_fpml_trade_xml, import_trade_json, standard_reference_data,
};

#[test]
fn fx06_carry_em_venues_vol_rv_vanilla_hedge_set_carry_basket_and_lsv_ko_hedge_work()
-> Result<(), Box<dyn std::error::Error>> {
    let val = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        val,
        [
            ("USD.SOFR.OIS:3M", 0.0450),
            ("USD.SOFR.OIS:6M", 0.0440),
            ("USD.SOFR.OIS:1Y", 0.0425),
            ("USD.SOFR.OIS:2Y", 0.0410),
            ("USD.SOFR.OIS:5Y", 0.0395),
            ("EUR.ESTR.OIS:3M", 0.0250),
            ("EUR.ESTR.OIS:6M", 0.0245),
            ("EUR.ESTR.OIS:1Y", 0.0240),
            ("EUR.ESTR.OIS:2Y", 0.0235),
            ("EUR.ESTR.OIS:5Y", 0.0230),
            ("GBP.SONIA.OIS:1Y", 0.0440),
            ("GBP.SONIA.OIS:2Y", 0.0420),
            ("GBP.SONIA.OIS:5Y", 0.0400),
            ("JPY.TONA.OIS:3M", 0.0035),
            ("JPY.TONA.OIS:1Y", 0.0050),
            ("FX.SPOT:EURUSD", 1.0850),
            ("FX.SPOT:GBPUSD", 1.2620),
            ("FX.SPOT:USDJPY", 152.00),
            ("FXOPT:EURUSD:3M:ATM", 0.0780),
            ("FXOPT:EURUSD:3M:25RR", -0.0065),
            ("FXOPT:EURUSD:3M:25BF", 0.0022),
            ("FXOPT:EURUSD:1Y:ATM", 0.0840),
            ("FXOPT:EURUSD:1Y:25RR", -0.0090),
            ("FXOPT:EURUSD:1Y:25BF", 0.0030),
            ("FXOPT:USDJPY:3M:ATM", 0.0950),
            ("FXOPT:USDJPY:3M:25RR", -0.0120),
            ("FXOPT:USDJPY:3M:25BF", 0.0035),
            ("FXOPT:USDJPY:1Y:ATM", 0.1020),
            ("FXOPT:USDJPY:1Y:25RR", -0.0140),
            ("FXOPT:USDJPY:1Y:25BF", 0.0040),
        ],
    )?;
    let mkt = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["3M", "6M", "1Y", "2Y", "5Y"])
        .rate_curve("EUR.ESTR.OIS", ["3M", "6M", "1Y", "2Y", "5Y"])
        .rate_curve("GBP.SONIA.OIS", ["1Y", "2Y", "5Y"])
        .rate_curve("JPY.TONA.OIS", ["3M", "1Y"])
        .fx_spot("EURUSD")
        .fx_spot("GBPUSD")
        .fx_spot("USDJPY")
        .fx_vol_surface("EURUSD", ["3M", "1Y"])
        .fx_vol_surface("USDJPY", ["3M", "1Y"])
        .build()?;
    let eng_mkt = mkt.engine_market();
    let eng_ctx = mkt.engine_context();
    let hor = val.add_days(180)?;

    let eurusd = CurrencyPair::new(Currency::from_str("EUR")?, Currency::from_str("USD")?)?;
    let gbpusd = CurrencyPair::new(Currency::from_str("GBP")?, Currency::from_str("USD")?)?;

    // 1. `evaluate_fx_carry`: `SpotUnchanged` realises forward points `(S_0 - F)` whereas `ForwardsRealised` == 0!
    let c_spot = evaluate_fx_carry(
        eurusd,
        hor,
        FxForwardRollRule::SpotUnchanged,
        None,
        eng_mkt,
        eng_ctx,
    )?;
    let c_fwd = evaluate_fx_carry(
        eurusd,
        hor,
        FxForwardRollRule::ForwardsRealised,
        None,
        eng_mkt,
        eng_ctx,
    )?;
    assert!((c_spot.unit_horizon_pnl_quote - (c_spot.spot - c_spot.forward)).abs() < 1e-12);
    assert_eq!(c_fwd.unit_horizon_pnl_quote, 0.0);
    assert!(c_spot.atm_vol.is_some() && c_spot.carry_to_vol.is_some());

    // 2. `EmFxRouteStore` onshore (`CNY`) vs offshore (`CNH`) vs NDF (`KRW`) venue resolution!
    let usd = Currency::from_str("USD")?;
    let cny = Currency::from_str("CNY")?;
    let cnh = Currency::from_str("CNH")?;
    let krw = Currency::from_str("KRW")?;
    let usdcny = CurrencyPair::new(usd, cny)?;
    let usdcnh = CurrencyPair::new(usd, cnh)?;
    let usdkrw = CurrencyPair::new(usd, krw)?;

    let mut em_routes = EmFxRouteStore::new();
    em_routes.insert(EmFxRoute {
        pair: usdcny,
        venue: EmSettlementVenue::OnshoreDeliverable,
        base_curve: CurveId::new("USD.DISC")?,
        quote_curve: CurveId::new("CNY.ONSHORE")?,
    });
    em_routes.insert(EmFxRoute {
        pair: usdcnh,
        venue: EmSettlementVenue::OffshoreDeliverable,
        base_curve: CurveId::new("USD.DISC")?,
        quote_curve: CurveId::new("CNH.OFFSHORE")?,
    });
    em_routes.insert(EmFxRoute {
        pair: usdkrw,
        venue: EmSettlementVenue::NonDeliverable {
            fixing_index: "KFTC.USDKRW.1530.SEL".parse()?,
        },
        base_curve: CurveId::new("USD.DISC")?,
        quote_curve: CurveId::new("KRW.NDF")?,
    });

    let em_mkt = tenorquant::market::Market::<f64>::builder()
        .with_curve(
            CurveId::new("USD.DISC")?,
            Arc::new(ConstantCurve::new(
                val,
                0.045,
                tenorquant::DayCount::Act365F,
            )),
        )?
        .with_curve(
            CurveId::new("CNY.ONSHORE")?,
            Arc::new(ConstantCurve::new(
                val,
                0.018,
                tenorquant::DayCount::Act365F,
            )),
        )?
        .with_curve(
            CurveId::new("CNH.OFFSHORE")?,
            Arc::new(ConstantCurve::new(
                val,
                0.026,
                tenorquant::DayCount::Act365F,
            )),
        )?
        .with_curve(
            CurveId::new("KRW.NDF")?,
            Arc::new(ConstantCurve::new(
                val,
                0.032,
                tenorquant::DayCount::Act365F,
            )),
        )?
        .with_discount_route(usd, usd, CurveId::new("USD.DISC")?)
        .with_discount_route(usd, cny, CurveId::new("USD.DISC")?)
        .with_discount_route(cny, cny, CurveId::new("CNY.ONSHORE")?)
        .with_discount_route(usd, cnh, CurveId::new("USD.DISC")?)
        .with_discount_route(cnh, cnh, CurveId::new("CNH.OFFSHORE")?)
        .with_discount_route(usd, krw, CurveId::new("USD.DISC")?)
        .with_discount_route(krw, krw, CurveId::new("KRW.NDF")?)
        .with_object(
            MarketObjectId::<FxRatesKind>::new(FX_RATES_ID)?,
            FxRates::new(
                BTreeMap::from([(usdcny, 7.20), (usdcnh, 7.23), (usdkrw, 1380.0)]),
                BTreeMap::new(),
            ),
        )
        .with_object(
            MarketObjectId::<EmFxRouteStoreKind>::new(EM_FX_ROUTES_ID)?,
            em_routes,
        )
        .build()?;

    let rep_cny = evaluate_fx_carry(
        usdcny,
        hor,
        FxForwardRollRule::SpotUnchanged,
        Some(0.045),
        &em_mkt,
        eng_ctx,
    )?;
    let rep_krw = evaluate_fx_carry(
        usdkrw,
        hor,
        FxForwardRollRule::SpotUnchanged,
        Some(0.085),
        &em_mkt,
        eng_ctx,
    )?;
    assert_eq!(
        rep_cny.settlement_venue,
        Some(EmSettlementVenue::OnshoreDeliverable)
    );
    assert!(matches!(
        rep_krw.settlement_venue,
        Some(EmSettlementVenue::NonDeliverable { .. })
    ));

    // 3. `evaluate_fx_vol_relative_value` & `build_fx_vanilla_hedge_set` (`EURUSD` premium-adjusted delta!)
    let spot_qk = tenorquant::parse_shorthand_key("FX.SPOT:EURUSD")?;
    let close = CloseId::new("LDN.1600")?;
    let src = SourceId::new("HIST")?;
    let mut snaps = Vec::with_capacity(40);
    for i in 0..40_i32 {
        let d = val.add_days(-45 + i)?;
        let s = 1.08 * (0.004 * ((i as f64) * 0.7).sin()).exp();
        let ts = Timestamp::new(format!("{d}T16:00:00Z"))?;
        snaps.push(
            SnapshotBuilder::new(AsOf {
                date: d,
                close: close.clone(),
            })
            .with_quote(
                spot_qk.clone(),
                s,
                InputUnit::Decimal,
                ts,
                src.clone(),
                QuoteStatus::Synthetic,
            )?
            .build("ref-v1")?,
        );
    }
    let fx_hist = MarketHistory::new(
        "EURUSD.SPOT.HIST",
        Provenance {
            source: "synthetic".into(),
            verified: val,
            notes: None,
        },
        snaps,
    )?;
    let conv_eu = ConventionId::new("FX.EURUSD.OPT")?;
    let conv_jp = ConventionId::new("FX.USDJPY.OPT")?;
    let exp_6m = val.add_days(180)?;
    let del_6m = val.add_days(182)?;
    let vol_rv = evaluate_fx_vol_relative_value(
        &conv_eu, exp_6m, del_6m, &spot_qk, &fx_hist, eng_mkt, eng_ctx,
    )?;
    assert!(vol_rv.implied_atm_vol > 0.0 && vol_rv.realized_vol > 0.0);

    let hedge_eu =
        build_fx_vanilla_hedge_set(&conv_eu, exp_6m, del_6m, 10_000_000.0, eng_mkt, eng_ctx)?;
    let hedge_jp =
        build_fx_vanilla_hedge_set(&conv_jp, exp_6m, del_6m, 10_000_000.0, eng_mkt, eng_ctx)?;
    assert_eq!(hedge_eu.delta_type, FxDeltaType::Spot);
    assert_eq!(hedge_jp.delta_type, FxDeltaType::SpotPremiumAdjusted);
    assert!(
        hedge_eu.put_25d_strike < hedge_eu.atm_strike
            && hedge_eu.atm_strike < hedge_eu.call_25d_strike
    );
    assert!(
        hedge_jp.put_25d_strike < hedge_jp.atm_strike
            && hedge_jp.atm_strike < hedge_jp.call_25d_strike
    );

    // 4. `build_fx_carry_basket` inverse-vol long/short ranking
    let basket = build_fx_carry_basket(
        &[(eurusd, Some(0.08)), (gbpusd, Some(0.09))],
        hor,
        10_000_000.0,
        1,
        eng_mkt,
        eng_ctx,
    )?;
    assert_eq!(basket.len(), 2);
    assert!(basket[0].signed_base_notional > 0.0 && basket[1].signed_base_notional < 0.0);
    assert!((basket[0].abs_risk_weight + basket[1].abs_risk_weight - 1.0).abs() < 1e-12);

    // 5. `AN07` Second-model FX exotic model-risk check: 6M EURUSD Knock-Out Call (`K = 1.085, B = 1.15`)
    //    simulated under `HestonModel` vs `LocalStochasticVol` (`mixing_factor = 0.65`)!
    let dom_c: Arc<dyn Curve<f64>> = Arc::new(ConstantCurve::new(
        val,
        0.044,
        tenorquant::DayCount::Act365F,
    ));
    let for_c: Arc<dyn Curve<f64>> = Arc::new(ConstantCurve::new(
        val,
        0.024,
        tenorquant::DayCount::Act365F,
    ));
    let h_params = HestonParams {
        v0: 0.0068,
        kappa: 2.0,
        theta: 0.0070,
        xi: 0.45,
        rho: -0.55,
    };
    let heston_fx = HestonModel::new(
        ModelId::new("EURUSD.HESTON")?,
        1.085,
        Arc::clone(&dom_c),
        Arc::clone(&for_c),
        h_params.clone(),
    )?;
    let surf_eu = fx_vol_surface(eng_mkt, &eurusd)?;
    let dupire_eu =
        DupireLocalVol::new(ModelId::new("EURUSD.DUPIRE")?, 1.085, dom_c, for_c, surf_eu)?;
    let lsv_fx = LocalStochasticVol::new(ModelId::new("EURUSD.LSV")?, dupire_eu, h_params, 0.65)?;

    let step_times: Vec<f64> = (1..=12).map(|k| 0.5 * (k as f64) / 12.0).collect();
    let hedge_cfg = tenorquant::analytics::DynamicHedgeConfig {
        step_times,
        cash_rate: 0.044,
        spot_carry_yield: 0.024,
        proportional_half_spread: 0.0002,
        paths: 512,
        seed: 2026,
        quasi_random: true,
        antithetic: true,
    };
    let ko_fx_payoff = |spots: &[f64]| {
        if spots.iter().any(|&s| s >= 1.15) {
            0.0
        } else {
            (spots.last().copied().unwrap_or(1.085) - 1.085).max(0.0) * 1_000_000.0
        }
    };
    let rep_heston = tenorquant::analytics::simulate_dynamic_hedge(
        &heston_fx,
        &hedge_cfg,
        (12_000.0, 220_000.0),
        |_, _, s_k, _| if s_k >= 1.15 { 0.0 } else { 220_000.0 },
        ko_fx_payoff,
    )?;
    let rep_lsv = tenorquant::analytics::simulate_dynamic_hedge(
        &lsv_fx,
        &hedge_cfg,
        (12_000.0, 220_000.0),
        |_, _, s_k, _| if s_k >= 1.15 { 0.0 } else { 220_000.0 },
        ko_fx_payoff,
    )?;
    assert!((rep_heston.hedging_pnl_std_dev - rep_lsv.hedging_pnl_std_dev).abs() > 1.0);

    Ok(())
}

#[test]
fn rt01_rt09_em_ois_conventions_cached_book_repricer_and_electronic_quoting()
-> Result<(), Box<dyn std::error::Error>> {
    let ref_data = standard_reference_data()?;

    // 1. Verified APAC/EM OIS conventions (`HKD.HONIA.OIS`, `CNY.FR007.OIS`, `KRW.KOFR.OIS`) are `Verified`!
    for conv_code in ["HKD.HONIA.OIS", "CNY.FR007.OIS", "KRW.KOFR.OIS"] {
        let conv = ref_data.get::<InstrumentConventionCatalogue>(&conv_code.parse()?)?;
        assert_eq!(
            conv.status,
            tenorquant::data::ConventionVerification::Verified,
            "{conv_code} should be Verified"
        );
    }

    // 2. `CachedSwapBookRepricer` matches full `Ois::price` across a 10-swap book to < 1e-8!
    let quotes = datasets::usd_rates_quotes()?;
    let mkt = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y", "10Y"])
        .build()?;
    let eng_mkt = mkt.engine_market();
    let eng_ctx = mkt.engine_context();
    let val = eng_ctx.valuation;
    let usd = Currency::from_str("USD")?;
    let usd_conv = eng_ctx
        .reference_data
        .get::<InstrumentConventionCatalogue>(&"USD.SOFR.OIS".parse()?)?;

    let mut positions = Vec::new();
    for yrs in 1..=10_i32 {
        let ois = Ois::from_convention(
            &usd_conv,
            OisTrade {
                date: val,
                tenor: Tenor::Years(yrs),
                notional: 5_000_000.0,
                fixed_rate: 0.038 + 0.0005 * (yrs as f64),
                currency: usd,
                pay_fixed: yrs % 2 == 0,
            },
            &eng_ctx.reference_data,
        )?;
        let qty = if yrs % 3 == 0 { -1.5 } else { 1.0 };
        positions.push((qty, ois));
    }

    let repricer = CachedSwapBookRepricer::compile(&positions, eng_ctx)?;
    assert!(repricer.unique_date_count() < 45);
    let fast_pv = repricer.reprice(eng_mkt)?;

    let mut exact_pv = 0.0_f64;
    for (qty, ois) in &positions {
        exact_pv += qty * *tenorquant::pricing::Priceable::price(ois, eng_mkt, eng_ctx)?.pv();
    }
    assert!((fast_pv - exact_pv).abs() < 1e-8);

    // 3. `quote_ois_electronic` skews quotes upward in rate when desk is net receive-fixed (`DV01 < 0`)
    let quote_flat = quote_ois_electronic(
        &positions[4].1,
        eng_mkt,
        eng_ctx,
        &ElectronicSwapQuoteSpec {
            current_inventory_dv01: 0.0,
            max_inventory_dv01: 50_000.0,
            risk_aversion_gamma: 1e-5,
            daily_rate_vol_bp: 6.0,
            horizon_days: 0.5,
            base_half_spread_bp: 0.25,
        },
    )?;
    let quote_recv_inv = quote_ois_electronic(
        &positions[4].1,
        eng_mkt,
        eng_ctx,
        &ElectronicSwapQuoteSpec {
            current_inventory_dv01: -30_000.0,
            max_inventory_dv01: 50_000.0,
            risk_aversion_gamma: 1e-5,
            daily_rate_vol_bp: 6.0,
            horizon_days: 0.5,
            base_half_spread_bp: 0.25,
        },
    )?;
    assert!(quote_flat.skew_bp.abs() < 1e-12);
    assert!(quote_recv_inv.skew_bp > 0.0);
    assert!(quote_recv_inv.bid_offer_width_bp > quote_flat.bid_offer_width_bp);

    Ok(())
}

#[test]
fn ap04_structured_credit_front_door_and_an02_envelope_cdm_fpml_interop_work()
-> Result<(), Box<dyn std::error::Error>> {
    let quotes = datasets::g10_cross_currency_quotes()?;
    let mkt = datasets::calibrate_g10_market(&quotes)?;
    let val = mkt.engine_context().valuation;
    let usd = Currency::from_str("USD")?;

    // 1. `AP04` Structured Credit (`CreditLinkedNote`, `NthToDefaultBasket`, `CdsIndexTranche`) via `Trade::structured`
    //    including full calibrated quote risk (`Trade::risk`)!
    let acme_spec = CreditKeyTemplateSpec {
        entity: "ACME".parse()?,
        tier: "SNRFOR".parse()?,
        doc_clause: "XR14".parse()?,
        currency: usd,
    };
    let sched_dates = vec![
        val,
        val.add_days(365)?,
        val.add_days(730)?,
        val.add_days(1095)?,
    ];
    let mut setup = PricingSetup::new("credit-closed-form");
    setup.category_assignments.insert(
        "credit.structured".into(),
        ProductModelAssignment {
            model_id: ModelId::new("MARKET.CURVES")?,
            engine: EngineSpec::ClosedForm,
        },
    );

    let cln_tpl = StructuredTemplate::new(
        "CLN-ACME-3Y",
        "credit.structured",
        setup.clone(),
        StructuredTemplateSpec::CreditLinkedNote {
            reference_credit: acme_spec.clone(),
            reference_recovery: 0.40,
            issuer_credit: None,
            notional: 5_000_000.0,
            coupon_or_spread: 0.0150,
            is_floating_spread: true,
            schedule_dates: sched_dates.clone(),
        },
    );
    let cln_trade = Trade::structured(cln_tpl.clone(), vec![])?
        .desk("StructuredCredit")
        .build()?;
    let cln_val = cln_trade.valuation(&mkt)?;
    let cln_risk = cln_trade.risk(&mkt, RiskOptions::new())?;
    assert!(*cln_val.pv.amount() > 4_500_000.0);
    assert!(!cln_risk.delta.values.is_empty());

    let ntd_tpl = StructuredTemplate::new(
        "FTD-ACME-3Y",
        "credit.structured",
        setup,
        StructuredTemplateSpec::NthToDefaultBasket {
            basket_id: "ACME.SINGLE".into(),
            constituents: vec![CopulaConstituentSpec {
                credit: acme_spec,
                weight: 1.0,
                recovery_rate: 0.40,
            }],
            k: 1,
            correlation: 0.30,
            notional: 5_000_000.0,
            coupon: 0.0100,
            currency: usd,
            schedule_dates: sched_dates,
            is_protection_buyer: true,
        },
    );
    let ntd_trade = Trade::structured(ntd_tpl, vec![])?.build()?;
    assert!(ntd_trade.valuation(&mkt)?.pv.amount().is_finite());

    // 2. `AN02` `TradeEnvelope` & `BookEnvelope` lossless JSON round-trip
    let sample_book = datasets::sample_book()?;
    let book_pv_before = sample_book.valuation(&mkt, usd)?;
    let book_json = export_book_json(&sample_book)?;
    let reimported_book = import_book_json(&book_json)?;
    let book_pv_after = reimported_book.valuation(&mkt, usd)?;
    assert!((*book_pv_before.total.amount() - *book_pv_after.total.amount()).abs() < 1e-10);

    // Structured template inside `TradePayloadSpec::Structured` round-trips cleanly too
    let struct_env = tenorquant::TradeEnvelope {
        schema_version: tenorquant::TRADE_ENVELOPE_SCHEMA_VERSION,
        trade_id: "CLN-ENV-1".into(),
        quantity: 1.0,
        conversion_pair: None,
        metadata: tenorquant::TradeMetadataSpec {
            desk: Some("Credit".into()),
            strategy: None,
            counterparty: Some("BANK_A".into()),
            csa: Some("CSA_USD".into()),
        },
        valuation_policy: None,
        convention_overrides: None,
        payload: tenorquant::TradePayloadSpec::Structured {
            template: Box::new(cln_tpl),
            models: vec![],
        },
    };
    let env_json = struct_env.to_json()?;
    let env_trade = import_trade_json(&env_json)?;
    assert!((*env_trade.valuation(&mkt)?.pv.amount() - *cln_val.pv.amount()).abs() < 1e-10);

    // Single vanilla trade round-trip
    let ois_t = Trade::ois("IRS-RT", "USD.SOFR.OIS", "5Y")
        .notional(10_000_000.0)
        .fixed_rate(0.039)
        .build()?;
    let ois_json = export_trade_json(&ois_t)?;
    let ois_back = import_trade_json(&ois_json)?;
    assert!(
        (*ois_t.valuation(&mkt)?.pv.amount() - *ois_back.valuation(&mkt)?.pv.amount()).abs()
            < 1e-10
    );

    // 3. ISDA / FINOS CDM JSON subset import (`import_cdm_trade_json`)
    let cdm_irs = import_cdm_trade_json(
        r#"{
          "tradeId": "CDM-IRS-01",
          "counterparty": "DEALER_X",
          "payout": {
            "payoutType": "interestRateSwap",
            "convention": "USD.SOFR.OIS",
            "tenor": "5Y",
            "notional": 10000000.0,
            "fixedRate": 0.039,
            "payFixed": true
          }
        }"#,
    )?;
    assert!(
        (*cdm_irs.valuation(&mkt)?.pv.amount() - *ois_t.valuation(&mkt)?.pv.amount()).abs() < 1e-10
    );

    let cdm_fx = import_cdm_trade_json(
        r#"{
          "tradeId": "CDM-FX-01",
          "payout": {
            "payoutType": "fxForward",
            "pair": "EUR/USD",
            "settlementOrTenor": "6M",
            "baseNotional": 2000000.0,
            "forwardRate": 1.095
          }
        }"#,
    )?;
    assert!(cdm_fx.valuation(&mkt)?.pv.amount().is_finite());

    let cdm_cds = import_cdm_trade_json(
        r#"{
          "tradeId": "CDM-CDS-01",
          "payout": {
            "payoutType": "creditDefaultSwap",
            "creditId": "ACME.SNRFOR.USD.XR14",
            "maturityOrTenor": "2031-12-20",
            "notional": 5000000.0,
            "runningCoupon": 0.01,
            "protectionBuyer": true
          }
        }"#,
    )?;
    assert!(cdm_cds.valuation(&mkt)?.pv.amount().is_finite());
    assert!(import_cdm_trade_json(r#"{"tradeId": "", "payout": {}}"#).is_err());

    // 4. FpML 5.x XML subset import (`import_fpml_trade_xml`)
    let fpml_swap = import_fpml_trade_xml(
        r#"<dataDocument fpmlVersion="5-12">
             <trade>
               <tradeId>FPML-IRS-01</tradeId>
               <swap>
                 <convention>USD.SOFR.OIS</convention>
                 <tenor>5Y</tenor>
                 <notional>10000000.0</notional>
                 <fixedRate>0.039</fixedRate>
                 <payFixed>true</payFixed>
               </swap>
             </trade>
           </dataDocument>"#,
    )?;
    assert!(
        (*fpml_swap.valuation(&mkt)?.pv.amount() - *ois_t.valuation(&mkt)?.pv.amount()).abs()
            < 1e-10
    );

    let fpml_fx = import_fpml_trade_xml(
        r#"<dataDocument fpmlVersion="5-12">
             <trade>
               <tradeId>FPML-FX-01</tradeId>
               <fxSingleLeg>
                 <currencyPair>EUR/USD</currencyPair>
                 <valueDate>6M</valueDate>
                 <baseNotional>2000000.0</baseNotional>
                 <exchangeRate>1.095</exchangeRate>
               </fxSingleLeg>
             </trade>
           </dataDocument>"#,
    )?;
    assert!(
        (*fpml_fx.valuation(&mkt)?.pv.amount() - *cdm_fx.valuation(&mkt)?.pv.amount()).abs()
            < 1e-10
    );

    let fpml_cds = import_fpml_trade_xml(
        r#"<dataDocument fpmlVersion="5-12">
             <trade>
               <tradeId>FPML-CDS-01</tradeId>
               <creditDefaultSwap>
                 <referenceEntity>ACME.SNRFOR.USD.XR14</referenceEntity>
                 <scheduledTerminationDate>2031-12-20</scheduledTerminationDate>
                 <notional>5000000.0</notional>
                 <fixedRate>0.01</fixedRate>
                 <protectionBuyer>true</protectionBuyer>
               </creditDefaultSwap>
             </trade>
           </dataDocument>"#,
    )?;
    assert!(
        (*fpml_cds.valuation(&mkt)?.pv.amount() - *cdm_cds.valuation(&mkt)?.pv.amount()).abs()
            < 1e-10
    );
    assert!(import_fpml_trade_xml("<broken>").is_err());

    let combined = Book::new(vec![cdm_irs, fpml_fx, fpml_cds])?;
    assert!(combined.valuation(&mkt, usd)?.total.amount().is_finite());

    Ok(())
}
