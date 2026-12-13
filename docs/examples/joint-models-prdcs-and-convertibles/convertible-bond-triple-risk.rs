use tenorquant::data::{CreditTierId, DocClauseId, EntityId, IndexId};
use tenorquant::hybrids::ConvertibleCallPutEvent;
use tenorquant::prelude::*;
use tenorquant::pricing::{EngineSpec, ModelId, PricingSetup};

fn fmt(x: f64) -> String {
    let s = format!("{:.2}", x.abs());
    let (i, d) = s.split_once('.').unwrap_or((&s, "00"));
    let mut rev = String::new();
    for (idx, ch) in i.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            rev.push(',');
        }
        rev.push(ch);
    }
    let grouped: String = rev.chars().rev().collect();
    let sign = if x < 0.0 { "-" } else { "" };
    format!("{sign}{grouped}.{d}")
}

fn main() -> Result<()> {
    let quotes = datasets::hybrid_cross_asset_quotes()?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y"])
        .equity_spot("AAPL")
        .cds_curve("ACME.SNRFOR.USD.XR14", ["1Y", "3Y", "5Y"], 0.01, 0.40)
        .build()?;

    let setup = PricingSetup::new("cb-tf").with_category(
        "cb",
        ModelId::new("CB.TF")?,
        EngineSpec::ClosedForm,
    );
    let make_cb = |conv_ratio: f64| -> Result<Trade> {
        let tpl = StructuredTemplate::new(
            "ACME-AAPL-CB-3Y",
            "cb",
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
                face_amount: 10_000_000.0,
                conversion_ratio: conv_ratio,
                maturity_date: Date::from_ymd(2029, 11, 20)?,
                coupon_schedule: vec![
                    (Date::from_ymd(2027, 11, 20)?, 250_000.0),
                    (Date::from_ymd(2028, 11, 20)?, 250_000.0),
                    (Date::from_ymd(2029, 11, 20)?, 250_000.0),
                ],
                call_put_events: vec![ConvertibleCallPutEvent {
                    time: 2.0,
                    clean_call_price: Some(11_200_000.0),
                    soft_call_trigger: None,
                    clean_put_price: Some(9_500_000.0),
                }],
                american_conversion: true,
                volatility: 0.28,
                dividend_yield: 0.005,
                lattice_steps: 80,
            },
        );
        Trade::structured(tpl, Vec::new())?.build()
    };

    let bond_floor = *make_cb(1.0)?.valuation(&market)?.pv.amount();
    let cb_trd = make_cb(44_000.0)?;
    let cb_pv = *cb_trd.valuation(&market)?.pv.amount();
    let parity = 44_000.0 * 225.0;

    println!("Conversion Parity (44,000 x $225) : {} USD", fmt(parity));
    println!("Risky Straight Bond Floor         : {} USD", fmt(bond_floor));
    println!("Callable/Putable Convertible PV   : {} USD", fmt(cb_pv));
    let risk = cb_trd.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    risk.show();
    Ok(())
}
