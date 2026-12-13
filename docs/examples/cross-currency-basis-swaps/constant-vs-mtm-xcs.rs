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
    let quotes = datasets::g10_cross_currency_next_quotes()?;
    let market = datasets::calibrate_g10_market(&quotes)?;

    let td = Date::from_ymd(2026, 11, 18)?;
    let const_xcs = Trade::cross_currency_swap(
        "GBPUSD-CONST-5Y",
        "GBP.SONIA.OIS",
        "USD.SOFR.OIS",
        "5Y",
    )
    .trade_date(td)
    .base_notional(10_000_000.0)
    .initial_fx_rate(1.2200)
    .base_spread(-0.0012)
    .pay_base(false)
    .build()?;

    let mtm_xcs = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "GBPUSD-MTM-5Y",
          "quantity": 1.0,
          "payload": {
            "type": "mtm_cross_currency_swap",
            "base_ois_convention": "GBP.SONIA.OIS",
            "quote_ois_convention": "USD.SOFR.OIS",
            "tenor": "5Y",
            "base_notional": 10000000.0,
            "base_spread": -0.0012,
            "pay_base": false,
            "clearing_profile": "INTERDEALER.RFR.XCS.2D",
            "trade_date": "2026-11-18"
          }
        }"#,
    )?;

    let pv_c = *const_xcs.valuation(&market)?.pv.amount();
    let pv_m = *mtm_xcs.valuation(&market)?.pv.amount();

    println!(
        "Seasoned Const-Notional XCS (FX0=1.2200) PV : {} USD",
        fmt_signed(pv_c)
    );
    println!(
        "Principal-Resetting MTM XCS              PV : {} USD",
        fmt_signed(pv_m)
    );
    let risk = const_xcs.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    risk.show();
    Ok(())
}
