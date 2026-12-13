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
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:6M", 0.0435),
            ("USD.SOFR.OIS:1Y", 0.0420),
            ("EUR.ESTR.OIS:6M", 0.0240),
            ("EUR.ESTR.OIS:1Y", 0.0230),
            ("FX.SPOT:EURUSD", 1.0850),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["6M", "1Y"])
        .rate_curve("EUR.ESTR.OIS", ["6M", "1Y"])
        .fx_spot("EURUSD")
        .build()?;

    let mid = ModelId::new("EURUSD.GK")?;
    let model = ModelTemplate::new(
        mid.clone(),
        ModelTemplateSpec::GarmanKohlhagen {
            pair: "EURUSD".into(),
            volatility: 0.085,
        },
    );
    let setup = PricingSetup::new("dsl-mc").with_category(
        "scripted",
        mid,
        EngineSpec::MonteCarlo {
            paths: 1024,
            seed: 42,
            quasi_random: true,
            antithetic: true,
            brownian_bridge: true,
            lsmc_basis: None,
            smoothing_half_width: Some(0.005),
        },
    );

    let build_dsl = |init_paid: f64| -> Result<Trade> {
        let script = format!(
            r#"
            payoff "EURUSD_SNOWBALL_TARF" currency USD collateral USD {{
              state paid = {init_paid:.1};
              event 2027-05-20 {{
                let s = observe("FX.EURUSD", 2027-05-20);
                let raw = select(s > 1.07, 1000000.0 * (s - 1.07), 0.0);
                let cpn = min(raw, max(0.0, 40000.0 - paid));
                set paid = (paid + cpn);
                pay cpn USD on 2027-05-24;
                if paid >= 40000.0 {{
                  terminate;
                }}
              }}
              event 2027-11-22 {{
                let s = observe("FX.EURUSD", 2027-11-22);
                if between(s, 1.05, 1.18) {{
                  let cpn = min(25000.0, max(0.0, 40000.0 - paid));
                  set paid = (paid + cpn);
                  pay cpn USD on 2027-11-24;
                }}
              }}
            }}
            "#
        );
        let tpl = StructuredTemplate::new(
            "DSL-EURUSD-TARF",
            "scripted",
            setup.clone(),
            StructuredTemplateSpec::PayoffDsl { script },
        );
        Trade::structured(tpl, vec![model.clone()])?.build()
    };

    let fresh = build_dsl(0.0)?;
    let seasoned = build_dsl(25000.0)?;
    println!(
        "Fresh DSL TARF (paid=$0)        PV : {} USD",
        fmt(*fresh.valuation(&market)?.pv.amount())
    );
    println!(
        "Seasoned DSL TARF (paid=$25,000) PV : {} USD",
        fmt(*seasoned.valuation(&market)?.pv.amount())
    );
    let risk = fresh.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    risk.show();
    Ok(())
}
