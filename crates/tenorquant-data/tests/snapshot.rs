//! Snapshot construction, hashing, JSON/CSV round trips, and validation.

use std::collections::BTreeSet;

use tenorquant_core::Date;
use tenorquant_data::{
    AsOf, Fixing, InputUnit, MarketSnapshot, Measure, QuoteStatus, Side, SnapshotBuilder, SourceId,
    Timestamp, ValidationRules, parse_snapshot_csv, template_key, to_csv, validate,
};

fn as_of() -> tenorquant_data::Result<AsOf> {
    Ok(AsOf {
        date: Date::from_ymd(2026, 11, 16)?,
        close: "NY_EOD".parse()?,
    })
}

fn timestamp() -> tenorquant_data::Result<Timestamp> {
    Timestamp::new("2026-11-16T16:00:00Z")
}

fn snapshot() -> tenorquant_data::Result<MarketSnapshot> {
    let key = template_key("USD.SOFR.OIS", "5Y", Measure::ParRate, Side::Mid)?;
    let bid = template_key("EUR.ESTR.OIS", "2Y", Measure::ParRate, Side::Bid)?;
    let ask = template_key("EUR.ESTR.OIS", "2Y", Measure::ParRate, Side::Ask)?;
    let future = template_key("CME.SR3", "Z26", Measure::Price, Side::Settle)?;
    SnapshotBuilder::new(as_of()?)
        .with_quote(
            key,
            4.25,
            InputUnit::Percent,
            timestamp()?,
            SourceId::new("TEST")?,
            QuoteStatus::Live,
        )?
        .with_quote(
            bid,
            200.0,
            InputUnit::BasisPoints,
            timestamp()?,
            SourceId::new("TEST")?,
            QuoteStatus::Live,
        )?
        .with_quote(
            ask,
            210.0,
            InputUnit::BasisPoints,
            timestamp()?,
            SourceId::new("TEST")?,
            QuoteStatus::Live,
        )?
        .with_quote(
            future,
            99.25,
            InputUnit::Price,
            timestamp()?,
            SourceId::new("TEST")?,
            QuoteStatus::Live,
        )?
        .with_fixing(
            "USD.SOFR".parse()?,
            Date::from_ymd(2026, 11, 13)?,
            Fixing {
                value: 0.042,
                published: Timestamp::new("2026-11-16T12:00:00Z")?,
                revised: false,
                sequence: None,
            },
        )?
        .build("2026.11.28")
}

#[test]
fn json_round_trip_preserves_the_snapshot_and_hash() -> tenorquant_data::Result<()> {
    let snapshot = snapshot()?;
    assert_eq!(snapshot.hash().len(), 64);
    let text = snapshot.to_json()?;
    let found = MarketSnapshot::from_json(&text)?;
    assert_eq!(found, snapshot);
    assert_eq!(found.hash(), snapshot.hash());
    let tampered = text.replace(snapshot.hash(), "bad");
    assert!(MarketSnapshot::from_json(&tampered).is_err());
    Ok(())
}

#[test]
fn csv_round_trip_preserves_quotes_fixings_and_hash() -> tenorquant_data::Result<()> {
    let snapshot = snapshot()?;
    let (data, mapping) = to_csv(&snapshot)?;
    let found = parse_snapshot_csv(&data, &mapping, as_of()?, "2026.11.28")?;
    assert_eq!(found, snapshot);
    assert_eq!(found.hash(), snapshot.hash());
    Ok(())
}

#[test]
fn canonical_quote_keys_and_timestamps_validate() -> tenorquant_data::Result<()> {
    let key = template_key("USD.SOFR.OIS", "5Y", Measure::ParRate, Side::Mid)?;
    assert_eq!(key.to_string(), "USD.SOFR.OIS|5Y|ParRate|Mid");
    assert_eq!(key.to_string().parse::<tenorquant_data::QuoteKey>()?, key);
    let month = template_key("CME.SR3", "Z26", Measure::Price, Side::Settle)?;
    assert_eq!(
        month.to_string().parse::<tenorquant_data::QuoteKey>()?,
        month
    );
    let expiry = template_key("EUR.EURIBOR.6M.IRS", "1Yx10Y", Measure::ParRate, Side::Mid)?;
    assert_eq!(
        expiry.to_string().parse::<tenorquant_data::QuoteKey>()?,
        expiry
    );
    assert!(Timestamp::new("2026-11-16 16:00").is_err());
    assert!(Timestamp::new("2026-11-16T25:00:00Z").is_err());
    Ok(())
}

