//! Append-only fixing revisions, point-in-time selection, and persistence.

use tenorquant_core::Date;
use tenorquant_data::{
    AsOf, Fixing, FixingStore, IndexId, MarketSnapshot, SnapshotBuilder, Timestamp,
    parse_snapshot_csv, to_csv,
};

fn fixing_date() -> tenorquant_data::Result<Date> {
    Ok(Date::from_ymd(2026, 1, 1)?)
}

fn original() -> tenorquant_data::Result<Fixing> {
    Ok(Fixing {
        value: 100.0,
        published: Timestamp::new("2026-01-10T12:00:00Z")?,
        revised: false,
        sequence: None,
    })
}

fn revision() -> tenorquant_data::Result<Fixing> {
    Ok(Fixing {
        value: 101.0,
        published: Timestamp::new("2026-01-20T12:00:00Z")?,
        revised: true,
        sequence: None,
    })
}

fn store() -> tenorquant_data::Result<FixingStore> {
    let index: IndexId = "US.CPI".parse()?;
    let date = fixing_date()?;
    FixingStore::new()
        .with_fixing(index.clone(), date, original()?)?
        .with_fixing(index.clone(), date, original()?)?
        .with_fixing(index, date, revision()?)
}

#[test]
fn revisions_preserve_original_values_and_point_in_time_selection() -> tenorquant_data::Result<()> {
    let store = store()?;
    let index: IndexId = "US.CPI".parse()?;
    let date = fixing_date()?;
    assert_eq!(
        store.get(&index, date).map(|fixing| fixing.value),
        Some(101.0)
    );
    assert_eq!(store.publications().len(), 2);
    let early = Timestamp::new("2026-01-15T12:00:00Z")?;
    let late = Timestamp::new("2026-01-25T12:00:00Z")?;
    assert_eq!(
        store
            .get_known_at(&index, date, &early)
            .map(|fixing| fixing.value),
        Some(100.0)
    );
    assert_eq!(
        store
            .get_known_at(&index, date, &late)
            .map(|fixing| fixing.value),
        Some(101.0)
    );
    let early_store = store.as_known_at(&early);
    assert_eq!(early_store.publications().len(), 1);
    assert_eq!(
        early_store.get(&index, date).map(|fixing| fixing.value),
        Some(100.0)
    );

    let mut unmarked = revision()?;
    unmarked.revised = false;
    unmarked.value = 102.0;
    unmarked.published = Timestamp::new("2026-01-30T12:00:00Z")?;
    assert!(
        store
            .clone()
            .with_fixing(index.clone(), date, unmarked)
            .is_err()
    );
    assert_eq!(store.publications().len(), 2);

    let mut same_time = revision()?;
    same_time.value = 102.0;
    assert!(
        store
            .clone()
            .with_fixing(index.clone(), date, same_time)
            .is_err()
    );
    assert_eq!(
        store.get(&index, date).map(|fixing| fixing.value),
        Some(101.0)
    );
    Ok(())
}

#[test]
fn snapshot_json_and_csv_round_trip_all_revision_vintages() -> tenorquant_data::Result<()> {
    let as_of = AsOf {
        date: Date::from_ymd(2026, 1, 31)?,
        close: "TEST".parse()?,
    };
    let index: IndexId = "US.CPI".parse()?;
    let date = fixing_date()?;
    let snapshot = SnapshotBuilder::new(as_of.clone())
        .with_fixing(index.clone(), date, original()?)?
        .with_fixing(index.clone(), date, revision()?)?
        .build("2026.01")?;
    assert_eq!(snapshot.fixings().publications().len(), 2);

    let json = snapshot.to_json()?;
    let from_json = MarketSnapshot::from_json(&json)?;
    assert_eq!(from_json, snapshot);
    assert_eq!(from_json.fixings().publications().len(), 2);

    let (csv, mapping) = to_csv(&snapshot)?;
    let from_csv = parse_snapshot_csv(&csv, &mapping, as_of, "2026.01")?;
    assert_eq!(from_csv, snapshot);
    assert_eq!(from_csv.fixings().publications().len(), 2);
    let cutoff = Timestamp::new("2026-01-15T12:00:00Z")?;
    assert_eq!(
        from_csv
            .fixings()
            .get_known_at(&index, date, &cutoff)
            .map(|fixing| fixing.value),
        Some(100.0)
    );
    Ok(())
}
