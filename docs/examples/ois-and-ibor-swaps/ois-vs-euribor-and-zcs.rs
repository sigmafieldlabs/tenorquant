use tenorquant::prelude::*;

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("EUR.ESTR.OIS:1Y", 0.0245),
            ("EUR.ESTR.OIS:2Y", 0.0235),
            ("EUR.ESTR.OIS:5Y", 0.0230),
            ("EUR.ESTR.OIS:10Y", 0.0242),
            ("EUR.EURIBOR.6M.IRS:1Y", 0.0265),
            ("EUR.EURIBOR.6M.IRS:2Y", 0.0256),
            ("EUR.EURIBOR.6M.IRS:5Y", 0.0254),
            ("EUR.EURIBOR.6M.IRS:10Y", 0.0268),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("EUR.ESTR.OIS", ["1Y", "2Y", "5Y", "10Y"])
        .ibor_curve("EUR.EURIBOR.6M.IRS", ["1Y", "2Y", "5Y", "10Y"], None, None)
        .build()?;

    let ois = Trade::ois("ESTR-5Y", "EUR.ESTR.OIS", "5Y")
        .notional(20_000_000.0)
        .fixed_rate(0.0220)
        .pay_fixed(true)
        .build()?;
    let ois_val = ois.valuation(&market)?;

    let irs = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "EURIBOR6M-5Y",
          "quantity": 1.0,
          "payload": {
            "type": "ibor_swap",
            "convention": "EUR.EURIBOR.6M.IRS",
            "tenor": "5Y",
            "notional": 20000000.0,
            "fixed_or_spread": 0.0244,
            "pay_first": true
          }
        }"#,
    )?;
    let irs_val = irs.valuation(&market)?;

    let basis = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "EUR-6M-ESTR-BASIS-5Y",
          "quantity": 1.0,
          "payload": {
            "type": "ibor_swap",
            "convention": "EUR.EURIBOR.6M.IRS",
            "second_convention": "EUR.ESTR.OIS",
            "tenor": "5Y",
            "notional": 20000000.0,
            "pay_first": false
          }
        }"#,
    )?;
    let basis_sp =
        basis.valuation(&market)?.par_rate_or_spread.unwrap_or(0.0) * 10_000.0;

    let zcs = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "EUR-ZCS-5Y",
          "quantity": 1.0,
          "payload": {
            "type": "zero_coupon_swap",
            "currency": "EUR",
            "tenor_or_maturity": "5Y",
            "notional": 20000000.0,
            "day_count": "act_365_f",
            "pay_fixed": true
          }
        }"#,
    )?;
    let zcs_par =
        zcs.valuation(&market)?.par_rate_or_spread.unwrap_or(0.0) * 100.0;

    let ois_par = ois_val.par_rate_or_spread.unwrap_or(0.0) * 100.0;
    let irs_par = irs_val.par_rate_or_spread.unwrap_or(0.0) * 100.0;
    println!(
        "5Y ESTR OIS (2.20% K)    : PV {:+.2} EUR | Par {ois_par:.4}%",
        *ois_val.pv.amount()
    );
    println!(
        "5Y 6M-Euribor (2.44% K)  : PV {:+.2} EUR | Par {irs_par:.4}%",
        *irs_val.pv.amount()
    );
    println!("5Y Euribor/ESTR Basis    : Par spread {basis_sp:+.2} bps");
    println!("5Y EUR Zero-Coupon Swap  : Par rate   {zcs_par:.4}%");
    println!("{}", irs.risk(&market, RiskOptions::new())?);
    Ok(())
}
