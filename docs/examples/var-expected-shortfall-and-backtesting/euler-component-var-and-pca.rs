use tenorquant::analyze_book_var_report;
use tenorquant::prelude::*;

fn main() -> Result<()> {
    let quotes = datasets::g10_cross_currency_quotes()?;
    let market = datasets::calibrate_g10_market(&quotes)?;
    let book = datasets::sample_book()?;

    let var_report = analyze_book_var_report(
        &book,
        &market,
        r#"{
          "confidence": 0.99,
          "days": 252,
          "ewma_lambda": 0.94,
          "daily_vol_bps": 5.5,
          "seed": 42
        }"#,
        Currency::new("USD")?,
    )?;
    println!("{var_report}");
    var_report.show();
    Ok(())
}
