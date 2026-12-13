use tenorquant::core::{DayCountContext, Real};
use tenorquant::data::IndexId;
use tenorquant::equity::equity_spot;
use tenorquant::market::{Market as EngineMarket, Result as EngineResult};
use tenorquant::prelude::*;
use tenorquant::pricing::{Priceable, PricingContext, PricingResult};

/// Custom power-forward equity-rate hybrid written once over `<T: Real>`:
/// pays `N * ((S_T / S_ref)^p - K)` discounted on the USD OIS curve.
#[derive(Debug, Clone)]
struct PowerEquityForward {
    notional: f64,
    ref_spot: f64,
    power: f64,
    strike_ratio: f64,
    maturity: Date,
}

impl Priceable for PowerEquityForward {
    fn price<T: Real>(
        &self,
        market: &EngineMarket<T>,
        context: &PricingContext,
    ) -> EngineResult<PricingResult<T>> {
        let usd = Currency::new("USD")?;
        let disc = market.discount(usd, usd)?;
        let df = disc.value(self.maturity)?;
        let tau = DayCount::Act365F.year_fraction(
            context.valuation,
            self.maturity,
            DayCountContext::default(),
        )?;

        let spx = IndexId::new("SPX")?;
        let s0 = equity_spot(market, &spx)?;
        let r = -df.clone().ln()? / T::from_f64(tau);
        let sigma = 0.18_f64;
        let p = self.power;

        let convexity = 0.5 * p * (p - 1.0) * sigma * sigma * tau;
        let drift = r * T::from_f64(p * tau) + T::from_f64(convexity);
        let ratio = s0 / T::from_f64(self.ref_spot);
        let expected_power = (ratio.ln()? * T::from_f64(p) + drift).exp();
        let undiscounted = T::from_f64(self.notional)
            * (expected_power - T::from_f64(self.strike_ratio));
        Ok(PricingResult::new(df * undiscounted))
    }
}

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:6M", 0.0430),
            ("USD.SOFR.OIS:1Y", 0.0420),
            ("USD.SOFR.OIS:2Y", 0.0405),
            ("EQ.SPOT:SPX", 5900.0),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["6M", "1Y", "2Y"])
        .equity_spot("SPX")
        .build()?;

    let custom = PowerEquityForward {
        notional: 10_000_000.0,
        ref_spot: 5900.0,
        power: 1.5,
        strike_ratio: 1.06,
        maturity: Date::from_ymd(2028, 11, 20)?,
    };
    let trade = Trade::from_instrument(
        "CUSTOM-POWER-FWD-2Y",
        custom,
        Currency::new("USD")?,
    )
    .desk("HYBRIDS")
    .strategy("QUANT_RND")
    .build()?;

    let risk = trade.risk(&market, RiskOptions::new().with_gamma(true))?;
    println!("Custom Power Forward PV : {:.2} USD", *risk.pv.amount());
    println!("{risk}");
    if let Some(gamma) = &risk.gamma {
        let diag_2y = gamma
            .values
            .iter()
            .find(|((a, b), _)| a == b && a.to_string().contains("2Y"))
            .map_or(0.0, |(_, v)| *v);
        println!("Dual2 2Y Rate Diagonal Gamma : {diag_2y:+.4} USD/bp^2");
    }
    Ok(())
}
