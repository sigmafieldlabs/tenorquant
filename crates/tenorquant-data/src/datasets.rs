//! Versioned volatility/credit quote helpers, listed-option chains, market histories, and
//! point-in-time scenario datasets with provenance and deterministic SHA-256 hashes.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tenorquant_core::{Date, Tenor};

use crate::{
    AsOf, ConventionId, Error, IndexId, InstrumentKey, MarketSnapshot, Measure, Provenance, Quote,
    QuoteKey, QuoteOverride, QuoteStatus, Result, SecurityId, Side, SnapshotDocument, SourceId,
    Strike, StrikeKind, Template, Term, Timestamp,
};

/// Constructs a canonical swaption volatility [`QuoteKey`].
///
/// # Errors
///
/// Returns an error if `measure` is not [`Measure::NormalVol`] or [`Measure::LognormalVol`].
pub fn swaption_vol_key(
    convention: ConventionId,
    expiry: Tenor,
    underlying: Tenor,
    strike: Option<Strike>,
    measure: Measure,
    side: Side,
) -> Result<QuoteKey> {
    if !matches!(measure, Measure::NormalVol | Measure::LognormalVol) {
        return Err(Error::InvalidData(format!(
            "swaption volatility key requires NormalVol or LognormalVol, found {measure}"
        )));
    }
    Ok(QuoteKey {
        instrument: InstrumentKey::Template(Template {
            convention,
            term: Term::ExpiryTenor(
                Box::new(Term::Tenor(expiry)),
                Box::new(Term::Tenor(underlying)),
            ),
            strike,
        }),
        measure,
        side,
    })
}

/// Constructs a canonical cap/floor volatility [`QuoteKey`].
///
/// # Errors
///
/// Returns an error if `measure` is not [`Measure::NormalVol`] or [`Measure::LognormalVol`].
pub fn cap_floor_vol_key(
    convention: ConventionId,
    term: Tenor,
    strike: Option<Strike>,
    measure: Measure,
    side: Side,
) -> Result<QuoteKey> {
    if !matches!(measure, Measure::NormalVol | Measure::LognormalVol) {
        return Err(Error::InvalidData(format!(
            "cap/floor volatility key requires NormalVol or LognormalVol, found {measure}"
        )));
    }
    Ok(QuoteKey {
        instrument: InstrumentKey::Template(Template {
            convention,
            term: Term::Tenor(term),
            strike,
        }),
        measure,
        side,
    })
}

/// Constructs a canonical FX ATM, delta-wing, risk-reversal, or butterfly [`QuoteKey`].
///
/// When `delta` is `None`, constructs an ATM quote (`LognormalVol`). When `delta` is `Some(d)`
/// with `d` in `(0, 0.5)`, constructs a delta-tagged quote (`LognormalVol`, `RiskReversal`, or
/// `Butterfly`).
///
/// # Errors
///
/// Returns an error for out-of-range delta or an incompatible volatility measure.
pub fn fx_smile_key(
    convention: ConventionId,
    term: Term,
    delta: Option<f64>,
    measure: Measure,
    side: Side,
) -> Result<QuoteKey> {
    let strike = match delta {
        None => {
            if measure != Measure::LognormalVol {
                return Err(Error::InvalidData(format!(
                    "FX ATM volatility key requires LognormalVol, found {measure}"
                )));
            }
            None
        }
        Some(d) => {
            if !d.is_finite() || d <= 0.0 || d >= 0.5 {
                return Err(Error::InvalidData(format!(
                    "FX wing delta {d} must lie in (0, 0.5)"
                )));
            }
            if !matches!(
                measure,
                Measure::LognormalVol | Measure::RiskReversal | Measure::Butterfly
            ) {
                return Err(Error::InvalidData(format!(
                    "FX wing smile key requires LognormalVol, RiskReversal, or Butterfly, found {measure}"
                )));
            }
            Some(Strike::new(StrikeKind::Delta, d)?)
        }
    };
    Ok(QuoteKey {
        instrument: InstrumentKey::Template(Template {
            convention,
            term,
            strike,
        }),
        measure,
        side,
    })
}

/// Constructs a canonical CDS running-spread, par-rate, or upfront [`QuoteKey`].
///
/// Standard running coupon (when supplied as a positive decimal, e.g. `0.01` for 100bp or `0.05`
/// for 500bp) is encoded as `Strike::Absolute(coupon_decimal)` so 100bp and 500bp quotes on the
/// same convention and tenor remain distinct.
///
/// # Errors
///
/// Returns an error for an incompatible measure or non-positive/non-finite coupon.
pub fn cds_quote_key(
    convention: ConventionId,
    term: Term,
    running_coupon_decimal: Option<f64>,
    measure: Measure,
    side: Side,
) -> Result<QuoteKey> {
    if !matches!(
        measure,
        Measure::ParRate | Measure::Spread | Measure::Upfront
    ) {
        return Err(Error::InvalidData(format!(
            "CDS quote key requires ParRate, Spread, or Upfront, found {measure}"
        )));
    }
    let strike = match running_coupon_decimal {
        None => None,
        Some(c) => {
            if !c.is_finite() || c < 0.0 {
                return Err(Error::InvalidData(
                    "CDS running coupon must be finite and non-negative".into(),
                ));
            }
            Some(Strike::new(StrikeKind::Absolute, c)?)
        }
    };
    Ok(QuoteKey {
        instrument: InstrumentKey::Template(Template {
            convention,
            term,
            strike,
        }),
        measure,
        side,
    })
}

