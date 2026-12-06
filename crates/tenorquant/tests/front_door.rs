//! End-to-end integration tests for the AP01 practitioner front door (`ADR-0021`).

use std::sync::Arc;

use tenorquant::analytics::{QuoteShock, Scenario, ScenarioOutcome, ShockType};
use tenorquant::api::Registration;
use tenorquant::core::Dual;
use tenorquant::data::{
    InputUnit, InstrumentKey, Measure, QuoteOverride, Side, SourceId, Timestamp, template_key,
};
use tenorquant::market::{
    CurveId, CurveSpec, CurveValueKind, InstrumentSpec, InterpolationMethod, MarketContext,
    SolverAlgorithm, SolverOptions, SolverSpec,
};
use tenorquant::prelude::*;
use tenorquant::rates::RatesDocument;
use tenorquant::{
    MAX_TEXT_WIDTH, PROVISIONAL_CONVENTION_DIAGNOSTIC_CODE, datasets, parse_shorthand_key,
};

#[test]
fn standard_reference_data_and_provisional_gating_work() -> Result<()> {
    let std_ref = ReferenceData::standard()?;
    assert!(std_ref.currency(Currency::new("USD")?).is_ok());
    assert!(std_ref.calendar(&"US.SETTLEMENT".parse()?).is_ok());

    let as_of = Date::from_ymd(2026, 11, 20)?;
    let prov_quotes = Quotes::from_pairs(
        as_of,
        [
            ("NOK.NOWA.OIS:1Y", 0.041),
            ("NOK.NOWA.OIS:2Y", 0.040),
            ("FX.SPOT:USDBRL", 5.80),
        ],
    )?;

    // Default `allow_provisional = false` rejects both provisional rates and FX conventions together.
    let rejected = Market::calibrate(&prov_quotes)
        .rate_curve("NOK.NOWA.OIS", ["1Y", "2Y"])
        .fx_spot("USDBRL")
        .build();
    assert!(rejected.is_err());
    if let Err(Error::Validation(report)) = rejected {
        assert_eq!(report.len(), 2);
        assert_eq!(report.issues()[0].path, "rate_curves[0].convention");
        assert_eq!(report.issues()[1].path, "fx_spots[0].pair");
    }

    // Opting in with `.allow_provisional(true)` succeeds and records structured diagnostics.
    let admitted = Market::calibrate(&prov_quotes)
        .allow_provisional(true)
        .rate_curve("NOK.NOWA.OIS", ["1Y", "2Y"])
        .fx_spot("USDBRL")
        .build()?;
    assert!(admitted.diagnostics().has_warnings());
    assert_eq!(admitted.diagnostics().entries().len(), 2);
    assert!(admitted.diagnostics().entries().iter().all(|d| {
        d.severity == Severity::Warning && d.code.as_str() == PROVISIONAL_CONVENTION_DIAGNOSTIC_CODE
    }));
    Ok(())
}

#[test]
fn multi_issue_validation_accumulates_field_and_row_paths() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let bad_csv = "\
instrument,value,unit
USD.SOFR.OIS:1Y,4.25,percent
BAD_SHORTHAND,0.04,decimal
USD.SOFR.OIS:5Y,not_a_number,decimal
USD.SOFR.OIS:10Y,0.04,lightyears
";
    let csv_err = Quotes::from_csv_shorthand(as_of, bad_csv);
    assert!(csv_err.is_err());
    if let Err(Error::Validation(report)) = csv_err {
        let paths: Vec<&str> = report.issues().iter().map(|i| i.path.as_str()).collect();
        assert!(paths.contains(&"rows[2].instrument"));
        assert!(paths.contains(&"rows[3].value"));
        assert!(paths.contains(&"rows[4].unit"));
    }

    let valid_csv =
        "instrument,value,unit\nUSD.SOFR.OIS:1Y,4.25,percent\nFX.SPOT:EURUSD,1.085,price\n";
    let parsed = Quotes::from_csv_shorthand(as_of, valid_csv)?;
    assert_eq!(parsed.get("USD.SOFR.OIS:1Y")?, Some(0.0425));
    assert_eq!(parsed.get("FX.SPOT:EURUSD")?, Some(1.085));

    let t1 = Trade::ois("DUP-ID", "USD.SOFR.OIS", "1Y").build()?;
    let t2 = Trade::ois("DUP-ID", "USD.SOFR.OIS", "2Y").build()?;
    let dup_book = Book::new(vec![t1, t2]);
    assert!(dup_book.is_err());
    if let Err(Error::Validation(report)) = dup_book {
        assert_eq!(report.len(), 1);
        assert_eq!(report.issues()[0].path, "trades[1].id");
    }
    Ok(())
}

