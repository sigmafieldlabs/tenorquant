//! Canonical quote keys, timestamps, fixing history, and snapshot vocabulary.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use tenorquant_core::{Date, StrongId, Tenor};

use crate::{ConventionId, Error, IndexId, Result};

/// A security identifier such as an ISIN or internal security key.
pub type SecurityId = StrongId<SecurityIdTag>;
/// Type tag for [`SecurityId`].
#[derive(Debug)]
pub struct SecurityIdTag;
/// A market-data source identifier.
pub type SourceId = StrongId<SourceIdTag>;
/// Type tag for [`SourceId`].
#[derive(Debug)]
pub struct SourceIdTag;
/// A named market close, such as `NY_EOD`.
pub type CloseId = StrongId<CloseIdTag>;
/// Type tag for [`CloseId`].
#[derive(Debug)]
pub struct CloseIdTag;

/// An ISO 8601 UTC timestamp in `YYYY-MM-DDTHH:MM:SSZ` form.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Timestamp(String);

impl Timestamp {
    /// Creates a validated UTC timestamp.
    ///
    /// # Errors
    ///
    /// Returns an error for a non-ISO date, invalid time, or missing UTC marker.
    pub fn new(value: impl Into<String>) -> Result<Self> {
        let value = value.into();
        let bytes = value.as_bytes();
        let shape = bytes.len() == 20
            && bytes.get(4) == Some(&b'-')
            && bytes.get(7) == Some(&b'-')
            && bytes.get(10) == Some(&b'T')
            && bytes.get(13) == Some(&b':')
            && bytes.get(16) == Some(&b':')
            && bytes.get(19) == Some(&b'Z')
            && bytes.iter().enumerate().all(|(index, byte)| {
                matches!(index, 4 | 7 | 10 | 13 | 16 | 19) || byte.is_ascii_digit()
            });
        if !shape {
            return Err(Error::InvalidData(format!(
                "timestamp {value:?} must have form YYYY-MM-DDTHH:MM:SSZ"
            )));
        }
        value
            .get(0..10)
            .ok_or_else(|| Error::InvalidData("timestamp date is missing".into()))?
            .parse::<Date>()
            .map_err(|error| Error::InvalidData(error.to_string()))?;
        let number = |start: usize, end: usize| -> Result<u32> {
            value
                .get(start..end)
                .ok_or_else(|| Error::InvalidData("timestamp component is missing".into()))?
                .parse::<u32>()
                .map_err(|_| Error::InvalidData("timestamp component is not numeric".into()))
        };
        let hour = number(11, 13)?;
        let minute = number(14, 16)?;
        let second = number(17, 19)?;
        if hour > 23 || minute > 59 || second > 59 {
            return Err(Error::InvalidData(format!(
                "timestamp {value:?} has an invalid time"
            )));
        }
        Ok(Self(value))
    }

    /// Returns the calendar date portion.
    ///
    /// # Errors
    ///
    /// Returns an error if the validated timestamp is internally inconsistent.
    pub fn date(&self) -> Result<Date> {
        self.0
            .get(0..10)
            .ok_or_else(|| Error::InvalidData("timestamp date is missing".into()))?
            .parse()
            .map_err(|error: tenorquant_core::Error| Error::InvalidData(error.to_string()))
    }

    /// Returns the timestamp text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Self::new(value).map_err(serde::de::Error::custom)
    }
}

#[cfg(feature = "schema")]
impl schemars::JsonSchema for Timestamp {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Timestamp".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "format": "date-time",
            "pattern": "^\\d{4}-\\d{2}-\\d{2}T\\d{2}:\\d{2}:\\d{2}Z$",
            "description": "A UTC timestamp in YYYY-MM-DDTHH:MM:SSZ form."
        })
    }
}

/// A dated close used to identify a snapshot.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AsOf {
    /// Close date.
    pub date: Date,
    /// Named close, such as `NY_EOD`.
    pub close: CloseId,
}

/// A template expiry, underlying term, contract month, or explicit date.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Term {
    /// A standard tenor.
    Tenor(Tenor),
    /// A contract month such as `Z26`.
    ContractMonth(String),
    /// An explicit date.
    Date(Date),
    /// An expiry and underlying term, such as `1Yx10Y`.
    ExpiryTenor(Box<Term>, Box<Term>),
}