/// Option payoff right on a listed option chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ListedOptionRight {
    /// Call option.
    Call,
    /// Put option.
    Put,
}

/// One listed option contract observation with bid/ask/settlement prices, implied volatility,
/// liquidity metrics, and explicit quote provenance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ListedOptionObservation {
    /// Exchange or OCC/HKEX contract identifier.
    pub security: SecurityId,
    /// Underlying equity or index identifier.
    pub underlying: IndexId,
    /// Contractual expiry date.
    pub expiry: Date,
    /// Positive option strike in index/price points.
    pub strike: f64,
    /// Call or put right.
    pub right: ListedOptionRight,
    /// Best bid price in native price units.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bid_price: Option<f64>,
    /// Best ask/offer price in native price units.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask_price: Option<f64>,
    /// Explicit mid price when published separately.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mid_price: Option<f64>,
    /// Official exchange closing/settlement price.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settlement_price: Option<f64>,
    /// Exchange- or vendor-published implied volatility (decimal), when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub implied_volatility: Option<f64>,
    /// Session traded contract volume.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<u64>,
    /// Open interest in contracts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_interest: Option<u64>,
    /// Observation UTC timestamp.
    pub observed: Timestamp,
    /// Data source identifier.
    pub source: SourceId,
    /// Quote quality/provenance status (`Live` vs `Synthetic` kept strictly separate).
    pub status: QuoteStatus,
}

impl ListedOptionObservation {
    /// Validates finite positive strike, non-negative prices, uncrossed bid/ask, and at least one
    /// price or implied-volatility observation.
    ///
    /// # Errors
    ///
    /// Returns an error if any field violates domain invariants.
    pub fn validate(&self) -> Result<()> {
        if !self.strike.is_finite() || self.strike <= 0.0 {
            return Err(Error::InvalidData(format!(
                "listed option {} strike {} must be finite and positive",
                self.security, self.strike
            )));
        }
        for (label, val) in [
            ("bid_price", self.bid_price),
            ("ask_price", self.ask_price),
            ("mid_price", self.mid_price),
            ("settlement_price", self.settlement_price),
        ] {
            if let Some(p) = val
                && (!p.is_finite() || p < 0.0)
            {
                return Err(Error::InvalidData(format!(
                    "listed option {} {label} {p} must be finite and non-negative",
                    self.security
                )));
            }
        }
        if let (Some(bid), Some(ask)) = (self.bid_price, self.ask_price)
            && bid > ask + 1e-12
        {
            return Err(Error::InvalidData(format!(
                "listed option {} has crossed bid {bid} > ask {ask}",
                self.security
            )));
        }
        if let Some(vol) = self.implied_volatility
            && (!vol.is_finite() || vol <= 0.0)
        {
            return Err(Error::InvalidData(format!(
                "listed option {} implied volatility {vol} must be finite and positive",
                self.security
            )));
        }
        if self.bid_price.is_none()
            && self.ask_price.is_none()
            && self.mid_price.is_none()
            && self.settlement_price.is_none()
            && self.implied_volatility.is_none()
        {
            return Err(Error::InvalidData(format!(
                "listed option {} carries neither a price nor an implied volatility",
                self.security
            )));
        }
        Ok(())
    }

    /// Returns explicit `mid_price`, else `(bid + ask) / 2`, else `settlement_price`.
    pub fn effective_price(&self) -> Option<f64> {
        if let Some(mid) = self.mid_price {
            return Some(mid);
        }
        if let (Some(bid), Some(ask)) = (self.bid_price, self.ask_price) {
            return Some(0.5 * (bid + ask));
        }
        self.settlement_price
    }

    /// Bid-ask spread (`ask - bid`) when both sides are present.
    pub fn bid_ask_spread(&self) -> Option<f64> {
        match (self.bid_price, self.ask_price) {
            (Some(bid), Some(ask)) => Some((ask - bid).max(0.0)),
            _ => None,
        }
    }
}

fn observation_cmp(left: &ListedOptionObservation, right: &ListedOptionObservation) -> Ordering {
    left.expiry
        .cmp(&right.expiry)
        .then_with(|| left.strike.total_cmp(&right.strike))
        .then_with(|| left.right.cmp(&right.right))
        .then_with(|| left.security.cmp(&right.security))
}

