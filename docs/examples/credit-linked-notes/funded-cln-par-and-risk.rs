use tenorquant::prelude::*;
use tenorquant::pricing::{EngineSpec, ModelId, PricingSetup};
use tenorquant::{
    CreditKeyTemplateSpec, StructuredTemplate, StructuredTemplateSpec,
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
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let quotes = Quotes::from_pairs(
        as_of,
        [
            ("USD.SOFR.OIS:1Y", 0.0420),
            ("USD.SOFR.OIS:2Y", 0.0408),
            ("USD.SOFR.OIS:3Y", 0.0402),
            ("CDS.ACME.SNRFOR.USD.XR14:1Y", 0.0095),
            ("CDS.ACME.SNRFOR.USD.XR14:3Y", 0.0135),
        ],
    )?;
    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "3Y"])
        .cds_curve("ACME.SNRFOR.USD.XR14", ["1Y", "3Y"], 0.01, 0.40)
        .build()?;

    let setup = PricingSetup::new("credit-analytic").with_category(
        "credit",
        ModelId::new("CREDIT.CURVE")?,
        EngineSpec::ClosedForm,
    );
    let ref_key = CreditKeyTemplateSpec {
        entity: "ACME".parse()?,
        tier: "SNRFOR".parse()?,
        doc_clause: "XR14".parse()?,
        currency: Currency::new("USD")?,
    };
    let dates = vec![
        Date::from_ymd(2026, 11, 20)?,
        Date::from_ymd(2027, 11, 22)?,
        Date::from_ymd(2028, 11, 20)?,
        Date::from_ymd(2029, 11, 20)?,
    ];

    let cln_float = Trade::structured(
        StructuredTemplate::new(
            "CLN-FLOAT-3Y",
            "credit",
            setup.clone(),
            StructuredTemplateSpec::CreditLinkedNote {
                reference_credit: ref_key.clone(),
                reference_recovery: 0.40,
                issuer_credit: None,
                notional: 10_000_000.0,
                coupon_or_spread: 0.0135,
                is_floating_spread: true,
                schedule_dates: dates.clone(),
            },
        ),
        vec![],
    )?
    .build()?;

    let cln_fixed = Trade::structured(
        StructuredTemplate::new(
            "CLN-FIXED-3Y",
            "credit",
            setup,
            StructuredTemplateSpec::CreditLinkedNote {
                reference_credit: ref_key,
                reference_recovery: 0.40,
                issuer_credit: None,
                notional: 10_000_000.0,
                coupon_or_spread: 0.0535,
                is_floating_spread: false,
                schedule_dates: dates,
            },
        ),
        vec![],
    )?
    .build()?;

    let pv_flt = *cln_float.valuation(&market)?.pv.amount();
    let pv_fix = *cln_fixed.valuation(&market)?.pv.amount();
    println!("3Y Floating CLN (SOFR + 135bp) PV : {} USD", fmt_usd(pv_flt));
    println!("3Y Fixed-Coupon CLN (5.35%)    PV : {} USD", fmt_usd(pv_fix));
    let risk = cln_fixed.risk(&market, RiskOptions::new())?;
    println!("{risk}");
    risk.show();
    Ok(())
}
