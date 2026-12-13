use tenorquant::compare_pricing_engines_report;
use tenorquant::prelude::*;

fn main() -> Result<()> {
    let heston_report = compare_pricing_engines_report(
        r#"{
          "model": "heston",
          "spot": 100.0,
          "strike": 95.0,
          "maturity": 1.0,
          "rate": 0.042,
          "dividend_yield": 0.015,
          "volatility": 0.22,
          "kappa": 2.0,
          "theta": 0.0484,
          "xi": 0.42,
          "rho": -0.70,
          "call": false
        }"#,
    )?;
    println!("{heston_report}");
    heston_report.show();
    Ok(())
}
