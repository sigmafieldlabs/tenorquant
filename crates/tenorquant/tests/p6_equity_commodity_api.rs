//! Phase P6 end-to-end front-door registration and structured-template integration tests (`AP05/AP06`).

use std::str::FromStr;
use std::sync::Arc;

use tenorquant::commodity::{
    COMMODITY_FORWARDS_ID, CommodityCurvePillar, CommodityDocument, CommodityForwardCurve,
    CommodityForwardStore, CommodityForwardStoreKind, MonthlySeasonalityProfile,
    commodity_future_contract,
};
use tenorquant::core::ContractMonth;
use tenorquant::data::{ConventionId, IndexId, ReferenceDataBuilder};
use tenorquant::equity::{EquityDocument, single_stock};
use tenorquant::market::{ConstantCurve, CurveId, MarketBuilder, MarketObjectId};
use tenorquant::pricing::{EngineSpec, ModelId, PricingSetup};
use tenorquant::{
    CommodityRegistration, Currency, Date, DayCount, EquityRegistration, Market, ModelTemplate,
    ModelTemplateSpec, Quotes, ReferenceData, StandardReferenceData, StructuredTemplate,
    StructuredTemplateSpec, Trade, standard_observable_registry, validate_payoff_dsl_to_json,
};

#[test]
fn ap05_ap06_registrations_observables_and_structured_templates_work()
-> Result<(), Box<dyn std::error::Error>> {
    // 1. StandardReferenceData bundles single stocks (`AAPL`, `0700.HK`) and commodities (`WTI`, `NYMEX.CL.FUT`, `LME.CA.3M`)
    let ref_data = ReferenceData::standard()?;
    let aapl = single_stock(&ref_data, &IndexId::new("AAPL")?)?;
    assert_eq!(aapl.currency, Currency::new("USD")?);
    let cl_fut = commodity_future_contract(&ref_data, &ConventionId::new("NYMEX.CL.FUT")?)?;
    let z27 = ContractMonth::from_str("Z27")?;
    let z27_exp = cl_fut.expiry_date(z27, &ref_data)?;
    assert!(z27_exp > Date::from_ymd(2027, 11, 15)?);

    // 2. Explicit EquityRegistration + CommodityRegistration build calibration registries & observables
    let base = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut rdb: ReferenceDataBuilder = base.overlay();
    let eq_reg = EquityRegistration::new(EquityDocument::from_json(include_str!(
        "../../../data/reference/equity.json"
    ))?);
    let cm_reg = CommodityRegistration::new(CommodityDocument::from_json(include_str!(
        "../../../data/reference/commodity.json"
    ))?);
    let _eq_cal = eq_reg.register_equity::<f64>(&mut rdb)?;
    let _cm_cal = cm_reg.register_commodities::<f64>(&mut rdb)?;

    let obs_reg = standard_observable_registry()?;
    assert!(obs_reg.get("AAPL").is_some());
    assert!(obs_reg.get("EQUITY.HSI").is_some());
    assert!(obs_reg.get("WTI").is_some());
    assert!(obs_reg.get("COMMODITY.BRENT").is_some());
    assert!(obs_reg.get("NYMEX.CL.FUT").is_some());

    // Payoff DSL referencing `WTI` and `AAPL` validates cleanly through `validate_payoff_dsl_to_json`
    let dsl = r#"
payoff "WTI_CALL" currency USD collateral USD {
    event 2027-11-19 {
        let w = observe("WTI", 2027-11-19);
        pay max(w - 72.0, 0.0) * 1000.0 USD on 2027-11-22;
    }
}
"#;
    let ast_json = validate_payoff_dsl_to_json(dsl)?;
    assert!(ast_json.contains("\"WTI\""));

    // 3. Calibrate a front-door Market (`USD` OIS + `SPX` spot) and price `EquityAutocallable` & `StrategyLinkedNote`
    let val = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        val,
        [
            ("USD.SOFR.OIS:6M", 0.045),
            ("USD.SOFR.OIS:1Y", 0.045),
            ("USD.SOFR.OIS:2Y", 0.044),
            ("EQ.SPOT:SPX", 5_900.0),
        ],
    )?;
    let mkt = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["6M", "1Y", "2Y"])
        .equity_spot("SPX")
        .build()?;

    let model_id = ModelId::new("EQ.SPX.HESTON")?;
    let mc_eng = EngineSpec::MonteCarlo {
        paths: 512,
        seed: 42,
        quasi_random: true,
        antithetic: true,
        brownian_bridge: false,
        lsmc_basis: None,
        smoothing_half_width: None,
    };
    let setup = PricingSetup::new("p6-setup")
        .with_category("equity_autocall", model_id.clone(), mc_eng.clone())
        .with_category("strategy_note", model_id.clone(), mc_eng.clone())
        .with_category("commodity_note", model_id.clone(), mc_eng);
    let autocall_tpl = StructuredTemplate::new(
        "TRD.SPX.AUTOCALL",
        "equity_autocall",
        setup.clone(),
        StructuredTemplateSpec::EquityAutocallable {
            currency: Currency::new("USD")?,
            notional: 1_000_000.0,
            initial_spot: 5_900.0,
            observation_dates: vec![Date::from_ymd(2027, 5, 20)?, Date::from_ymd(2027, 11, 22)?],
            autocall_barrier_ratios: vec![1.02, 0.98],
            coupon_barrier_ratio: 0.75,
            periodic_coupon: 0.045,
            memory_coupon: true,
            put_knock_in_ratio: 0.65,
            put_strike_ratio: 1.0,
            smoothing_width_ratio: 0.01,
        },
    );
    let autocall_json = autocall_tpl.to_json()?;
    assert_eq!(StructuredTemplate::from_json(&autocall_json)?, autocall_tpl);

    let heston_tpl = ModelTemplate::new(
        model_id,
        ModelTemplateSpec::EquityHeston {
            underlying: IndexId::new("SPX")?,
            currency: Currency::new("USD")?,
            dividend_plus_borrow_rate: 0.015,
            v0: 0.0324,
            kappa: 2.0,
            theta: 0.04,
            xi: 0.35,
            rho: -0.65,
        },
    );
    let autocall_trade = Trade::structured(autocall_tpl, vec![heston_tpl])?.build()?;
    let autocall_val = autocall_trade.valuation(&mkt)?;
    assert!(*autocall_val.pv.amount() > 850_000.0 && *autocall_val.pv.amount() < 1_100_000.0);

    // Strategy-Linked Note (`AN06`) priced via `Trade::structured`
    let sln_tpl = StructuredTemplate::new(
        "TRD.VT15.NOTE",
        "strategy_note",
        setup.clone(),
        StructuredTemplateSpec::StrategyLinkedNote {
            currency: Currency::new("USD")?,
            notional: 1_000_000.0,
            redemption_floor_pct: 1.0,
            participation: 1.10,
            strike_ratio: 1.0,
            maturity_date: Date::from_ymd(2027, 11, 22)?,
            target_volatility: 0.15,
            annual_fee_rate: 0.005,
        },
    );
    let sln_trade = Trade::structured(sln_tpl, Vec::new())?.build()?;
    let sln_pv = *sln_trade.valuation(&mkt)?.pv.amount();
    assert!(sln_pv > 980_000.0 && sln_pv < 1_080_000.0);

    // Commodity-Linked Note (`CM06`) priced via `StructuredTemplateInstrument` on engine market
    let usd = Currency::new("USD")?;
    let usd_disc = CurveId::new("USD.OIS")?;
    let mut fwd_store = CommodityForwardStore::new();
    fwd_store.insert(CommodityForwardCurve::new(
        IndexId::new("WTI")?,
        vec![CommodityCurvePillar {
            contract_month: z27,
            expiry_date: z27_exp,
            price: 72.0,
        }],
        MonthlySeasonalityProfile::default(),
    )?);
    let eng_mkt = MarketBuilder::new()
        .with_curve(
            usd_disc.clone(),
            Arc::new(ConstantCurve::new(val, 0.045, DayCount::Act365F)),
        )?
        .with_discount_route(usd, usd, usd_disc)
        .with_object(
            MarketObjectId::<CommodityForwardStoreKind>::new(COMMODITY_FORWARDS_ID)?,
            fwd_store,
        )
        .build()?;
    let cln_tpl = StructuredTemplate::new(
        "TRD.WTI.CLN",
        "commodity_note",
        setup,
        StructuredTemplateSpec::CommodityLinkedNote {
            index: IndexId::new("WTI")?,
            currency: usd,
            contract_month: z27,
            maturity_date: z27_exp,
            notional: 1_000_000.0,
            redemption_floor_pct: 1.0,
            participation: 0.85,
            reference_price: 72.0,
            call_strike_pct: 1.0,
            cap_strike_pct: Some(1.25),
            volatility: 0.28,
        },
    );
    let cln_inst = tenorquant::StructuredTemplateInstrument::new(cln_tpl, Vec::new(), obs_reg)?;
    let ctx = tenorquant::market::MarketContext::new(val, Arc::new(ref_data));
    let cln_pv = *tenorquant::pricing::Priceable::price(&cln_inst, &eng_mkt, &ctx)?.pv();
    assert!(cln_pv > 950_000.0 && cln_pv < 1_100_000.0);
    Ok(())
}
