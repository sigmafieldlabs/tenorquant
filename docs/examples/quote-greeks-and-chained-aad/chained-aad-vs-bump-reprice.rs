use std::collections::BTreeMap;
use tenorquant::{format_shorthand_key, prelude::*};

fn calibrate_chain(pairs: &[(&str, f64)]) -> Result<Market> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(as_of, pairs.iter().copied())?;
    Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y"])
        .rate_curve("EUR.ESTR.OIS", ["1Y", "2Y", "5Y"])
        .fx_spot("EURUSD")
        .xcs_curve("EUR.ESTR.OIS", "USD.SOFR.OIS", ["1Y", "2Y", "5Y"])
        .build()
}

fn main() -> Result<()> {
    let base_pairs = [
        ("USD.SOFR.OIS:1Y", 0.0418),
        ("USD.SOFR.OIS:2Y", 0.0402),
        ("USD.SOFR.OIS:5Y", 0.0388),
        ("EUR.ESTR.OIS:1Y", 0.0238),
        ("EUR.ESTR.OIS:2Y", 0.0228),
        ("EUR.ESTR.OIS:5Y", 0.0224),
        ("FX.SPOT:EURUSD", 1.0850),
        ("EURUSD.XCS:1Y", -0.0012),
        ("EURUSD.XCS:2Y", -0.0015),
        ("EURUSD.XCS:5Y", -0.0018),
    ];
    let market = calibrate_chain(&base_pairs)?;
    let xcs = Trade::cross_currency_swap(
        "EURUSD-XCS-3Y",
        "EUR.ESTR.OIS",
        "USD.SOFR.OIS",
        "3Y",
    )
    .base_notional(25_000_000.0)
    .base_spread(0.0010)
    .initial_fx_rate(1.0850)
    .pay_base(true)
    .build()?;

    let risk = xcs.risk(&market, RiskOptions::new())?;
    let aad_map: BTreeMap<String, f64> = risk
        .delta
        .values
        .iter()
        .map(|(k, &v)| (format_shorthand_key(k), v))
        .collect();

    let check_keys = [
        "USD.SOFR.OIS:2Y",
        "USD.SOFR.OIS:5Y",
        "EUR.ESTR.OIS:2Y",
        "EUR.ESTR.OIS:5Y",
        "EURUSD.XCS:2Y",
        "EURUSD.XCS:5Y",
    ];
    let h = 0.5e-4;
    for key in check_keys {
        let up: Vec<(&str, f64)> = base_pairs
            .iter()
            .map(|&(k, v)| (k, if k == key { v + h } else { v }))
            .collect();
        let dn: Vec<(&str, f64)> = base_pairs
            .iter()
            .map(|&(k, v)| (k, if k == key { v - h } else { v }))
            .collect();
        let m_up = calibrate_chain(&up)?;
        let m_dn = calibrate_chain(&dn)?;
        let pv_up = *xcs.valuation(&m_up)?.pv.amount();
        let pv_dn = *xcs.valuation(&m_dn)?.pv.amount();
        let fd_1bp = (pv_up - pv_dn) / (2.0 * h) * 1e-4;
        let aad_1bp = aad_map.get(key).copied().unwrap_or(0.0);
        let diff = (aad_1bp - fd_1bp).abs();
        println!(
            "{key:<16} | AAD {aad_1bp:+8.2} | \
             Central FD {fd_1bp:+8.2} | Diff {diff:.4} USD"
        );
    }

    println!("{risk}");
    risk.show();
    Ok(())
}
