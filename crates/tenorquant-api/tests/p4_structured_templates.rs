//! Integration tests for `AP02` & `AP03` structured templates, observable registration, model
//! templates, JSON schema versioning, `Trade::structured` calibrated-quote risk, and `Book` valuation.

use std::str::FromStr;

use tenorquant_api::{
    Book, Market, ModelTemplate, ModelTemplateSpec, Quotes, RiskOptions, StructuredTemplate,
    StructuredTemplateSpec, Trade, build_model_store, price_structured_template_json,
    standard_observable_registry, validate_payoff_dsl_to_json,
};
use tenorquant_core::{Currency, Date};
use tenorquant_market::OptionType;
use tenorquant_pricing::{
    BarrierDirection, BarrierKnock, BarrierMonitoring, BarrierSpec, EngineSpec, LsmcBasisSpec,
    ModelId, PricingSetup, ProductState,
};
use tenorquant_rates::RangeAccrualPeriod;

#[test]
fn ap02_ap03_observables_model_templates_and_structured_trades_price_and_compute_quote_risk()
-> Result<(), Box<dyn std::error::Error>> {
    // 1. Standard rates & FX observable registry (`AP02` & `AP03`)
    let reg = standard_observable_registry()?;
    assert!(reg.get("USD.SOFR").is_some());
    assert!(reg.get("RATE.USD.SOFR").is_some());
    assert!(reg.get("CMS.USD.SOFR.OIS.10Y").is_some());
    assert!(reg.get("US.CPI.U").is_some());
    assert!(reg.get("FX.EURUSD").is_some());
    assert!(reg.get("EURUSD").is_some());
    assert!(reg.get("SPOT").is_some());
    assert!(reg.get("UNREGISTERED.MYSTERY.INDEX").is_none());

    // Payoff DSL validator accepts registered observables and rejects unregistered ones!
    let valid_dsl = r#"payoff "FX_DIGITAL_NOTE" currency USD collateral USD {
  state knocked = 0.0;
  event 2027-05-20 {
    let s = observe("FX.EURUSD", 2027-05-20);
    if s >= 1.09 {
      pay 25000.0 USD on 2027-05-24;
    }
  }
}"#;
    let payoff_json = validate_payoff_dsl_to_json(valid_dsl)?;
    assert!(payoff_json.contains("\"schema_version\": 1"));

    let bad_dsl = valid_dsl.replace("FX.EURUSD", "UNKNOWN.FX.PAIR");
    assert!(validate_payoff_dsl_to_json(&bad_dsl).is_err());

    // 2. Calibrate multi-currency USD/EUR + FX vol market
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:3M", 0.0445),
            ("USD.SOFR.OIS:6M", 0.0435),
            ("USD.SOFR.OIS:1Y", 0.0420),
            ("USD.SOFR.OIS:2Y", 0.0405),
            ("USD.SOFR.OIS:5Y", 0.0390),
            ("EUR.ESTR.OIS:3M", 0.0245),
            ("EUR.ESTR.OIS:1Y", 0.0230),
            ("EUR.ESTR.OIS:2Y", 0.0225),
            ("FX.SPOT:EURUSD", 1.0850),
            ("FXOPT:EURUSD:6M:ATM", 0.0820),
            ("FXOPT:EURUSD:6M:25RR", -0.0070),
            ("FXOPT:EURUSD:6M:25BF", 0.0025),
            ("FXOPT:EURUSD:1Y:ATM", 0.0850),
            ("FXOPT:EURUSD:1Y:25RR", -0.0080),
            ("FXOPT:EURUSD:1Y:25BF", 0.0028),
        ],
    )?;

    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["3M", "6M", "1Y", "2Y", "5Y"])
        .rate_curve("EUR.ESTR.OIS", ["3M", "1Y", "2Y"])
        .fx_spot("EURUSD")
        .fx_vol_surface("EURUSD", ["6M", "1Y"])
        .build()?;

    let usd = Currency::from_str("USD")?;
    let hw_id = ModelId::new("USD.HW1F")?;
    let gk_id = ModelId::new("EURUSD.GK")?;
    let heston_id = ModelId::new("EURUSD.HESTON")?;
    let lsv_id = ModelId::new("EURUSD.LSV")?;

    let models = vec![
        ModelTemplate::new(
            hw_id.clone(),
            ModelTemplateSpec::HullWhite1F {
                currency: usd,
                discount_curve: None,
                mean_reversion: 0.03,
                volatility: 0.0085,
                terminal_horizon: 6.0,
            },
        ),
        ModelTemplate::new(
            gk_id.clone(),
            ModelTemplateSpec::GarmanKohlhagen {
                pair: "EURUSD".into(),
                volatility: 0.085,
            },
        ),
        ModelTemplate::new(
            heston_id.clone(),
            ModelTemplateSpec::Heston {
                pair: "EURUSD".into(),
                v0: 0.0072,
                kappa: 1.8,
                theta: 0.0075,
                xi: 0.22,
                rho: -0.30,
            },
        ),
        ModelTemplate::new(
            lsv_id.clone(),
            ModelTemplateSpec::LocalStochasticVol {
                pair: "EURUSD".into(),
                surface_id: None,
                v0: 0.0072,
                kappa: 1.8,
                theta: 0.0075,
                xi: 0.22,
                rho: -0.30,
                mixing_factor: 0.5,
            },
        ),
    ];

    // JSON round-trip and schema_version enforcement on ModelTemplate
    let hw_json = models[0].to_json()?;
    assert_eq!(ModelTemplate::from_json(&hw_json)?, models[0]);
    let bad_ver = hw_json.replace("\"schema_version\": 1", "\"schema_version\": 99");
    assert!(ModelTemplate::from_json(&bad_ver).is_err());

    let store = build_model_store(&models, market.engine_market())?;
    assert!(store.get(&hw_id).is_ok());
    assert!(store.get(&lsv_id).is_ok());

    // 3. Build Rates (`BermudanSwaption`, `RangeAccrual`) & FX (`FxBarrierOption`, `DualCurrencyInvestment`, `FxTarf`)
    //    structured templates and verify JSON serialization + `Trade::structured` + `Book` + Quote Delta!
    let setup = PricingSetup::new("p4-desk-setup")
        .with_category(
            "rates_bermudan",
            hw_id.clone(),
            EngineSpec::TrinomialTree { steps: 80 },
        )
        .with_category(
            "rates_mc",
            hw_id,
            EngineSpec::MonteCarlo {
                paths: 512,
                seed: 42,
                quasi_random: true,
                antithetic: true,
                brownian_bridge: true,
                lsmc_basis: Some(LsmcBasisSpec::Laguerre { degree: 2 }),
                smoothing_half_width: Some(0.001),
            },
        )
        .with_category("fx_barrier", gk_id.clone(), EngineSpec::ClosedForm)
        .with_category(
            "fx_mc",
            gk_id,
            EngineSpec::MonteCarlo {
                paths: 512,
                seed: 77,
                quasi_random: true,
                antithetic: true,
                brownian_bridge: true,
                lsmc_basis: None,
                smoothing_half_width: Some(0.005),
            },
        );
    setup.validate()?;

    let berm_tpl = StructuredTemplate::new(
        "BERM_USD_1Y3Y",
        "rates_bermudan",
        setup.clone(),
        StructuredTemplateSpec::BermudanSwaption {
            currency: usd,
            is_payer: true,
            notional: 10_000_000.0,
            fixed_rate: 0.039,
            start_date: Date::from_ymd(2027, 11, 22)?,
            payment_dates: vec![
                Date::from_ymd(2028, 11, 20)?,
                Date::from_ymd(2029, 11, 20)?,
                Date::from_ymd(2030, 11, 20)?,
            ],
            accruals: vec![1.0, 1.0, 1.0],
            exercise_dates: vec![
                Date::from_ymd(2027, 11, 22)?,
                Date::from_ymd(2028, 11, 20)?,
                Date::from_ymd(2029, 11, 20)?,
            ],
        },
    );
    let berm_json = berm_tpl.to_json()?;
    assert_eq!(StructuredTemplate::from_json(&berm_json)?, berm_tpl);

    let ra_tpl = StructuredTemplate::new(
        "RA_USD_1Y",
        "rates_mc",
        setup.clone(),
        StructuredTemplateSpec::RangeAccrual {
            currency: usd,
            notional: 5_000_000.0,
            max_coupon_rate: 0.055,
            primary_corridor: ("RATE:0.5".into(), 0.02, 0.06),
            secondary_corridor: None,
            periods: vec![RangeAccrualPeriod {
                observation_dates: vec![
                    Date::from_ymd(2027, 2, 22)?,
                    Date::from_ymd(2027, 5, 20)?,
                    Date::from_ymd(2027, 8, 20)?,
                ],
                payment_date: Date::from_ymd(2027, 11, 22)?,
                year_fraction: 1.0,
            }],
        },
    );
    assert!(ra_tpl.expand_payoff()?.is_some());

    let bar_tpl = StructuredTemplate::new(
        "FX_BARRIER_EURUSD",
        "fx_barrier",
        setup.clone(),
        StructuredTemplateSpec::FxBarrierOption {
            pair: "EURUSD".into(),
            option_type: OptionType::Call,
            strike: 1.09,
            base_notional: 2_000_000.0,
            expiry_date: Date::from_ymd(2027, 11, 20)?,
            barrier: BarrierSpec::single(
                BarrierDirection::Down,
                BarrierKnock::Out,
                1.02,
                0.0,
                BarrierMonitoring::Continuous,
            ),
        },
    );

    let dci_tpl = StructuredTemplate::new(
        "FX_DCI_EURUSD",
        "fx_barrier",
        setup.clone(),
        StructuredTemplateSpec::DualCurrencyInvestment {
            pair: "EURUSD".into(),
            principal_quote: 1_085_000.0,
            enhanced_coupon_rate: 0.075,
            accrual_fraction: 0.5,
            conversion_strike: 1.085,
            start_date: as_of,
            expiry_date: Date::from_ymd(2027, 5, 20)?,
            delivery_date: Date::from_ymd(2027, 5, 24)?,
            volatility_override: None,
        },
    );

    let tarf_tpl = StructuredTemplate::new(
        "FX_TARF_EURUSD",
        "fx_mc",
        setup,
        StructuredTemplateSpec::FxTarf {
            fx_observable: "SPOT".into(),
            settlement_currency: usd,
            base_notional: 500_000.0,
            strike: 1.08,
            downside_gearing: 2.0,
            target_profit: 30_000.0,
            exact_cap: true,
            schedule: vec![
                (Date::from_ymd(2027, 2, 22)?, Date::from_ymd(2027, 2, 24)?),
                (Date::from_ymd(2027, 5, 20)?, Date::from_ymd(2027, 5, 24)?),
                (Date::from_ymd(2027, 8, 20)?, Date::from_ymd(2027, 8, 24)?),
            ],
        },
    )
    .with_state(ProductState::new().with_paid_to_date(5_000.0));

    // Thin JSON boundary helper matches direct `Trade::structured` valuation identically!
    let models_json = serde_json::to_string(&models)?;
    let bar_pv_json = price_structured_template_json(&bar_tpl.to_json()?, &models_json, &market)?;

    let berm_trade = Trade::structured(berm_tpl, models.clone())?
        .desk("RATES_EXOTICS")
        .build()?;
    let ra_trade = Trade::structured(ra_tpl, models.clone())?
        .desk("RATES_EXOTICS")
        .build()?;
    let bar_trade = Trade::structured(bar_tpl, models.clone())?
        .desk("FX_EXOTICS")
        .build()?;
    let dci_trade = Trade::structured(dci_tpl, models.clone())?
        .desk("FX_EXOTICS")
        .build()?;
    let tarf_trade = Trade::structured(tarf_tpl, models)?
        .desk("FX_EXOTICS")
        .build()?;

    let bar_val = bar_trade.valuation(&market)?;
    assert!((*bar_val.pv.amount() - bar_pv_json).abs() < 1e-12);
    assert!(*berm_trade.valuation(&market)?.pv.amount() > 0.0);
    assert!(*ra_trade.valuation(&market)?.pv.amount() > 0.0);
    assert!(*dci_trade.valuation(&market)?.pv.amount() > 900_000.0);
    assert!(tarf_trade.valuation(&market)?.pv.amount().is_finite());

    // Calibrated quote sensitivities (`Trade::risk`) propagate smoothly through `StructuredTemplateInstrument`!
    let bar_risk = bar_trade.risk(&market, RiskOptions::new())?;
    assert!(!bar_risk.delta.values.is_empty());
    let berm_risk = berm_trade.risk(&market, RiskOptions::new())?;
    assert!(!berm_risk.delta.values.is_empty());

    // Multi-desk `Book` valuation aggregates all structured trades cleanly!
    let book = Book::builder()
        .trade(berm_trade)
        .trade(ra_trade)
        .trade(bar_trade)
        .trade(dci_trade)
        .trade(tarf_trade)
        .build()?;
    let book_val = book.valuation(&market, usd)?;
    assert!(*book_val.total.amount() > 1_000_000.0);
    assert_eq!(book_val.by_desk.len(), 2);

    Ok(())
}
