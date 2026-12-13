use tenorquant::prelude::*;
use tenorquant::pricing::{EngineSpec, ModelId, PricingSetup};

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
    let quotes = datasets::hybrid_cross_asset_quotes()?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y"])
        .rate_curve("JPY.TONA.OIS", ["1Y", "2Y", "5Y"])
        .fx_spot("USDJPY")
        .build()?;

    let mid = ModelId::new("HYB.USDJPY.2CHW")?;
    let model = ModelTemplate::new(
        mid.clone(),
        ModelTemplateSpec::TwoCurrencyRatesFx {
            pair: "USDJPY".into(),
            a_dom: 0.03,
            sigma_dom: 0.007,
            a_for: 0.05,
            sigma_for: 0.010,
            sigma_fx: 0.11,
            rho_df: 0.25,
            rho_dx: -0.30,
            rho_fx: -0.20,
        },
    );
    let setup = PricingSetup::new("prdc-2chw").with_category(
        "prdc",
        mid,
        EngineSpec::MonteCarlo {
            paths: 1024,
            seed: 77,
            quasi_random: false,
            antithetic: true,
            brownian_bridge: false,
            lsmc_basis: None,
            smoothing_half_width: None,
        },
    );
    let dates = vec![
        Date::from_ymd(2027, 11, 22)?,
        Date::from_ymd(2028, 11, 20)?,
        Date::from_ymd(2029, 11, 20)?,
    ];
    let mk_prdc = |call_idx: Option<usize>, tarn: Option<f64>| -> Result<f64> {
        let tpl = StructuredTemplate::new(
            "USDJPY-PRDC-3Y",
            "prdc",
            setup.clone(),
            StructuredTemplateSpec::CallablePrdc {
                pair: "USDJPY".into(),
                notional: 100_000_000.0,
                initial_fx: 150.0,
                foreign_gearing: 0.08,
                domestic_deduction: 0.04,
                coupon_cap: Some(0.10),
                coupon_dates: dates.clone(),
                accruals: vec![1.0, 1.0, 1.0],
                callable_from_index: call_idx,
                tarn_cap: tarn,
            },
        );
        let trd = Trade::structured(tpl, vec![model.clone()])?.build()?;
        Ok(*trd.valuation(&market)?.pv.amount())
    };

    let pv_nc = mk_prdc(None, None)?;
    let pv_call = mk_prdc(Some(1), None)?;
    let pv_tarn = mk_prdc(None, Some(0.09))?;

    println!("Non-Callable 3Y USDJPY PRDC Coupon PV : {} JPY", fmt(pv_nc));
    println!(
        "Bermudan Callable (Yr 2+) PRDC PV     : {} JPY",
        fmt(pv_call)
    );
    println!(
        "Issuer Bermudan Call Option Value     : {} JPY",
        fmt(pv_nc - pv_call)
    );
    println!(
        "TARN-Capped (9% Target) PRDC PV       : {} JPY",
        fmt(pv_tarn)
    );
    Ok(())
}