/// Versioned JSON representation of a [`ListedOptionChain`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ListedOptionChainDocument {
    /// Format version, currently `1`.
    pub schema_version: u32,
    /// Close date and session identifier.
    pub as_of: AsOf,
    /// Underlying index or equity identifier.
    pub underlying: IndexId,
    /// Optional underlying spot/index close at `as_of`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spot: Option<f64>,
    /// Reference-data version used to interpret exchange conventions.
    pub reference_data_version: String,
    /// Dataset source and verification metadata.
    pub provenance: Provenance,
    /// Contract observations sorted in canonical `(expiry, strike, right, security)` order.
    pub observations: Vec<ListedOptionObservation>,
    /// Lower-case SHA-256 content hash over the document with `hash` empty.
    pub hash: String,
}

/// Immutable, content-hashed listed-option chain snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct ListedOptionChain {
    as_of: AsOf,
    underlying: IndexId,
    spot: Option<f64>,
    reference_data_version: String,
    provenance: Provenance,
    observations: Vec<ListedOptionObservation>,
    hash: String,
}

impl ListedOptionChain {
    /// Validates, canonically sorts, and content-hashes a listed-option chain.
    ///
    /// Rejects mixed `Synthetic` and non-`Synthetic` observations in the same chain so synthetic
    /// test fixtures can never be silently blended with sourced closing quotes.
    ///
    /// # Errors
    ///
    /// Returns an error for empty observations, mismatched underlyings, duplicate contract keys,
    /// mixed synthetic/live statuses, or invalid observations.
    pub fn new(
        as_of: AsOf,
        underlying: IndexId,
        spot: Option<f64>,
        reference_data_version: impl Into<String>,
        provenance: Provenance,
        mut observations: Vec<ListedOptionObservation>,
    ) -> Result<Self> {
        let reference_data_version = reference_data_version.into();
        if reference_data_version.trim().is_empty() {
            return Err(Error::InvalidData(
                "listed-option chain reference_data_version cannot be empty".into(),
            ));
        }
        if let Some(s) = spot
            && (!s.is_finite() || s <= 0.0)
        {
            return Err(Error::InvalidData(
                "listed-option chain spot must be finite and positive".into(),
            ));
        }
        if observations.is_empty() {
            return Err(Error::InvalidData(
                "listed-option chain requires at least one observation".into(),
            ));
        }
        let mut seen_securities = BTreeSet::new();
        let mut seen_contracts = BTreeSet::new();
        let mut any_synthetic = false;
        let mut any_non_synthetic = false;
        for obs in &observations {
            obs.validate()?;
            if obs.underlying != underlying {
                return Err(Error::InvalidData(format!(
                    "observation {} underlying {} does not match chain underlying {}",
                    obs.security, obs.underlying, underlying
                )));
            }
            if !seen_securities.insert(obs.security.clone()) {
                return Err(Error::InvalidData(format!(
                    "duplicate listed-option security {}",
                    obs.security
                )));
            }
            if !seen_contracts.insert((obs.expiry, obs.strike.to_bits(), obs.right)) {
                return Err(Error::InvalidData(format!(
                    "duplicate listed-option contract ({}, {}, {:?})",
                    obs.expiry, obs.strike, obs.right
                )));
            }
            if obs.status == QuoteStatus::Synthetic {
                any_synthetic = true;
            } else {
                any_non_synthetic = true;
            }
        }
        if any_synthetic && any_non_synthetic {
            return Err(Error::InvalidData(
                "listed-option chain cannot mix Synthetic and non-Synthetic observations".into(),
            ));
        }
        observations.sort_by(observation_cmp);
        let mut doc = ListedOptionChainDocument {
            schema_version: 1,
            as_of: as_of.clone(),
            underlying: underlying.clone(),
            spot,
            reference_data_version: reference_data_version.clone(),
            provenance: provenance.clone(),
            observations: observations.clone(),
            hash: String::new(),
        };
        let hash = sha256_json(&doc)?;
        doc.hash.clone_from(&hash);
        Ok(Self {
            as_of,
            underlying,
            spot,
            reference_data_version,
            provenance,
            observations,
            hash,
        })
    }

    /// Parses and verifies a versioned [`ListedOptionChain`] from JSON text.
    ///
    /// # Errors
    ///
    /// Returns an error for malformed JSON, unsupported schema, invalid observations, or hash mismatch.
    pub fn from_json(text: &str) -> Result<Self> {
        let doc: ListedOptionChainDocument =
            serde_json::from_str(text).map_err(|err| Error::Json(err.to_string()))?;
        if doc.schema_version != 1 {
            return Err(Error::InvalidData(format!(
                "unsupported listed-option chain schema {}",
                doc.schema_version
            )));
        }
        let expected = doc.hash.clone();
        let chain = Self::new(
            doc.as_of,
            doc.underlying,
            doc.spot,
            doc.reference_data_version,
            doc.provenance,
            doc.observations,
        )?;
        if !expected.is_empty() && chain.hash != expected {
            return Err(Error::InvalidData(format!(
                "listed-option chain hash mismatch: expected {expected}, found {}",
                chain.hash
            )));
        }
        Ok(chain)
    }

