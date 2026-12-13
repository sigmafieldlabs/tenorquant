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
    let quotes = datasets::usd_rates_quotes()?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y", "10Y"])
        .build()?;

    let usd = Currency::new("USD")?;
    let hw_id = ModelId::new("USD.HW1F")?;
    let models = vec![ModelTemplate::new(
        hw_id.clone(),
        ModelTemplateSpec::HullWhite1F {
            currency: usd,
            discount_curve: None,
            mean_reversion: 0.04,
            volatility: 0.0085,
            terminal_horizon: 6.0,
        },
    )];
    let setup = PricingSetup::new("hw-tree-setup").with_category(
        "rates_tree",
        hw_id,
        EngineSpec::TrinomialTree { steps: 120 },
    );

    let d1 = Date::from_ymd(2027, 11, 22)?;
    let d2 = Date::from_ymd(2028, 11, 20)?;
    let d3 = Date::from_ymd(2029, 11, 20)?;
    let d4 = Date::from_ymd(2030, 11, 20)?;

    let euro_1y3y = Trade::structured(
        StructuredTemplate::new(
            "EURO-1Y3Y",
            "rates_tree",
            setup.clone(),
            StructuredTemplateSpec::BermudanSwaption {
                currency: usd,
                is_payer: true,
                notional: 10_000_000.0,
                fixed_rate: 0.0395,
                start_date: d1,
                payment_dates: vec![d2, d3, d4],
                accruals: vec![1.0, 1.0, 1.0],
                exercise_dates: vec![d1],
            },
        ),
        models.clone(),
    )?
    .build()?;

    let berm_3nc1 = Trade::structured(
        StructuredTemplate::new(
            "BERM-4NC1",
            "rates_tree",
            setup.clone(),
            StructuredTemplateSpec::BermudanSwaption {
                currency: usd,
                is_payer: true,
                notional: 10_000_000.0,
                fixed_rate: 0.0395,
                start_date: d1,
                payment_dates: vec![d2, d3, d4],
                accruals: vec![1.0, 1.0, 1.0],
                exercise_dates: vec![d1, d2, d3],
            },
        ),
        models.clone(),
    )?
    .build()?;

    let callable_bond = Trade::structured(
        StructuredTemplate::new(
            "CALL-BOND-4NC1",
            "rates_tree",
            setup,
            StructuredTemplateSpec::CallableBond {
                currency: usd,
                face_amount: 10_000_000.0,
                coupon_rate: 0.0440,
                payment_dates: vec![d1, d2, d3, d4],
                accruals: vec![1.0, 1.0, 1.0, 1.0],
                call_schedule: vec![(d1, 1.0), (d2, 1.0), (d3, 1.0)],
            },
        ),
        models,
    )?
    .build()?;

    let pv_euro = *euro_1y3y.valuation(&market)?.pv.amount();
    let pv_berm = *berm_3nc1.valuation(&market)?.pv.amount();
    let switch_val = pv_berm - pv_euro;
    let pv_call = *callable_bond.valuation(&market)?.pv.amount();
    let risk = berm_3nc1.risk(&market, RiskOptions::new())?;
    let sw_sign = if switch_val >= 0.0 { "+" } else { "" };

    println!("Co-terminal 1Yx3Y European PV : {} USD", fmt_usd(pv_euro));
    println!("Annual 4NC1 Bermudan PV       : {} USD", fmt_usd(pv_berm));
    println!(
        "Multi-date switch optionity   : {sw_sign}{} USD",
        fmt_usd(switch_val)
    );
    println!("4.40% Callable Bond (par call): {} USD", fmt_usd(pv_call));
    println!("{risk}");
    risk.show();
    Ok(())
}
