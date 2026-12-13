use tenorquant::prelude::*;

fn fmt(x: f64) -> String {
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
    let sign = if x < 0.0 { "-" } else { "" };
    format!("{sign}{grouped}.{d}")
}

fn main() -> Result<()> {
    let book = datasets::sample_book()?;
    let pnl_days: Vec<f64> = (0..60)
        .map(|i| {
            if i % 15 != 0 {
                (i as f64) * 310.0 - 3800.0
            } else {
                -18500.0 - (i as f64) * 120.0
            }
        })
        .collect();
    let n = pnl_days.len() as f64;
    let mean_pnl = pnl_days.iter().sum::<f64>() / n;
    let var_pnl = pnl_days
        .iter()
        .map(|x| (x - mean_pnl) * (x - mean_pnl))
        .sum::<f64>()
        / (n - 1.0);

    let hist_95 = book.historical_var(&pnl_days, 0.95)?;
    let hist_99 = book.historical_var(&pnl_days, 0.99)?;
    let para_99 = book.parametric_var(mean_pnl, var_pnl, 0.99)?;

    println!(
        "Empirical 95% Historical VaR : {} | ES {} USD",
        fmt(hist_95.value_at_risk),
        fmt(hist_95.expected_shortfall)
    );
    println!(
        "Empirical 99% Historical VaR : {} | ES {} USD",
        fmt(hist_99.value_at_risk),
        fmt(hist_99.expected_shortfall)
    );
    println!(
        "Gaussian  99% Parametric VaR : {} | ES {} USD",
        fmt(para_99.value_at_risk),
        fmt(para_99.expected_shortfall)
    );
    Ok(())
}