    /// Encodes the chain with its deterministic SHA-256 hash.
    ///
    /// # Errors
    ///
    /// Propagates JSON encoding errors.
    pub fn to_json(&self) -> Result<String> {
        serde_json::to_string(&self.document()).map_err(|err| Error::Json(err.to_string()))
    }

    /// Returns the serializable document representation.
    pub fn document(&self) -> ListedOptionChainDocument {
        ListedOptionChainDocument {
            schema_version: 1,
            as_of: self.as_of.clone(),
            underlying: self.underlying.clone(),
            spot: self.spot,
            reference_data_version: self.reference_data_version.clone(),
            provenance: self.provenance.clone(),
            observations: self.observations.clone(),
            hash: self.hash.clone(),
        }
    }

    /// Snapshot date and close.
    pub fn as_of(&self) -> &AsOf {
        &self.as_of
    }

    /// Underlying index/equity ID.
    pub fn underlying(&self) -> &IndexId {
        &self.underlying
    }

    /// Optional underlying spot close.
    pub fn spot(&self) -> Option<f64> {
        self.spot
    }

    /// Reference-data version.
    pub fn reference_data_version(&self) -> &str {
        &self.reference_data_version
    }

    /// Chain provenance metadata.
    pub fn provenance(&self) -> &Provenance {
        &self.provenance
    }

    /// Deterministic SHA-256 content hash.
    pub fn hash(&self) -> &str {
        &self.hash
    }

    /// Whether this chain is a synthetic fixture rather than sourced market data.
    pub fn is_synthetic(&self) -> bool {
        self.observations
            .first()
            .is_some_and(|obs| obs.status == QuoteStatus::Synthetic)
    }

    /// Canonically ordered observations.
    pub fn observations(&self) -> &[ListedOptionObservation] {
        &self.observations
    }

    /// Distinct expiry dates in chronological order.
    pub fn expiries(&self) -> Vec<Date> {
        let mut dates: Vec<Date> = self.observations.iter().map(|obs| obs.expiry).collect();
        dates.dedup();
        dates
    }

    /// Observations for one `expiry`.
    pub fn slice(&self, expiry: Date) -> Vec<&ListedOptionObservation> {
        self.observations
            .iter()
            .filter(|obs| obs.expiry == expiry)
            .collect()
    }
}

/// Return/change convention used when extracting historical quote changes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReturnTransform {
    /// Arithmetic difference `q_t - q_{t-1}`.
    Absolute,
    /// Proportional change `(q_t - q_{t-1}) / q_{t-1}`.
    Relative,
    /// Logarithmic return `ln(q_t / q_{t-1})` for strictly positive observables.
    Log,
    /// Shifted logarithmic return `ln((q_t + shift) / (q_{t-1} + shift))`.
    ShiftedLog {
        /// Positive rate/price shift ensuring `q + shift > 0`.
        shift: f64,
    },
}

impl ReturnTransform {
    /// Applies the return transform from `previous` to `current`.
    ///
    /// # Errors
    ///
    /// Returns an error if denominators or log arguments are non-positive or non-finite.
    pub fn apply(self, previous: f64, current: f64) -> Result<f64> {
        if !previous.is_finite() || !current.is_finite() {
            return Err(Error::InvalidData(
                "historical quote values must be finite".into(),
            ));
        }
        match self {
            Self::Absolute => Ok(current - previous),
            Self::Relative => {
                if previous.abs() <= 1e-15 {
                    return Err(Error::InvalidData(
                        "relative return requires non-zero previous quote".into(),
                    ));
                }
                Ok((current - previous) / previous)
            }
            Self::Log => {
                if previous <= 0.0 || current <= 0.0 {
                    return Err(Error::InvalidData(
                        "log return requires strictly positive quotes".into(),
                    ));
                }
                Ok((current / previous).ln())
            }
            Self::ShiftedLog { shift } => {
                if !shift.is_finite() || previous + shift <= 0.0 || current + shift <= 0.0 {
                    return Err(Error::InvalidData(format!(
                        "shifted-log return with shift {shift} requires q + shift > 0"
                    )));
                }
                Ok(((current + shift) / (previous + shift)).ln())
            }
        }
    }
}

/// Policy when a requested [`QuoteKey`] is absent from an intermediate snapshot in a [`MarketHistory`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum MissingHistoryPolicy {
    /// Return an error naming the missing key and snapshot date.
    Strict,
    /// Carry forward the last prior observation (still errors if absent on the initial snapshot).
    ForwardFill,
}

/// Extracted `(T - 1) × K` historical quote-change panel in chronological and key order.
#[derive(Debug, Clone, PartialEq)]
pub struct QuoteChangeSeries {
    /// Observation end-dates for each row (`len == rows`).
    pub dates: Vec<Date>,
    /// Ordered quote keys (`len == cols`).
    pub keys: Vec<QuoteKey>,
    /// Row-major `(dates.len() × keys.len())` transformed changes.
    pub changes: Vec<f64>,
}

