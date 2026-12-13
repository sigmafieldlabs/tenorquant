use tenorquant::ConventionOverridesSpec;
use tenorquant::prelude::*;

fn main() -> Result<()> {
    let quotes = datasets::usd_rates_quotes()?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y", "10Y"])
        .build()?;

    let std_swap = Trade::ois("SOFR-STD-ACT360", "USD.SOFR.OIS", "5Y")
        .notional(10_000_000.0)
        .build()?;

    let mut overrides = ConventionOverridesSpec::default();
    overrides.fixed_frequency = Some(Frequency::SemiAnnual);
    overrides.fixed_day_count = Some(DayCount::ThirtyE360);
    let corp_swap = Trade::ois("SOFR-CORP-30E360", "USD.SOFR.OIS", "5Y")
        .notional(10_000_000.0)
        .build()?
        .with_convention_overrides(overrides);

    let par_std = std_swap
        .valuation(&market)?
        .par_rate_or_spread
        .unwrap_or(0.0)
        * 100.0;
    let par_corp = corp_swap
        .valuation(&market)?
        .par_rate_or_spread
        .unwrap_or(0.0)
        * 100.0;
    let diff_bps = (par_corp - par_std) * 100.0;

    println!("Standard Annual ACT/360 Par : {par_std:.4}%");
    println!("Custom Semi 30E/360 Par     : {par_corp:.4}%");
    println!("Day-count & freq basis      : {diff_bps:+.2} bp");
    Ok(())
}
