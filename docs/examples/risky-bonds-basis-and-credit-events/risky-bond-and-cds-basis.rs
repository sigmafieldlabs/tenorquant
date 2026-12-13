use tenorquant::prelude::*;

fn fmt_usd(x: f64) -> String {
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
    if x < 0.0 {
        format!("-{grouped}.{d}")
    } else {
        format!("{grouped}.{d}")
    }
}

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:1Y", 0.0420),
            ("USD.SOFR.OIS:3Y", 0.0402),
            ("USD.SOFR.OIS:5Y", 0.0392),
            ("CDS.ACME.SNRFOR.USD.XR14:1Y", 0.0085),
            ("CDS.ACME.SNRFOR.USD.XR14:3Y", 0.0115),
            ("CDS.ACME.SNRFOR.USD.XR14:5Y", 0.0140),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "3Y", "5Y"])
        .cds_curve("ACME.SNRFOR.USD.XR14", ["1Y", "3Y", "5Y"], 0.01, 0.40)
        .build()?;

    let risky_bond = Trade::risky_bond(
        "ACME-BOND-5Y",
        "ACME.SNRFOR.USD.XR14",
        Date::from_ymd(2026, 11, 20)?,
        Date::from_ymd(2031, 11, 20)?,
        0.0525,
    )
    .notional(10_000_000.0)
    .recovery_rate(0.40)
    .build()?;

    let credit_asw = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "ACME-ASW-5Y",
          "quantity": 1.0,
          "payload": {
            "type": "credit_asset_swap",
            "credit_id": "ACME.SNRFOR.USD.XR14",
            "issue_date": "2026-11-20",
            "maturity_date": "2031-11-20",
            "coupon_rate": 0.0525,
            "notional": 10000000.0,
            "recovery_rate": 0.40,
            "bond_clean_price": 98.40,
            "float_convention": "USD.SOFR.OIS",
            "market_value_mode": false
          }
        }"#,
    )?;

    let pv_bond = *risky_bond.valuation(&market)?.pv.amount();
    let asw_sp_bp = credit_asw
        .valuation(&market)?
        .par_rate_or_spread
        .unwrap_or(0.0)
        * 10_000.0;
    let cds_5y_bp = 140.0;
    let basis_bp = cds_5y_bp - asw_sp_bp;

    println!("5.25% Risky Corporate Bond PV : {} USD", fmt_usd(pv_bond));
    println!("Par-Par ASW Spread @ 98.40 Px : {asw_sp_bp:+.2} bps");
    println!("5Y CDS - ASW Bond Basis       : {basis_bp:+.2} bps");
    Ok(())
}