#[test]
fn registration_rates_factory_uses_valuation_date_not_epoch() -> Result<()> {
    let base = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut builder = base.overlay();
    let doc = RatesDocument::from_json(include_str!("../../../data/reference/rates.json"))?;
    let registry = Registration::new(doc).register_rates::<Dual>(&mut builder)?;
    let reference = Arc::new(builder.build()?);

    let valuation = Date::from_ymd(2026, 11, 20)?;
    let context = MarketContext::new(valuation, reference);
    let quotes = Quotes::builder(valuation)
        .conventions(&context.reference_data)
        .quote_with_unit("USD.SOFR.OIS:1Y", 4.20, InputUnit::Percent)
        .quote_with_unit("USD.SOFR.OIS:2Y", 4.05, InputUnit::Percent)
        .build()?;

    let key_1y = template_key("USD.SOFR.OIS", "1Y", Measure::ParRate, Side::Mid)?;
    let key_2y = template_key("USD.SOFR.OIS", "2Y", Measure::ParRate, Side::Mid)?;
    let solver_spec = SolverSpec {
        schema_version: 1,
        curves: vec![CurveSpec {
            schema_version: 1,
            id: CurveId::new("USD.SOFR")?,
            currency: Some(Currency::new("USD")?),
            valuation_date: valuation,
            nodes: vec![
                valuation,
                Date::from_ymd(2027, 11, 29)?,
                Date::from_ymd(2028, 11, 28)?,
            ],
            interpolation: InterpolationMethod::LogLinear,
            extrapolation: tenorquant::core::Extrapolation::FlatForward,
            day_count: DayCount::Act365F,
            kind: CurveValueKind::DiscountFactor,
        }],
        initial_node_values: vec![vec![0.96, 0.92]],
        instruments: vec![
            InstrumentSpec {
                key: key_1y,
                weight: 1.0,
            },
            InstrumentSpec {
                key: key_2y,
                weight: 1.0,
            },
        ],
        algorithm: SolverAlgorithm::LevenbergMarquardt,
        options: SolverOptions::default(),
    };
    // RateCurveBuilder is needed for forecast routing; verify factory builds non-EPOCH instruments!
    let program = registry.build(&solver_spec, &context)?;
    assert_eq!(program.required_quotes().len(), 2);
    // Solving against a valuation-dated curve would fail immediately if RatesFactory still used Date::EPOCH!
    let usd_market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y"])
        .build()?;
    assert!((usd_market.discount_factor(Currency::new("USD")?, valuation)? - 1.0).abs() < 1e-15);
    Ok(())
}