#[test]
fn validation_reports_missing_stale_outlier_crossed_and_unknown() -> tenorquant_data::Result<()> {
    let stale_key = template_key("EUR.ESTR.OIS", "2Y", Measure::ParRate, Side::Bid)?;
    let snapshot = SnapshotBuilder::new(as_of()?)
        .with_quote(
            stale_key.clone(),
            0.03,
            InputUnit::Decimal,
            Timestamp::new("2026-11-01T16:00:00Z")?,
            SourceId::new("TEST")?,
            QuoteStatus::Stale,
        )?
        .with_quote(
            template_key("EUR.ESTR.OIS", "2Y", Measure::ParRate, Side::Ask)?,
            0.02,
            InputUnit::Decimal,
            timestamp()?,
            SourceId::new("TEST")?,
            QuoteStatus::Live,
        )?
        .build("2026.11.28")?;
    let required = template_key("MISSING", "1Y", Measure::ParRate, Side::Mid)?;
    let rules = ValidationRules {
        required_quotes: BTreeSet::from([required]),
        required_fixings: BTreeSet::from([("USD.SOFR".parse()?, Date::from_ymd(2026, 11, 14)?)]),
        known_conventions: BTreeSet::from(["USD.SOFR.OIS".parse()?]),
        ..ValidationRules::default()
    };
    let diagnostics = validate(&snapshot, Some(&snapshot), &rules)?;
    assert!(diagnostics.has_errors());
    assert!(diagnostics.has_warnings());
    let codes: Vec<&str> = diagnostics
        .entries()
        .iter()
        .map(|entry| entry.code.as_str())
        .collect();
    for expected in [
        "data.marketdata.missing-quote",
        "data.marketdata.missing-fixing",
        "data.marketdata.unknown-convention",
        "data.marketdata.stale-quote",
        "data.marketdata.crossed-quote",
    ] {
        assert!(codes.contains(&expected), "missing {expected} in {codes:?}");
    }
    Ok(())
}

#[test]
fn snapshot_diff_reports_changed_and_added_quotes() -> tenorquant_data::Result<()> {
    let previous = snapshot()?;
    let changed = previous.with_overrides(&[tenorquant_data::QuoteOverride {
        key: template_key("USD.SOFR.OIS", "5Y", Measure::ParRate, Side::Mid)?,
        value: 0.05,
        observed: Timestamp::new("2026-11-16T17:00:00Z")?,
        author: SourceId::new("MANUAL:test")?,
    }])?;
    let diff = previous.diff(&changed);
    let key = template_key("USD.SOFR.OIS", "5Y", Measure::ParRate, Side::Mid)?;
    let change = diff
        .changes
        .get(&key)
        .ok_or_else(|| tenorquant_data::Error::MissingData("missing diff entry".into()))?;
    assert_eq!(change.from.as_ref().map(|quote| quote.value), Some(0.0425));
    assert_eq!(change.to.as_ref().map(|quote| quote.value), Some(0.05));
    Ok(())
}

#[test]
fn point_in_time_fixings_exclude_later_publications() -> tenorquant_data::Result<()> {
    let snapshot = snapshot()?;
    let earlier = snapshot
        .fixings()
        .as_known_at(&Timestamp::new("2026-11-15T23:59:59Z")?);
    assert!(
        earlier
            .get(&"USD.SOFR".parse()?, Date::from_ymd(2026, 11, 13)?)
            .is_none()
    );
    let later = snapshot
        .fixings()
        .as_known_at(&Timestamp::new("2026-11-16T23:59:59Z")?);
    assert!(
        later
            .get(&"USD.SOFR".parse()?, Date::from_ymd(2026, 11, 13)?)
            .is_some()
    );
    Ok(())
}

#[test]
fn snapshot_diff_omits_unchanged_and_reports_removed_quotes() -> tenorquant_data::Result<()> {
    let previous = snapshot()?;
    assert!(previous.diff(&previous).changes.is_empty());
    let mut document = previous.document();
    let removed = template_key("USD.SOFR.OIS", "5Y", Measure::ParRate, Side::Mid)?;
    document.quotes.retain(|entry| entry.key != removed);
    document.hash.clear();
    let text = serde_json::to_string(&document)
        .map_err(|error| tenorquant_data::Error::Json(error.to_string()))?;
    let current = MarketSnapshot::from_json(&text)?;
    let diff = previous.diff(&current);
    let change = diff
        .changes
        .get(&removed)
        .ok_or_else(|| tenorquant_data::Error::MissingData("missing removed quote".into()))?;
    assert!(change.from.is_some());
    assert!(change.to.is_none());
    Ok(())
}
