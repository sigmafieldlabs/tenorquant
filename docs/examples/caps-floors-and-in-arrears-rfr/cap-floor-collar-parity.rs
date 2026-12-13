use tenorquant::VolatilityModel;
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
            ("USD.SOFR.OIS:1Y", 0.0420),
            ("USD.SOFR.OIS:2Y", 0.0405),
            ("USD.SOFR.OIS:3Y", 0.0398),
            ("USD.SOFR.OIS:5Y", 0.0392),
            ("CAP:USD.SOFR.OIS:1Y:0.04", 0.0078),
            ("CAP:USD.SOFR.OIS:2Y:0.04", 0.0084),
            ("CAP:USD.SOFR.OIS:3Y:0.04", 0.0088),
            ("CAP:USD.SOFR.OIS:5Y:0.04", 0.0091),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "3Y", "5Y"])
        .caplet_surface(
            "USD.SOFR.OIS",
            ["1Y", "2Y", "3Y", "5Y"],
            0.04,
            VolatilityModel::Normal,
        )
        .build()?;

    let cap_400 = Trade::cap("CAP-5Y-400", "USD.SOFR.OIS", "5Y", 0.0400)
        .notional(10_000_000.0)
        .build()?;
    let flr_400 = Trade::floor("FLR-5Y-400", "USD.SOFR.OIS", "5Y", 0.0400)
        .notional(10_000_000.0)
        .build()?;
    let flr_350 = Trade::floor("FLR-5Y-350", "USD.SOFR.OIS", "5Y", 0.0350)
        .notional(10_000_000.0)
        .build()?;
    let collar = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "COLLAR-5Y",
          "quantity": 1.0,
          "payload": {
            "type": "cap_floor",
            "convention": "USD.SOFR.OIS",
            "tenor": "5Y",
            "notional": 10000000.0,
            "cap_strike": 0.0400,
            "floor_strike": 0.0350,
            "long": true
          }
        }"#,
    )?;
    let swap_400 = Trade::ois("OIS-5Y-400", "USD.SOFR.OIS", "5Y")
        .notional(10_000_000.0)
        .fixed_rate(0.0400)
        .pay_fixed(true)
        .build()?;

    let pv_cap = *cap_400.valuation(&market)?.pv.amount();
    let pv_flr4 = *flr_400.valuation(&market)?.pv.amount();
    let pv_flr35 = *flr_350.valuation(&market)?.pv.amount();
    let pv_col = *collar.valuation(&market)?.pv.amount();
    let pv_swp = *swap_400.valuation(&market)?.pv.amount();
    let col_err = (pv_col - (pv_cap - pv_flr35)).abs();

    println!("5Y 4.00% Cap PV            : {} USD", fmt_signed(pv_cap));
    println!("5Y 4.00% Floor PV          : {} USD", fmt_signed(pv_flr4));
    println!(
        "Cap - Floor (4.00% K)      : {} USD",
        fmt_signed(pv_cap - pv_flr4)
    );
    println!("5Y 4.00% Payer OIS PV      : {} USD", fmt_signed(pv_swp));
    println!(
        "4.00%/3.50% Collar PV      : {} USD (decomp diff {col_err:.2} USD)",
        fmt_signed(pv_col)
    );
    Ok(())
}
