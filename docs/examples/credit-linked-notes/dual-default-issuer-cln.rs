use tenorquant::prelude::*;
use tenorquant::pricing::{EngineSpec, ModelId, PricingSetup};
use tenorquant::{
    CreditKeyTemplateSpec, DirectCreditInputKind, MarketSpec, MarketStageSpec,
    StructuredTemplate, StructuredTemplateSpec,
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
            ("USD.SOFR.OIS:3Y", 0.0402),
            ("CDS.ACME.SNRFOR.USD.XR14:1Y", 0.0095),
            ("CDS.ACME.SNRFOR.USD.XR14:3Y", 0.0135),
            ("HAZARD:ISSUERBK.SNRFOR.USD.XR14:1Y", 0.0065),
            ("HAZARD:ISSUERBK.SNRFOR.USD.XR14:3Y", 0.0085),
        ],
    )?;
    let spec = MarketSpec::new(vec![
        MarketStageSpec::RateCurve {
            convention: "USD.SOFR.OIS".into(),
            tenors: vec!["1Y".into(), "3Y".into()],
            interpolation: None,
            day_count: None,
        },
        MarketStageSpec::CdsCurve {
            credit_id: "ACME.SNRFOR.USD.XR14".into(),
            terms: vec!["1Y".into(), "3Y".into()],
            running_coupon: 0.01,
            recovery_rate: 0.40,
            use_upfront: false,
        },
        MarketStageSpec::DirectCreditCurve {
            credit_id: "ISSUERBK.SNRFOR.USD.XR14".into(),
            input_kind: DirectCreditInputKind::HazardRate,
            recovery_rate: 0.40,
            interpolation: None,
            pillars: vec!["1Y".into(), "3Y".into()],
        },
    ]);
    let market = Market::calibrate_spec(&quotes, &spec)?;

    let setup = PricingSetup::new("credit-analytic").with_category(
        "credit",
        ModelId::new("CREDIT.CURVE")?,
        EngineSpec::ClosedForm,
    );
    let usd = Currency::new("USD")?;
    let ref_key = CreditKeyTemplateSpec {
        entity: "ACME".parse()?,
        tier: "SNRFOR".parse()?,
        doc_clause: "XR14".parse()?,
        currency: usd,
    };
    let iss_key = CreditKeyTemplateSpec {
        entity: "ISSUERBK".parse()?,
        tier: "SNRFOR".parse()?,
        doc_clause: "XR14".parse()?,
        currency: usd,
    };
    let dates = vec![
        Date::from_ymd(2026, 11, 20)?,
        Date::from_ymd(2027, 11, 22)?,
        Date::from_ymd(2028, 11, 20)?,
        Date::from_ymd(2029, 11, 20)?,
    ];

    let spv_cln = Trade::structured(
        StructuredTemplate::new(
            "SPV-CLN-3Y",
            "credit",
            setup.clone(),
            StructuredTemplateSpec::CreditLinkedNote {
                reference_credit: ref_key.clone(),
                reference_recovery: 0.40,
                issuer_credit: None,
                notional: 10_000_000.0,
                coupon_or_spread: 0.0535,
                is_floating_spread: false,
                schedule_dates: dates.clone(),
            },
        ),
        vec![],
    )?
    .build()?;

    let bank_cln = Trade::structured(
        StructuredTemplate::new(
            "BANK-CLN-3Y",
            "credit",
            setup,
            StructuredTemplateSpec::CreditLinkedNote {
                reference_credit: ref_key,
                reference_recovery: 0.40,
                issuer_credit: Some((iss_key, 0.40)),
                notional: 10_000_000.0,
                coupon_or_spread: 0.0535,
                is_floating_spread: false,
                schedule_dates: dates,
            },
        ),
        vec![],
    )?
    .build()?;

    let pv_spv = *spv_cln.valuation(&market)?.pv.amount();
    let pv_bnk = *bank_cln.valuation(&market)?.pv.amount();
    let wedge = pv_bnk - pv_spv;
    let w_sign = if wedge >= 0.0 { "+" } else { "" };

    println!("Collateralized SPV CLN PV    : {} USD", fmt_usd(pv_spv));
    println!("Bank-Issued Dual-Default PV  : {} USD", fmt_usd(pv_bnk));
    println!("Issuer Credit Risk Discount  : {w_sign}{} USD", fmt_usd(wedge));
    Ok(())
}
