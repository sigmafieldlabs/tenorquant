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
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:6M", 0.0425),
            ("USD.SOFR.OIS:1Y", 0.0410),
            ("USD.SOFR.OIS:2Y", 0.0395),
            ("EQ.SPOT:SPX", 5900.0),
            ("EQ.FWD:SPX:6M", 5982.0),
            ("EQ.FWD:SPX:1Y", 6060.0),
            ("EQOPT:CBOE.SPX.OPT:Z27:5000", 0.2280),
            ("EQOPT:CBOE.SPX.OPT:Z27:5500", 0.2040),
            ("EQOPT:CBOE.SPX.OPT:Z27:5900", 0.1860),
            ("EQOPT:CBOE.SPX.OPT:Z27:6300", 0.1740),
            ("EQOPT:CBOE.SPX.OPT:Z27:6800", 0.1670),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["6M", "1Y", "2Y"])
        .equity_spot("SPX")
        .equity_dividend_curve("SPX", ["6M", "1Y"])
        .equity_ssvi_surface(
            "CBOE.SPX.OPT",
            ["Z27"],
            [5000.0, 5500.0, 5900.0, 6300.0, 6800.0],
        )
        .build()?;

    let var_swap = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "SPX-VAR-Z27",
          "quantity": 1.0,
          "payload": {
            "type": "variance_swap",
            "underlying": "SPX",
            "surface_contract_id": "CBOE.SPX.OPT",
            "expiry_or_month": "Z27",
            "strike_vol": 0.1950,
            "vega_notional": 100000.0,
            "is_volatility_swap": false,
            "total_days": 252,
            "long_variance": true
          }
        }"#,
    )?;
    let vol_swap = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "SPX-VOL-Z27",
          "quantity": 1.0,
          "payload": {
            "type": "variance_swap",
            "underlying": "SPX",
            "surface_contract_id": "CBOE.SPX.OPT",
            "expiry_or_month": "Z27",
            "strike_vol": 0.1950,
            "vega_notional": 100000.0,
            "is_volatility_swap": true,
            "vol_of_vol": 0.35,
            "total_days": 252,
            "long_variance": true
          }
        }"#,
    )?;

    let val_var = var_swap.valuation(&market)?;
    let val_vol = vol_swap.valuation(&market)?;
    let fair_var_vol = val_var.par_rate_or_spread.unwrap_or(0.0) * 100.0;
    let fair_vol_strike = val_vol.par_rate_or_spread.unwrap_or(0.0) * 100.0;
    let exp = Date::from_ymd(2027, 12, 17)?;
    let atm_vol = market.equity_vol("CBOE.SPX.OPT", exp, 5900.0)? * 100.0;

    println!("SPX Z27 ATM Implied Vol (K=5900)    : {atm_vol:.3}%");
    println!(
        "Fair Variance Swap Strike (K_var)   : {fair_var_vol:.3}% | \
         PV {} USD",
        fmt_signed(*val_var.pv.amount())
    );
    println!(
        "Fair Volatility Swap Strike (K_vol) : {fair_vol_strike:.3}% | \
         PV {} USD",
        fmt_signed(*val_vol.pv.amount())
    );
    let risk = var_swap.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    risk.show();
    Ok(())
}
