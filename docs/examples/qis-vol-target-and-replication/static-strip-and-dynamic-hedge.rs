use tenorquant::analyze_qis_and_hedging_report;
use tenorquant::prelude::*;

fn main() -> Result<()> {
    let static_rep = analyze_qis_and_hedging_report(
        r#"{"mode": "static_replication", "spot": 100.0}"#,
    )?;
    println!("{static_rep}");

    let dyn_hedge = analyze_qis_and_hedging_report(
        r#"{
          "mode": "dynamic_hedge",
          "spot": 100.0,
          "world_vol": 0.24,
          "hedger_vol": 0.20,
          "rebalance_steps": 52,
          "half_spread_bps": 5.0
        }"#,
    )?;
    println!("{dyn_hedge}");
    dyn_hedge.show();
    Ok(())
}
