//! Registration, override provenance, and missing-report tests.

use std::sync::Arc;

use tenorquant_api::{QuoteOverride, Registration};
use tenorquant_core::{Date, Dual};
use tenorquant_data::{
    AsOf, Quote, QuoteStatus, ReferenceData, SnapshotBuilder, SourceId, Timestamp,
};
use tenorquant_market::{
    CurveId, CurveSpec, CurveValueKind, InstrumentSpec, InterpolationMethod, MarketContext,
    SolverSpec, missing_quotes,
};
use tenorquant_rates::RatesDocument;

fn context() -> tenorquant_market::Result<MarketContext> {
    let base = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut builder = base.overlay();
    Registration::new(
        RatesDocument::from_json(include_str!("../../../data/reference/rates.json"))
            .map_err(|error| tenorquant_market::Error::InvalidSpecification(error.to_string()))?,
    )
    .register_rates::<Dual>(&mut builder)?;
    Ok(MarketContext::new(Date::EPOCH, Arc::new(builder.build()?)))
}

fn spec() -> tenorquant_market::Result<SolverSpec> {
    Ok(SolverSpec {
        schema_version: 1,
        curves: vec![CurveSpec {
            schema_version: 1,
            id: CurveId::new("USD.SOFR")?,
            currency: Some(tenorquant_core::Currency::new("USD")?),
            valuation_date: Date::EPOCH,
            nodes: vec![
                Date::EPOCH,
                Date::EPOCH.add_days(365)?,
                Date::EPOCH.add_days(730)?,
            ],
            interpolation: InterpolationMethod::LogLinear,
            extrapolation: tenorquant_core::Extrapolation::FlatForward,
            day_count: tenorquant_core::DayCount::Act365F,
            kind: CurveValueKind::DiscountFactor,
        }],
        initial_node_values: vec![vec![0.8, 0.8]],
        instruments: vec![InstrumentSpec {
            key: tenorquant_data::template_key(
                "USD.SOFR.OIS",
                "1Y",
                tenorquant_data::Measure::ParRate,
                tenorquant_data::Side::Mid,
            )?,
            weight: 1.0,
        }],
        algorithm: tenorquant_market::SolverAlgorithm::LevenbergMarquardt,
        options: tenorquant_market::SolverOptions::default(),
    })
}

#[test]
fn registration_builds_rates_programs() -> tenorquant_market::Result<()> {
    let context = context()?;
    let registration = Registration::new(
        RatesDocument::from_json(include_str!("../../../data/reference/rates.json"))
            .map_err(|error| tenorquant_market::Error::InvalidSpecification(error.to_string()))?,
    );
    let mut builder = context.reference_data.overlay();
    let registry = registration.register_rates::<Dual>(&mut builder)?;
    let spec = spec()?;
    let program = registry.build(&spec, &context)?;
    assert_eq!(program.required_quotes().len(), 1);
    let snapshot = SnapshotBuilder::new(AsOf {
        date: Date::EPOCH,
        close: "TEST".parse()?,
    })
    .build("2026.11.28")?;
    assert_eq!(missing_quotes(&program, &snapshot).len(), 1);
    Ok(())
}

#[test]
fn overrides_preserve_original_and_mark_author() -> tenorquant_data::Result<()> {
    let key = tenorquant_data::template_key(
        "USD.SOFR.OIS",
        "1Y",
        tenorquant_data::Measure::ParRate,
        tenorquant_data::Side::Mid,
    )?;
    let snapshot = SnapshotBuilder::new(AsOf {
        date: Date::EPOCH,
        close: "TEST".parse()?,
    })
    .with_canonical_quote(
        key.clone(),
        Quote {
            value: 0.04,
            observed: Timestamp::new("1970-01-01T00:00:00Z")?,
            source: SourceId::new("TEST")?,
            status: QuoteStatus::Live,
        },
    )?
    .build("2026.11.28")?;
    let overridden = snapshot.with_overrides(&[QuoteOverride {
        key: key.clone(),
        value: 0.05,
        observed: Timestamp::new("1970-01-02T00:00:00Z")?,
        author: SourceId::new("MANUAL:reviewer")?,
    }])?;
    assert_eq!(snapshot.quote(&key).map(|quote| quote.value), Some(0.04));
    assert_eq!(overridden.quote(&key).map(|quote| quote.value), Some(0.05));
    assert_eq!(
        overridden.quote(&key).map(|quote| quote.status),
        Some(QuoteStatus::Manual)
    );
    assert_eq!(
        overridden.quote(&key).map(|quote| quote.source.as_str()),
        Some("MANUAL:reviewer")
    );
    assert_ne!(snapshot.hash(), overridden.hash());
    Ok(())
}

