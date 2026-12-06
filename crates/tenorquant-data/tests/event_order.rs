//! Explicit sequence ordering for same-time fixing publications.

use tenorquant_core::Date;
use tenorquant_data::{
    AsOf, EventOrder, Fixing, FixingStore, IndexId, MarketSnapshot, SnapshotBuilder, Timestamp,
    parse_snapshot_csv, to_csv,
};

fn original() -> tenorquant_data::Result<Fixing> {
    Ok(Fixing {
        value: 100.0,
        published: Timestamp::new("2026-01-20T16:00:00Z")?,
        revised: false,
        sequence: Some(10),
    })
}

fn revision() -> tenorquant_data::Result<Fixing> {
    Ok(Fixing {
        value: 101.0,
        published: Timestamp::new("2026-01-20T16:00:00Z")?,
        revised: true,
        sequence: Some(20),
    })
}

fn store() -> tenorquant_data::Result<FixingStore> {
    let index: IndexId = "US.CPI".parse()?;
    let date = Date::from_ymd(2026, 1, 1)?;
    FixingStore::new()
        .with_fixing(index.clone(), date, revision()?)?
        .with_fixing(index, date, original()?)
}

#[test]
fn sequence_orders_same_timestamp_publications_and_cutoffs() -> tenorquant_data::Result<()> {
    let store = store()?;
    let index: IndexId = "US.CPI".parse()?;
    let date = Date::from_ymd(2026, 1, 1)?;
    let timestamp = Timestamp::new("2026-01-20T16:00:00Z")?;
    assert_eq!(store.publications().len(), 2);
    assert_eq!(
        store.publications().first().map(|entry| entry.2.value),
        Some(100.0)
    );
    assert_eq!(
        store.get(&index, date).map(|fixing| fixing.value),
        Some(101.0)
    );
    let early = EventOrder::new(timestamp.clone(), 15);
    let late = EventOrder::new(timestamp, 25);
    assert_eq!(
        store
            .get_ordered_at(&index, date, &early)
            .map(|fixing| fixing.value),
        Some(100.0)
    );
    assert_eq!(
        store
            .get_ordered_at(&index, date, &late)
            .map(|fixing| fixing.value),
        Some(101.0)
    );
    assert_eq!(store.as_ordered_at(&early).publications().len(), 1);

    let mut conflict = revision()?;
    conflict.value = 102.0;
    assert!(store.clone().with_fixing(index, date, conflict).is_err());
    Ok(())
}

#[test]
fn sequence_round_trips_through_snapshot_json_and_csv() -> tenorquant_data::Result<()> {
    let index: IndexId = "US.CPI".parse()?;
    let date = Date::from_ymd(2026, 1, 1)?;
    let as_of = AsOf {
        date: Date::from_ymd(2026, 1, 31)?,
        close: "TEST".parse()?,
    };
    let snapshot = SnapshotBuilder::new(as_of.clone())
        .with_fixing(index.clone(), date, original()?)?
        .with_fixing(index, date, revision()?)?
        .build("2026.01")?;
    let json = snapshot.to_json()?;
    let from_json = MarketSnapshot::from_json(&json)?;
    assert_eq!(from_json, snapshot);
    let (csv, mapping) = to_csv(&snapshot)?;
    let from_csv = parse_snapshot_csv(&csv, &mapping, as_of, "2026.01")?;
    assert_eq!(from_csv, snapshot);
    assert_eq!(
        from_csv
            .fixings()
            .publications()
            .iter()
            .map(|entry| entry.2.sequence)
            .collect::<Vec<_>>(),
        vec![Some(10), Some(20)]
    );
    Ok(())
}
