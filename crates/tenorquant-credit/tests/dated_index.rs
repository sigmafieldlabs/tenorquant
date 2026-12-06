//! Dated index-version identity, default settlement, and idempotence tests.

use std::sync::Arc;

use tenorquant_core::{
    BusinessDayConvention, Currency, Date, DayCount, Frequency, GenerationDirection,
    RollConvention, ScheduleSpec, StubConvention,
};
use tenorquant_credit::{
    CdsIndex, CdsIndexConstituent, CreditCurveKey, CreditEvent, CreditEventBook, CreditEventKind,
    CreditEventStatus, DatedCdsIndex, ProtectionSide,
};
use tenorquant_data::{Measure, ReferenceData, Side, template_key};
use tenorquant_market::{ConstantCurve, CurveId, Market, MarketContext, Result};

fn date(value: &str) -> Result<Date> {
    Ok(value.parse()?)
}

fn credit_key(entity: &str) -> Result<CreditCurveKey> {
    Ok(CreditCurveKey {
        entity: entity.parse()?,
        tier: "SNR".parse()?,
        doc_clause: "XR".parse()?,
        currency: Currency::new("USD")?,
    })
}

fn index() -> Result<CdsIndex> {
    Ok(CdsIndex {
        schedule: ScheduleSpec {
            effective_date: date("2026-01-02")?,
            termination_date: date("2029-01-02")?,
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
                credit: credit_key("ENTITY.A")?,
                recovery_rate: 0.4,
                weight: 0.5,
            },
            CdsIndexConstituent {
                credit: credit_key("ENTITY.B")?,
                recovery_rate: 0.4,
                weight: 0.5,
            },
        ],
        quote_key: template_key("CDS.INDEX.DATED", "3Y", Measure::ParRate, Side::Mid)?,
    })
}

fn dated_index() -> Result<DatedCdsIndex> {
    DatedCdsIndex::new("TEST.INDEX", 42, 1, date("2026-01-02")?, index()?)
}

fn context() -> Result<MarketContext> {
    let data = ReferenceData::from_json(include_str!("../../../data/reference/initial.json"))?;
    Ok(MarketContext::new(date("2026-06-01")?, Arc::new(data)))
}

fn market() -> Result<Market<f64>> {
    let valuation = date("2026-06-01")?;
    let discount_id = CurveId::new("USD.DISC")?;
    let discount = ConstantCurve::new(valuation, 0.03, DayCount::Act365F);
    Market::builder()
        .with_curve(discount_id.clone(), Arc::new(discount))?
        .with_discount_route(Currency::new("USD")?, Currency::new("USD")?, discount_id)
        .build()
}

fn event() -> Result<CreditEvent> {
    Ok(CreditEvent {
        id: "INDEX-DEFAULT-A-1".into(),
        entity: credit_key("ENTITY.A")?.entity,
        determination_date: date("2026-06-01")?,
        settlement_date: date("2026-06-05")?,
        kind: CreditEventKind::Default,
        recovery_rate: None,
        sequence: None,
    })
}

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "actual {actual:.16e}, expected {expected:.16e}"
    );
}

