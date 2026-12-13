use tenorquant::market::covered_interest_forward;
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

fn main() -> Result<()> {
    let quotes = datasets::desk_quotes()?;
    let market = datasets::calibrate_desk_market(&quotes)?;

    let eur = Currency::new("EUR")?;
    let usd = Currency::new("USD")?;
    let d_1y = Date::from_ymd(2027, 11, 22)?;

    let spot_eu = market.fx_spot("EURUSD")?;
    let df_eur = market.discount_factor(eur, d_1y)?;
    let df_usd = market.discount_factor(usd, d_1y)?;
    let cip_eu = covered_interest_forward(spot_eu, df_eur, df_usd)?;
    let mkt_fwd_eu = market.fx_forward("EURUSD", d_1y)?;
    let pts_eu = (mkt_fwd_eu - spot_eu) * 10_000.0;

    let spot_uj = market.fx_spot("USDJPY")?;
    let mkt_fwd_uj = market.fx_forward("USDJPY", d_1y)?;
    let pts_uj = (mkt_fwd_uj - spot_uj) * 100.0;

    let fwd_trade = Trade::fx_forward("EURUSD-FWD-1Y", "EURUSD", "1Y")
        .base_notional(10_000_000.0)
        .fixed_forward(1.0850)
        .build()?;
    let val = fwd_trade.valuation(&market)?;
    let par_fwd = val.par_rate_or_spread.unwrap_or(0.0);

    println!(
        "EURUSD Spot {spot_eu:.4} | 1Y CIP {cip_eu:.4} | \
         Pts {pts_eu:+.1} pips"
    );
    println!(
        "USDJPY Spot {spot_uj:.2} | 1Y Fwd {mkt_fwd_uj:.2} | \
         Pts {pts_uj:+.1} sen"
    );
    println!(
        "EUR 10M Fwd @ 1.0850 : PV {} USD | Fair Fwd {par_fwd:.4}",
        fmt_signed(*val.pv.amount())
    );
    Ok(())
}
