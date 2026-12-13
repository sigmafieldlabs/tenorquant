use tenorquant::format_shorthand_key;
use tenorquant::prelude::*;

fn fmt_signed(x: f64) -> String {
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
    let sign = if x >= 0.0 { "+" } else { "-" };
    format!("{sign}{grouped}.{d}")
}

fn spot_delta(trade: &Trade, market: &Market) -> Result<f64> {
    let r = trade.risk(market, RiskOptions::new())?;
    Ok(r.delta
        .values
        .iter()
        .find(|(k, _)| format_shorthand_key(k) == "FX.SPOT:EURUSD")
        .map(|(_, &v)| v)
        .unwrap_or(0.0))
}

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:3M", 0.0442),
            ("USD.SOFR.OIS:6M", 0.0432),
            ("USD.SOFR.OIS:1Y", 0.0418),
            ("EUR.ESTR.OIS:3M", 0.0252),
            ("EUR.ESTR.OIS:6M", 0.0246),
            ("EUR.ESTR.OIS:1Y", 0.0238),
            ("FX.SPOT:EURUSD", 1.0850),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["3M", "6M", "1Y"])
        .rate_curve("EUR.ESTR.OIS", ["3M", "6M", "1Y"])
        .fx_spot("EURUSD")
        .build()?;

    let outright = Trade::fx_forward("OUTRIGHT-6M", "EURUSD", "6M")
        .base_notional(10_000_000.0)
        .fixed_forward(1.0950)
        .build()?;
    let fx_swap = Trade::fx_swap("FX-SWAP-3Mx6M", "EURUSD", "3M", "6M")
        .base_notional(10_000_000.0)
        .near_rate(1.0900)
        .far_rate(1.0950)
        .build()?;

    println!(
        "Outright 6M Forward spot delta : {} USD/bp",
        fmt_signed(spot_delta(&outright, &market)?)
    );
    println!(
        "3Mx6M FX Swap net spot delta   : {} USD/bp",
        fmt_signed(spot_delta(&fx_swap, &market)?)
    );
    let swap_risk = fx_swap.risk(&market, RiskOptions::new())?;
    println!("{swap_risk}");
    swap_risk.show();
    Ok(())
}
