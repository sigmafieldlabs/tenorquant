use tenorquant::InterpolationMethod;
use tenorquant::prelude::*;

fn main() -> Result<()> {
    let quotes = datasets::usd_rates_quotes()?;
    let tenors = ["1Y", "2Y", "5Y", "10Y"];

    let mkt_loglin = Market::calibrate(&quotes)
        .rate_curve_with_options(
            "USD.SOFR.OIS",
            tenors,
            Some(InterpolationMethod::LogLinear),
            None,
        )
        .build()?;
    let mkt_mc = Market::calibrate(&quotes)
        .rate_curve_with_options(
            "USD.SOFR.OIS",
            tenors,
            Some(InterpolationMethod::MonotoneConvex),
            None,
        )
        .build()?;

    let d1 = Date::from_ymd(2029, 11, 20)?;
    let d2 = Date::from_ymd(2030, 11, 20)?;
    let f_ll =
        mkt_loglin.forward_rate("USD.SOFR", d1, d2, DayCount::Act360)? * 100.0;
    let f_mc =
        mkt_mc.forward_rate("USD.SOFR", d1, d2, DayCount::Act360)? * 100.0;
    let diff_bp = (f_mc - f_ll) * 100.0;

    println!("3Y->4Y Forward (LogLinear DF)    : {f_ll:.4}%");
    println!("3Y->4Y Forward (MonotoneConvex)  : {f_mc:.4}%");
    println!("Off-pillar spline difference     : {diff_bp:+.2} bp");
    Ok(())
}
