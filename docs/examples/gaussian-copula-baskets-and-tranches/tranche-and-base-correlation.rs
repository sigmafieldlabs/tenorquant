use tenorquant::prelude::*;
use tenorquant::pricing::{EngineSpec, ModelId, PricingSetup};
use tenorquant::{
    CopulaConstituentSpec, CreditKeyTemplateSpec, DirectCreditInputKind,
    MarketSpec, MarketStageSpec, StructuredTemplate, StructuredTemplateSpec,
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

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:1Y", 0.0420),
            ("USD.SOFR.OIS:3Y", 0.0402),
            ("USD.SOFR.OIS:5Y", 0.0392),
            ("HAZARD:NAME1.SNRFOR.USD.XR14:5Y", 0.0200),
            ("HAZARD:NAME2.SNRFOR.USD.XR14:5Y", 0.0220),
            ("HAZARD:NAME3.SNRFOR.USD.XR14:5Y", 0.0240),
            ("HAZARD:NAME4.SNRFOR.USD.XR14:5Y", 0.0260),
            ("HAZARD:NAME5.SNRFOR.USD.XR14:5Y", 0.0280),
        ],
    )?;
    let mut stages = vec![MarketStageSpec::RateCurve {
        convention: "USD.SOFR.OIS".into(),
        tenors: vec!["1Y".into(), "3Y".into(), "5Y".into()],
        interpolation: None,
        day_count: None,
    }];
    for i in [1, 2, 3, 4, 5] {
        stages.push(MarketStageSpec::DirectCreditCurve {
            credit_id: format!("NAME{i}.SNRFOR.USD.XR14"),
            input_kind: DirectCreditInputKind::HazardRate,
            recovery_rate: 0.40,
            interpolation: None,
            pillars: vec!["5Y".into()],
        });
    }
    let market = Market::calibrate_spec(&quotes, &MarketSpec::new(stages))?;

    let usd = Currency::new("USD")?;
    let setup = PricingSetup::new("tranche-setup").with_category(
        "credit",
        ModelId::new("CREDIT.COPULA")?,
        EngineSpec::ClosedForm,
    );
    let mut pool = Vec::new();
    for i in [1, 2, 3, 4, 5] {
        pool.push(CopulaConstituentSpec {
            credit: CreditKeyTemplateSpec {
                entity: format!("NAME{i}").parse()?,
                tier: "SNRFOR".parse()?,
                doc_clause: "XR14".parse()?,
                currency: usd,
            },
            weight: 0.20,
            recovery_rate: 0.40,
        });
    }
    let dates = vec![
        Date::from_ymd(2026, 11, 20)?,
        Date::from_ymd(2028, 11, 20)?,
        Date::from_ymd(2030, 11, 20)?,
        Date::from_ymd(2031, 11, 20)?,
    ];

    let make_tranche =
        |tid: &str, att: f64, det: f64, cpn: f64, rho: f64| -> Result<Trade> {
            Trade::structured(
                StructuredTemplate::new(
                    tid,
                    "credit",
                    setup.clone(),
                    StructuredTemplateSpec::CdsIndexTranche {
                        index_name: "BESPOKE-5".into(),
                        constituents: pool.clone(),
                        attach: att,
                        detach: det,
                        notional: 10_000_000.0,
                        running_coupon: cpn,
                        upfront_fee_fraction: 0.0,
                        compound_correlation: rho,
                        currency: usd,
                        schedule_dates: dates.clone(),
                        is_protection_buyer: true,
                    },
                ),
                vec![],
            )?
            .build()
        };

    for rho in [0.15, 0.55] {
        let eq = *make_tranche("EQ-0-15", 0.00, 0.15, 0.0500, rho)?
            .valuation(&market)?
            .pv
            .amount();
        let sr = *make_tranche("SR-30-60", 0.30, 0.60, 0.0100, rho)?
            .valuation(&market)?
            .pv
            .amount();
        println!(
            "Corr rho={rho:.2} | Equity [0-15%] PV {} | \
             Senior [30-60%] PV {} USD",
            fmt_signed(eq),
            fmt_signed(sr)
        );
    }

    let mezz = make_tranche("MEZZ-15-30", 0.15, 0.30, 0.0100, 0.30)?;
    let risk = mezz.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    risk.show();
    Ok(())
}