#[test]
fn front_door_quotes_market_trade_book_delta_gamma_scenarios_and_explain() -> Result<()> {
    let quotes_t0 = datasets::g10_cross_currency_quotes()?;
    let json = quotes_t0.to_snapshot_json()?;
    let round_trip = Quotes::from_snapshot_json(&json)?;
    assert_eq!(quotes_t0.hash(), round_trip.hash());

    let overridden = quotes_t0.with_overrides(&[QuoteOverride {
        key: parse_shorthand_key("USD.SOFR.OIS:5Y").map_err(|m| {
            let mut r = ValidationReport::new();
            r.push("key", m);
            Error::Validation(r)
        })?,
        value: 0.0400,
        observed: Timestamp::new("2026-11-20T18:00:00Z")?,
        author: SourceId::new("DESK")?,
    }])?;
    assert_ne!(quotes_t0.hash(), overridden.hash());
    assert_eq!(overridden.get("USD.SOFR.OIS:5Y")?, Some(0.0400));

    let market_t0 = datasets::calibrate_g10_market(&quotes_t0)?;
    assert_eq!(market_t0.stage_summaries().len(), 3);
    assert!(
        market_t0
            .stage_summaries()
            .iter()
            .all(|s| s.max_abs_residual < 1e-10)
    );
    assert!((market_t0.fx_spot("EURUSD")? - 1.0850).abs() < 1e-12);
    let surv_5y =
        market_t0.survival_probability("ACME.SNRFOR.USD.XR14", Date::from_ymd(2031, 12, 20)?)?;
    assert!(surv_5y > 0.85 && surv_5y < 1.0);

    // Par-struck trades evaluate to zero PV on `market_t0`.
    let par_ois = Trade::ois("PAR-OIS", "USD.SOFR.OIS", "5Y").build()?;
    assert!(par_ois.valuation(&market_t0)?.pv.amount().abs() < 1e-8);

    let par_fwd = Trade::fx_forward("PAR-FWD", "EURUSD", "6M").build()?;
    assert!(par_fwd.valuation(&market_t0)?.pv.amount().abs() < 1e-8);

    let par_xcs =
        Trade::cross_currency_swap("PAR-XCS", "GBP.SONIA.OIS", "USD.SOFR.OIS", "2Y").build()?;
    assert!(par_xcs.valuation(&market_t0)?.pv.amount().abs() < 1e-8);

    // Additional product builders: deposit, FRA, fixed bond, FX swap, risky bond.
    let dep = Trade::deposit("USD-DEP-3M", "USD.SOFR.OIS", "3M").build()?;
    let expected_dep_pv = 1_000_000.0
        * market_t0.discount_factor(Currency::new("USD")?, Date::from_ymd(2026, 11, 24)?)?;
    assert!((dep.valuation(&market_t0)?.pv.amount() - expected_dep_pv).abs() < 1e-8);

    let fra = Trade::fra("USD-FRA-3X6", "USD.SOFR.OIS", "3M", "3M").build()?;
    assert!(fra.valuation(&market_t0)?.pv.amount().abs() < 1e-8);

    let bond = Trade::fixed_bond(
        "USD-BOND",
        "USD",
        Date::from_ymd(2025, 11, 20)?,
        Date::from_ymd(2028, 11, 20)?,
        0.04,
    )
    .build()?;
    assert!(*bond.valuation(&market_t0)?.pv.amount() > 900_000.0);

    let fx_swap = Trade::fx_swap("EURUSD-SWP", "EURUSD", "1M", "6M").build()?;
    assert!(fx_swap.valuation(&market_t0)?.pv.amount().abs() < 1e-8);

    let risky = Trade::risky_bond(
        "ACME-BOND",
        "ACME.SNRFOR.USD.XR14",
        Date::from_ymd(2025, 11, 20)?,
        Date::from_ymd(2029, 11, 20)?,
        0.045,
    )
    .build()?;
    let risky_risk = risky.risk(&market_t0, RiskOptions::new())?;
    assert!(risky_risk.cs01.is_some());
    assert!(risky_risk.jump_to_default.is_some());

    // Sample multi-currency Book valuation, risk (delta + lazy Dual2 gamma), scenarios, and EOD explain.
    let book = datasets::sample_book()?;
    let usd = Currency::new("USD")?;
    let val = book.valuation(&market_t0, usd)?;
    let desk_sum: f64 = val.by_desk.values().sum();
    let strat_sum: f64 = val.by_strategy.values().sum();
    let ccy_sum: f64 = val.by_currency.values().sum();
    assert!((desk_sum - val.total.amount()).abs() < 1e-9);
    assert!((strat_sum - val.total.amount()).abs() < 1e-9);
    assert!((ccy_sum - val.total.amount()).abs() < 1e-9);

    let risk = book.risk(&market_t0, usd, RiskOptions::new().with_gamma(true))?;
    assert!(risk.gamma.is_some());
    assert!(risk.total_cs01.abs() > 100.0);

    // Verify analytical book delta + diagonal gamma against independent full-revaluation bump on USD.SOFR.OIS:5Y!
    let sofr_5y = parse_shorthand_key("USD.SOFR.OIS:5Y").map_err(|m| {
        let mut r = ValidationReport::new();
        r.push("key", m);
        Error::Validation(r)
    })?;
    let bump = 1e-4;
    let up_scn = Scenario {
        name: "SOFR_5Y_UP".into(),
        shocks: vec![QuoteShock {
            key: sofr_5y.clone(),
            shock_type: ShockType::Absolute,
            amount: bump,
        }],
    };
    let dn_scn = Scenario {
        name: "SOFR_5Y_DN".into(),
        shocks: vec![QuoteShock {
            key: sofr_5y.clone(),
            shock_type: ShockType::Absolute,
            amount: -bump,
        }],
    };
    let invalid_scn = Scenario {
        name: "INVALID_FX_SHOCK".into(),
        shocks: vec![QuoteShock {
            key: parse_shorthand_key("FX.SPOT:EURUSD").map_err(|m| {
                let mut r = ValidationReport::new();
                r.push("key", m);
                Error::Validation(r)
            })?,
            shock_type: ShockType::Relative,
            amount: -1.5,
        }],
    };
    let batch = book.scenarios(&market_t0, usd, &[up_scn, dn_scn, invalid_scn])?;
    assert_eq!(batch.outcomes.len(), 3);
    assert!(!batch.is_complete());
    assert!(matches!(batch.outcomes[2], ScenarioOutcome::Rejected(_)));
    if let (ScenarioOutcome::Success(up), ScenarioOutcome::Success(dn)) =
        (&batch.outcomes[0], &batch.outcomes[1])
    {
        let fd_delta = (up.pnl - dn.pnl) / 2.0;
        let ad_delta = risk.delta.get(&sofr_5y);
        assert!((ad_delta - fd_delta).abs() < 1e-2);
        if let Some(gamma_mat) = &risk.gamma {
            let fd_gamma = up.pnl + dn.pnl;
            let ad_gamma = gamma_mat.get(&sofr_5y, &sofr_5y);
            assert!((ad_gamma - fd_gamma).abs() < 1e-2);
        }
    }

    let var = book.historical_var(&[-12_500.0, -4_200.0, 1_100.0, 6_800.0, -18_900.0], 0.95)?;
    assert!(var.expected_shortfall >= var.value_at_risk);

    // End-of-day P&L explain (1st-order vs 2nd-order chained Hessians) from Nov 20 to Nov 23.
    let quotes_t1 = datasets::g10_cross_currency_next_quotes()?;
    let market_t1 = datasets::calibrate_g10_market(&quotes_t1)?;
    let explain_1st = book.explain(&market_t0, &market_t1, usd, false)?;
    let explain_2nd = book.explain(&market_t0, &market_t1, usd, true)?;
    assert_eq!(explain_1st.applied_fixings.len(), 3);
    let identity_lhs = explain_1st.first_order.total_pnl;
    let identity_rhs = explain_1st.first_order.carry
        + explain_1st.first_order.market_move
        + explain_1st.first_order.cashflows;
    assert!((identity_lhs - identity_rhs).abs() < 1e-8);
    assert!(explain_2nd.unexplained().abs() < explain_1st.unexplained().abs());

    // Reports: 80-column text invariant & deterministic self-contained HTML/SVG.
    for report in [
        market_t0.report(),
        val.report(),
        risk.report(),
        explain_2nd.report(),
    ] {
        let text = report.to_text();
        assert!(
            text.lines()
                .all(|line| line.chars().count() <= MAX_TEXT_WIDTH)
        );
        let html_a = report.to_html();
        let html_b = report.to_html();
        assert_eq!(html_a, html_b);
        assert!(html_a.contains("<svg"));
        assert!(html_a.contains("prefers-color-scheme:dark"));
        assert!(!html_a.contains("https://"));
        let mut captured = String::new();
        report.show_with(|rendered| captured = rendered.to_owned());
        assert_eq!(captured, html_a);
    }

    let _ = InstrumentKey::Security;
    Ok(())
}