impl QuoteChangeSeries {
    /// Number of historical return intervals (`dates.len()`).
    pub fn rows(&self) -> usize {
        self.dates.len()
    }

    /// Number of quote series (`keys.len()`).
    pub fn cols(&self) -> usize {
        self.keys.len()
    }

    /// Returns row `row_index` of length `cols()`.
    ///
    /// # Errors
    ///
    /// Returns an error if `row_index >= self.rows()`.
    pub fn row(&self, row_index: usize) -> Result<&[f64]> {
        let cols = self.keys.len();
        let start = row_index.saturating_mul(cols);
        let end = start.saturating_add(cols);
        if row_index >= self.dates.len() || end > self.changes.len() {
            return Err(Error::InvalidData(format!(
                "history row {row_index} out of bounds for {} rows",
                self.dates.len()
            )));
        }
        self.changes
            .get(start..end)
            .ok_or_else(|| Error::InvalidData("missing history row slice".into()))
    }
}

/// Versioned JSON representation of a [`MarketHistory`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MarketHistoryDocument {
    /// Format version, currently `1`.
    pub schema_version: u32,
    /// History identifier.
    pub id: String,
    /// Source and verification metadata.
    pub provenance: Provenance,
    /// Strictly chronologically ordered snapshot documents.
    pub snapshots: Vec<SnapshotDocument>,
    /// Deterministic SHA-256 content hash over the document with `hash` empty.
    pub hash: String,
}

/// Immutable, chronologically ordered sequence of [`MarketSnapshot`]s with provenance.
#[derive(Debug, Clone, PartialEq)]
pub struct MarketHistory {
    id: String,
    provenance: Provenance,
    snapshots: Vec<MarketSnapshot>,
    hash: String,
}

impl MarketHistory {
    /// Constructs a validated, chronologically ordered [`MarketHistory`].
    ///
    /// # Errors
    ///
    /// Returns an error for an empty ID, empty snapshot list, duplicate `AsOf` closes, or
    /// mismatched `reference_data_version` values across snapshots.
    pub fn new(
        id: impl Into<String>,
        provenance: Provenance,
        mut snapshots: Vec<MarketSnapshot>,
    ) -> Result<Self> {
        let id = id.into();
        if id.trim().is_empty() {
            return Err(Error::InvalidData(
                "market history id cannot be empty".into(),
            ));
        }
        if snapshots.is_empty() {
            return Err(Error::InvalidData(
                "market history requires at least one snapshot".into(),
            ));
        }
        snapshots.sort_by(|left, right| left.as_of().cmp(right.as_of()));
        for pair in snapshots.windows(2) {
            if let [left, right] = pair {
                if left.as_of() == right.as_of() {
                    return Err(Error::InvalidData(format!(
                        "duplicate snapshot as_of {:?} in market history {id}",
                        left.as_of()
                    )));
                }
                if left.reference_data_version() != right.reference_data_version() {
                    return Err(Error::InvalidData(format!(
                        "inconsistent reference_data_version in market history {id}: {} vs {}",
                        left.reference_data_version(),
                        right.reference_data_version()
                    )));
                }
            }
        }
        let mut doc = MarketHistoryDocument {
            schema_version: 1,
            id: id.clone(),
            provenance: provenance.clone(),
            snapshots: snapshots.iter().map(MarketSnapshot::document).collect(),
            hash: String::new(),
        };
        let hash = sha256_json(&doc)?;
        doc.hash.clone_from(&hash);
        Ok(Self {
            id,
            provenance,
            snapshots,
            hash,
        })
    }

    /// Parses and verifies a versioned [`MarketHistory`] from JSON text.
    ///
    /// # Errors
    ///
    /// Returns an error for malformed JSON, unsupported schema, invalid snapshots, or hash mismatch.
    pub fn from_json(text: &str) -> Result<Self> {
        let doc: MarketHistoryDocument =
            serde_json::from_str(text).map_err(|err| Error::Json(err.to_string()))?;
        if doc.schema_version != 1 {
            return Err(Error::InvalidData(format!(
                "unsupported market-history schema {}",
                doc.schema_version
            )));
        }
        let expected = doc.hash.clone();
        let mut snapshots = Vec::with_capacity(doc.snapshots.len());
        for snap_doc in doc.snapshots {
            let snap_json =
                serde_json::to_string(&snap_doc).map_err(|err| Error::Json(err.to_string()))?;
            snapshots.push(MarketSnapshot::from_json(&snap_json)?);
        }
        let history = Self::new(doc.id, doc.provenance, snapshots)?;
        if !expected.is_empty() && history.hash != expected {
            return Err(Error::InvalidData(format!(
                "market-history hash mismatch: expected {expected}, found {}",
                history.hash
            )));
        }
        Ok(history)
    }

