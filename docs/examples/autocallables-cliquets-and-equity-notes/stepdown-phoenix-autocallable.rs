use tenorquant::prelude::*;
use tenorquant::pricing::{EngineSpec, ModelId, PricingSetup};
use tenorquant::{
    ModelTemplate, ModelTemplateSpec, StructuredTemplate,
    StructuredTemplateSpec,
};

fn fmt_usd(x: f64) -> String {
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
    if x < 0.0 {
        format!("-{grouped}.{d}")
    } else {
        format!("{grouped}.{d}")
    }
}

fn main() -> Result<()> {
    let quotes = datasets::equity_and_single_stock_quotes()?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["6M", "1Y", "2Y"])
        .equity_spot("SPX")
        .build()?;

    let usd = Currency::new("USD")?;
    let m_id = ModelId::new("SPX.HESTON")?;
    let models = vec![ModelTemplate::new(
        m_id.clone(),
        ModelTemplateSpec::EquityHeston {
            underlying: "SPX".parse()?,
            currency: usd,
            dividend_plus_borrow_rate: 0.0150,
            v0: 0.0324,
            kappa: 2.0,
            theta: 0.0361,
            xi: 0.38,
            rho: -0.70,
        },
    )];
    let setup = PricingSetup::new("eq-heston-mc").with_category(
        "eq_note",
        m_id,
        EngineSpec::MonteCarlo {
            paths: 1024,
            seed: 42,
            quasi_random: true,
            antithetic: true,
            brownian_bridge: true,
            lsmc_basis: None,
            smoothing_half_width: Some(0.01),
        },
    );

    let obs = vec![
        Date::from_ymd(2027, 5, 20)?,
        Date::from_ymd(2027, 11, 22)?,
        Date::from_ymd(2028, 5, 22)?,
        Date::from_ymd(2028, 11, 20)?,
    ];
    let build_phoenix = |memory: bool| -> Result<Trade> {
        Trade::structured(
            StructuredTemplate::new(
                "SPX-PHOENIX-2Y",
                "eq_note",
                setup.clone(),
                StructuredTemplateSpec::EquityAutocallable {
                    currency: usd,
                    notional: 10_000_000.0,
                    initial_spot: 5900.0,
                    observation_dates: obs.clone(),
                    autocall_barrier_ratios: vec![1.00, 0.98, 0.95, 0.92],
                    coupon_barrier_ratio: 0.75,
                    periodic_coupon: 0.0450,
                    memory_coupon: memory,
                    put_knock_in_ratio: 0.65,
                    put_strike_ratio: 1.00,
                    smoothing_width_ratio: 0.01,
                },
            ),
            models.clone(),
        )?
        .build()
    };

    let phx_no_mem = build_phoenix(false)?;
    let phx_mem = build_phoenix(true)?;
    let pv_no = *phx_no_mem.valuation(&market)?.pv.amount();
    let pv_mem = *phx_mem.valuation(&market)?.pv.amount();
    let diff = pv_mem - pv_no;
    let d_sign = if diff >= 0.0 { "+" } else { "" };

    println!("Step-Down Phoenix (No Memory) PV : {} USD", fmt_usd(pv_no));
    println!("Step-Down Phoenix (Memory)    PV : {} USD", fmt_usd(pv_mem));
    println!(
        "Snowball Memory Coupon Value     : {d_sign}{} USD",
        fmt_usd(diff)
    );
    let risk = phx_mem.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    risk.show();
    Ok(())
}