impl Term {
    /// Creates a validated futures-style contract month.
    ///
    /// # Errors
    ///
    /// Returns an error unless `value` is one valid month code followed by two digits.
    pub fn contract_month(value: impl Into<String>) -> Result<Self> {
        let value = value.into();
        let bytes = value.as_bytes();
        let valid = bytes.len() == 3
            && bytes
                .first()
                .is_some_and(|month| b"FGHJKMNQUVXZ".contains(month))
            && bytes.get(1).is_some_and(u8::is_ascii_digit)
            && bytes.get(2).is_some_and(u8::is_ascii_digit);
        if valid {
            Ok(Self::ContractMonth(value))
        } else {
            Err(Error::InvalidData(format!(
                "invalid contract month {value:?}"
            )))
        }
    }
}

impl fmt::Display for Term {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Tenor(tenor) => tenor.fmt(formatter),
            Self::ContractMonth(month) => formatter.write_str(month),
            Self::Date(date) => date.fmt(formatter),
            Self::ExpiryTenor(expiry, underlying) => write!(formatter, "{expiry}x{underlying}"),
        }
    }
}

impl FromStr for Term {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self> {
        if let Some((expiry, underlying)) = value.split_once('x') {
            return Ok(Self::ExpiryTenor(
                Box::new(expiry.parse()?),
                Box::new(underlying.parse()?),
            ));
        }
        if value.contains('-') {
            return Ok(Self::Date(value.parse().map_err(
                |error: tenorquant_core::Error| Error::InvalidData(error.to_string()),
            )?));
        }
        if value.len() == 3 && value.chars().next().is_some_and(char::is_alphabetic) {
            return Self::contract_month(value);
        }
        Ok(Self::Tenor(value.parse().map_err(
            |error: tenorquant_core::Error| Error::InvalidData(error.to_string()),
        )?))
    }
}

impl Serialize for Term {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Term {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        value.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(feature = "schema")]
impl schemars::JsonSchema for Term {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Term".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "type": "string",
            "description": "A tenor, contract month, ISO date, or expiry/underlying pair such as 1Yx10Y."
        })
    }
}

/// The interpretation of an option strike in a quote key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum StrikeKind {
    /// Absolute strike value.
    Absolute,
    /// Strike relative to at-the-money.
    RelativeToAtm,
    /// Delta strike.
    Delta,
}

impl fmt::Display for StrikeKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::Absolute => "Absolute",
            Self::RelativeToAtm => "RelativeToAtm",
            Self::Delta => "Delta",
        };
        formatter.write_str(text)
    }
}

impl FromStr for StrikeKind {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self> {
        match value {
            "Absolute" => Ok(Self::Absolute),
            "RelativeToAtm" => Ok(Self::RelativeToAtm),
            "Delta" => Ok(Self::Delta),
            _ => Err(Error::InvalidData(format!("unknown strike kind {value}"))),
        }
    }
}

/// A finite strike with deterministic total ordering.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Strike {
    /// Strike interpretation.
    pub kind: StrikeKind,
    /// Finite numeric value in the interpretation's units.
    pub value: f64,
}

impl Strike {
    /// Creates a finite strike.
    ///
    /// # Errors
    ///
    /// Returns an error for NaN or infinity.
    pub fn new(kind: StrikeKind, value: f64) -> Result<Self> {
        if value.is_finite() {
            Ok(Self { kind, value })
        } else {
            Err(Error::InvalidData("strike must be finite".into()))
        }
    }
}

impl PartialEq for Strike {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind && self.value.to_bits() == other.value.to_bits()
    }
}
impl Eq for Strike {}
impl PartialOrd for Strike {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Strike {
    fn cmp(&self, other: &Self) -> Ordering {
        self.kind
            .cmp(&other.kind)
            .then_with(|| self.value.total_cmp(&other.value))
    }
}
impl Hash for Strike {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.kind.hash(state);
        self.value.to_bits().hash(state);
    }
}

/// A standard quoted instrument template.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Template {
    /// Convention identifier.
    pub convention: ConventionId,
    /// Template term or contract month.
    pub term: Term,
    /// Optional option strike.
    pub strike: Option<Strike>,
}

/// A template or specific security used as a quote's identity.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum InstrumentKey {
    /// A standard template.
    Template(Template),
    /// A specific security.
    Security(SecurityId),
}