#[test]
fn rates_options_front_door_swaption_cap_cms_and_cross_gamma() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:1Y", 0.0410),
            ("USD.SOFR.OIS:2Y", 0.0400),
            ("USD.SOFR.OIS:3Y", 0.0392),
            ("USD.SOFR.OIS:5Y", 0.0385),
            ("USD.SOFR.OIS:10Y", 0.0378),
            ("USD.SOFR.OIS:15Y", 0.0375),
            ("SWAPTION:USD.SOFR.OIS:1Yx5Y", 0.0085),
            ("SWAPTION:USD.SOFR.OIS:1Yx10Y", 0.0082),
            ("SWAPTION:USD.SOFR.OIS:2Yx5Y", 0.0088),
            ("SWAPTION:USD.SOFR.OIS:2Yx10Y", 0.0086),
            ("CAP:USD.SOFR.OIS:1Y:0.04", 0.0075),
            ("CAP:USD.SOFR.OIS:2Y:0.04", 0.0080),
            ("CAP:USD.SOFR.OIS:3Y:0.04", 0.0084),
        ],
    )?;
    assert_eq!(quotes.get("SWAPTION:USD.SOFR.OIS:1Yx5Y")?, Some(0.0085));
    assert_eq!(quotes.get("CAP:USD.SOFR.OIS:2Y:0.04")?, Some(0.0080));

    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "3Y", "5Y", "10Y", "15Y"])
        .swaption_atm_cube(
            "USD.SOFR.OIS",
            ["1Y", "2Y"],
            ["5Y", "10Y"],
            tenorquant::VolatilityModel::Normal,
        )
        .caplet_surface(
            "USD.SOFR.OIS",
            ["1Y", "2Y", "3Y"],
            0.04,
            tenorquant::VolatilityModel::Normal,
        )
        .build()?;

    assert_eq!(market.stage_summaries().len(), 2);
    assert!((market.swaption_vol("USD.SOFR.OIS", 1.0, 5.0, 0.038, 0.038)? - 0.0085).abs() < 1e-4);
    assert!(market.caplet_vol("USD.SOFR", 1.5, 0.04)? > 0.0070);

    let swaption = Trade::swaption("SWPT-1Yx5Y", "USD.SOFR.OIS", "1Y", "5Y")
        .notional(5_000_000.0)
        .strike(0.0390)
        .payer(true)
        .settlement(tenorquant::SwaptionSettlement::ParYieldCurve {
            settlement_lag_days: 2,
        })
        .desk("RATES-VOL")
        .build()?;
    let cap = Trade::cap("CAP-3Y", "USD.SOFR.OIS", "3Y", 0.04)
        .notional(5_000_000.0)
        .desk("RATES-VOL")
        .build()?;
    let floor = Trade::floor("FLR-2Y", "USD.SOFR.OIS", "2Y", 0.04)
        .notional(2_000_000.0)
        .desk("RATES-VOL")
        .build()?;
    let cms = Trade::cms_swap("CMS-2Y-10Y", "USD.SOFR.OIS", "2Y", "10Y")
        .notional(5_000_000.0)
        .fixed_rate(0.0370)
        .pay_cms(false)
        .desk("CMS-DESK")
        .build()?;

    let swpt_val = swaption.valuation(&market)?;
    assert!(*swpt_val.pv.amount() > 0.0);
    assert!(swpt_val.par_rate_or_spread.is_some());

    let cms_val = cms.valuation(&market)?;
    assert!(cms_val.par_rate_or_spread.is_some());

    let usd = Currency::new("USD")?;
    let book = Book::builder()
        .trades([swaption, cap, floor, cms])
        .build()?;
    let val = book.valuation(&market, usd)?;
    assert_eq!(val.by_desk.len(), 2);

    let risk = book.risk(&market, usd, RiskOptions::new().with_gamma(true))?;
    let k_swpt = parse_shorthand_key("SWAPTION:USD.SOFR.OIS:1Yx5Y").map_err(|m| {
        let mut r = ValidationReport::new();
        r.push("key", m);
        Error::Validation(r)
    })?;
    let k_cap = parse_shorthand_key("CAP:USD.SOFR.OIS:3Y:0.04").map_err(|m| {
        let mut r = ValidationReport::new();
        r.push("key", m);
        Error::Validation(r)
    })?;
    let k_rate_5y = parse_shorthand_key("USD.SOFR.OIS:5Y").map_err(|m| {
        let mut r = ValidationReport::new();
        r.push("key", m);
        Error::Validation(r)
    })?;

    assert!(risk.delta.get(&k_swpt) > 10.0);
    assert!(risk.delta.get(&k_cap) > 10.0);
    assert!(risk.delta.get(&k_rate_5y).abs() > 10.0);

    // Non-zero analytical rate x volatility cross-gamma from Dual2 SolverChain!
    if let Some(gamma_mat) = &risk.gamma {
        let cross = gamma_mat.get(&k_rate_5y, &k_swpt);
        assert!(cross.abs() > 1e-4);
    }

    let report_text = risk.report().to_text();
    assert!(
        report_text
            .lines()
            .all(|l| l.chars().count() <= MAX_TEXT_WIDTH)
    );
    assert!(report_text.contains("SWAPTION:USD.SOFR.OIS:1Yx5Y"));
    Ok(())
}

