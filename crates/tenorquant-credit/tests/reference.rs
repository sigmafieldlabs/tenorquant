//! Tests for DA01 regional CDS legal conventions, entity facts, index series, and auction records.

use std::sync::Arc;

use tenorquant_core::{Currency, Date};
use tenorquant_credit::{
    CreditDocument, CreditEventBook, CreditEventStatus, ProtectionSide, RestructuringClause,
    StandardCds, cds_legal_convention, credit_auction_record, credit_index_series,
    entity_credit_fact,
};
use tenorquant_data::{ConventionVerification, ReferenceData};
use tenorquant_market::{MarketContext, Result};

#[test]
fn credit_reference_document_loads_validates_and_converts_auctions() -> Result<()> {
    let base = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))
        .map_err(|err| tenorquant_market::Error::InvalidSpecification(err.to_string()))?;
    let mut overlay = base.overlay();
    let doc = CreditDocument::from_json(include_str!("../../../data/reference/credit.json"))?;
    let round_trip = CreditDocument::from_json(&doc.to_json()?)?;
    assert_eq!(round_trip, doc);
    doc.register(&mut overlay);
    let reference_data = Arc::new(
        overlay
            .build()
            .map_err(|err| tenorquant_market::Error::InvalidSpecification(err.to_string()))?,
    );

    let na = cds_legal_convention(&reference_data, &"CDS.NA.CORP".parse()?)?;
    assert_eq!(na.restructuring, RestructuringClause::NoRestructuring);
    assert_eq!(na.standard_coupons_bps, vec![100, 500]);
    assert_eq!(na.status, ConventionVerification::Verified);

    let eu = cds_legal_convention(&reference_data, &"CDS.EU.CORP".parse()?)?;
    assert_eq!(eu.currency, Currency::new("EUR")?);
    assert_eq!(eu.restructuring, RestructuringClause::ModModR2014);
    assert_eq!(eu.status, ConventionVerification::Verified);

    let em = cds_legal_convention(&reference_data, &"CDS.EM.SOV".parse()?)?;
    assert_eq!(em.status, ConventionVerification::Provisional);

    let acme = entity_credit_fact(&reference_data, &"ACME".parse()?)?;
    let key = acme.default_curve_key();
    assert_eq!(key.entity.as_str(), "ACME");
    assert_eq!(key.doc_clause.as_str(), "XR14");

    let cdx = credit_index_series(&reference_data, &"CDX.NA.IG".parse()?, 43)?;
    assert_eq!(cdx.initial_constituents, 125);
    assert!((cdx.running_coupon - 0.01).abs() < 1e-15);

    let itraxx = credit_index_series(&reference_data, &"ITRAXX.EUROPE".parse()?, 42)?;
    assert_eq!(itraxx.currency, Currency::new("EUR")?);

    // Auction record converts into an executable idempotent CreditEvent
    let auction = credit_auction_record(&reference_data, "DC-EXEMPLAR-ACME-2026")?;
    let event = auction.to_credit_event()?;
    let context = MarketContext::new(Date::from_ymd(2026, 11, 20)?, reference_data);
    let cds = StandardCds {
        credit: key,
        convention: na.to_standard_cds_convention(),
        trade_date: Date::from_ymd(2026, 9, 21)?,
        maturity: Date::from_ymd(2031, 12, 20)?,
        notional: 10_000_000.0,
        coupon: 0.01,
        recovery_rate: na.senior_recovery,
        side: ProtectionSide::Buyer,
        quote_key: "CDS.ACME|5Y|ParRate|Mid"
            .parse()
            .map_err(|err: tenorquant_data::Error| {
                tenorquant_market::Error::InvalidSpecification(err.to_string())
            })?,
    };
    let mut event_book = CreditEventBook::new();
    let _pos = event_book.apply_to_product(cds, event.clone(), &context)?;
    let second = event_book.apply(event)?;
    assert_eq!(second.status, CreditEventStatus::AlreadyApplied);
    Ok(())
}
