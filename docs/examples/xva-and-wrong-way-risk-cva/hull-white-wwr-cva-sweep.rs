use tenorquant::analytics::{HullWhiteWwrResult, HullWhiteWwrSpec};
use tenorquant::compute_hull_white_wwr_cva_json;

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let exposures = vec![
        vec![1.8, 2.6, 3.2],
        vec![0.2, 0.4, 0.5],
        vec![2.9, 3.8, 4.5],
        vec![0.1, 0.1, 0.2],
    ];
    for (label, b_slope) in [
        ("Right-Way Risk (b = -0.30)", -0.30),
        ("Independent CVA (b = +0.00)", 0.00),
        ("Moderate WWR    (b = +0.35)", 0.35),
        ("Severe WWR      (b = +0.70)", 0.70),
    ] {
        let spec = HullWhiteWwrSpec {
            times: vec![1.0, 2.0, 3.0],
            exposures: exposures.clone(),
            discount_factors: vec![0.96, 0.92, 0.88],
            market_survival_probabilities: vec![0.98, 0.96, 0.94],
            lgd: 0.60,
            wwr_slope_b: b_slope,
        };
        let req = serde_json::to_string(&spec)?;
        let out: HullWhiteWwrResult =
            serde_json::from_str(&compute_hull_white_wwr_cva_json(&req)?)?;
        let q3 = out.model_survival_probabilities[2] * 100.0;
        println!(
            "{label} -> CVA {:.4}M USD | 3Y Surv {q3:.2}%",
            out.cva
        );
    }
    Ok(())
}
