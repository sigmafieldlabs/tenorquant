use tenorquant::prelude::*;

fn main() -> Result<()> {
    let bsm_rep = compare_pricing_engines_report(
        r#"{
          "model": "black_scholes",
          "spot": 5900.0,
          "strike": 5300.0,
          "maturity": 1.0,
          "rate": 0.0410,
          "dividend_yield": 0.0150,
          "volatility": 0.20,
          "call": false
        }"#,
    )?;
    println!("{bsm_rep}");
    bsm_rep.show();

    let heston_rep = compare_pricing_engines_report(
        r#"{
          "model": "heston",
          "spot": 5900.0,
          "strike": 5300.0,
          "maturity": 1.0,
          "rate": 0.0410,
          "dividend_yield": 0.0150,
          "volatility": 0.20,
          "call": false,
          "kappa": 2.0,
          "theta": 0.04,
          "xi": 0.35,
          "rho": -0.75
        }"#,
    )?;
    println!("{heston_rep}");

    let merton_rep = compare_pricing_engines_report(
        r#"{
          "model": "merton_jump",
          "spot": 5900.0,
          "strike": 5300.0,
          "maturity": 0.25,
          "rate": 0.0435,
          "dividend_yield": 0.0150,
          "volatility": 0.16,
          "call": false,
          "jump_intensity": 0.80,
          "jump_mean": -0.08,
          "jump_std": 0.12
        }"#,
    )?;
    println!("{merton_rep}");
    Ok(())
}