/// The quoted measure, whose canonical unit is fixed by its kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Measure {
    /// Decimal par rate.
    ParRate,
    /// Decimal spread.
    Spread,
    /// Price in the security's price units.
    Price,
    /// Decimal yield.
    Yield,
    /// Normal volatility as a decimal.
    NormalVol,
    /// Lognormal volatility as a decimal.
    LognormalVol,
    /// FX rate.
    FxRate,
    /// FX forward points.
    FxPoints,
    /// Decimal continuously compounded zero rate.
    ZeroRate,
    /// Upfront points of notional.
    Upfront,
    /// FX risk-reversal volatility.
    RiskReversal,
    /// FX butterfly volatility.
    Butterfly,
}

impl Measure {
    const NAMES: &'static [(&'static str, Self)] = &[
        ("ParRate", Self::ParRate),
        ("Spread", Self::Spread),
        ("Price", Self::Price),
        ("Yield", Self::Yield),
        ("NormalVol", Self::NormalVol),
        ("LognormalVol", Self::LognormalVol),
        ("FxRate", Self::FxRate),
        ("FxPoints", Self::FxPoints),
        ("ZeroRate", Self::ZeroRate),
        ("Upfront", Self::Upfront),
        ("RiskReversal", Self::RiskReversal),
        ("Butterfly", Self::Butterfly),
    ];
}

impl fmt::Display for Measure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (name, measure) in Self::NAMES {
            if measure == self {
                return formatter.write_str(name);
            }
        }
        Err(fmt::Error)
    }
}

impl FromStr for Measure {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self> {
        Self::NAMES
            .iter()
            .find_map(|(name, measure)| (*name == value).then_some(*measure))
            .ok_or_else(|| Error::InvalidData(format!("unknown quote measure {value}")))
    }
}

/// The side of a quote.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum Side {
    /// Mid-market.
    Mid,
    /// Bid.
    Bid,
    /// Ask or offer.
    Ask,
    /// Official settlement.
    Settle,
}

impl fmt::Display for Side {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::Mid => "Mid",
            Self::Bid => "Bid",
            Self::Ask => "Ask",
            Self::Settle => "Settle",
        };
        formatter.write_str(text)
    }
}

impl FromStr for Side {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self> {
        match value {
            "Mid" => Ok(Self::Mid),
            "Bid" => Ok(Self::Bid),
            "Ask" => Ok(Self::Ask),
            "Settle" => Ok(Self::Settle),
            _ => Err(Error::InvalidData(format!("unknown quote side {value}"))),
        }
    }
}

/// The complete identity of a quote, independent of vendor and source.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct QuoteKey {
    /// Quoted template or security.
    pub instrument: InstrumentKey,
    /// Quoted measure.
    pub measure: Measure,
    /// Quoted side.
    pub side: Side,
}

impl fmt::Display for QuoteKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.instrument {
            InstrumentKey::Template(template) => {
                write!(formatter, "{}|{}", template.convention, template.term)?;
                if let Some(strike) = template.strike {
                    write!(formatter, "|{}:{}", strike.kind, strike.value)?;
                }
            }
            InstrumentKey::Security(security) => security.fmt(formatter)?,
        }
        write!(formatter, "|{}|{}", self.measure, self.side)
    }
}

impl FromStr for QuoteKey {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self> {
        let parts: Vec<&str> = value.split('|').collect();
        let (instrument, measure_index, side_index) = match parts.as_slice() {
            [security, measure, side]
                if !security.is_empty() && !measure.is_empty() && !side.is_empty() =>
            {
                (InstrumentKey::Security(SecurityId::new(*security)?), 1, 2)
            }
            [convention, term, _measure, _side] => (
                InstrumentKey::Template(Template {
                    convention: ConventionId::new(*convention)?,
                    term: term.parse()?,
                    strike: None,
                }),
                2,
                3,
            ),
            [convention, term, strike, _measure, _side] => {
                let (kind, strike_value) = strike
                    .split_once(':')
                    .ok_or_else(|| Error::InvalidData(format!("invalid strike in {value}")))?;
                let value = strike_value
                    .parse::<f64>()
                    .map_err(|_| Error::InvalidData("strike is not numeric".into()))?;
                (
                    InstrumentKey::Template(Template {
                        convention: ConventionId::new(*convention)?,
                        term: term.parse()?,
                        strike: Some(Strike::new(kind.parse()?, value)?),
                    }),
                    3,
                    4,
                )
            }
            _ => return Err(Error::InvalidData(format!("invalid quote key {value}"))),
        };
        Ok(Self {
            instrument,
            measure: parts
                .get(measure_index)
                .ok_or_else(|| Error::InvalidData("quote measure is missing".into()))?
                .parse()?,
            side: parts
                .get(side_index)
                .ok_or_else(|| Error::InvalidData("quote side is missing".into()))?
                .parse()?,
        })
    }
}

