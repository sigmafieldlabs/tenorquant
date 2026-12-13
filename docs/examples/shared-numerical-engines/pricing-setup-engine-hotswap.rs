use tenorquant::prelude::*;
use tenorquant::pricing::{EngineSpec, LsmcBasisSpec, ModelId, PricingSetup};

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
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:1Y", 0.0420),
            ("USD.SOFR.OIS:2Y", 0.0405),
            ("USD.SOFR.OIS:5Y", 0.0390),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y"])
        .build()?;

    let usd = Currency::new("USD")?;
    let mid = ModelId::new("USD.HW1F")?;
    let model = ModelTemplate::new(
        mid.clone(),
        ModelTemplateSpec::HullWhite1F {
            currency: usd,
            discount_curve: None,
            mean_reversion: 0.03,
            volatility: 0.0085,
            terminal_horizon: 6.0,
        },
    );
    let spec = StructuredTemplateSpec::BermudanSwaption {
        currency: usd,
        is_payer: true,
        notional: 10_000_000.0,
        fixed_rate: 0.0390,
        start_date: Date::from_ymd(2027, 11, 22)?,
        payment_dates: vec![
            Date::from_ymd(2028, 11, 20)?,
            Date::from_ymd(2029, 11, 20)?,
            Date::from_ymd(2030, 11, 20)?,
        ],
        accruals: vec![1.0, 1.0, 1.0],
        exercise_dates: vec![
            Date::from_ymd(2027, 11, 22)?,
            Date::from_ymd(2028, 11, 20)?,
            Date::from_ymd(2029, 11, 20)?,
        ],
    };

    let price_with = |eng: EngineSpec| -> Result<f64> {
        let setup = PricingSetup::new("hotswap-setup").with_category(
            "rates_berm",
            mid.clone(),
            eng,
        );
        let tpl = StructuredTemplate::new(
            "BERM-1Y3Y-USD",
            "rates_berm",
            setup,
            spec.clone(),
        );
        let trd = Trade::structured(tpl, vec![model.clone()])?.build()?;
        Ok(*trd.valuation(&market)?.pv.amount())
    };

    let pv_tree = price_with(EngineSpec::TrinomialTree { steps: 120 })?;
    let pv_pde = price_with(EngineSpec::Pde1D {
        space_steps: 120,
        time_steps: 80,
        std_devs: 5.0,
        rannacher_steps: 2,
    })?;
    let pv_lsmc = price_with(EngineSpec::MonteCarlo {
        paths: 2048,
        seed: 42,
        quasi_random: true,
        antithetic: true,
        brownian_bridge: true,
        lsmc_basis: Some(LsmcBasisSpec::Laguerre { degree: 2 }),
        smoothing_half_width: None,
    })?;

    println!(
        "Trinomial Tree (120 steps) Bermudan PV : {} USD",
        fmt(pv_tree)
    );
    println!(
        "1D Rannacher PDE (120x80)  Bermudan PV : {} USD",
        fmt(pv_pde)
    );
    println!(
        "Sobol LSMC (2048 paths)    Bermudan PV : {} USD",
        fmt(pv_lsmc)
    );
    Ok(())
}
