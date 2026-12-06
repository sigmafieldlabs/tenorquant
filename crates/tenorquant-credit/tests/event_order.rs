//! Explicit sequence ordering and conflict handling for credit events.

use tenorquant_core::Date;
use tenorquant_credit::{CreditEvent, CreditEventBook, CreditEventKind, CreditEventStatus};
use tenorquant_market::Result;

fn event(id: &str, sequence: u64) -> Result<CreditEvent> {
    Ok(CreditEvent {
        id: id.into(),
        entity: "ENTITY.EVENT".parse()?,
        determination_date: Date::from_ymd(2026, 1, 20)?,
        settlement_date: Date::from_ymd(2026, 1, 22)?,
        kind: CreditEventKind::Default,
        recovery_rate: None,
        sequence: Some(sequence),
    })
}

#[test]
fn credit_events_sort_by_sequence_and_reject_duplicate_sequence() -> Result<()> {
    let mut book = CreditEventBook::new();
    book.apply(event("EVENT.B", 20)?)?;
    book.apply(event("EVENT.A", 10)?)?;
    let ordered = book.events_in_order();
    assert_eq!(ordered.len(), 2);
    assert_eq!(
        ordered.first().map(|event| event.id.as_str()),
        Some("EVENT.A")
    );
    assert_eq!(
        ordered.get(1).map(|event| event.id.as_str()),
        Some("EVENT.B")
    );
    assert!(book.apply(event("EVENT.C", 10)?).is_err());
    let repeated = book.apply(event("EVENT.A", 10)?)?;
    assert_eq!(repeated.status, CreditEventStatus::AlreadyApplied);
    assert_eq!(book.events_in_order().len(), 2);
    Ok(())
}
