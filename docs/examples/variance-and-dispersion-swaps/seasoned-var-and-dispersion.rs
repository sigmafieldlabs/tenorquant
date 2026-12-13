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

    let seasoned_var = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "SPX-VAR-SEASONED",
          "quantity": 1.0,
          "payload": {
            "type": "variance_swap",
            "underlying": "SPX",
            "surface_contract_id": "CBOE.SPX.OPT",
            "expiry_or_month": "Z27",
            "strike_vol": 0.1950,
            "vega_notional": 100000.0,
            "realised_variance": 0.0625,
            "elapsed_days": 126,
            "total_days": 252,
            "long_variance": true
          }
        }"#,
    )?;
    let dispersion = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "SPX-DISPERSION-Z27",
          "quantity": 1.0,
          "payload": {
            "type": "dispersion_swap",
            "index_underlying": "SPX",
            "index_surface_id": "CBOE.SPX.OPT",
            "expiry_or_month": "Z27",
            "index_strike_vol": 0.2050,
            "constituents": [
              ["AAPL", 0.35, 0.2750, 0.2850],
              ["MSFT", 0.35, 0.2550, 0.2650],
              ["NVDA", 0.30, 0.4200, 0.4350]
            ],
            "vega_notional": 100000.0,
            "long_dispersion": true
          }
        }"#,
    )?;

    let pv_seas = *seasoned_var.valuation(&market)?.pv.amount();
    let val_disp = dispersion.valuation(&market)?;
    let impl_corr = val_disp.par_rate_or_spread.unwrap_or(0.0) * 100.0;

    println!(
        "Mid-Life Seasoned Var Swap (25% real) : {} USD",
        fmt_signed(pv_seas)
    );
    println!(
        "Long Dispersion Package PV            : {} USD | \
         Implied Corr {impl_corr:.1}%",
        fmt_signed(*val_disp.pv.amount())
    );
    Ok(())
}
