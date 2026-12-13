use serde_json::json;
use tenorquant::prelude::*;

fn main() -> Result<()> {
    let cases = [
        ("Neg skew, low nu ", -0.35, 0.20),
        ("Pos skew, low nu ", 0.20, 0.20),
        ("Neg skew, high nu", -0.35, 0.55),
        ("Pos skew, high nu", 0.20, 0.55),
    ];
    let hdr = concat!(
        "Regime             | 2.90% Rec | 3.90% ATM | 4.90% Pay",
        " |     Skew |     Bfly"
    );
    println!("{hdr}");
    println!("{}", "-".repeat(hdr.len()));

    for (label, rho, nu) in cases {
        let spec = json!({
            "forward": 0.0390,
            "expiry": 1.0,
            "alpha": 0.0430,
            "beta": 0.50,
            "rho": rho,
            "nu": nu,
            "shift": 0.0200,
            "strikes": [0.0290, 0.0390, 0.0490],
        });
        let rep = analyze_sabr_smile_report(&spec.to_string())?;
        let (mut low, mut atm, mut high) = (0.0_f64, 0.0_f64, 0.0_f64);
        for line in rep.to_text().lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 3 {
                match parts[0] {
                    "2.90%" => low = parts[2].parse().unwrap_or(0.0),
                    "3.90%" => atm = parts[2].parse().unwrap_or(0.0),
                    "4.90%" => high = parts[2].parse().unwrap_or(0.0),
                    _ => {}
                }
            }
        }
        let skew = high - low;
        let bfly = 0.5 * (low + high) - atm;
        println!(
            "{label}  | {low:6.1} bp | {atm:6.1} bp | {high:6.1} bp \
             | {skew:+5.1} bp | {bfly:+5.2} bp"
        );
    }
    Ok(())
}