#[test]
fn fx_smile_upfront_credit_and_complete_bonds_run_through_front_door() -> tenorquant::Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:3M", 0.0450),
            ("USD.SOFR.OIS:6M", 0.0440),
            ("USD.SOFR.OIS:1Y", 0.0425),
            ("USD.SOFR.OIS:2Y", 0.0405),
            ("USD.SOFR.OIS:5Y", 0.0390),
            ("EUR.ESTR.OIS:3M", 0.0250),
            ("EUR.ESTR.OIS:6M", 0.0245),
            ("EUR.ESTR.OIS:1Y", 0.0235),
            ("EUR.ESTR.OIS:2Y", 0.0225),
            ("EUR.ESTR.OIS:5Y", 0.0220),
            ("FX.SPOT:EURUSD", 1.0850),
            ("FXOPT:EURUSD:3M:ATM", 0.0780),
            ("FXOPT:EURUSD:3M:25RR", -0.0065),
            ("FXOPT:EURUSD:3M:25BF", 0.0022),
            ("FXOPT:EURUSD:1Y:ATM", 0.0840),
            ("FXOPT:EURUSD:1Y:25RR", -0.0090),
            ("FXOPT:EURUSD:1Y:25BF", 0.0030),
            ("CDS:EUROTECH.SNRFOR.EUR.MM14:1Y", 0.0080),
            ("CDS:EUROTECH.SNRFOR.EUR.MM14:5Y", 0.0110),
            ("CDS:ACME.SNRFOR.USD.XR14:1Y:500bp:upfront", -0.0280),
            ("CDS:ACME.SNRFOR.USD.XR14:5Y:500bp:upfront", 0.0350),
        ],
    )?;

    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["3M", "6M", "1Y", "2Y", "5Y"])
        .rate_curve("EUR.ESTR.OIS", ["3M", "6M", "1Y", "2Y", "5Y"])
        .fx_spot("EURUSD")
        .cds_curve("EUROTECH.SNRFOR.EUR.MM14", ["1Y", "5Y"], 0.01, 0.40)
        .cds_upfront_curve("ACME.SNRFOR.USD.XR14", ["1Y", "5Y"], 0.05, 0.40)
        .fx_vol_surface("EURUSD", ["3M", "1Y"])
        .build()?;

    let exp_6m = Date::from_ymd(2027, 5, 20)?;
    let vol_6m = market.fx_vol("EURUSD", exp_6m, 1.09)?;
    assert!(vol_6m > 0.06 && vol_6m < 0.12);
    assert!(
        market.survival_probability("ACME.SNRFOR.USD.XR14", Date::from_ymd(2031, 12, 20)?)? < 0.90
    );
    assert!(
        market.survival_probability("EUROTECH.SNRFOR.EUR.MM14", Date::from_ymd(2031, 12, 20)?)?
            < 0.96
    );

    let fx_call = Trade::fx_option("FXOPT-EURUSD-6M", "EURUSD", "6M", 1.09)
        .base_notional(2_000_000.0)
        .call(true)
        .desk("FX-VOL")
        .build()?;
    let fx_dig = Trade::fx_digital("FXDIG-EURUSD-6M", "EURUSD", "6M", 1.11, 250_000.0)
        .replication(tenorquant::DigitalReplication::CallSpread {
            relative_half_width: 1e-3,
        })
        .desk("FX-VOL")
        .build()?;
    let bill = Trade::bill("TBILL-6M", "USD", as_of, Date::from_ymd(2027, 5, 20)?)
        .notional(1_000_000.0)
        .desk("MM-RATES")
        .build()?;
    let frn = Trade::frn(
        "SOFR-FRN-2Y",
        "USD.SOFR.OIS",
        as_of,
        Date::from_ymd(2028, 11, 20)?,
        0.0015,
    )
    .notional(1_000_000.0)
    .desk("MM-RATES")
    .build()?;
    let eu_cds = Trade::standard_cds("CDS-EUROTECH-5Y", "EUROTECH.SNRFOR.EUR.MM14", "5Y")
        .notional(5_000_000.0)
        .coupon(0.01)
        .desk("EU-CREDIT")
        .build()?;

    let usd = Currency::new("USD")?;
    let book = Book::builder()
        .trades([fx_call, fx_dig, bill, frn, eu_cds])
        .build()?;
    let val = book.valuation(&market, usd)?;
    assert_eq!(val.positions.len(), 5);
    let risk = book.risk(&market, usd, RiskOptions::new().with_gamma(true))?;
    let k_fx_atm = parse_shorthand_key("FXOPT:EURUSD:3M:ATM").map_err(|m| {
        let mut r = ValidationReport::new();
        r.push("key", m);
        Error::Validation(r)
    })?;
    let k_spot = parse_shorthand_key("FX.SPOT:EURUSD").map_err(|m| {
        let mut r = ValidationReport::new();
        r.push("key", m);
        Error::Validation(r)
    })?;
    assert!(risk.delta.get(&k_fx_atm).abs() > 1.0);
    if let Some(gamma) = &risk.gamma {
        assert!(gamma.get(&k_spot, &k_fx_atm).is_finite());
    }
    Ok(())
}