#[test]
fn default_reduces_notional_and_separates_weighted_recovery() -> Result<()> {
    let predecessor = dated_index()?;
    let event = event()?;
    let context = context()?;
    let market = market()?;
    let mut book = CreditEventBook::new();
    let first = predecessor.apply_default(&mut book, event.clone(), &context)?;
    assert_eq!(first.status, CreditEventStatus::Applied);
    assert_eq!(first.version.family, "TEST.INDEX");
    assert_eq!(first.version.series, 42);
    assert_eq!(first.version.version, 2);
    assert_eq!(first.version.effective_date, event.determination_date);
    close(first.notional_factor, 0.5, 0.0);
    close(first.version.index.notional, 500_000.0, 0.0);
    close(predecessor.index.notional, 1_000_000.0, 0.0);
    assert_eq!(predecessor.index.constituents.len(), 2);
    assert_eq!(first.version.index.constituents.len(), 1);
    let survivor = first.version.index.constituents.first().ok_or_else(|| {
        tenorquant_market::Error::InvalidSpecification("missing surviving constituent".into())
    })?;
    assert_eq!(survivor.credit.entity, credit_key("ENTITY.B")?.entity);
    close(survivor.weight, 1.0, 1e-15);
    close(first.defaulted_position.product.notional, 500_000.0, 0.0);

    let settlement = first.defaulted_position.settlement(&market, &context)?;
    let discount = (-0.03_f64 * 4.0 / 365.0).exp();
    let accrued = 500_000.0 * 0.01 * 61.0 / 360.0;
    close(settlement.recovery_payment, 300_000.0 * discount, 1e-9);
    close(settlement.accrued_premium, -accrued * discount, 1e-9);
    close(settlement.total, (300_000.0 - accrued) * discount, 1e-9);

    let second = predecessor.apply_default(&mut book, event.clone(), &context)?;
    assert_eq!(second.status, CreditEventStatus::AlreadyApplied);
    assert_eq!(book.events().count(), 1);
    close(second.version.index.notional, 500_000.0, 0.0);
    close(
        second
            .defaulted_position
            .settlement(&market, &context)?
            .total,
        settlement.total,
        1e-12,
    );
    assert!(
        first
            .version
            .apply_default(&mut book, event, &context)
            .is_err()
    );
    close(first.version.index.notional, 500_000.0, 0.0);
    assert_eq!(book.events().count(), 1);
    Ok(())
}

#[test]
fn dated_index_rejects_invalid_composition_and_event_transitions() -> Result<()> {
    let mut duplicate = index()?;
    duplicate
        .constituents
        .get_mut(1)
        .ok_or_else(|| {
            tenorquant_market::Error::InvalidSpecification("missing second constituent".into())
        })?
        .credit = credit_key("ENTITY.A")?;
    assert!(DatedCdsIndex::new("TEST.INDEX", 42, 1, date("2026-01-02")?, duplicate).is_err());
    let mut empty = index()?;
    empty.constituents.clear();
    assert!(DatedCdsIndex::new("TEST.INDEX", 42, 1, date("2026-01-02")?, empty).is_err());
    let mut weights = index()?;
    weights
        .constituents
        .get_mut(0)
        .ok_or_else(|| {
            tenorquant_market::Error::InvalidSpecification("missing first constituent".into())
        })?
        .weight = 0.4;
    assert!(DatedCdsIndex::new("TEST.INDEX", 42, 1, date("2026-01-02")?, weights).is_err());

    let predecessor = dated_index()?;
    let context = context()?;
    let mut book = CreditEventBook::new();
    let mut auction = event()?;
    auction.kind = CreditEventKind::AuctionSettlement;
    auction.recovery_rate = Some(0.35);
    auction.sequence = None;
    assert!(
        predecessor
            .apply_default(&mut book, auction, &context)
            .is_err()
    );
    assert_eq!(book.events().count(), 0);

    let first = predecessor.apply_default(&mut book, event()?, &context)?;
    let final_default = CreditEvent {
        id: "INDEX-DEFAULT-B-1".into(),
        entity: credit_key("ENTITY.B")?.entity,
        ..event()?
    };
    let terminal = first
        .version
        .apply_default(&mut book, final_default.clone(), &context)?;
    assert_eq!(terminal.status, CreditEventStatus::Applied);
    assert_eq!(terminal.version.version, 3);
    close(terminal.notional_factor, 0.0, 0.0);
    close(terminal.version.index.notional, 0.0, 0.0);
    assert!(terminal.version.index.constituents.is_empty());
    close(terminal.defaulted_position.product.notional, 500_000.0, 0.0);
    terminal.version.validate()?;
    let repeated = first
        .version
        .apply_default(&mut book, final_default, &context)?;
    assert_eq!(repeated.status, CreditEventStatus::AlreadyApplied);
    close(repeated.version.index.notional, 0.0, 0.0);
    assert_eq!(book.events().count(), 2);
    Ok(())
}
