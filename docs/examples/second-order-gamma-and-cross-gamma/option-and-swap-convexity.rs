use std::collections::BTreeMap;
use tenorquant::{format_shorthand_key, prelude::*};

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:1Y", 0.0418),
            ("USD.SOFR.OIS:2Y", 0.0402),
            ("USD.SOFR.OIS:5Y", 0.0388),
            ("USD.SOFR.OIS:10Y", 0.0398),
            ("EUR.ESTR.OIS:1Y", 0.0238),
            ("EUR.ESTR.OIS:2Y", 0.0228),
            ("FX.SPOT:EURUSD", 1.0850),
            ("FXOPT:EURUSD:1Y:ATM", 0.0845),
            ("FXOPT:EURUSD:1Y:25RR", -0.0095),
            ("FXOPT:EURUSD:1Y:25BF", 0.0032),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y", "10Y"])
        .rate_curve("EUR.ESTR.OIS", ["1Y", "2Y"])
        .fx_spot("EURUSD")
        .fx_vol_surface("EURUSD", ["1Y"])
        .build()?;

    let book = Book::from_trades([
        Trade::fx_option("EURUSD-CALL-1Y", "EURUSD", "1Y", 1.1300)
            .base_notional(25_000_000.0)
            .call(true)
            .desk("FX Vol")
            .build()?,
        Trade::ois("USD-OIS-10Y", "USD.SOFR.OIS", "10Y")
            .notional(25_000_000.0)
            .fixed_rate(0.0398)
            .pay_fixed(false)
            .desk("Rates")
            .build()?,
    ])?;

    let opts = RiskOptions::new().with_gamma(true);
    let risk = book.risk(&market, Currency::new("USD")?, opts)?;
    let mut g_map: BTreeMap<(String, String), f64> = BTreeMap::new();
    if let Some(gm) = &risk.gamma {
        for ((k1, k2), &v) in &gm.values {
            g_map.insert(
                (format_shorthand_key(k1), format_shorthand_key(k2)),
                v,
            );
        }
    }

    println!("Diagonal Gamma (USD / +1 bp^2):");
    for k in [
        "FX.SPOT:EURUSD",
        "FXOPT:EURUSD:1Y:ATM",
        "USD.SOFR.OIS:10Y",
    ] {
        let val = g_map
            .get(&(k.to_owned(), k.to_owned()))
            .copied()
            .unwrap_or(0.0);
        println!("  {k:<22} : {val:+8.4}");
    }

    println!("Off-Diagonal Cross-Gamma (USD / +1 bp^2):");
    for (k1, k2) in [
        ("FX.SPOT:EURUSD", "FXOPT:EURUSD:1Y:ATM"),
        ("FX.SPOT:EURUSD", "USD.SOFR.OIS:1Y"),
        ("USD.SOFR.OIS:1Y", "FXOPT:EURUSD:1Y:ATM"),
    ] {
        let val = g_map
            .get(&(k1.to_owned(), k2.to_owned()))
            .copied()
            .unwrap_or(0.0);
        let label = format!("{k1} x {k2}");
        println!("  {label:<45} : {val:+8.4}");
    }

    println!("{risk}");
    risk.show();
    Ok(())
}