#[test]
fn fx_and_credit_registrations_merge_and_build_calibration_instruments()
-> tenorquant_market::Result<()> {
    let base = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut builder = base.overlay();
    let rates_reg = Registration::new(
        RatesDocument::from_json(include_str!("../../../data/reference/rates.json"))
            .map_err(|error| tenorquant_market::Error::InvalidSpecification(error.to_string()))?,
    )
    .register_rates::<Dual>(&mut builder)?;
    let fx_reg = tenorquant_api::FxRegistration::new(tenorquant_fx::FxDocument::from_json(
        include_str!("../../../data/reference/fx.json"),
    )?)
    .register_fx::<Dual>(&mut builder)?;
    let acme_key = tenorquant_credit::CreditCurveKey {
        entity: "ACME".parse()?,
        tier: "SNRFOR".parse()?,
        doc_clause: "XR14".parse()?,
        currency: tenorquant_core::Currency::new("USD")?,
    };
    let credit_reg =
        tenorquant_api::CreditRegistration::new(tenorquant_credit::CreditDocument::from_json(
            include_str!("../../../data/reference/credit.json"),
        )?)
        .with_index_constituents(
            "CDX.NA.IG".parse()?,
            43,
            vec![tenorquant_credit::CdsIndexConstituent {
                credit: acme_key,
                recovery_rate: 0.40,
                weight: 1.0,
            }],
        )
        .register_credit::<Dual>(&mut builder)?;

    let combined = rates_reg.merge(fx_reg).merge(credit_reg);
    assert!(combined.contains(&"FX.EURUSD.OPT".parse()?));
    assert!(combined.contains(&"FX.SPOT.EURUSD".parse()?));
    assert!(combined.contains(&"FX.FWD.EURUSD".parse()?));
    assert!(combined.contains(&"FX.DEP.USD".parse()?));
    assert!(combined.contains(&"CDS.EUROTECH.SNRFOR.EUR.MM14".parse()?));
    assert!(combined.contains(&"CDX.NA.IG.S43".parse()?));

    let valuation = Date::from_ymd(2026, 11, 20)?;
    let context = MarketContext::new(valuation, Arc::new(builder.build()?));

    let fx_dep_key = tenorquant_api::parse_shorthand_key("FX.DEP:USD:3M")
        .map_err(tenorquant_market::Error::InvalidSpecification)?;
    let fx_dep_inst = combined.build_instrument(
        &InstrumentSpec {
            key: fx_dep_key.clone(),
            weight: 1.0,
        },
        &context,
    )?;
    assert_eq!(fx_dep_inst.key(), &fx_dep_key);

    let fx_smile_key = tenorquant_api::parse_shorthand_key("FXOPT:EURUSD:3M:25BF")
        .map_err(tenorquant_market::Error::InvalidSpecification)?;
    let fx_smile_inst = combined.build_instrument(
        &InstrumentSpec {
            key: fx_smile_key.clone(),
            weight: 1.0,
        },
        &context,
    )?;
    assert_eq!(fx_smile_inst.key(), &fx_smile_key);

    let cds_upfront_key =
        tenorquant_api::parse_shorthand_key("CDS:ACME.SNRFOR.USD.XR14:5Y:500bp:upfront")
            .map_err(tenorquant_market::Error::InvalidSpecification)?;
    let cds_inst = combined.build_instrument(
        &InstrumentSpec {
            key: cds_upfront_key.clone(),
            weight: 1.0,
        },
        &context,
    )?;
    assert_eq!(cds_inst.key(), &cds_upfront_key);

    let cdx_key = tenorquant_data::template_key(
        "CDX.NA.IG.S43",
        "5Y",
        tenorquant_data::Measure::ParRate,
        tenorquant_data::Side::Mid,
    )?;
    let cdx_inst = combined.build_instrument(
        &InstrumentSpec {
            key: cdx_key.clone(),
            weight: 1.0,
        },
        &context,
    )?;
    assert_eq!(cdx_inst.key(), &cdx_key);
    Ok(())
}

#[test]
fn equity_registration_merges_with_all_packs_and_builds_listed_instruments()
-> tenorquant_market::Result<()> {
    let base = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let mut builder = base.overlay();
    let rates_reg = Registration::new(
        RatesDocument::from_json(include_str!("../../../data/reference/rates.json"))
            .map_err(|error| tenorquant_market::Error::InvalidSpecification(error.to_string()))?,
    )
    .register_rates::<Dual>(&mut builder)?;
    let fx_reg = tenorquant_api::FxRegistration::new(tenorquant_fx::FxDocument::from_json(
        include_str!("../../../data/reference/fx.json"),
    )?)
    .register_fx::<Dual>(&mut builder)?;
    let credit_reg =
        tenorquant_api::CreditRegistration::new(tenorquant_credit::CreditDocument::from_json(
            include_str!("../../../data/reference/credit.json"),
        )?)
        .register_credit::<Dual>(&mut builder)?;
    let equity_reg =
        tenorquant_api::EquityRegistration::new(tenorquant_equity::EquityDocument::from_json(
            include_str!("../../../data/reference/equity.json"),
        )?)
        .register_equity::<Dual>(&mut builder)?;

    let combined = rates_reg.merge(fx_reg).merge(credit_reg).merge(equity_reg);
    assert!(combined.contains(&"EQ.SPOT.SPX".parse()?));
    assert!(combined.contains(&"EQ.FWD.SPX".parse()?));
    assert!(combined.contains(&"CME.ES.FUT".parse()?));
    assert!(combined.contains(&"HKEX.HSI.FUT".parse()?));
    assert!(combined.contains(&"CBOE.SPX.OPT".parse()?));
    assert!(combined.contains(&"CBOE.SPXW.PM.OPT".parse()?));
    assert!(combined.contains(&"HKEX.HSI.OPT".parse()?));

    let valuation = Date::from_ymd(2026, 11, 20)?;
    let context = MarketContext::new(valuation, Arc::new(builder.build()?));

    for shorthand in [
        "EQ.SPOT:SPX",
        "EQ.FWD:SPX:6M",
        "CME.ES.FUT:H27",
        "EQOPT:CBOE.SPX.OPT:H27:5950",
        "EQOPT:HKEX.HSI.OPT:M27:20000",
    ] {
        let key = tenorquant_api::parse_shorthand_key(shorthand)
            .map_err(tenorquant_market::Error::InvalidSpecification)?;
        assert_eq!(tenorquant_api::format_shorthand_key(&key), shorthand);
        let inst = combined.build_instrument(
            &InstrumentSpec {
                key: key.clone(),
                weight: 1.0,
            },
            &context,
        )?;
        assert_eq!(inst.key(), &key);
    }
    Ok(())
}
