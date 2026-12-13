use tenorquant::market::covered_interest_forward;
use tenorquant::prelude::*;

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:1Y", 0.0425),
            ("USD.SOFR.OIS:2Y", 0.0410),
            ("USD.SOFR.OIS:5Y", 0.0395),
            ("EUR.ESTR.OIS:1Y", 0.0245),
            ("EUR.ESTR.OIS:2Y", 0.0235),
            ("EUR.ESTR.OIS:5Y", 0.0230),
            ("FX.SPOT:EURUSD", 1.0850),
            ("EURUSD.XCS:1Y", -0.0018),
            ("EURUSD.XCS:2Y", -0.0022),
            ("EURUSD.XCS:5Y", -0.0026),
        ],
    )?;
    let tenors = ["1Y", "2Y", "5Y"];
    let mkt_basis = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", tenors)
        .rate_curve("EUR.ESTR.OIS", tenors)
        .fx_spot("EURUSD")
        .xcs_curve("EUR.ESTR.OIS", "USD.SOFR.OIS", tenors)
        .build()?;

    let d_5y = Date::from_ymd(2031, 11, 20)?;
    let usd = Currency::new("USD")?;
    let eur = Currency::new("EUR")?;
    let spot = mkt_basis.fx_spot("EURUSD")?;
    let df_usd = mkt_basis.discount_factor(usd, d_5y)?;
    let df_eur_ois = mkt_basis.discount_factor(eur, d_5y)?;
    let df_eur_csa =
        mkt_basis.curve_discount_factor_by_id("EURUSD.XCS.DISC", d_5y)?;

    let fwd_naive = covered_interest_forward(spot, df_eur_ois, df_usd)?;
    let fwd_basis = covered_interest_forward(spot, df_eur_csa, df_usd)?;
    let wedge_pips = (fwd_basis - fwd_naive) * 10_000.0;

    let xcs_5y = Trade::cross_currency_swap(
        "EURUSD-XCS-5Y",
        "EUR.ESTR.OIS",
        "USD.SOFR.OIS",
        "5Y",
    )
    .base_notional(10_000_000.0)
    .pay_base(true)
    .build()?;
    let par_bp = xcs_5y
        .valuation(&mkt_basis)?
        .par_rate_or_spread
        .unwrap_or(0.0)
        * 10_000.0;

    println!(
        "5Y EUR DF (EUR-CSA vs USD-CSA) : {df_eur_ois:.6} vs {df_eur_csa:.6}"
    );
    println!("5Y EURUSD Naive OIS-CIP Fwd    : {fwd_naive:.4}");
    println!(
        "5Y EURUSD Basis-Adjusted Fwd   : {fwd_basis:.4} \
         ({wedge_pips:+.1} pips)"
    );
    println!("Repriced 5Y EURUSD XCS Basis   : {par_bp:+.2} bps");
    Ok(())
}
