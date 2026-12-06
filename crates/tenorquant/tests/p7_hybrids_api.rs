//! Phase P7 end-to-end front-door registration, joint-model template, structured hybrid,
//! cross-asset calibrated risk, and Wrong-Way-Risk CVA integration tests (`AP07`).

use tenorquant::analytics::{HullWhiteWwrResult, HullWhiteWwrSpec};
use tenorquant::data::{CreditTierId, CurrencyPair, DocClauseId, EntityId, IndexId};
use tenorquant::hybrids::ConvertibleCallPutEvent;
use tenorquant::market::OptionType;
use tenorquant::pricing::{EngineSpec, ModelId, ObservableRegistry, PricingSetup};
use tenorquant::{
    Book, CreditKeyTemplateSpec, Currency, Date, HybridRegistration, Market, ModelTemplate,
    ModelTemplateSpec, Quotes, RiskOptions, StructuredTemplate, StructuredTemplateSpec, Trade,
    compute_hull_white_wwr_cva_json, price_structured_template_json, standard_observable_registry,
    validate_payoff_dsl_to_json,
};

#[test]
fn ap07_hybrid_registration_joint_models_prdc_convertible_and_wwr_cva_work()
-> Result<(), Box<dyn std::error::Error>> {
    // 1. Explicit `HybridRegistration` + `standard_observable_registry` + `PR02` DSL
    let mut custom_obs = ObservableRegistry::new();
    let hyb_reg = HybridRegistration::new()
        .with_fx_pair(CurrencyPair::new(
            Currency::new("AUD")?,
            Currency::new("JPY")?,
        )?)
        .with_quanto_asset(IndexId::new("FTSE")?, Currency::new("USD")?);
    hyb_reg.register_observables(&mut custom_obs);
    assert!(custom_obs.get("HYBRID.FX.AUDJPY").is_some());
    assert!(custom_obs.get("QUANTO.FTSE.USD").is_some());
    assert!(custom_obs.get("COMPOSITE.FTSE.USD").is_some());

    let std_obs = standard_observable_registry()?;
    assert!(std_obs.get("HYBRID.FX.USDJPY").is_some());
    assert!(std_obs.get("QUANTO.NKY.USD").is_some());
    assert!(std_obs.get("COMPOSITE.SX5E.USD").is_some());

    let quanto_dsl = r#"
payoff "QUANTO_NKY_CALL" currency USD collateral USD {
    event 2027-11-19 {
        let s = observe("QUANTO.NKY.USD", 2027-11-19);
        pay max(s - 38000.0, 0.0) * 10.0 USD on 2027-11-22;
    }
}
"#;
    let dsl_json = validate_payoff_dsl_to_json(quanto_dsl)?;
    assert!(dsl_json.contains("QUANTO.NKY.USD"));

    // 2. Calibrate multi-currency + equity + credit front-door `Market`
    let val = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        val,
        [
            ("USD.SOFR.OIS:1Y", 0.045),
            ("USD.SOFR.OIS:2Y", 0.044),
            ("USD.SOFR.OIS:5Y", 0.042),
            ("EUR.ESTR.OIS:1Y", 0.028),
            ("EUR.ESTR.OIS:2Y", 0.027),
            ("EUR.ESTR.OIS:5Y", 0.026),
            ("JPY.TONA.OIS:1Y", 0.008),
            ("JPY.TONA.OIS:2Y", 0.010),
            ("JPY.TONA.OIS:5Y", 0.012),
            ("FX.SPOT:EURUSD", 1.08),
            ("FX.SPOT:USDJPY", 150.0),
            ("EQ.SPOT:SX5E", 4_900.0),
            ("EQ.SPOT:AAPL", 225.0),
            ("CDS:ACME.SNRFOR.USD.XR14:1Y", 0.0120),
            ("CDS:ACME.SNRFOR.USD.XR14:3Y", 0.0145),
            ("CDS:ACME.SNRFOR.USD.XR14:5Y", 0.0165),
        ],
    )?;

    let mkt = Market::calibrate(&quotes)
        .allow_provisional(true)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y"])
        .rate_curve("EUR.ESTR.OIS", ["1Y", "2Y", "5Y"])
        .rate_curve("JPY.TONA.OIS", ["1Y", "2Y", "5Y"])
        .fx_spot("EURUSD")
        .fx_spot("USDJPY")
        .equity_spot("SX5E")
        .equity_spot("AAPL")
        .cds_curve("ACME.SNRFOR.USD.XR14", ["1Y", "3Y", "5Y"], 0.01, 0.40)
        .build()?;
    assert!(!mkt.diagnostics().is_empty());

    // 3. `QuantoOption` and `CompositeOption` on `SX5E` (`EUR` asset settled in `USD`)
    let hyb_fx_id = ModelId::new("HYB.USDJPY.2CHW")?;
    let hyb_eq_id = ModelId::new("HYB.AAPL.SR")?;
    let mc_eng = EngineSpec::MonteCarlo {
        paths: 1_024,
        seed: 77,
        quasi_random: false,
        antithetic: true,
        brownian_bridge: false,
        lsmc_basis: None,
        smoothing_half_width: None,
    };
    let setup = PricingSetup::new("p7-setup")
        .with_category("prdc", hyb_fx_id.clone(), mc_eng)
        .with_category("quanto", hyb_eq_id.clone(), EngineSpec::ClosedForm);

    let quanto_tpl = StructuredTemplate::new(
        "TRD.SX5E.QUANTO",
        "quanto",
        setup.clone(),
        StructuredTemplateSpec::QuantoOption {
            underlying: IndexId::new("SX5E")?,
            fx_pair: "EURUSD".into(),
            option_type: OptionType::Call,
            strike_foreign: 4_900.0,
            quanto_multiplier: 100.0,
            expiry_date: Date::from_ymd(2027, 11, 22)?,
            sigma_asset: 0.18,
            sigma_fx: 0.10,
            rho_asset_fx: 0.30,
            dividend_yield: 0.025,
            long: true,
        },
    );
    let comp_tpl = StructuredTemplate::new(
        "TRD.SX5E.COMP",
        "quanto",
        setup.clone(),
        StructuredTemplateSpec::CompositeOption {
            underlying: IndexId::new("SX5E")?,
            fx_pair: "EURUSD".into(),
            option_type: OptionType::Call,
            strike_domestic: 4_900.0 * 1.08,
            notional_units: 100.0,
            expiry_date: Date::from_ymd(2027, 11, 22)?,
            sigma_asset: 0.18,
            sigma_fx: 0.10,
            rho_asset_fx: 0.30,
            dividend_yield: 0.025,
            long: true,
        },
    );
    let quanto_trd = Trade::structured(quanto_tpl.clone(), Vec::new())?.build()?;
    let comp_trd = Trade::structured(comp_tpl, Vec::new())?.build()?;
    assert!(*quanto_trd.valuation(&mkt)?.pv.amount() > 15_000.0);
    assert!(*comp_trd.valuation(&mkt)?.pv.amount() > *quanto_trd.valuation(&mkt)?.pv.amount());

    // 4. `ConvertibleBond` coupled to `USD.SOFR.OIS`, `EQ.SPOT:AAPL`, AND `CDS:ACME.SNRFOR.USD.XR14`!
    let cb_tpl = StructuredTemplate::new(
        "TRD.ACME.CB",
        "quanto",
        setup.clone(),
        StructuredTemplateSpec::ConvertibleBond {
            underlying: IndexId::new("AAPL")?,
            currency: Currency::new("USD")?,
            issuer_credit: Some((
                CreditKeyTemplateSpec {
                    entity: EntityId::new("ACME")?,
                    tier: CreditTierId::new("SNRFOR")?,
                    doc_clause: DocClauseId::new("XR14")?,
                    currency: Currency::new("USD")?,
                },
                0.40,
            )),
            credit_spread: 0.0,
            face_amount: 100.0,
            conversion_ratio: 0.44,
            maturity_date: Date::from_ymd(2029, 11, 20)?,
            coupon_schedule: vec![
                (Date::from_ymd(2027, 11, 20)?, 2.5),
                (Date::from_ymd(2028, 11, 20)?, 2.5),
                (Date::from_ymd(2029, 11, 20)?, 2.5),
            ],
            call_put_events: vec![ConvertibleCallPutEvent {
                time: 2.0,
                clean_call_price: Some(112.0),
                soft_call_trigger: None,
                clean_put_price: Some(95.0),
            }],
            american_conversion: true,
            volatility: 0.28,
            dividend_yield: 0.005,
            lattice_steps: 80,
        },
    );
    let cb_trd = Trade::structured(cb_tpl, Vec::new())?.build()?;
    let cb_val = cb_trd.valuation(&mkt)?;
    assert!(*cb_val.pv.amount() > 95.0 && *cb_val.pv.amount() < 140.0);

    let cb_risk = cb_trd.risk(&mkt, RiskOptions::default())?;
    let aapl_delta = cb_risk
        .delta
        .values
        .iter()
        .find(|(k, _)| k.to_string().contains("AAPL"))
        .map_or(0.0, |(_, v)| *v);
    let cds_delta = cb_risk
        .delta
        .values
        .iter()
        .filter(|(k, _)| k.to_string().contains("ACME"))
        .map(|(_, v)| *v)
        .sum::<f64>();
    assert!(
        aapl_delta > 1e-5,
        "convertible must have positive equity delta, got {aapl_delta}"
    );
    assert!(
        cds_delta < -1e-4,
        "convertible must have negative CDS spread sensitivity, got {cds_delta}"
    );

    // 5. `TwoCurrencyRatesFx` + `AssetStochasticRates` + `CallablePrdc` (non-callable & callable)
    let prdc_model = ModelTemplate::new(
        hyb_fx_id,
        ModelTemplateSpec::TwoCurrencyRatesFx {
            pair: "USDJPY".into(),
            a_dom: 0.03,
            sigma_dom: 0.007,
            a_for: 0.05,
            sigma_for: 0.010,
            sigma_fx: 0.11,
            rho_df: 0.25,
            rho_dx: -0.30,
            rho_fx: -0.20,
        },
    );
    let asr_model = ModelTemplate::new(
        hyb_eq_id,
        ModelTemplateSpec::AssetStochasticRates {
            underlying: IndexId::new("AAPL")?,
            currency: Currency::new("USD")?,
            dividend_or_convenience_yield: 0.005,
            sigma_asset: 0.25,
            a_rate: 0.04,
            sigma_rate: 0.009,
            rho_asset_rate: 0.20,
        },
    );
    assert_eq!(
        ModelTemplate::from_json(&prdc_model.to_json()?)?,
        prdc_model
    );
    assert_eq!(ModelTemplate::from_json(&asr_model.to_json()?)?, asr_model);

    let prdc_dates = vec![
        Date::from_ymd(2027, 11, 22)?,
        Date::from_ymd(2028, 11, 20)?,
        Date::from_ymd(2029, 11, 20)?,
    ];
    let prdc_non_call_tpl = StructuredTemplate::new(
        "TRD.USDJPY.PRDC.NC",
        "prdc",
        setup.clone(),
        StructuredTemplateSpec::CallablePrdc {
            pair: "USDJPY".into(),
            notional: 100_000_000.0,
            initial_fx: 150.0,
            foreign_gearing: 0.08,
            domestic_deduction: 0.04,
            coupon_cap: Some(0.10),
            coupon_dates: prdc_dates.clone(),
            accruals: vec![1.0, 1.0, 1.0],
            callable_from_index: None,
            tarn_cap: None,
        },
    );
    let prdc_call_tpl = StructuredTemplate::new(
        "TRD.USDJPY.PRDC.CALL",
        "prdc",
        setup,
        StructuredTemplateSpec::CallablePrdc {
            pair: "USDJPY".into(),
            notional: 100_000_000.0,
            initial_fx: 150.0,
            foreign_gearing: 0.08,
            domestic_deduction: 0.04,
            coupon_cap: Some(0.10),
            coupon_dates: prdc_dates,
            accruals: vec![1.0, 1.0, 1.0],
            callable_from_index: Some(1),
            tarn_cap: None,
        },
    );
    let models_json = serde_json::to_string(&vec![prdc_model.clone(), asr_model])?;
    let pv_nc = price_structured_template_json(&prdc_non_call_tpl.to_json()?, &models_json, &mkt)?;
    let pv_call = price_structured_template_json(&prdc_call_tpl.to_json()?, &models_json, &mkt)?;
    assert!(pv_nc > pv_call && pv_call > 0.0);

    // Multi-currency Book aggregating USD Quanto + USD Convertible + JPY PRDC into USD!
    let prdc_trd = Trade::structured(prdc_non_call_tpl, vec![prdc_model])?.build()?;
    let book = Book::new(vec![quanto_trd, cb_trd, prdc_trd])?;
    let book_val = book.valuation(&mkt, Currency::new("USD")?)?;
    assert!(*book_val.total.amount() > 50_000.0);

    // 6. Wrong-Way-Risk CVA JSON workflow (`compute_hull_white_wwr_cva_json`)
    let wwr_spec = HullWhiteWwrSpec {
        times: vec![1.0, 2.0, 3.0],
        exposures: vec![
            vec![1.5, 2.2, 2.8],
            vec![0.3, 0.5, 0.6],
            vec![2.4, 3.1, 3.9],
            vec![0.1, 0.2, 0.2],
        ],
        discount_factors: vec![0.96, 0.92, 0.88],
        market_survival_probabilities: vec![0.98, 0.96, 0.94],
        lgd: 0.60,
        wwr_slope_b: 0.35,
    };
    let wwr_out: HullWhiteWwrResult = serde_json::from_str(&compute_hull_white_wwr_cva_json(
        &serde_json::to_string(&wwr_spec)?,
    )?)?;
    let indep_spec = HullWhiteWwrSpec {
        wwr_slope_b: 0.0,
        ..wwr_spec
    };
    let indep_out: HullWhiteWwrResult = serde_json::from_str(&compute_hull_white_wwr_cva_json(
        &serde_json::to_string(&indep_spec)?,
    )?)?;
    assert!(wwr_out.cva > indep_out.cva);
    assert!((wwr_out.model_survival_probabilities[2] - 0.94).abs() < 1e-8);

    Ok(())
}
