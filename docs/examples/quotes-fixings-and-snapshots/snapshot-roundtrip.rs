use tenorquant::prelude::*;

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:3M", 0.0430),
            ("USD.SOFR.OIS:6M", 0.0418),
            ("USD.SOFR.OIS:1Y", 0.0405),
            ("USD.SOFR.OIS:2Y", 0.0392),
            ("USD.SOFR.OIS:5Y", 0.0388),
            ("FIXING:USD.SOFR:2026-11-18", 0.0455),
            ("FIXING:USD.SOFR:2026-11-19", 0.0455),
        ],
    )?;

    let snapshot_json = quotes.to_snapshot_json()?;
    let reloaded = Quotes::from_snapshot_json(&snapshot_json)?;
    let same_hash = if quotes.hash() == reloaded.hash() {
        "yes"
    } else {
        "no"
    };

    let market = Market::calibrate(&reloaded)
        .rate_curve("USD.SOFR.OIS", ["3M", "6M", "1Y", "2Y", "5Y"])
        .build()?;
    let trade_dt = Date::from_ymd(2026, 11, 16)?;
    let seasoned = Trade::ois("SOFR-SEASONED-1Y", "USD.SOFR.OIS", "1Y")
        .notional(10_000_000.0)
        .fixed_rate(0.0405)
        .pay_fixed(true)
        .trade_date(trade_dt)
        .build()?;
    let val = seasoned.valuation(&market)?;

    println!(
        "Snapshot JSON : {} bytes | hash={} | verified={same_hash}",
        snapshot_json.len(),
        &reloaded.hash()[..12]
    );
    println!(
        "Seasoned 1Y   : PV {:+.2} {}",
        *val.pv.amount(),
        val.pv.currency().code()
    );
    println!("{val}");
    val.show();
    Ok(())
}