    /// Encodes the history with its deterministic SHA-256 content hash.
    ///
    /// # Errors
    ///
    /// Propagates JSON encoding errors.
    pub fn to_json(&self) -> Result<String> {
        let doc = MarketHistoryDocument {
            schema_version: 1,
            id: self.id.clone(),
            provenance: self.provenance.clone(),
            snapshots: self
                .snapshots
                .iter()
                .map(MarketSnapshot::document)
                .collect(),
            hash: self.hash.clone(),
        };
        serde_json::to_string(&doc).map_err(|err| Error::Json(err.to_string()))
    }

    /// History identifier.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Provenance metadata.
    pub fn provenance(&self) -> &Provenance {
        &self.provenance
    }

    /// Chronologically ordered snapshots.
    pub fn snapshots(&self) -> &[MarketSnapshot] {
        &self.snapshots
    }

    /// Number of snapshots.
    pub fn len(&self) -> usize {
        self.snapshots.len()
    }

    /// Always `false` for a constructed [`MarketHistory`].
    pub fn is_empty(&self) -> bool {
        self.snapshots.is_empty()
    }

    /// Deterministic SHA-256 content hash.
    pub fn hash(&self) -> &str {
        &self.hash
    }

    /// Slices snapshots with `start <= snapshot.as_of().date <= end`.
    ///
    /// # Errors
    ///
    /// Returns an error if `start > end` or no snapshots fall in the window.
    pub fn window(&self, start: Date, end: Date) -> Result<Self> {
        if start > end {
            return Err(Error::InvalidData(
                "history window start cannot follow end".into(),
            ));
        }
        let filtered: Vec<MarketSnapshot> = self
            .snapshots
            .iter()
            .filter(|s| start <= s.as_of().date && s.as_of().date <= end)
            .cloned()
            .collect();
        Self::new(self.id.clone(), self.provenance.clone(), filtered)
    }

    /// Point-in-time view retaining only quotes observed at or before `cutoff` and fixings
    /// published at or before `cutoff`, dropping snapshots that have not yet occurred by
    /// `cutoff.date()`.
    ///
    /// # Errors
    ///
    /// Returns an error if no snapshots remain at or before `cutoff`.
    pub fn as_known_at(&self, cutoff: &Timestamp) -> Result<Self> {
        let cutoff_date = cutoff.date()?;
        let mut filtered = Vec::new();
        for snap in &self.snapshots {
            if snap.as_of().date > cutoff_date {
                continue;
            }
            let mut builder = crate::SnapshotBuilder::new(snap.as_of().clone());
            let mut kept_any = false;
            for (key, quote) in snap.quotes() {
                if &quote.observed <= cutoff {
                    builder = builder.with_canonical_quote(key.clone(), quote.clone())?;
                    kept_any = true;
                }
            }
            let fixings = snap.fixings().as_known_at(cutoff);
            for (index, date, fixing) in fixings.publications() {
                builder = builder.with_fixing(index, date, fixing)?;
            }
            if kept_any {
                filtered.push(builder.build(snap.reference_data_version())?);
            }
        }
        Self::new(self.id.clone(), self.provenance.clone(), filtered)
    }

    /// Extracts a `(T - 1) × K` matrix of historical quote changes across consecutive snapshots.
    ///
    /// Keys absent from `transforms` default to [`ReturnTransform::Absolute`].
    ///
    /// # Errors
    ///
    /// Returns an error if fewer than two snapshots are present, `keys` is empty, a required
    /// quote is missing under `missing_policy`, or a return transform fails domain checks.
    pub fn extract_changes(
        &self,
        keys: &[QuoteKey],
        transforms: &BTreeMap<QuoteKey, ReturnTransform>,
        missing_policy: MissingHistoryPolicy,
    ) -> Result<QuoteChangeSeries> {
        if self.snapshots.len() < 2 {
            return Err(Error::InvalidData(
                "extracting quote changes requires at least two snapshots".into(),
            ));
        }
        if keys.is_empty() {
            return Err(Error::InvalidData(
                "extracting quote changes requires at least one quote key".into(),
            ));
        }
        let cols = keys.len();
        let mut levels = vec![0.0_f64; self.snapshots.len() * cols];
        for (col, key) in keys.iter().enumerate() {
            let mut last_val: Option<f64> = None;
            for (row, snap) in self.snapshots.iter().enumerate() {
                let resolved = match snap.quote(key) {
                    Some(Quote { value, .. }) => {
                        last_val = Some(*value);
                        *value
                    }
                    None => match (missing_policy, last_val) {
                        (MissingHistoryPolicy::ForwardFill, Some(prev)) => prev,
                        _ => {
                            return Err(Error::MissingData(format!(
                                "quote {key} on {}",
                                snap.as_of().date
                            )));
                        }
                    },
                };
                if let Some(slot) = levels.get_mut(row * cols + col) {
                    *slot = resolved;
                }
            }
        }
        let rows = self.snapshots.len() - 1;
        let mut dates = Vec::with_capacity(rows);
        let mut changes = Vec::with_capacity(rows * cols);
        for row in 1..self.snapshots.len() {
            let snap = self
                .snapshots
                .get(row)
                .ok_or_else(|| Error::InvalidData("missing snapshot".into()))?;
            dates.push(snap.as_of().date);
            for (col, key) in keys.iter().enumerate() {
                let prev = levels
                    .get((row - 1) * cols + col)
                    .copied()
                    .ok_or_else(|| Error::InvalidData("missing previous level".into()))?;
                let curr = levels
                    .get(row * cols + col)
                    .copied()
                    .ok_or_else(|| Error::InvalidData("missing current level".into()))?;
                let transform = transforms
                    .get(key)
                    .copied()
                    .unwrap_or(ReturnTransform::Absolute);
                changes.push(transform.apply(prev, curr)?);
            }
        }
        Ok(QuoteChangeSeries {
            dates,
            keys: keys.to_vec(),
            changes,
        })
    }
}

