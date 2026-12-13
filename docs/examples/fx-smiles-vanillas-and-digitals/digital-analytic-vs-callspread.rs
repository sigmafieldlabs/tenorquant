use tenorquant::format_shorthand_key;
use tenorquant::fx::{DigitalReplication, FxDigitalPayoff};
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

fn rr_vega(t: &Trade, market: &Market) -> Result<f64> {
    let r = t.risk(market, RiskOptions::new())?;
    Ok(r.delta
        .values
        .iter()
        .find(|(k, _)| format_shorthand_key(k) == "FXOPT:EURUSD:6M:25RR")
        .map(|(_, &v)| v)
        .unwrap_or(0.0))
}

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:6M", 0.0432),
            ("EUR.ESTR.OIS:6M", 0.0246),
            ("FX.SPOT:EURUSD", 1.0850),
            ("FXOPT:EURUSD:6M:ATM", 0.0805),
            ("FXOPT:EURUSD:6M:25RR", -0.0120),
            ("FXOPT:EURUSD:6M:25BF", 0.0030),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["6M"])
        .rate_curve("EUR.ESTR.OIS", ["6M"])
        .fx_spot("EURUSD")
        .fx_vol_surface("EURUSD", ["6M"])
        .build()?;

    let dig_analytic = Trade::fx_digital(
        "DIG-ANALYTIC",
        "EURUSD",
        "6M",
        1.0600,
        1_000_000.0,
    )
    .call(false)
    .payoff(FxDigitalPayoff::DomesticCashOrNothing)
    .replication(DigitalReplication::Analytic)
    .build()?;

    let dig_spread = Trade::fx_digital(
        "DIG-SPREAD-50PIP",
        "EURUSD",
        "6M",
        1.0600,
        1_000_000.0,
    )
    .call(false)
    .payoff(FxDigitalPayoff::DomesticCashOrNothing)
    .replication(DigitalReplication::CallSpread {
        relative_half_width: 0.0025,
    })
    .build()?;

    let pv_an = *dig_analytic.valuation(&market)?.pv.amount();
    let pv_sp = *dig_spread.valuation(&market)?.pv.amount();
    let skew_adj = pv_sp - pv_an;
    let sk_sign = if skew_adj >= 0.0 { "+" } else { "" };

    println!("Flat-Strike Analytic Digital Put : {} USD", fmt_usd(pv_an));
    println!("50-pip Put-Spread Digital Put    : {} USD", fmt_usd(pv_sp));
    println!(
        "Digital skew adjustment (-dVol/dK): {sk_sign}{} USD",
        fmt_usd(skew_adj)
    );
    println!(
        "25RR Risk-Reversal Vega : Analytic {:+.2} vs Spread {:+.2} USD/bp",
        rr_vega(&dig_analytic, &market)?,
        rr_vega(&dig_spread, &market)?
    );
    Ok(())
}
