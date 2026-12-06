//! Snapshot CSV plus ticker-to-canonical-key mapping.

use std::collections::BTreeMap;

use csv::{ReaderBuilder, StringRecord, WriterBuilder};

use crate::{
    AsOf, Error, Fixing, IndexId, InstrumentKey, MarketSnapshot, QuoteKey, QuoteStatus, Result,
    Side, SnapshotBuilder, SourceId, Strike, StrikeKind, Template, Timestamp,
};

/// Parses snapshot CSV and its ticker mapping.
///
/// The CSV preserves quotes and fixings. Mapping rows identify templates by `convention` and
/// `term`, or securities by `security`, and always include `measure` and `side`.
///
/// # Errors
///
/// Returns row- or field-specific errors for malformed CSV, unknown tickers, invalid values,
/// duplicates, and inconsistent mappings.
pub fn parse_snapshot_csv(
    snapshot_text: &str,
    mapping_text: &str,
    as_of: AsOf,
    reference_data_version: &str,
) -> Result<MarketSnapshot> {
    let mappings = read_mappings(mapping_text)?;
    let mut reader = ReaderBuilder::new().from_reader(snapshot_text.as_bytes());
    let headers = reader
        .headers()
        .map_err(|error| Error::Csv(error.to_string()))?
        .clone();
    let mut builder = SnapshotBuilder::new(as_of);
    for (offset, record) in reader.records().enumerate() {
        let record = record.map_err(|error| Error::Csv(error.to_string()))?;
        let row = offset + 2;
        let kind = field(&record, &headers, "kind")?;
        let value = number(field(&record, &headers, "value")?, "value", row)?;
        let observed = Timestamp::new(field(&record, &headers, "observed")?)?;
        match kind {
            "quote" => {
                let ticker = field(&record, &headers, "ticker")?;
                let key = mappings.get(ticker).cloned().ok_or_else(|| {
                    Error::Csv(format!("row {row}: no mapping for ticker {ticker}"))
                })?;
                let unit = match field(&record, &headers, "unit")? {
                    "decimal" => crate::InputUnit::Decimal,
                    "percent" => crate::InputUnit::Percent,
                    "basis_points" => crate::InputUnit::BasisPoints,
                    "price" => crate::InputUnit::Price,
                    other => return Err(Error::Csv(format!("row {row}: unknown unit {other}"))),
                };
                builder = builder.with_quote(
                    key,
                    value,
                    unit,
                    observed,
                    SourceId::new(field(&record, &headers, "source")?)?,
                    field(&record, &headers, "status")?.parse::<QuoteStatus>()?,
                )?;
            }
            "fixing" => {
                let index = IndexId::new(field(&record, &headers, "index")?)?;
                let date = field(&record, &headers, "date")?.parse().map_err(
                    |error: tenorquant_core::Error| Error::InvalidData(error.to_string()),
                )?;
                let revised = match field(&record, &headers, "revised")? {
                    "true" => true,
                    "false" => false,
                    other => {
                        return Err(Error::Csv(format!(
                            "row {row}: revised must be true or false, found {other}"
                        )));
                    }
                };
                let sequence =
                    match field(&record, &headers, "sequence") {
                        Ok("") => None,
                        Ok(value) => Some(value.parse::<u64>().map_err(|_| {
                            Error::Csv(format!("row {row}: invalid sequence {value}"))
                        })?),
                        Err(_) => None,
                    };
                builder = builder.with_fixing(
                    index,
                    date,
                    Fixing {
                        value,
                        published: observed,
                        revised,
                        sequence,
                    },
                )?;
            }
            other => {
                return Err(Error::Csv(format!(
                    "row {row}: unknown record kind {other}"
                )));
            }
        }
    }
    builder.build(reference_data_version)
}