/// Shock semantics inside a [`PointInTimeScenario`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ScenarioShockKind {
    /// Add `magnitude` to the base canonical quote (`q + magnitude`).
    Absolute,
    /// Multiply the base canonical quote by `1 + magnitude` (`q * (1 + magnitude)`).
    Relative,
    /// Replace the quote value directly with `magnitude`.
    Override,
}

/// One quote shock in a [`PointInTimeScenario`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ScenarioShockEntry {
    /// Target quote key.
    pub key: QuoteKey,
    /// Shock rule.
    pub kind: ScenarioShockKind,
    /// Finite shock magnitude in canonical units (or decimal fraction for `Relative`).
    pub magnitude: f64,
}

/// Named historical or hypothetical stress scenario stamped with publication time and provenance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PointInTimeScenario {
    /// Unique scenario identifier within its dataset.
    pub id: String,
    /// Human-readable description of the historical episode or hypothetical stress.
    pub description: String,
    /// Optional historical episode close from which the shocks were calibrated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub historical_as_of: Option<AsOf>,
    /// Publication / governance approval timestamp used for point-in-time filtering.
    pub published: Timestamp,
    /// Source and review metadata.
    pub provenance: Provenance,
    /// Ordered quote shocks.
    pub shocks: Vec<ScenarioShockEntry>,
}

impl PointInTimeScenario {
    /// Validates scenario identity and shock entries.
    ///
    /// # Errors
    ///
    /// Returns an error for empty IDs, empty shocks, duplicate target keys, or non-finite magnitudes.
    pub fn validate(&self) -> Result<()> {
        if self.id.trim().is_empty() {
            return Err(Error::InvalidData("scenario id cannot be empty".into()));
        }
        if self.shocks.is_empty() {
            return Err(Error::InvalidData(format!(
                "scenario {} must contain at least one shock",
                self.id
            )));
        }
        let mut seen = BTreeSet::new();
        for shock in &self.shocks {
            if !shock.magnitude.is_finite() {
                return Err(Error::InvalidData(format!(
                    "scenario {} shock for {} is non-finite",
                    self.id, shock.key
                )));
            }
            if !seen.insert(shock.key.clone()) {
                return Err(Error::InvalidData(format!(
                    "duplicate shock key {} in scenario {}",
                    shock.key, self.id
                )));
            }
        }
        Ok(())
    }
}

/// Versioned JSON representation of a [`ScenarioDataset`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ScenarioDatasetDocument {
    /// Format version, currently `1`.
    pub schema_version: u32,
    /// Dataset identifier.
    pub id: String,
    /// Dataset-level provenance metadata.
    pub provenance: Provenance,
    /// Scenarios sorted by ID.
    pub scenarios: Vec<PointInTimeScenario>,
    /// Deterministic SHA-256 content hash over the document with `hash` empty.
    pub hash: String,
}

/// Immutable, content-hashed collection of point-in-time stress scenarios.
#[derive(Debug, Clone, PartialEq)]
pub struct ScenarioDataset {
    id: String,
    provenance: Provenance,
    scenarios: BTreeMap<String, PointInTimeScenario>,
    hash: String,
}

impl ScenarioDataset {
    /// Creates and hashes a validated [`ScenarioDataset`].
    ///
    /// # Errors
    ///
    /// Returns an error for empty dataset ID, duplicate scenario IDs, or invalid scenario shocks.
    pub fn new(
        id: impl Into<String>,
        provenance: Provenance,
        scenarios: Vec<PointInTimeScenario>,
    ) -> Result<Self> {
        let id = id.into();
        if id.trim().is_empty() {
            return Err(Error::InvalidData(
                "scenario dataset id cannot be empty".into(),
            ));
        }
        let mut map = BTreeMap::new();
        for mut scenario in scenarios {
            scenario.validate()?;
            scenario.shocks.sort_by(|a, b| a.key.cmp(&b.key));
            if map.insert(scenario.id.clone(), scenario.clone()).is_some() {
                return Err(Error::InvalidData(format!(
                    "duplicate scenario id {} in dataset {id}",
                    scenario.id
                )));
            }
        }
        let mut doc = ScenarioDatasetDocument {
            schema_version: 1,
            id: id.clone(),
            provenance: provenance.clone(),
            scenarios: map.values().cloned().collect(),
            hash: String::new(),
        };
        let hash = sha256_json(&doc)?;
        doc.hash.clone_from(&hash);
        Ok(Self {
            id,
            provenance,
            scenarios: map,
            hash,
        })
    }

