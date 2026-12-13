use tenorquant::prelude::*;

fn clean_zero(x: f64) -> f64 {
    if x.abs() < 1e-5 { 0.0 } else { x.abs() }
}

fn main() -> Result<()> {
    let quotes = datasets::desk_quotes()?;
    let market = datasets::calibrate_desk_market(&quotes)?;

    let ois_par = Trade::ois("PAR-OIS-5Y", "USD.SOFR.OIS", "5Y")
        .notional(10_000_000.0)
        .fixed_rate(0.0388)
        .pay_fixed(true)
        .build()?;
    let ois_err = clean_zero(*ois_par.valuation(&market)?.pv.amount());

    let fx_c = Trade::fx_option("FX-C", "EURUSD", "1Y", 1.0950)
        .base_notional(10_000_000.0)
        .call(true)
        .build()?;
    let fx_p = Trade::fx_option("FX-P", "EURUSD", "1Y", 1.0950)
        .base_notional(10_000_000.0)
        .call(false)
        .build()?;
    let fx_f = Trade::fx_forward("FX-F", "EURUSD", "1Y")
        .base_notional(10_000_000.0)
        .fixed_forward(1.0950)
        .build()?;
    let fx_pcp_err = clean_zero(
        *fx_c.valuation(&market)?.pv.amount()
            - *fx_p.valuation(&market)?.pv.amount()
            - *fx_f.valuation(&market)?.pv.amount(),
    );

    let eq_c = Trade::index_option("SPX-C", "CBOE.SPX.OPT", "M27", 5900.0)
        .call(true)
        .contracts(10.0)
        .build()?;
    let eq_p = Trade::index_option("SPX-P", "CBOE.SPX.OPT", "M27", 5900.0)
        .call(false)
        .contracts(10.0)
        .build()?;
    let eq_f = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "SPX-F",
          "quantity": 1.0,
          "payload": {
            "type": "index_forward",
            "index": "SPX",
            "expiry_or_tenor": "2027-06-17",
            "strike": 5900.0,
            "multiplier": 1000.0,
            "long": true
          }
        }"#,
    )?;
    let eq_pcp_err = clean_zero(
        *eq_c.valuation(&market)?.pv.amount()
            - *eq_p.valuation(&market)?.pv.amount()
            - *eq_f.valuation(&market)?.pv.amount(),
    );

    let cds_b = Trade::standard_cds(
        "CDS-BUY",
        "ACME.SNRFOR.USD.XR14",
        "2031-12-20",
    )
    .notional(10_000_000.0)
    .coupon(0.0100)
    .protection_buyer(true)
    .build()?;
    let cds_s = Trade::standard_cds(
        "CDS-SELL",
        "ACME.SNRFOR.USD.XR14",
        "2031-12-20",
    )
    .notional(10_000_000.0)
    .coupon(0.0100)
    .protection_buyer(false)
    .build()?;
    let cds_sym_err = clean_zero(
        *cds_b.valuation(&market)?.pv.amount()
            + *cds_s.valuation(&market)?.pv.amount(),
    );

    println!("5Y OIS par-quote calibration residual : {ois_err:.4} USD");
    println!("1Y EURUSD FX put-call parity residual : {fx_pcp_err:.4} USD");
    println!("M27 SPX equity put-call parity error  : {eq_pcp_err:.4} USD");
    println!("5Y ACME CDS buyer+seller zero-sum err : {cds_sym_err:.4} USD");
    Ok(())
}
