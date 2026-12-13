use tenorquant::prelude::*;

fn fmt_usd(x: f64, signed: bool) -> String {
    let v = if x.abs() < 1e-9 { 0.0 } else { x };
    let sign = if v < 0.0 {
        "-"
    } else if signed {
        "+"
    } else {
        ""
    };
    let s = format!("{:.2}", v.abs());
    let (int_part, dec_part) = s.split_once('.').unwrap_or((&s, "00"));
    let mut rev = String::new();
    for (idx, ch) in int_part.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            rev.push(',');
        }
        rev.push(ch);
    }
    let grouped: String = rev.chars().rev().collect();
    format!("{sign}{grouped}.{dec_part}")
}

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:6M", 0.0425),
            ("USD.SOFR.OIS:1Y", 0.0410),
            ("USD.SOFR.OIS:2Y", 0.0395),
            ("EQ.SPOT:SPX", 5900.00),
            ("EQ.FWD:SPX:6M", 5985.00),
            ("EQ.FWD:SPX:1Y", 6065.00),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["6M", "1Y", "2Y"])
        .equity_spot("SPX")
        .equity_dividend_curve("SPX", ["6M", "1Y"])
        .build()?;

    let trs_tr = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "SPX-TRS-TOTAL",
          "quantity": 1.0,
          "payload": {
            "type": "equity_trs",
            "underlying": "SPX",
            "funding_convention": "USD.SOFR.OIS",
            "tenor": "1Y",
            "shares": 1000.0,
            "dividend_pass_through": 1.0,
            "receive_equity": true
          }
        }"#,
    )?;
    let trs_pr = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "SPX-TRS-PRICE",
          "quantity": 1.0,
          "payload": {
            "type": "equity_trs",
            "underlying": "SPX",
            "funding_convention": "USD.SOFR.OIS",
            "tenor": "1Y",
            "shares": 1000.0,
            "dividend_pass_through": 0.0,
            "receive_equity": true
          }
        }"#,
    )?;
    let trs_seasoned = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "SPX-TRS-MTM",
          "quantity": 1.0,
          "payload": {
            "type": "equity_trs",
            "underlying": "SPX",
            "funding_convention": "USD.SOFR.OIS",
            "tenor": "1Y",
            "shares": 1000.0,
            "initial_price": 5800.00,
            "funding_spread": 0.0035,
            "dividend_pass_through": 1.0,
            "receive_equity": true
          }
        }"#,
    )?;
    let div_par = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "SPX-DIVSWAP-PAR",
          "quantity": 1.0,
          "payload": {
            "type": "dividend_swap",
            "underlying": "SPX",
            "start_date": "2026-11-20",
            "maturity_date": "2027-11-22",
            "multiplier": 1000.0,
            "realised_dividends": 0.0,
            "long_dividends": true
          }
        }"#,
    )?;
    let div_seas = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "SPX-DIVSWAP-SEAS",
          "quantity": 1.0,
          "payload": {
            "type": "dividend_swap",
            "underlying": "SPX",
            "start_date": "2026-11-20",
            "maturity_date": "2027-11-22",
            "multiplier": 1000.0,
            "dividend_strike": 82.00,
            "realised_dividends": 20.00,
            "long_dividends": true
          }
        }"#,
    )?;

    let raw_tr =
        trs_tr.valuation(&market)?.par_rate_or_spread.unwrap_or(0.0) * 1e4;
    let tr_sp_bps = if raw_tr.abs() < 1e-9 { 0.0 } else { raw_tr };
    let pr_sp_bps =
        trs_pr.valuation(&market)?.par_rate_or_spread.unwrap_or(0.0) * 1e4;
    let trs_pv = *trs_seasoned.valuation(&market)?.pv.amount();
    let div_k = div_par.valuation(&market)?.par_rate_or_spread.unwrap_or(0.0);
    let div_pv = *div_seas.valuation(&market)?.pv.amount();

    println!("1Y Total-Return TRS par spread : {tr_sp_bps:+.2} bps over SOFR");
    println!("1Y Price-Return TRS par spread : {pr_sp_bps:+.2} bps over SOFR");
    println!(
        "Seasoned Total-Return TRS PV   : {} USD",
        fmt_usd(trs_pv, true)
    );
    println!("1Y SPX Dividend Swap par level : {div_k:.2} index pts");
    println!(
        "Seasoned Dividend Swap PV      : {} USD",
        fmt_usd(div_pv, true)
    );
    Ok(())
}
