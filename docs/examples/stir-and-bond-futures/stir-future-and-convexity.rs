use tenorquant::prelude::*;

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:6M", 0.0422),
            ("USD.SOFR.OIS:1Y", 0.0405),
            ("USD.SOFR.OIS:2Y", 0.0390),
            ("USD.SOFR.OIS:3Y", 0.0386),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["6M", "1Y", "2Y", "3Y"])
        .build()?;

    let raw_stir = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "SR3-2YX3M-RAW",
          "quantity": 1.0,
          "payload": {
            "type": "stir_future",
            "convention": "USD.SOFR.OIS",
            "start_tenor": "2Y",
            "length_tenor": "3M",
            "quoted_price": 96.2000,
            "contracts": 40.0,
            "contract_notional": 1000000.0,
            "convexity_adjustment": 0.0,
            "long": true
          }
        }"#,
    )?;
    let adj_stir = Trade::from_json(
        r#"{
          "schema_version": 1,
          "trade_id": "SR3-2YX3M-CONV",
          "quantity": 1.0,
          "payload": {
            "type": "stir_future",
            "convention": "USD.SOFR.OIS",
            "start_tenor": "2Y",
            "length_tenor": "3M",
            "quoted_price": 96.2000,
            "contracts": 40.0,
            "contract_notional": 1000000.0,
            "convexity_adjustment": 0.0300,
            "long": true
          }
        }"#,
    )?;

    let v_raw = raw_stir.valuation(&market)?;
    let v_adj = adj_stir.valuation(&market)?;
    let px_raw = v_raw.par_rate_or_spread.unwrap_or(0.0);
    let px_adj = v_adj.par_rate_or_spread.unwrap_or(0.0);
    let pv_raw = *v_raw.pv.amount();
    let pv_adj = *v_adj.pv.amount();

    println!(
        "Unadjusted 2Yx3M STIR : Fair IMM {px_raw:.4} | \
         Impl rate {:.4}% | PV {pv_raw:+.2} USD",
        100.0 - px_raw
    );
    println!(
        "Convexity-adj (+3bp)  : Fair IMM {px_adj:.4} | \
         Impl rate {:.4}% | PV {pv_adj:+.2} USD",
        100.0 - px_adj
    );
    println!("Convexity PV drag     : {:+.2} USD", pv_adj - pv_raw);
    Ok(())
}
