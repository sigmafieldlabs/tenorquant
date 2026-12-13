use tenorquant::market::covered_interest_forward;
use tenorquant::prelude::*;

fn main() -> Result<()> {
    let quotes = datasets::g10_cross_currency_quotes()?;
    let market = datasets::calibrate_g10_market(&quotes)?;

    let eur = Currency::new("EUR")?;
    let usd = Currency::new("USD")?;
    let d_1y = Date::from_ymd(2027, 11, 22)?;
    let d_5y = Date::from_ymd(2031, 11, 20)?;

    let spot = market.fx_spot("EURUSD")?;
    let df_eur = market.discount_factor(eur, d_1y)?;
    let df_usd = market.discount_factor(usd, d_1y)?;
    let fwd_parity = covered_interest_forward(spot, df_eur, df_usd)?;
    let df_usd_5y = market.discount_factor(usd, d_5y)?;

    println!(
        "TenorQuant {} | as_of {}",
        env!("CARGO_PKG_VERSION"),
        market.as_of_date()
    );
    println!(
        "Quotes loaded : {} (sha256 {})",
        quotes.len(),
        &quotes.hash()[..12]
    );
    println!("USD 5Y DF     : {df_usd_5y:.6}");
    println!("EURUSD spot   : {spot:.4} -> 1Y CIP forward : {fwd_parity:.4}");
    Ok(())
}
