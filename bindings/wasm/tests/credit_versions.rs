//! Dated credit-index transitions running inside a WebAssembly runtime.
#![cfg(target_arch = "wasm32")]

use std::sync::Arc;

use tenorquant::core::{
    BusinessDayConvention, GenerationDirection, RollConvention, ScheduleSpec, StubConvention,
};
use tenorquant::credit::{
    CdsIndex, CdsIndexConstituent, CdsIndexDefaultApplication, CreditCurveKey, CreditEvent,
    CreditEventBook, CreditEventKind, DatedCdsIndex, ProtectionSide,
};
use tenorquant::data::{Measure, Side, template_key};
use tenorquant::market::MarketContext;
use tenorquant::{Currency, Date, DayCount, Frequency, ReferenceData};
use wasm_bindgen_test::wasm_bindgen_test;

fn credit_key(entity: &str) -> tenorquant_market::Result<CreditCurveKey> {
    Ok(CreditCurveKey {
        entity: entity.parse()?,
        tier: "SNR".parse()?,
        doc_clause: "XR".parse()?,
        currency: Currency::new("USD")?,
    })
}

fn apply_default() -> tenorquant_market::Result<(DatedCdsIndex, CdsIndexDefaultApplication)> {
    let effective = Date::from_ymd(2026, 1, 2)?;
    let index = CdsIndex {
        schedule: ScheduleSpec {
            effective_date: effective,
            termination_date: Date::from_ymd(2029, 1, 2)?,
            frequency: Frequency::Quarterly,
            roll: RollConvention::Day(2),
            business_day_convention: BusinessDayConvention::Unadjusted,
            accrual_calendar: "US.SETTLEMENT".parse()?,
            payment_calendar: "US.SETTLEMENT".parse()?,
            payment_lag: 0,
            fixing_offset: 0,
            generation: GenerationDirection::Forward,
            stub: StubConvention::Short,
        },
        currency: Currency::new("USD")?,
        notional: 1_000_000.0,
        coupon: 0.01,
        day_count: DayCount::Act360,
        settles_accrual: true,
        pays_at_default_time: false,
        payment_convention: BusinessDayConvention::Unadjusted,
        side: ProtectionSide::Buyer,
        constituents: vec![
            CdsIndexConstituent {
                credit: credit_key("ENTITY.WASM.A")?,
                recovery_rate: 0.4,
                weight: 0.5,
            },
            CdsIndexConstituent {
                credit: credit_key("ENTITY.WASM.B")?,
                recovery_rate: 0.4,
                weight: 0.5,
            },
        ],
        quote_key: template_key("CDS.INDEX.WASM", "3Y", Measure::ParRate, Side::Mid)?,
    };
    let predecessor = DatedCdsIndex::new("TEST.WASM", 1, 1, effective, index)?;
    let data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    let context = MarketContext::new(Date::from_ymd(2026, 6, 1)?, Arc::new(data));
    let event = CreditEvent {
        id: "WASM-DEFAULT-1".into(),
        entity: credit_key("ENTITY.WASM.A")?.entity,
        determination_date: Date::from_ymd(2026, 6, 1)?,
        settlement_date: Date::from_ymd(2026, 6, 5)?,
        kind: CreditEventKind::Default,
        recovery_rate: None,
        sequence: None,
    };
    let mut book = CreditEventBook::new();
    let application = predecessor.apply_default(&mut book, event, &context)?;
    Ok((predecessor, application))
}

#[wasm_bindgen_test]
fn dated_index_default_runs() {
    let result = apply_default();
    assert!(result.is_ok());
    if let Ok((predecessor, application)) = result {
        assert_eq!(predecessor.index.notional, 1_000_000.0);
        assert_eq!(application.version.index.notional, 500_000.0);
        assert_eq!(application.version.version, 2);
        assert_eq!(application.version.index.constituents.len(), 1);
        assert_eq!(application.defaulted_position.product.notional, 500_000.0);
        assert!(
            application
                .version
                .index
                .constituents
                .first()
                .is_some_and(|constituent| (constituent.weight - 1.0).abs() < 1e-15)
        );
    }
}
