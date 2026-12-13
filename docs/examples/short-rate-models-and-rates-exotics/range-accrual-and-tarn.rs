use tenorquant::prelude::*;
use tenorquant::pricing::{EngineSpec, ModelId, PricingSetup};
use tenorquant::rates::RangeAccrualPeriod;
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
    let quotes = datasets::usd_rates_quotes()?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y", "10Y"])
        .build()?;

    let usd = Currency::new("USD")?;
    let g2_id = ModelId::new("USD.G2PP")?;
    let models = vec![ModelTemplate::new(
        g2_id.clone(),
        ModelTemplateSpec::G2PlusPlus {
            currency: usd,
            discount_curve: None,
            a: 0.05,
            sigma: 0.0075,
            b: 0.35,
            eta: 0.0060,
            rho: -0.65,
            terminal_horizon: 4.0,
        },
    )];
    let setup = PricingSetup::new("g2-mc-setup").with_category(
        "rates_mc",
        g2_id,
        EngineSpec::MonteCarlo {
            paths: 1024,
            seed: 42,
            quasi_random: true,
            antithetic: true,
            brownian_bridge: true,
            lsmc_basis: None,
            smoothing_half_width: Some(0.001),
        },
    );

    let range_note = Trade::structured(
        StructuredTemplate::new(
            "RA-CORRIDOR-1Y",
            "rates_mc",
            setup.clone(),
            StructuredTemplateSpec::RangeAccrual {
                currency: usd,
                notional: 10_000_000.0,
                max_coupon_rate: 0.0580,
                primary_corridor: ("RATE:0.5".into(), 0.0300, 0.0525),
                secondary_corridor: None,
                periods: vec![RangeAccrualPeriod {
                    observation_dates: vec![
                        Date::from_ymd(2027, 2, 22)?,
                        Date::from_ymd(2027, 5, 20)?,
                        Date::from_ymd(2027, 8, 20)?,
                        Date::from_ymd(2027, 11, 18)?,
                    ],
                    payment_date: Date::from_ymd(2027, 11, 22)?,
                    year_fraction: 1.0,
                }],
            },
        ),
        models.clone(),
    )?
    .build()?;

    let tarn_note = Trade::structured(
        StructuredTemplate::new(
            "TARN-3Y-CAP",
            "rates_mc",
            setup,
            StructuredTemplateSpec::TargetRedemptionNote {
                currency: usd,
                notional: 10_000_000.0,
                rate_observable: "RATE:1.0".into(),
                strike_rate: 0.0900,
                gearing: 1.5,
                target_coupon_amount: 800_000.0,
                include_principal_redemption: true,
                schedule: vec![
                    (
                        Date::from_ymd(2027, 11, 18)?,
                        Date::from_ymd(2027, 11, 22)?,
                        1.0,
                    ),
                    (
                        Date::from_ymd(2028, 11, 16)?,
                        Date::from_ymd(2028, 11, 20)?,
                        1.0,
                    ),
                    (
                        Date::from_ymd(2029, 11, 16)?,
                        Date::from_ymd(2029, 11, 20)?,
                        1.0,
                    ),
                ],
            },
        ),
        models,
    )?
    .build()?;

    let pv_ra = *range_note.valuation(&market)?.pv.amount();
    let pv_tarn = *tarn_note.valuation(&market)?.pv.amount();
    println!("1Y Corridor Range Accrual Coupon PV : {} USD", fmt_usd(pv_ra));
    println!("3Y Inverse-Floater TARN Note PV     : {} USD", fmt_usd(pv_tarn));
    Ok(())
}