    /// Parses and verifies a versioned [`ScenarioDataset`] from JSON text.
    ///
    /// # Errors
    ///
    /// Returns an error for malformed JSON, unsupported schema, invalid scenarios, or hash mismatch.
    pub fn from_json(text: &str) -> Result<Self> {
        let doc: ScenarioDatasetDocument =
            serde_json::from_str(text).map_err(|err| Error::Json(err.to_string()))?;
        if doc.schema_version != 1 {
            return Err(Error::InvalidData(format!(
                "unsupported scenario-dataset schema {}",
                doc.schema_version
            )));
        }
        let expected = doc.hash.clone();
        let dataset = Self::new(doc.id, doc.provenance, doc.scenarios)?;
        if !expected.is_empty() && dataset.hash != expected {
            return Err(Error::InvalidData(format!(
                "scenario-dataset hash mismatch: expected {expected}, found {}",
                dataset.hash
            )));
        }
        Ok(dataset)
    }

    /// Encodes the scenario dataset to versioned JSON text.
    ///
    /// # Errors
    ///
    /// Propagates JSON encoding errors.
    pub fn to_json(&self) -> Result<String> {
        let doc = ScenarioDatasetDocument {
            schema_version: 1,
            id: self.id.clone(),
            provenance: self.provenance.clone(),
            scenarios: self.scenarios.values().cloned().collect(),
            hash: self.hash.clone(),
        };
        serde_json::to_string(&doc).map_err(|err| Error::Json(err.to_string()))
    }

    /// Dataset ID.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Dataset provenance.
    pub fn provenance(&self) -> &Provenance {
        &self.provenance
    }

    /// Content SHA-256 hash.
    pub fn hash(&self) -> &str {
        &self.hash
    }

    /// Looks up a scenario by ID.
    ///
    /// # Errors
    ///
    /// Returns an error if `scenario_id` is absent.
    pub fn scenario(&self, scenario_id: &str) -> Result<&PointInTimeScenario> {
        self.scenarios
            .get(scenario_id)
            .ok_or_else(|| Error::MissingData(format!("scenario {scenario_id}")))
    }

    /// Iterates over scenarios in deterministic ID order.
    pub fn scenarios(&self) -> impl Iterator<Item = &PointInTimeScenario> {
        self.scenarios.values()
    }

    /// Returns a point-in-time dataset containing only scenarios published at or before `cutoff`.
    ///
    /// # Errors
    ///
    /// Propagates dataset hashing errors.
    pub fn as_known_at(&self, cutoff: &Timestamp) -> Result<Self> {
        let kept: Vec<PointInTimeScenario> = self
            .scenarios
            .values()
            .filter(|scenario| &scenario.published <= cutoff)
            .cloned()
            .collect();
        Self::new(self.id.clone(), self.provenance.clone(), kept)
    }

    /// Applies `scenario_id` to `snapshot`, returning a new content-hashed [`MarketSnapshot`].
    ///
    /// `Absolute` and `Relative` shocks require the target quote to exist in `snapshot`.
    ///
    /// # Errors
    ///
    /// Returns an error if `scenario_id` is unknown, a shocked quote is missing, or the shocked
    /// value is non-finite.
    pub fn apply_to_snapshot(
        &self,
        scenario_id: &str,
        snapshot: &MarketSnapshot,
        author: SourceId,
    ) -> Result<MarketSnapshot> {
        let scenario = self.scenario(scenario_id)?;
        let mut overrides = Vec::with_capacity(scenario.shocks.len());
        for shock in &scenario.shocks {
            let new_value = match shock.kind {
                ScenarioShockKind::Override => shock.magnitude,
                ScenarioShockKind::Absolute => {
                    let base = snapshot.quote(&shock.key).ok_or_else(|| {
                        Error::MissingData(format!(
                            "base quote {} required by scenario {}",
                            shock.key, scenario.id
                        ))
                    })?;
                    base.value + shock.magnitude
                }
                ScenarioShockKind::Relative => {
                    let base = snapshot.quote(&shock.key).ok_or_else(|| {
                        Error::MissingData(format!(
                            "base quote {} required by scenario {}",
                            shock.key, scenario.id
                        ))
                    })?;
                    base.value * (1.0 + shock.magnitude)
                }
            };
            overrides.push(QuoteOverride {
                key: shock.key.clone(),
                value: new_value,
                observed: scenario.published.clone(),
                author: author.clone(),
            });
        }
        snapshot.with_overrides(&overrides)
    }
}

fn sha256_json<S: Serialize>(value: &S) -> Result<String> {
    let payload = serde_json::to_vec(value).map_err(|err| Error::Json(err.to_string()))?;
    let mut hasher = Sha256::new();
    hasher.update(&payload);
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    Ok(hex)
}
