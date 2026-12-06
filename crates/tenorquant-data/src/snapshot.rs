//! Immutable market snapshots, unit normalisation, and deterministic content hashes.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tenorquant_core::{Date, StrongId};

use crate::{
    AsOf, Error, Fixing, FixingStore, IndexId, InstrumentKey, Measure, Quote, QuoteKey,
    QuoteStatus, Result, SourceId,
};

/// The unit in which an external quote is supplied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputUnit {
    /// Canonical decimal or native price units.
    Decimal,
    /// Percent; converted by multiplying by 0.01.
    Percent,
    /// Basis points; converted by multiplying by 0.0001.
    BasisPoints,
    /// Native security price units, valid only for price measures.
    Price,
}

/// A quote key/value pair in a snapshot document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct QuoteEntry {
    /// Quote identity.
    pub key: QuoteKey,
    /// Quote value and provenance.
    pub quote: Quote,
}

/// An index fixing in a snapshot document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FixingEntry {
    /// Published index.
    pub index: IndexId,
    /// Fixing date, which need not equal publication date.
    pub date: Date,
    /// Fixing value and publication metadata.
    pub fixing: Fixing,
}

/// The versioned JSON representation of a market snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SnapshotDocument {
    /// Format version, currently 1.
    pub schema_version: u32,
    /// Snapshot date and close.
    pub as_of: AsOf,
    /// Quotes in canonical key order.
    pub quotes: Vec<QuoteEntry>,
    /// Fixings in index/date order.
    pub fixings: Vec<FixingEntry>,
    /// Reference-data release used to interpret the snapshot.
    pub reference_data_version: String,
    /// Lower-case SHA-256 hash of the document with this field set to an empty string.
    pub hash: String,
}

/// An immutable, content-hashed market snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct MarketSnapshot {
    as_of: AsOf,
    quotes: BTreeMap<QuoteKey, Quote>,
    fixings: FixingStore,
    reference_data_version: String,
    hash: String,
}

impl MarketSnapshot {
    /// Parses and verifies a versioned snapshot.
    ///
    /// # Errors
    ///
    /// Returns an error for malformed JSON, unsupported schema, duplicate entries, or hash mismatch.
    pub fn from_json(text: &str) -> Result<Self> {
        let document: SnapshotDocument =
            serde_json::from_str(text).map_err(|error| Error::Json(error.to_string()))?;
        if document.schema_version != 1 {
            return Err(Error::InvalidData(format!(
                "unsupported snapshot schema {}",
                document.schema_version
            )));
        }
        let expected = document.hash.clone();
        let snapshot = from_document(document)?;
        if !expected.is_empty() && snapshot.hash != expected {
            return Err(Error::InvalidData(format!(
                "snapshot hash mismatch: expected {expected}, found {}",
                snapshot.hash
            )));
        }
        Ok(snapshot)
    }

    /// Serialises the snapshot with its deterministic content hash.
    ///
    /// # Errors
    ///
    /// Returns an error if JSON encoding fails.
    pub fn to_json(&self) -> Result<String> {
        serde_json::to_string(&self.document()).map_err(|error| Error::Json(error.to_string()))
    }

    /// Returns the snapshot's document representation.
    pub fn document(&self) -> SnapshotDocument {
        document_from_parts(
            self.as_of.clone(),
            self.quotes.clone(),
            self.fixings.clone(),
            self.reference_data_version.clone(),
            self.hash.clone(),
        )
    }

    /// Returns the date and named close.
    pub fn as_of(&self) -> &AsOf {
        &self.as_of
    }

    /// Finds a quote by its canonical key.
    pub fn quote(&self, key: &QuoteKey) -> Option<&Quote> {
        self.quotes.get(key)
    }

    /// Iterates over quotes in canonical key order.
    pub fn quotes(&self) -> impl Iterator<Item = (&QuoteKey, &Quote)> {
        self.quotes.iter()
    }

    /// Returns historical fixings.
    pub fn fixings(&self) -> &FixingStore {
        &self.fixings
    }

    /// Returns the reference-data release version.
    pub fn reference_data_version(&self) -> &str {
        &self.reference_data_version
    }

    /// Returns the deterministic SHA-256 content hash.
    pub fn hash(&self) -> &str {
        &self.hash
    }

