use tenorquant::prelude::*;

fn main() -> Result<()> {
    let quotes = datasets::usd_rates_quotes()?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y", "10Y"])
        .build()?;

    let swap = Trade::ois("USD-OIS-5Y", "USD.SOFR.OIS", "5Y")
        .notional(10_000_000.0)
        .fixed_rate(0.0375)
        .pay_fixed(true)
        .build()?;
    let book = Book::from_trades([swap.clone()])?;

    let snap_json = quotes.to_snapshot_json()?;
    let trade_json = swap.to_json()?;
    let book_json = book.to_json()?;

    let snap_v: serde_json::Value =
        serde_json::from_str(&snap_json).unwrap_or_default();
    let trade_v: serde_json::Value =
        serde_json::from_str(&trade_json).unwrap_or_default();
    let book_v: serde_json::Value =
        serde_json::from_str(&book_json).unwrap_or_default();

    let q_reload = Quotes::from_snapshot_json(&snap_json)?;
    let b_reload = Book::from_json(&book_json)?;
    let hash_ok = q_reload.hash() == quotes.hash();
    let usd = Currency::new("USD")?;
    let pv_diff = (*b_reload.valuation(&market, usd)?.total.amount()
        - *book.valuation(&market, usd)?.total.amount())
    .abs();

    let mut future_doc = trade_v.clone();
    future_doc["schema_version"] = serde_json::json!(99);
    let bad_str = serde_json::to_string(&future_doc).unwrap_or_default();
    let v99_rejected = match Trade::from_json(&bad_str) {
        Err(Error::Validation(rep)) => {
            rep.issues().iter().any(|i| i.path == "schema_version")
        }
        _ => false,
    };

    println!("Engine release version       : {}", version());
    println!(
        "Envelope schema versions     : snap={} trade={} book={}",
        snap_v["schema_version"],
        trade_v["schema_version"],
        book_v["schema_version"]
    );
    println!("Snapshot SHA-256 preserved   : {hash_ok}");
    println!("Book round-trip PV diff      : {pv_diff:.8} USD");
    println!("Unknown schema_version=99    : rejected={v99_rejected}");
    Ok(())
}