/// Serialises a snapshot to `(snapshot_csv, mapping_csv)`.
///
/// Generated tickers are stable `Q0001`, `Q0002`, … in canonical quote-key order.
///
/// # Errors
///
/// Returns an error if CSV encoding fails.
pub fn to_csv(snapshot: &MarketSnapshot) -> Result<(String, String)> {
    let mut snapshot_writer = WriterBuilder::new().from_writer(Vec::new());
    snapshot_writer
        .write_record([
            "kind", "ticker", "value", "unit", "observed", "source", "status", "index", "date",
            "revised", "sequence",
        ])
        .map_err(|error| Error::Csv(error.to_string()))?;
    let mut mapping_writer = WriterBuilder::new().from_writer(Vec::new());
    mapping_writer
        .write_record([
            "ticker",
            "convention",
            "term",
            "measure",
            "side",
            "strike_kind",
            "strike_value",
            "security",
        ])
        .map_err(|error| Error::Csv(error.to_string()))?;

    for (index, (key, quote)) in snapshot.quotes().enumerate() {
        let ticker = format!("Q{:04}", index + 1);
        snapshot_writer
            .write_record([
                "quote",
                &ticker,
                &quote.value.to_string(),
                "decimal",
                quote.observed.as_str(),
                quote.source.as_str(),
                &quote.status.to_string(),
                "",
                "",
                "",
                "",
            ])
            .map_err(|error| Error::Csv(error.to_string()))?;
        let measure = key.measure.to_string();
        let side = key.side.to_string();
        match &key.instrument {
            InstrumentKey::Template(template) => {
                let (strike_kind, strike_value) = template
                    .strike
                    .map(|strike| (strike.kind.to_string(), strike.value.to_string()))
                    .unwrap_or_default();
                mapping_writer
                    .write_record([
                        &ticker,
                        template.convention.as_str(),
                        &template.term.to_string(),
                        &measure,
                        &side,
                        &strike_kind,
                        &strike_value,
                        "",
                    ])
                    .map_err(|error| Error::Csv(error.to_string()))?;
            }
            InstrumentKey::Security(security) => {
                mapping_writer
                    .write_record([&ticker, "", "", &measure, &side, "", "", security.as_str()])
                    .map_err(|error| Error::Csv(error.to_string()))?;
            }
        }
    }
    for (index, date, fixing) in snapshot.fixings().publications() {
        snapshot_writer
            .write_record([
                "fixing",
                "",
                &fixing.value.to_string(),
                "decimal",
                fixing.published.as_str(),
                "",
                "",
                index.as_str(),
                &date.to_string(),
                if fixing.revised { "true" } else { "false" },
                &fixing
                    .sequence
                    .map(|sequence| sequence.to_string())
                    .unwrap_or_default(),
            ])
            .map_err(|error| Error::Csv(error.to_string()))?;
    }
    Ok((finish(snapshot_writer)?, finish(mapping_writer)?))
}

fn read_mappings(text: &str) -> Result<BTreeMap<String, QuoteKey>> {
    let mut reader = ReaderBuilder::new().from_reader(text.as_bytes());
    let headers = reader
        .headers()
        .map_err(|error| Error::Csv(error.to_string()))?
        .clone();
    let mut mappings = BTreeMap::new();
    for (offset, record) in reader.records().enumerate() {
        let record = record.map_err(|error| Error::Csv(error.to_string()))?;
        let row = offset + 2;
        let ticker = field(&record, &headers, "ticker")?.to_owned();
        let measure = field(&record, &headers, "measure")?.parse()?;
        let side = field(&record, &headers, "side")?.parse::<Side>()?;
        let security = optional_field(&record, &headers, "security")?;
        let convention = optional_field(&record, &headers, "convention")?;
        let instrument = if let Some(security) = security {
            InstrumentKey::Security(strong_id(security)?)
        } else {
            let convention = convention.ok_or_else(|| {
                Error::Csv(format!("row {row}: template mapping needs a convention"))
            })?;
            let strike = match optional_field(&record, &headers, "strike_kind")? {
                Some(kind) => {
                    let value = optional_field(&record, &headers, "strike_value")?
                        .ok_or_else(|| Error::Csv(format!("row {row}: strike value is missing")))?
                        .parse::<f64>()
                        .map_err(|_| Error::Csv(format!("row {row}: strike is not numeric")))?;
                    Some(Strike::new(kind.parse::<StrikeKind>()?, value)?)
                }
                None => None,
            };
            InstrumentKey::Template(Template {
                convention: strong_id(convention)?,
                term: field(&record, &headers, "term")?.parse()?,
                strike,
            })
        };
        if mappings
            .insert(
                ticker.clone(),
                QuoteKey {
                    instrument,
                    measure,
                    side,
                },
            )
            .is_some()
        {
            return Err(Error::Csv(format!("row {row}: duplicate ticker {ticker}")));
        }
    }
    Ok(mappings)
}

fn field<'a>(record: &'a StringRecord, headers: &StringRecord, name: &str) -> Result<&'a str> {
    let index = headers
        .iter()
        .position(|header| header == name)
        .ok_or_else(|| Error::Csv(format!("missing column {name}")))?;
    record
        .get(index)
        .ok_or_else(|| Error::Csv(format!("missing field {name}")))
}

fn optional_field<'a>(
    record: &'a StringRecord,
    headers: &StringRecord,
    name: &str,
) -> Result<Option<&'a str>> {
    let Some(index) = headers.iter().position(|header| header == name) else {
        return Ok(None);
    };
    Ok(record.get(index).filter(|value| !value.is_empty()))
}

fn strong_id<Tag>(value: &str) -> Result<tenorquant_core::StrongId<Tag>> {
    tenorquant_core::StrongId::new(value).map_err(Into::into)
}

fn number(value: &str, name: &str, row: usize) -> Result<f64> {
    value
        .parse::<f64>()
        .map_err(|_| Error::Csv(format!("row {row}: {name} is not numeric")))
}

fn finish(writer: csv::Writer<Vec<u8>>) -> Result<String> {
    let bytes = writer
        .into_inner()
        .map_err(|error| Error::Csv(error.to_string()))?;
    String::from_utf8(bytes).map_err(|error| Error::Csv(error.to_string()))
}
