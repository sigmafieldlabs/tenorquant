use tenorquant::fx::FxTouchKind;
use tenorquant::market::OptionType;
use tenorquant::prelude::*;
use tenorquant::pricing::{
    BarrierDirection, BarrierKnock, BarrierMonitoring, BarrierSpec, EngineSpec,
    ModelId, PricingSetup,
};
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
    let quotes = datasets::desk_quotes()?;
    let market = datasets::calibrate_desk_market(&quotes)?;

    let gk_id = ModelId::new("EURUSD.GK")?;
    let models = vec![ModelTemplate::new(
        gk_id.clone(),
        ModelTemplateSpec::GarmanKohlhagen {
            pair: "EURUSD".into(),
            volatility: 0.0845,
        },
    )];
    let setup = PricingSetup::new("fx-closed-form").with_category(
        "fx_analytic",
        gk_id,
        EngineSpec::ClosedForm,
    );

    let make_bar = |tid: &str, knock: BarrierKnock| -> Result<Trade> {
        Trade::structured(
            StructuredTemplate::new(
                tid,
                "fx_analytic",
                setup.clone(),
                StructuredTemplateSpec::FxBarrierOption {
                    pair: "EURUSD".into(),
                    option_type: OptionType::Call,
                    strike: 1.0900,
                    base_notional: 5_000_000.0,
                    expiry_date: Date::from_ymd(2027, 11, 20)?,
                    barrier: BarrierSpec::single(
                        BarrierDirection::Down,
                        knock,
                        1.0300,
                        0.0,
                        BarrierMonitoring::Continuous,
                    ),
                },
            ),
            models.clone(),
        )?
        .build()
    };

    let dko = make_bar("EURUSD-DKO-103", BarrierKnock::Out)?;
    let dki = make_bar("EURUSD-DKI-103", BarrierKnock::In)?;
    let van =
        Trade::fx_option("EURUSD-VAN-109", "EURUSD", "2027-11-20", 1.0900)
            .base_notional(5_000_000.0)
            .call(true)
            .volatility(0.0845)
            .build()?;

    let dnt = Trade::structured(
        StructuredTemplate::new(
            "EURUSD-DNT",
            "fx_analytic",
            setup.clone(),
            StructuredTemplateSpec::FxTouchOption {
                pair: "EURUSD".into(),
                touch_kind: FxTouchKind::DoubleNoTouch {
                    lower: 1.0400,
                    upper: 1.1300,
                },
                payout: 250_000.0,
                expiry_date: Date::from_ymd(2027, 5, 20)?,
            },
        ),
        models.clone(),
    )?
    .build()?;

    let dci = Trade::structured(
        StructuredTemplate::new(
            "EURUSD-DCI-6M",
            "fx_analytic",
            setup,
            StructuredTemplateSpec::DualCurrencyInvestment {
                pair: "EURUSD".into(),
                principal_quote: 1_085_000.0,
                enhanced_coupon_rate: 0.0780,
                accrual_fraction: 0.5,
                conversion_strike: 1.0850,
                start_date: Date::from_ymd(2026, 11, 20)?,
                expiry_date: Date::from_ymd(2027, 5, 20)?,
                delivery_date: Date::from_ymd(2027, 5, 24)?,
                volatility_override: None,
            },
        ),
        models,
    )?
    .build()?;

    let pv_ko = *dko.valuation(&market)?.pv.amount();
    let pv_ki = *dki.valuation(&market)?.pv.amount();
    let pv_van = *van.valuation(&market)?.pv.amount();
    let pv_dnt = *dnt.valuation(&market)?.pv.amount();
    let pv_dci = *dci.valuation(&market)?.pv.amount();

    println!("Down-and-Out Call (1.03 B) : {} USD", fmt_usd(pv_ko));
    println!("Down-and-In  Call (1.03 B) : {} USD", fmt_usd(pv_ki));
    println!(
        "DKO + DKI vs Vanilla Call  : {} vs {} USD",
        fmt_usd(pv_ko + pv_ki),
        fmt_usd(pv_van)
    );
    println!(
        "6M Double-No-Touch [1.04, 1.13] ($250k) : {} USD",
        fmt_usd(pv_dnt)
    );
    println!(
        "6M 7.80% Dual Currency Deposit ($1.085M): {} USD",
        fmt_usd(pv_dci)
    );
    let risk = dko.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    risk.show();
    Ok(())
}