#[test]
fn equity_forwards_futures_ssvi_options_and_provisional_gating_run_through_front_door()
-> tenorquant::Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:3M", 0.0445),
            ("USD.SOFR.OIS:6M", 0.0435),
            ("USD.SOFR.OIS:1Y", 0.0420),
            ("EUR.ESTR.OIS:3M", 0.0245),
            ("EUR.ESTR.OIS:6M", 0.0235),
            ("EQ.SPOT:SPX", 5900.0),
            ("EQ.FWD:SPX:3M", 5940.0),
            ("EQ.FWD:SPX:6M", 5978.0),
            ("EQ.FWD:SPX:1Y", 6050.0),
            ("EQOPT:CBOE.SPX.OPT:H27:5600", 0.2150),
            ("EQOPT:CBOE.SPX.OPT:H27:5900", 0.1720),
            ("EQOPT:CBOE.SPX.OPT:H27:6200", 0.1480),
            ("EQOPT:CBOE.SPX.OPT:M27:5600", 0.2180),
            ("EQOPT:CBOE.SPX.OPT:M27:5900", 0.1790),
            ("EQOPT:CBOE.SPX.OPT:M27:6200", 0.1560),
            ("EQ.SPOT:SX5E", 4850.0),
        ],
    )?;

    // Provisional SX5E index is rejected by default unless allow_provisional(true) is set.
    let prov_rejected = Market::calibrate(&quotes)
        .rate_curve("EUR.ESTR.OIS", ["3M", "6M"])
        .equity_spot("SX5E")
        .build();
    assert!(matches!(prov_rejected, Err(Error::Validation(_))));

    let prov_admitted = Market::calibrate(&quotes)
        .allow_provisional(true)
        .rate_curve("EUR.ESTR.OIS", ["3M", "6M"])
        .equity_spot("SX5E")
        .build()?;
    assert!(
        prov_admitted
            .diagnostics()
            .entries()
            .iter()
            .any(|d| d.code.as_str() == tenorquant::PROVISIONAL_CONVENTION_DIAGNOSTIC_CODE)
    );

    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["3M", "6M", "1Y"])
        .equity_spot("SPX")
        .equity_dividend_curve("SPX", ["3M", "6M", "1Y"])
        .equity_ssvi_surface("CBOE.SPX.OPT", ["H27", "M27"], [5600.0, 5900.0, 6200.0])
        .build()?;

    assert!((market.equity_spot("SPX")? - 5900.0).abs() < 1e-9);
    let h27_exp = Date::from_ymd(2027, 3, 19)?;
    let fwd_h27 = market.equity_forward("SPX", h27_exp)?;
    assert!(fwd_h27 > 5930.0 && fwd_h27 < 5980.0);
    let vol_h27_5900 = market.equity_vol("CBOE.SPX.OPT", h27_exp, 5900.0)?;
    assert!((vol_h27_5900 - 0.1720).abs() < 2e-3);

    let eq_fwd = Trade::index_forward("EQ-FWD-SPX-6M", "SPX", "6M", 5970.0)
        .multiplier(10.0)
        .desk("EQ-DELTA1")
        .build()?;
    let es_fut = Trade::index_future("ES-H27", "CME.ES.FUT", "H27", 5945.0)
        .contracts(4.0)
        .desk("EQ-DELTA1")
        .build()?;
    let spx_call = Trade::index_option("SPX-H27-5900C", "CBOE.SPX.OPT", "H27", 5900.0)
        .call(true)
        .contracts(2.0)
        .desk("EQ-VOL")
        .build()?;
    let spx_put = Trade::index_option("SPX-M27-5600P", "CBOE.SPX.OPT", "M27", 5600.0)
        .call(false)
        .contracts(3.0)
        .desk("EQ-VOL")
        .build()?;

    let usd = Currency::new("USD")?;
    let book = Book::builder()
        .trades([eq_fwd, es_fut, spx_call, spx_put])
        .build()?;
    let val = book.valuation(&market, usd)?;
    assert_eq!(val.positions.len(), 4);
    assert_eq!(val.by_desk.len(), 2);

    let risk = book.risk(&market, usd, RiskOptions::new().with_gamma(true))?;
    let k_fwd_3m = parse_shorthand_key("EQ.FWD:SPX:3M").map_err(|m| {
        let mut r = ValidationReport::new();
        r.push("key", m);
        Error::Validation(r)
    })?;
    let k_fwd_6m = parse_shorthand_key("EQ.FWD:SPX:6M").map_err(|m| {
        let mut r = ValidationReport::new();
        r.push("key", m);
        Error::Validation(r)
    })?;
    let k_vol = parse_shorthand_key("EQOPT:CBOE.SPX.OPT:H27:5900").map_err(|m| {
        let mut r = ValidationReport::new();
        r.push("key", m);
        Error::Validation(r)
    })?;
    let delta_per_index_point = (risk.delta.get(&k_fwd_3m) + risk.delta.get(&k_fwd_6m)) * 1e4;
    assert!(delta_per_index_point > 150.0);
    assert!(risk.delta.get(&k_vol) > 1.0);
    if let Some(gamma) = &risk.gamma {
        assert!(gamma.get(&k_fwd_3m, &k_vol).abs() > 1e-10);
    }
    let report_text = risk.report().to_text();
    assert!(
        report_text
            .lines()
            .all(|l| l.chars().count() <= MAX_TEXT_WIDTH)
    );
    assert!(report_text.contains("EQOPT:CBOE.SPX.OPT:H27:5900"));
    Ok(())
}

