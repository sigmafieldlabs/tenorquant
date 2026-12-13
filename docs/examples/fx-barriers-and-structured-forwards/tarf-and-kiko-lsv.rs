use tenorquant::prelude::*;
use tenorquant::pricing::{EngineSpec, ModelId, PricingSetup, ProductState};
use tenorquant::{
    ModelTemplate, ModelTemplateSpec, StructuredTemplate,
    StructuredTemplateSpec,
};

fn fmt_signed(x: f64) -> String {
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
    let sign = if x >= 0.0 { "+" } else { "-" };
    format!("{sign}{grouped}.{d}")
}

fn lsv_context(mix: f64) -> Result<(Vec<ModelTemplate>, PricingSetup)> {
    let lsv_id = ModelId::new("EURUSD.LSV")?;
    let models = vec![ModelTemplate::new(
        lsv_id.clone(),
        ModelTemplateSpec::LocalStochasticVol {
            pair: "EURUSD".into(),
            surface_id: None,
            v0: 0.0070,
            kappa: 1.80,
            theta: 0.0072,
            xi: 0.28,
            rho: -0.35,
            mixing_factor: mix,
        },
    )];
    let setup = PricingSetup::new("fx-lsv-mc").with_category(
        "fx_mc",
        lsv_id,
        EngineSpec::MonteCarlo {
            paths: 512,
            seed: 77,
            quasi_random: true,
            antithetic: true,
            brownian_bridge: true,
            lsmc_basis: None,
            smoothing_half_width: Some(0.002),
        },
    );
    Ok((models, setup))
}

fn build_tarf(mix: f64, paid: f64) -> Result<Trade> {
    let usd = Currency::new("USD")?;
    let (models, setup) = lsv_context(mix)?;
    let schedule = vec![
        (
            Date::from_ymd(2027, 2, 18)?,
            Date::from_ymd(2027, 2, 22)?,
        ),
        (
            Date::from_ymd(2027, 5, 20)?,
            Date::from_ymd(2027, 5, 24)?,
        ),
        (
            Date::from_ymd(2027, 8, 20)?,
            Date::from_ymd(2027, 8, 24)?,
        ),
        (
            Date::from_ymd(2027, 11, 18)?,
            Date::from_ymd(2027, 11, 22)?,
        ),
    ];
    let tpl = StructuredTemplate::new(
        "EURUSD-TARF-1Y",
        "fx_mc",
        setup,
        StructuredTemplateSpec::FxTarf {
            fx_observable: "SPOT".into(),
            settlement_currency: usd,
            base_notional: 1_000_000.0,
            strike: 1.0750,
            downside_gearing: 2.0,
            target_profit: 60_000.0,
            exact_cap: true,
            schedule,
        },
    )
    .with_state(ProductState::new().with_paid_to_date(paid));
    Trade::structured(tpl, models)?.build()
}

fn main() -> Result<()> {
    let quotes = datasets::desk_quotes()?;
    let market = datasets::calibrate_desk_market(&quotes)?;

    let usd = Currency::new("USD")?;
    let (models_55, setup_55) = lsv_context(0.55)?;
    let kiko = Trade::structured(
        StructuredTemplate::new(
            "EURUSD-KIKO-1Y",
            "fx_mc",
            setup_55,
            StructuredTemplateSpec::FxKiko {
                fx_observable: "SPOT".into(),
                settlement_currency: usd,
                base_notional: 1_000_000.0,
                strike: 1.0800,
                knock_in_lower: 1.0300,
                knock_out_upper: 1.1400,
                is_forward_payoff: true,
                observation_dates: vec![
                    Date::from_ymd(2027, 2, 18)?,
                    Date::from_ymd(2027, 5, 20)?,
                    Date::from_ymd(2027, 8, 20)?,
                    Date::from_ymd(2027, 11, 18)?,
                ],
                delivery_date: Date::from_ymd(2027, 11, 22)?,
            },
        ),
        models_55,
    )?
    .build()?;

    let pv_lv = *build_tarf(0.0, 0.0)?.valuation(&market)?.pv.amount();
    let pv_lsv = *build_tarf(0.55, 0.0)?.valuation(&market)?.pv.amount();
    let pv_sv = *build_tarf(1.0, 0.0)?.valuation(&market)?.pv.amount();
    let pv_seasoned =
        *build_tarf(0.55, 40_000.0)?.valuation(&market)?.pv.amount();
    let pv_kiko = *kiko.valuation(&market)?.pv.amount();

    println!(
        "TARF PV @ Dupire Local Vol (mix=0.00) : {} USD",
        fmt_signed(pv_lv)
    );
    println!(
        "TARF PV @ Blended LSV      (mix=0.55) : {} USD",
        fmt_signed(pv_lsv)
    );
    println!(
        "TARF PV @ Full Heston SV   (mix=1.00) : {} USD",
        fmt_signed(pv_sv)
    );
    println!(
        "Seasoned TARF ($40k/$60k paid) PV     : {} USD",
        fmt_signed(pv_seasoned)
    );
    println!(
        "1Y KIKO Forward [1.03 KI / 1.14 KO]   : {} USD",
        fmt_signed(pv_kiko)
    );
    Ok(())
}
