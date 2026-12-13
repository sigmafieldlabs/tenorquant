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
            ("HAZARD:NAME1.SNRFOR.USD.XR14:5Y", 0.0180),
            ("HAZARD:NAME2.SNRFOR.USD.XR14:5Y", 0.0200),
            ("HAZARD:NAME3.SNRFOR.USD.XR14:5Y", 0.0220),
        ],
    )?;
    let mut stages = vec![MarketStageSpec::RateCurve {
        convention: "USD.SOFR.OIS".into(),
        tenors: vec!["1Y".into(), "3Y".into(), "5Y".into()],
        interpolation: None,
        day_count: None,
    }];
    for i in [1, 2, 3] {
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
    let setup = PricingSetup::new("copula-setup").with_category(
        "credit",
        ModelId::new("CREDIT.COPULA")?,
        EngineSpec::ClosedForm,
    );
    let mut constituents = Vec::new();
    for i in [1, 2, 3] {
        constituents.push(CopulaConstituentSpec {
            credit: CreditKeyTemplateSpec {
                entity: format!("NAME{i}").parse()?,
                tier: "SNRFOR".parse()?,
                doc_clause: "XR14".parse()?,
                currency: usd,
            },
            weight: 1.0 / 3.0,
            recovery_rate: 0.40,
        });
    }
    let dates = vec![
        Date::from_ymd(2026, 11, 20)?,
        Date::from_ymd(2028, 11, 20)?,
        Date::from_ymd(2030, 11, 20)?,
        Date::from_ymd(2031, 11, 20)?,
    ];

    for rho in [0.05, 0.40, 0.80] {
        let mut pvs = [0.0; 2];
        for (idx, k) in [1_usize, 3_usize].into_iter().enumerate() {
            let t = Trade::structured(
                StructuredTemplate::new(
                    format!("NTD-{k}"),
                    "credit",
                    setup.clone(),
                    StructuredTemplateSpec::NthToDefaultBasket {
                        basket_id: "CORP-3NAME".into(),
                        constituents: constituents.clone(),
                        k,
                        correlation: rho,
                        notional: 10_000_000.0,
                        coupon: 0.0100,
                        currency: usd,
                        schedule_dates: dates.clone(),
                        is_protection_buyer: true,
                    },
                ),
                vec![],
            )?
            .build()?;
            pvs[idx] = *t.valuation(&market)?.pv.amount();
        }
        println!(
            "Corr rho={rho:.2} | 1st-to-Default PV {} | \
             3rd-to-Default PV {} USD",
            fmt_signed(pvs[0]),
            fmt_signed(pvs[1])
        );
    }
    Ok(())
}
