//! Explicit event sequencing for same-time fixings and credit events in WASM.
#![cfg(target_arch = "wasm32")]

use tenorquant::Date;
use tenorquant::credit::{CreditEvent, CreditEventBook, CreditEventKind};
use tenorquant::data::{EventOrder, Fixing, FixingStore, Timestamp};
use wasm_bindgen_test::wasm_bindgen_test;

fn evaluate() -> tenorquant_market::Result<(f64, f64, usize, String, bool)> {
    let index: tenorquant_data::IndexId = "US.CPI".parse()?;
    let date = Date::from_ymd(2026, 1, 1)?;
    let original = Fixing {
        value: 100.0,
        published: Timestamp::new("2026-01-20T16:00:00Z")?,
        revised: false,
        sequence: Some(10),
    };
    let revision = Fixing {
        value: 101.0,
        published: Timestamp::new("2026-01-20T16:00:00Z")?,
        revised: true,
        sequence: Some(20),
    };
    let store = FixingStore::new()
        .with_fixing(index.clone(), date, revision)?
        .with_fixing(index.clone(), date, original)?;
    let cutoff = EventOrder::new(Timestamp::new("2026-01-20T16:00:00Z")?, 15);
    let original_value = store
        .get_ordered_at(&index, date, &cutoff)
        .map(|fixing| fixing.value)
        .ok_or_else(|| tenorquant_market::Error::MissingData("original fixing".into()))?;
    let latest = store
        .get(&index, date)
        .map(|fixing| fixing.value)
        .ok_or_else(|| tenorquant_market::Error::MissingData("latest fixing".into()))?;
    let mut book = CreditEventBook::new();
    for (id, sequence) in [("EVENT.B", 20), ("EVENT.A", 10)] {
        book.apply(CreditEvent {
            id: id.into(),
            entity: "ENTITY.EVENT".parse()?,
            determination_date: date,
            settlement_date: date.add_days(2)?,
            kind: CreditEventKind::Default,
            recovery_rate: None,
            sequence: Some(sequence),
        })?;
    }
    let first = book
        .events_in_order()
        .first()
        .map(|event| event.id.clone())
        .ok_or_else(|| tenorquant_market::Error::MissingData("credit event".into()))?;
    let duplicate = book
        .apply(CreditEvent {
            id: "EVENT.C".into(),
            entity: "ENTITY.EVENT".parse()?,
            determination_date: date,
            settlement_date: date.add_days(2)?,
            kind: CreditEventKind::Default,
            recovery_rate: None,
            sequence: Some(10),
        })
        .is_err();
    Ok((
        original_value,
        latest,
        store.publications().len(),
        first,
        duplicate,
    ))
}

#[wasm_bindgen_test]
fn event_sequences_order_same_timestamp_data() {
    let result = evaluate();
    assert!(result.is_ok());
    if let Ok((original, latest, publications, first, duplicate)) = result {
        assert_eq!(original, 100.0);
        assert_eq!(latest, 101.0);
        assert_eq!(publications, 2);
        assert_eq!(first, "EVENT.A");
        assert!(duplicate);
    }
}
