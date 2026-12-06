//! Causal structured payoffs, two-currency callable PRDCs, and defaultable
//! convertible bonds.

use tenorquant::data::{CreditTierId, DocClauseId, EntityId, IndexId};
use tenorquant::hybrids::ConvertibleCallPutEvent;
use tenorquant::prelude::*;
use tenorquant::pricing::{EngineSpec, ModelId, PricingSetup};

fn main() -> Result<()> {
    let payoff_json = validate_payoff_dsl_to_json(
        r#"
        payoff "QUANTO_NKY_CALL" currency USD collateral USD {
            event 2027-11-19 {
                let s = observe("QUANTO.NKY.USD", 2027-11-19);
                pay max(s - 38000.0, 0.0) * 10.0 USD on 2027-11-22;
            }
        }
        "#,
    )?;
    assert!(payoff_json.contains("QUANTO.NKY.USD"));

    let quotes = datasets::hybrid_cross_asset_quotes()?;
    let market = Market::calibrate(&quotes)
        .allow_provisional(true)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y"])
        .rate_curve("EUR.ESTR.OIS", ["1Y", "2Y", "5Y"])
        .rate_curve("JPY.TONA.OIS", ["1Y", "2Y", "5Y"])
        .fx_spot("EURUSD")
        .fx_spot("USDJPY")
        .equity_spot("AAPL")
        .cds_curve("ACME.SNRFOR.USD.XR14", ["1Y", "3Y", "5Y"], 0.01, 0.40)
        .build()?;

    let hyb_id = ModelId::new("HYB.USDJPY.2CHW")?;
    let setup = PricingSetup::new("desk-hybrids")
        .with_category(
            "prdc",
            hyb_id.clone(),
            EngineSpec::MonteCarlo {
                paths: 1_024,
                seed: 42,
                quasi_random: false,
                antithetic: true,
                brownian_bridge: false,
                lsmc_basis: None,
                smoothing_half_width: None,
            },
        )
        .with_category("convertible", hyb_id.clone(), EngineSpec::ClosedForm);

    let prdc_model = ModelTemplate::new(
        hyb_id,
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

    let prdc = Trade::structured(
        StructuredTemplate::new(
            "USDJPY-PRDC-3Y",
            "prdc",
            setup.clone(),
            StructuredTemplateSpec::CallablePrdc {
                pair: "USDJPY".into(),
                notional: 100_000_000.0,
                initial_fx: 150.0,
                foreign_gearing: 0.08,
                domestic_deduction: 0.04,
                coupon_cap: Some(0.10),
                coupon_dates: vec![
                    Date::from_ymd(2027, 11, 22)?,
                    Date::from_ymd(2028, 11, 20)?,
                    Date::from_ymd(2029, 11, 20)?,
                ],
                accruals: vec![1.0, 1.0, 1.0],
                callable_from_index: Some(1),
                tarn_cap: None,
            },
        ),
        vec![prdc_model],
    )?
    .build()?;

    let convertible = Trade::structured(
        StructuredTemplate::new(
            "AAPL-CB-2029",
            "convertible",
            setup,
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
        ),
        Vec::new(),
    )?
    .build()?;

    prdc.valuation(&market)?.show();
    convertible.risk(&market, RiskOptions::default())?.show();
    Ok(())
}
