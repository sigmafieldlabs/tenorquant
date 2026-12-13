use tenorquant::analyze_qis_and_hedging_report;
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
    let qis_report = analyze_qis_and_hedging_report(
        r#"{
          "mode": "vol_target",
          "target_volatility": 0.15,
          "max_leverage": 1.50
        }"#,
    )?;
    println!("{qis_report}");
    qis_report.show();

    let quotes = datasets::usd_rates_quotes()?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y"])
        .build()?;
    let setup = PricingSetup::new("qis-cf").with_category(
        "qis",
        ModelId::new("QIS.CF")?,
        EngineSpec::ClosedForm,
    );
    let tpl = StructuredTemplate::new(
        "QIS-VT15-NOTE-3Y",
        "qis",
        setup,
        StructuredTemplateSpec::StrategyLinkedNote {
            currency: Currency::new("USD")?,
            notional: 10_000_000.0,
            redemption_floor_pct: 1.00,
            participation: 1.15,
            strike_ratio: 1.00,
            maturity_date: Date::from_ymd(2029, 11, 20)?,
            target_volatility: 0.15,
            annual_fee_rate: 0.0050,
        },
    );
    let note = Trade::structured(tpl, Vec::new())?.build()?;
    println!(
        "3Y 100%-Protected 115%-Part Vol-Target Note PV : {} USD",
        fmt(*note.valuation(&market)?.pv.amount())
    );
    Ok(())
}
