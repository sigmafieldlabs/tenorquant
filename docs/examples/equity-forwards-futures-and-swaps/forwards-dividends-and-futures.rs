use tenorquant::prelude::*;

fn fmt_num(x: f64, signed: bool) -> String {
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
            ("USD.SOFR.OIS:3M", 0.0435),
            ("USD.SOFR.OIS:6M", 0.0425),
            ("USD.SOFR.OIS:1Y", 0.0410),
            ("USD.SOFR.OIS:2Y", 0.0395),
            ("EQ.SPOT:SPX", 5900.00),
            ("EQ.FWD:SPX:3M", 5943.00),
            ("EQ.FWD:SPX:6M", 5985.00),
            ("EQ.FWD:SPX:1Y", 6065.00),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["3M", "6M", "1Y", "2Y"])
        .equity_spot("SPX")
        .equity_dividend_curve("SPX", ["3M", "6M", "1Y"])
        .build()?;

    let fwd_clean = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "SPX-FWD-1Y-CLEAN",
          "quantity": 1.0,
          "payload": {
            "type": "index_forward",
            "index": "SPX",
            "expiry_or_tenor": "1Y",
            "strike": 6000.00,
            "multiplier": 100.0,
            "long": true
          }
        }"#,
    )?;
    let fwd_escrow = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "SPX-FWD-1Y-DIV",
          "quantity": 1.0,
          "convention_overrides": {
            "equity_repo_spread": 0.0050,
            "discrete_dividends": [
              { "ex_date": "2027-03-19", "amount": 25.0 },
              { "ex_date": "2027-06-18", "amount": 25.0 }
            ]
          },
          "payload": {
            "type": "index_forward",
            "index": "SPX",
            "expiry_or_tenor": "1Y",
            "strike": 6000.00,
            "multiplier": 100.0,
            "long": true
          }
        }"#,
    )?;
    let es_fut = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "ES-Z27-2X",
          "quantity": 1.0,
          "payload": {
            "type": "index_future",
            "contract_id": "CME.ES.FUT",
            "expiry_or_month": "Z27",
            "quoted_price": 6000.00,
            "contracts": 2.0,
            "long": true
          }
        }"#,
    )?;

    let v_clean = fwd_clean.valuation(&market)?;
    let v_escrow = fwd_escrow.valuation(&market)?;
    let v_fut = es_fut.valuation(&market)?;

    let f_clean = v_clean.par_rate_or_spread.unwrap_or(0.0);
    let f_escrow = v_escrow.par_rate_or_spread.unwrap_or(0.0);
    let f_fut = v_fut.par_rate_or_spread.unwrap_or(0.0);

    println!(
        "OTC 1Y SPX Fwd (continuous)  : Fair {} | PV {} USD",
        fmt_num(f_clean, false),
        fmt_num(*v_clean.pv.amount(), true)
    );
    println!(
        "OTC 1Y SPX Fwd (divs + repo) : Fair {} | PV {} USD",
        fmt_num(f_escrow, false),
        fmt_num(*v_escrow.pv.amount(), true)
    );
    println!(
        "CME E-mini ES Z27 (2x $50)   : Fair {} | VM {} USD",
        fmt_num(f_fut, false),
        fmt_num(*v_fut.pv.amount(), true)
    );
    let risk = fwd_clean.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    risk.show();
    Ok(())
}
