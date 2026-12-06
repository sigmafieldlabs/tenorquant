//! Phase P5 verification inside a WebAssembly runtime (`AN04`, `CR04–07`, `RT09`, `AN06–07`,
//! `AP04`, and `AN02`).
#![cfg(target_arch = "wasm32")]

use std::str::FromStr;

use tenorquant::analytics::{
    AvellanedaStoikovSpec, CrifDocument, CrifRecord, CrifRiskType, SaCcrNettingSetSpec,
    SimmParameterSet, avellaneda_stoikov_quotes, compute_saccr_ead, compute_simm,
};
use tenorquant::credit::OneFactorGaussianCopula;
use tenorquant::prelude::*;
use tenorquant::pricing::{
    EngineSpec, ModelId, PricingSetup, ProductModelAssignment, SaCcrAssetClass,
    SaCcrTradeAttributes,
};
use tenorquant::{
    CopulaConstituentSpec, CreditKeyTemplateSpec, StructuredTemplate, StructuredTemplateSpec,
    compute_simm_public_json, datasets, export_book_json, import_book_json, import_cdm_trade_json,
    import_fpml_trade_xml, validate_trade_import_json,
};
use wasm_bindgen_test::wasm_bindgen_test;

fn run_p5_wasm() -> Result<()> {
    // 1. AN04 SA-CCR & SIMM inside WASM
    let saccr_spec = SaCcrNettingSetSpec {
        netting_set_id: "WASM-NS-1".into(),
        trades: vec![SaCcrTradeAttributes {
            trade_id: "WASM-IRS-5Y".into(),
            asset_class: SaCcrAssetClass::InterestRate,
            hedging_set: "USD".into(),
            entity_or_subtype: String::new(),
            credit_quality: None,
            notional: 10_000_000.0,
            supervisory_delta: 1.0,
            start_years: 0.0,
            end_years: 5.0,
            maturity_years: 5.0,
            current_mtm: 25_000.0,
        }],
        csa: None,
        current_collateral_held: 0.0,
    };
    let ead = compute_saccr_ead(&saccr_spec).map_err(|e| {
        let mut r = ValidationReport::new();
        r.push("saccr", e.to_string());
        Error::Validation(r)
    })?;
    assert!(ead.ead > 250_000.0);

    let crif = CrifDocument::new(
        "WASM-PORT",
        "USD",
        vec![CrifRecord {
            trade_id: Some("T1".into()),
            risk_type: CrifRiskType::RiskIrCurve,
            qualifier: "USD".into(),
            bucket: "USD".into(),
            label1: "5Y".into(),
            label2: "OIS".into(),
            amount_usd: 5_000.0,
        }],
    );
    let simm = compute_simm(&crif, &SimmParameterSet::public_illustrative()).map_err(|e| {
        let mut r = ValidationReport::new();
        r.push("simm", e.to_string());
        Error::Validation(r)
    })?;
    assert!(simm.total_initial_margin > 200_000.0);
    let demo_im = compute_simm_public_json(include_str!("../../../data/demo/crif.json"))?;
    assert!(demo_im > 0.0);

    // 2. CR05 Andersen-Sidenius-Basu 1F Gaussian copula & AN07 Avellaneda-Stoikov in WASM
    let copula = OneFactorGaussianCopula::new(0.01, 24).map_err(|e| {
        let mut r = ValidationReport::new();
        r.push("copula", e.to_string());
        Error::Validation(r)
    })?;
    let p_default = vec![0.05_f64; 10];
    let lgds = vec![0.60_f64; 10];
    let weights = vec![0.10_f64; 10];
    let el_eq = copula
        .expected_tranche_loss(&p_default, &lgds, &weights, 0.30, 0.0, 0.06)
        .map_err(|e| {
            let mut r = ValidationReport::new();
            r.push("tranche", e.to_string());
            Error::Validation(r)
        })?;
    assert!(el_eq > 0.0 && el_eq < 0.06);

    let as_quote = avellaneda_stoikov_quotes(&AvellanedaStoikovSpec {
        mid_price: 100.0,
        inventory: 2.0,
        max_inventory: 10.0,
        risk_aversion: 0.1,
        volatility: 1.5,
        horizon: 0.25,
        order_arrival_kappa: 1.5,
    })
    .map_err(|e| {
        let mut r = ValidationReport::new();
        r.push("as_quote", e.to_string());
        Error::Validation(r)
    })?;
    assert!(
        as_quote.ask_price > as_quote.bid_price
            && ((as_quote.bid_price + as_quote.ask_price) * 0.5) < 100.0
    );

    // 3. AP04 Structured Credit (`CreditLinkedNote` & `NthToDefaultBasket`) + AN02 Interop in WASM
    let quotes = datasets::g10_cross_currency_quotes()?;
    let mkt = datasets::calibrate_g10_market(&quotes)?;
    let val = mkt.engine_context().valuation;
    let usd = Currency::from_str("USD")?;
    let acme_spec = CreditKeyTemplateSpec {
        entity: "ACME".parse()?,
        tier: "SNRFOR".parse()?,
        doc_clause: "XR14".parse()?,
        currency: usd,
    };
    let sched = vec![val, val.add_days(365)?, val.add_days(730)?];
    let mut setup = PricingSetup::new("wasm-credit");
    setup.category_assignments.insert(
        "credit.structured".into(),
        ProductModelAssignment {
            model_id: ModelId::new("MARKET.CURVES")?,
            engine: EngineSpec::ClosedForm,
        },
    );
    let cln_tpl = StructuredTemplate::new(
        "WASM-CLN",
        "credit.structured",
        setup.clone(),
        StructuredTemplateSpec::CreditLinkedNote {
            reference_credit: acme_spec.clone(),
            reference_recovery: 0.40,
            issuer_credit: None,
            notional: 1_000_000.0,
            coupon_or_spread: 0.0125,
            is_floating_spread: true,
            schedule_dates: sched.clone(),
        },
    );
    let cln_trade = Trade::structured(cln_tpl, vec![])?.build()?;
    assert!(*cln_trade.valuation(&mkt)?.pv.amount() > 900_000.0);
    assert!(
        !cln_trade
            .risk(&mkt, RiskOptions::new())?
            .delta
            .values
            .is_empty()
    );

    let ntd_tpl = StructuredTemplate::new(
        "WASM-FTD",
        "credit.structured",
        setup,
        StructuredTemplateSpec::NthToDefaultBasket {
            basket_id: "ACME.WASM".into(),
            constituents: vec![CopulaConstituentSpec {
                credit: acme_spec,
                weight: 1.0,
                recovery_rate: 0.40,
            }],
            k: 1,
            correlation: 0.30,
            notional: 1_000_000.0,
            coupon: 0.0100,
            currency: usd,
            schedule_dates: sched,
            is_protection_buyer: true,
        },
    );
    let ntd_trade = Trade::structured(ntd_tpl, vec![])?.build()?;
    assert!(ntd_trade.valuation(&mkt)?.pv.amount().is_finite());

    let book = datasets::sample_book()?;
    let book_json = export_book_json(&book)?;
    let reimported = import_book_json(&book_json)?;
    assert_eq!(reimported.len(), book.len());

    let cdm_json = r#"{"tradeId":"WASM-CDM-1","payout":{"payoutType":"interestRateSwap","convention":"USD.SOFR.OIS","tenor":"5Y","notional":1000000.0,"fixedRate":0.04,"payFixed":true}}"#;
    let cdm_trade = import_cdm_trade_json(cdm_json)?;
    assert!(cdm_trade.valuation(&mkt)?.pv.amount().is_finite());

    let fpml_xml = "<FpML><trade><tradeId>WASM-FPML-1</tradeId><fxSingleLeg><currencyPair>EURUSD</currencyPair><valueDate>6M</valueDate><baseNotional>1000000</baseNotional><exchangeRate>1.09</exchangeRate></fxSingleLeg></trade></FpML>";
    let fpml_trade = import_fpml_trade_xml(fpml_xml)?;
    assert!(fpml_trade.valuation(&mkt)?.pv.amount().is_finite());
    let env_out = validate_trade_import_json("fpml", fpml_xml)?;
    assert!(env_out.contains("WASM-FPML-1"));

    Ok(())
}

#[wasm_bindgen_test]
fn p5_xva_simm_structured_credit_and_interop_work_in_wasm() {
    assert!(run_p5_wasm().is_ok());
}