/// The provenance and quality of a quote.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum QuoteStatus {
    /// Live source value.
    Live,
    /// Stale source value.
    Stale,
    /// Indicative rather than executable value.
    Indicative,
    /// Manual override.
    Manual,
    /// Derived from other quotes.
    Derived,
    /// Generated from a known synthetic truth.
    Synthetic,
}

impl fmt::Display for QuoteStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::Live => "live",
            Self::Stale => "stale",
            Self::Indicative => "indicative",
            Self::Manual => "manual",
            Self::Derived => "derived",
            Self::Synthetic => "synthetic",
        };
        formatter.write_str(text)
    }
}

impl FromStr for QuoteStatus {
    type Err = Error;

    fn from_str(value: &str) -> Result<Self> {
        match value {
            "live" => Ok(Self::Live),
            "stale" => Ok(Self::Stale),
            "indicative" => Ok(Self::Indicative),
            "manual" => Ok(Self::Manual),
            "derived" => Ok(Self::Derived),
            "synthetic" => Ok(Self::Synthetic),
            _ => Err(Error::InvalidData(format!("unknown quote status {value}"))),
        }
    }
}

/// A quote in the canonical unit of its measure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Quote {
    /// Canonical value; rates and volatilities are decimals.
    pub value: f64,
    /// Observation timestamp.
    pub observed: Timestamp,
    /// Source identifier, which is provenance rather than identity.
    pub source: SourceId,
    /// Quote quality.
    pub status: QuoteStatus,
}

/// Explicit ordering for same-time events and publication cutoffs.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct EventOrder {
    /// Whole-second UTC event or publication timestamp.
    pub timestamp: Timestamp,
    /// Caller-assigned sequence used to distinguish events at the same timestamp.
    pub sequence: u64,
}

impl EventOrder {
    /// Creates an explicit timestamp/sequence ordering key. No priority is inferred from sequence.
    pub fn new(timestamp: Timestamp, sequence: u64) -> Self {
        Self {
            timestamp,
            sequence,
        }
    }
}

/// A published historical fixing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Fixing {
    /// Fixing value.
    pub value: f64,
    /// Publication timestamp.
    pub published: Timestamp,
    /// Whether this value revises an earlier publication.
    pub revised: bool,
    /// Optional caller-assigned sequence for publications sharing `published`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u64>,
}

/// Immutable fixing publications keyed by index and fixing date.
///
/// Latest values are available through `get`, while all publication vintages are retained in
/// chronological order. A revision never overwrites an earlier publication.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FixingStore {
    entries: BTreeMap<IndexId, BTreeMap<Date, Fixing>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    history: BTreeMap<IndexId, BTreeMap<Date, Vec<Fixing>>>,
}

fn publication_order(fixing: &Fixing) -> EventOrder {
    EventOrder::new(fixing.published.clone(), fixing.sequence.unwrap_or(0))
}

impl FixingStore {
    /// Creates an empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the latest fixing when present.
    pub fn get(&self, index: &IndexId, date: Date) -> Option<&Fixing> {
        self.entries
            .get(index)
            .and_then(|entries| entries.get(&date))
    }

    /// Returns the latest fixing published at or before `cutoff`.
    pub fn get_known_at(&self, index: &IndexId, date: Date, cutoff: &Timestamp) -> Option<&Fixing> {
        self.history
            .get(index)
            .and_then(|entries| entries.get(&date))
            .and_then(|publications| {
                publications
                    .iter()
                    .filter(|fixing| &fixing.published <= cutoff)
                    .next_back()
            })
            .or_else(|| {
                self.get(index, date)
                    .filter(|fixing| &fixing.published <= cutoff)
            })
    }

    /// Returns the latest fixing at or before an explicit timestamp/sequence cutoff.
    pub fn get_ordered_at(
        &self,
        index: &IndexId,
        date: Date,
        cutoff: &EventOrder,
    ) -> Option<&Fixing> {
        self.history
            .get(index)
            .and_then(|entries| entries.get(&date))
            .and_then(|publications| {
                publications
                    .iter()
                    .filter(|fixing| publication_order(fixing) <= cutoff.clone())
                    .next_back()
            })
            .or_else(|| {
                self.get(index, date)
                    .filter(|fixing| publication_order(fixing) <= cutoff.clone())
            })
    }

