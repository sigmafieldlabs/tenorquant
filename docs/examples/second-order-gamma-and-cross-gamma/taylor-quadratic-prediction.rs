use std::collections::BTreeMap;
use tenorquant::{format_shorthand_key, prelude::*};

fn fmt_usd(x: f64) -> String {
    let v = if x.abs() < 1e-9 { 0.0 } else { x };
    let sign = if v < 0.0 { "-" } else { "+" };
    let s = format!("{:.2}", v.abs());
    let (int_part, dec_part) = s.split_once('.').unwrap_or((&s, "00"));
    let mut rev = String::new();
    for (idx, ch) in int_part.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            rev.push(',');
        }
        rev.push(ch);
    }
    let grouped: String = rev.chars().rev().collect();
    format!("{sign}{grouped}.{dec_part}")
}

fn calibrate(pairs: &[(&str, f64)]) -> Result<Market> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(as_of, pairs.iter().copied())?;
    Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y", "10Y"])
        .rate_curve("EUR.ESTR.OIS", ["1Y", "2Y"])
        .fx_spot("EURUSD")
        .fx_vol_surface("EURUSD", ["1Y"])
        .build()
}

fn main() -> Result<()> {
    let base_pairs = [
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
    ];
    let m_base = calibrate(&base_pairs)?;
    let book = Book::from_trades([
        Trade::fx_option("EURUSD-CALL-1Y", "EURUSD", "1Y", 1.1300)
            .base_notional(25_000_000.0)
            .call(true)
            .build()?,
        Trade::ois("USD-OIS-10Y", "USD.SOFR.OIS", "10Y")
            .notional(25_000_000.0)
            .fixed_rate(0.0398)
            .pay_fixed(false)
            .build()?,
    ])?;

    let usd = Currency::new("USD")?;
    let risk = book.risk(&m_base, usd, RiskOptions::new().with_gamma(true))?;

    let mut shock_map: BTreeMap<String, f64> = BTreeMap::new();
    let shocked_pairs: Vec<(&str, f64)> = base_pairs
        .iter()
        .map(|&(k, v)| {
            let bump = if k.starts_with("USD.SOFR.OIS:") {
                0.0050
            } else if k == "FX.SPOT:EURUSD" {
                0.0300
            } else {
                0.0
            };
            shock_map.insert(k.to_owned(), bump * 1e4);
            (k, v + bump)
        })
        .collect();

    let m_shock = calibrate(&shocked_pairs)?;
    let shocked_pv = *book.valuation(&m_shock, usd)?.total.amount();
    let exact_pnl = shocked_pv - *risk.total_pv.amount();

    let mut delta_pnl = 0.0;
    for (qk, &d) in &risk.delta.values {
        let k = format_shorthand_key(qk);
        delta_pnl += d * shock_map.get(&k).copied().unwrap_or(0.0);
    }

    let mut diag_gamma = 0.0;
    let mut full_gamma = 0.0;
    if let Some(gm) = &risk.gamma {
        for ((qk1, qk2), &g) in &gm.values {
            let k1 = format_shorthand_key(qk1);
            let k2 = format_shorthand_key(qk2);
            let dq1 = shock_map.get(&k1).copied().unwrap_or(0.0);
            let dq2 = shock_map.get(&k2).copied().unwrap_or(0.0);
            let term = 0.5 * g * dq1 * dq2;
            full_gamma += term;
            if k1 == k2 {
                diag_gamma += term;
            }
        }
    }
    let taylor_diag = delta_pnl + diag_gamma;
    let taylor_full = delta_pnl + full_gamma;

    println!("Exact Full-Reval P&L            : {} USD", fmt_usd(exact_pnl));
    println!(
        "1st-Order Delta Only            : {} USD (Err {} USD)",
        fmt_usd(delta_pnl),
        fmt_usd(exact_pnl - delta_pnl)
    );
    println!(
        "2nd-Order (Delta + Diag Gamma)  : {} USD (Err {} USD)",
        fmt_usd(taylor_diag),
        fmt_usd(exact_pnl - taylor_diag)
    );
    println!(
        "2nd-Order (Full Cross-Gamma)    : {} USD (Err {} USD)",
        fmt_usd(taylor_full),
        fmt_usd(exact_pnl - taylor_full)
    );
    Ok(())
}
