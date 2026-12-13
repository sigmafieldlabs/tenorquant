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

fn build_american(
    id: &str,
    strike: f64,
    is_call: bool,
    use_tree: bool,
) -> Result<Trade> {
    Trade::from_json(&format!(
        r#"{{
          "schema_version": 1,
          "trade_id": "{id}",
          "quantity": 1.0,
          "convention_overrides": {{
            "discrete_dividends": [
              {{ "ex_date": "2027-02-12", "amount": 2.50 }},
              {{ "ex_date": "2027-05-14", "amount": 2.50 }},
              {{ "ex_date": "2027-08-13", "amount": 2.50 }},
              {{ "ex_date": "2027-11-12", "amount": 2.50 }}
            ]
          }},
          "payload": {{
            "type": "american_stock_option",
            "underlying": "AAPL",
            "expiry_or_tenor": "2027-11-19",
            "strike": {strike},
            "call": {is_call},
            "contracts": 10.0,
            "multiplier": 100.0,
            "flat_volatility": 0.28,
            "use_tree": {use_tree},
            "tree_steps": 200,
            "pde_grid": [220, 160],
            "long": true
          }}
        }}"#
    ))
}

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:6M", 0.0425),
            ("USD.SOFR.OIS:1Y", 0.0410),
            ("USD.SOFR.OIS:2Y", 0.0395),
            ("EQ.SPOT:AAPL", 225.00),
            ("EQ.FWD:AAPL:6M", 229.20),
            ("EQ.FWD:AAPL:1Y", 233.50),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["6M", "1Y", "2Y"])
        .equity_spot("AAPL")
        .equity_dividend_curve("AAPL", ["6M", "1Y"])
        .build()?;

    let put_tree = build_american("AAPL-260P-TREE", 260.0, false, true)?;
    let put_pde = build_american("AAPL-260P-PDE", 260.0, false, false)?;
    let call_tree = build_american("AAPL-200C-TREE", 200.0, true, true)?;
    let call_pde = build_american("AAPL-200C-PDE", 200.0, true, false)?;

    let pv_pt = *put_tree.valuation(&market)?.pv.amount();
    let pv_pp = *put_pde.valuation(&market)?.pv.amount();
    let pv_ct = *call_tree.valuation(&market)?.pv.amount();
    let pv_cp = *call_pde.valuation(&market)?.pv.amount();

    println!("10x AAPL 260 Amer Put  (Tree) : {} USD", fmt_usd(pv_pt, false));
    println!(
        "10x AAPL 260 Amer Put  (PDE)  : {} USD (Diff {} USD)",
        fmt_usd(pv_pp, false),
        fmt_usd(pv_pt - pv_pp, true)
    );
    println!("10x AAPL 200 Amer Call (Tree) : {} USD", fmt_usd(pv_ct, false));
    println!(
        "10x AAPL 200 Amer Call (PDE)  : {} USD (Diff {} USD)",
        fmt_usd(pv_cp, false),
        fmt_usd(pv_ct - pv_cp, true)
    );
    Ok(())
}