    /// Returns the quote changes from `self` to `other` in canonical key order.
    pub fn diff(&self, other: &Self) -> SnapshotDiff {
        let mut changes = std::collections::BTreeMap::new();
        for (key, from) in &self.quotes {
            let to = other.quote(key);
            if to != Some(from) {
                changes.insert(
                    key.clone(),
                    QuoteChange {
                        from: Some(from.clone()),
                        to: to.cloned(),
                    },
                );
            }
        }
        for (key, to) in &other.quotes {
            if !self.quotes.contains_key(key) {
                changes.insert(
                    key.clone(),
                    QuoteChange {
                        from: None,
                        to: Some(to.clone()),
                    },
                );
            }
        }
        SnapshotDiff {
            from_version: self.reference_data_version.clone(),
            to_version: other.reference_data_version.clone(),
            changes,
        }
    }

    /// Returns a new snapshot with manual quote overrides, preserving the original snapshot.
    ///
    /// Overrides replace existing quotes or add new ones. Every override is marked `Manual` with
    /// its author as provenance.
    ///
    /// # Errors
    ///
    /// Returns an error for duplicate keys or invalid resulting snapshot data.
    pub fn with_overrides(&self, overrides: &[crate::QuoteOverride]) -> Result<Self> {
        let mut quotes = self.quotes.clone();
        for quote_override in overrides {
            quotes.insert(
                quote_override.key.clone(),
                Quote {
                    value: quote_override.value,
                    observed: quote_override.observed.clone(),
                    source: quote_override.author.clone(),
                    status: QuoteStatus::Manual,
                },
            );
        }
        let document = document_from_parts(
            self.as_of.clone(),
            quotes,
            self.fixings.clone(),
            self.reference_data_version.clone(),
            String::new(),
        );
        let hash = content_hash(&document)?;
        let SnapshotDocument {
            as_of,
            quotes,
            fixings,
            reference_data_version,
            ..
        } = document;
        let mut fixing_store = FixingStore::new();
        for entry in fixings {
            fixing_store.insert(entry.index, entry.date, entry.fixing)?;
        }
        Ok(Self {
            as_of,
            quotes: quotes
                .into_iter()
                .map(|entry| (entry.key, entry.quote))
                .collect(),
            fixings: fixing_store,
            reference_data_version,
            hash,
        })
    }
}

/// A mutable builder used to construct or overlay a snapshot.
pub struct SnapshotBuilder {
    as_of: AsOf,
    quotes: BTreeMap<QuoteKey, Quote>,
    fixings: FixingStore,
}

impl SnapshotBuilder {
    /// Creates an empty builder for one close.
    pub fn new(as_of: AsOf) -> Self {
        Self {
            as_of,
            quotes: BTreeMap::new(),
            fixings: FixingStore::new(),
        }
    }

    /// Adds a quote after converting its value to the measure's canonical unit.
    ///
    /// # Errors
    ///
    /// Returns an error for a duplicate key, non-finite value, or incompatible unit and measure.
    pub fn with_quote(
        self,
        key: QuoteKey,
        value: f64,
        unit: InputUnit,
        observed: crate::Timestamp,
        source: SourceId,
        status: QuoteStatus,
    ) -> Result<Self> {
        let value = normalise(value, unit, key.measure)?;
        self.with_canonical_quote(
            key,
            Quote {
                value,
                observed,
                source,
                status,
            },
        )
    }

    /// Adds a quote already expressed in its canonical unit.
    ///
    /// # Errors
    ///
    /// Returns an error for a duplicate key or non-finite value.
    pub fn with_canonical_quote(mut self, key: QuoteKey, quote: Quote) -> Result<Self> {
        if !quote.value.is_finite() {
            return Err(Error::InvalidData(format!("non-finite quote for {key}")));
        }
        if self.quotes.contains_key(&key) {
            return Err(Error::InvalidData(format!("duplicate quote key {key}")));
        }
        self.quotes.insert(key, quote);
        Ok(self)
    }

    /// Adds a historical fixing publication without overwriting earlier vintages.
    ///
    /// # Errors
    ///
    /// Returns an error for a non-finite value, conflicting publication at the same timestamp, or
    /// a changed value not marked as revised.
    pub fn with_fixing(mut self, index: IndexId, date: Date, fixing: Fixing) -> Result<Self> {
        self.fixings.insert(index, date, fixing)?;
        Ok(self)
    }

