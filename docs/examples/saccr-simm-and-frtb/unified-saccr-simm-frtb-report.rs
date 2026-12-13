use tenorquant::analyze_regulatory_capital_report;
use tenorquant::prelude::*;

fn main() -> Result<()> {
    let quotes = datasets::g10_cross_currency_quotes()?;
    let market = datasets::calibrate_g10_market(&quotes)?;
    let book = datasets::sample_book()?;

    let reg_report = analyze_regulatory_capital_report(
        &book,
        &market,
        r#"{
          "netting_set_id": "NS-G10-MACRO-01",
          "collateral_held": 25000.0
        }"#,
        Currency::new("USD")?,
    )?;
    println!("{reg_report}");
    reg_report.show();
    Ok(())
}