    /// Returns a new store with one publication appended, or an identical existing publication.
    ///
    /// # Errors
    ///
    /// Returns an error for a non-finite value, conflicting data at the same timestamp and sequence,
    /// or a changed value not marked as revised.
    pub fn with_fixing(mut self, index: IndexId, date: Date, fixing: Fixing) -> Result<Self> {
        self.insert(index, date, fixing)?;
        Ok(self)
    }

    /// Returns latest entries in deterministic index/date order.
    pub fn entries(&self) -> impl Iterator<Item = (&IndexId, &BTreeMap<Date, Fixing>)> {
        self.entries.iter()
    }

    /// Returns every publication in deterministic index/date and chronological publication order.
    pub fn publications(&self) -> Vec<(IndexId, Date, Fixing)> {
        let mut result = Vec::new();
        for (index, entries) in &self.entries {
            for (date, latest) in entries {
                if let Some(publications) = self
                    .history
                    .get(index)
                    .and_then(|history| history.get(date))
                    .filter(|publications| !publications.is_empty())
                {
                    result.extend(
                        publications
                            .iter()
                            .cloned()
                            .map(|fixing| (index.clone(), *date, fixing)),
                    );
                } else {
                    result.push((index.clone(), *date, latest.clone()));
                }
            }
        }
        result
    }

    /// Returns a new store containing only publications known at or before `cutoff`.
    pub fn as_known_at(&self, cutoff: &Timestamp) -> Self {
        let mut result = Self::new();
        for (index, date, fixing) in self.publications() {
            if &fixing.published <= cutoff {
                result
                    .entries
                    .entry(index.clone())
                    .or_default()
                    .insert(date, fixing.clone());
                result
                    .history
                    .entry(index)
                    .or_default()
                    .entry(date)
                    .or_default()
                    .push(fixing);
            }
        }
        result
    }

    /// Returns a new store containing only publications at or before an explicit ordering cutoff.
    pub fn as_ordered_at(&self, cutoff: &EventOrder) -> Self {
        let mut result = Self::new();
        for (index, date, fixing) in self.publications() {
            if publication_order(&fixing) <= cutoff.clone() {
                result
                    .entries
                    .entry(index.clone())
                    .or_default()
                    .insert(date, fixing.clone());
                result
                    .history
                    .entry(index)
                    .or_default()
                    .entry(date)
                    .or_default()
                    .push(fixing);
            }
        }
        result
    }

    pub(crate) fn insert(&mut self, index: IndexId, date: Date, fixing: Fixing) -> Result<()> {
        if !fixing.value.is_finite() {
            return Err(Error::InvalidData(format!(
                "non-finite fixing for {index} on {date}"
            )));
        }
        if self.get(&index, date) == Some(&fixing) {
            return Ok(());
        }
        let existing = self.get(&index, date).cloned();
        let publications = self
            .history
            .entry(index.clone())
            .or_default()
            .entry(date)
            .or_default();
        if publications.is_empty()
            && let Some(existing) = existing
        {
            publications.push(existing);
        }
        if publications.contains(&fixing) {
            return Ok(());
        }
        if publications
            .iter()
            .any(|previous| publication_order(previous) == publication_order(&fixing))
        {
            return Err(Error::InvalidData(format!(
                "conflicting fixing publications for {index} on {date} at {} sequence {}",
                fixing.published,
                fixing.sequence.unwrap_or(0)
            )));
        }
        if publications
            .iter()
            .filter(|previous| publication_order(previous) < publication_order(&fixing))
            .next_back()
            .is_some_and(|previous| previous.value != fixing.value)
            && !fixing.revised
        {
            return Err(Error::InvalidData(format!(
                "changed fixing for {index} on {date} must be marked as revised"
            )));
        }
        let position = publications
            .iter()
            .position(|previous| publication_order(previous) > publication_order(&fixing))
            .unwrap_or(publications.len());
        publications.insert(position, fixing);
        let latest = publications.last().cloned().ok_or_else(|| {
            Error::InvalidData(format!("missing fixing publication for {index} on {date}"))
        })?;
        self.entries.entry(index).or_default().insert(date, latest);
        Ok(())
    }
}