    /// Builds and hashes a snapshot.
    ///
    /// # Errors
    ///
    /// Returns an error for an empty reference-data version or JSON encoding failure.
    pub fn build(self, reference_data_version: impl Into<String>) -> Result<MarketSnapshot> {
        let reference_data_version = reference_data_version.into();
        if reference_data_version.is_empty()
            || reference_data_version.trim() != reference_data_version
        {
            return Err(Error::InvalidData(
                "snapshot reference-data version is empty".into(),
            ));
        }
        let document = document_from_parts(
            self.as_of,
            self.quotes,
            self.fixings,
            reference_data_version,
            String::new(),
        );
        let hash = content_hash(&document)?;
        let SnapshotDocument {
            as_of,
            quotes,
            fixings,
            reference_data_version,
            ..
        } = document;
        let mut fixing_store = FixingStore::new();
        for entry in fixings {
            fixing_store.insert(entry.index, entry.date, entry.fixing)?;
        }
        Ok(MarketSnapshot {
            as_of,
            quotes: quotes
                .into_iter()
                .map(|entry| (entry.key, entry.quote))
                .collect(),
            fixings: fixing_store,
            reference_data_version,
            hash,
        })
    }
}

fn from_document(document: SnapshotDocument) -> Result<MarketSnapshot> {
    let mut builder = SnapshotBuilder::new(document.as_of);
    for entry in document.quotes {
        builder = builder.with_canonical_quote(entry.key, entry.quote)?;
    }
    for entry in document.fixings {
        builder = builder.with_fixing(entry.index, entry.date, entry.fixing)?;
    }
    builder.build(document.reference_data_version)
}

fn document_from_parts(
    as_of: AsOf,
    quotes: BTreeMap<QuoteKey, Quote>,
    fixings: FixingStore,
    reference_data_version: String,
    hash: String,
) -> SnapshotDocument {
    SnapshotDocument {
        schema_version: 1,
        as_of,
        quotes: quotes
            .into_iter()
            .map(|(key, quote)| QuoteEntry { key, quote })
            .collect(),
        fixings: fixings
            .publications()
            .into_iter()
            .map(|(index, date, fixing)| FixingEntry {
                index,
                date,
                fixing,
            })
            .collect(),
        reference_data_version,
        hash,
    }
}

fn content_hash(document: &SnapshotDocument) -> Result<String> {
    let text = serde_json::to_string(document).map_err(|error| Error::Json(error.to_string()))?;
    Ok(Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn normalise(value: f64, unit: InputUnit, measure: Measure) -> Result<f64> {
    let price_measure = matches!(
        measure,
        Measure::Price | Measure::FxRate | Measure::FxPoints
    );
    let factor = match (unit, measure) {
        (InputUnit::Price, _) if !price_measure => {
            return Err(Error::InvalidData(format!(
                "price unit is incompatible with {measure}"
            )));
        }
        (InputUnit::Percent | InputUnit::BasisPoints, _) if price_measure => {
            return Err(Error::InvalidData(format!(
                "rate unit is incompatible with {measure}"
            )));
        }
        (InputUnit::Decimal | InputUnit::Price, _) => 1.0,
        (InputUnit::Percent, _) => 0.01,
        (InputUnit::BasisPoints, _) => 0.0001,
    };
    let result = value * factor;
    if result.is_finite() {
        Ok(result)
    } else {
        Err(Error::InvalidData(format!(
            "quote {value} is not finite after unit conversion"
        )))
    }
}

/// A quote's values in two snapshots.
#[derive(Debug, Clone, PartialEq)]
pub struct QuoteChange {
    /// Previous value and provenance, if the quote existed.
    pub from: Option<Quote>,
    /// New value and provenance, if the quote exists.
    pub to: Option<Quote>,
}

/// The quote differences between two snapshots.
#[derive(Debug, Clone, PartialEq)]
pub struct SnapshotDiff {
    /// Previous reference-data version.
    pub from_version: String,
    /// New reference-data version.
    pub to_version: String,
    /// Changes in canonical quote-key order, including added and removed quotes.
    pub changes: std::collections::BTreeMap<QuoteKey, QuoteChange>,
}

/// A manual quote override with author provenance.
#[derive(Debug, Clone)]
pub struct QuoteOverride {
    /// Quote being replaced or added.
    pub key: QuoteKey,
    /// New canonical quote value.
    pub value: f64,
    /// Observation timestamp assigned to the override.
    pub observed: crate::Timestamp,
    /// Manual author identifier.
    pub author: SourceId,
}

/// Constructs a template quote key without optional strike data.
///
/// # Errors
///
/// Propagates convention and term parsing errors.
pub fn template_key(
    convention: &str,
    term: &str,
    measure: Measure,
    side: crate::Side,
) -> Result<QuoteKey> {
    Ok(QuoteKey {
        instrument: InstrumentKey::Template(crate::Template {
            convention: StrongId::new(convention)?,
            term: term.parse()?,
            strike: None,
        }),
        measure,
        side,
    })
}