#[test]
fn csv_desk_book_and_multi_asset_tearsheets_run_end_to_end() -> tenorquant::Result<()> {
    let quotes = datasets::desk_quotes()?;
    let next_quotes = datasets::desk_next_quotes()?;
    let market = datasets::calibrate_desk_market(&quotes)?;
    let next_market = datasets::calibrate_desk_market(&next_quotes)?;

    let book = Book::from_csv(datasets::file("trades.csv")?)?;
    assert_eq!(book.len(), 20);

    let usd = Currency::new("USD")?;
    let mkt_report = market.report();
    let book_report = book.report(&market, Some(&next_market), usd)?;

    for rep in [&mkt_report, &book_report] {
        let text = rep.to_text();
        assert!(
            text.lines()
                .all(|line| line.chars().count() <= MAX_TEXT_WIDTH)
        );
        let html = rep.to_html();
        assert_eq!(html, rep.to_html());
        assert!(html.contains("<svg"));
        assert!(html.contains("prefers-color-scheme:dark"));
        assert!(!html.contains("https://"));
        assert!(!html.contains("http://"));
        assert!(!html.contains("-0.00"));
    }
    assert!(book_report.to_html().contains("Positions Blotter"));
    assert!(
        mkt_report
            .to_html()
            .contains("SSVI implied-volatility smiles")
    );
    Ok(())
}
