//! Practitioner market-data and fixing container (`Quotes`) with compact shorthand parsing.

use tenorquant_core::{Currency, Date, Tenor};
use tenorquant_data::{
    AsOf, Fixing, IndexId, InputUnit, InstrumentKey, MarketSnapshot, Measure, Quote, QuoteKey,
    QuoteOverride, QuoteStatus, ReferenceData, Side, SnapshotBuilder, SnapshotDiff, SourceId,
    Strike, StrikeKind, Template, Term, Timestamp, cds_quote_key, fx_smile_key, parse_snapshot_csv,
};

use crate::conventions::{credit_convention_id, parse_credit_curve_key, parse_currency_pair};
use crate::{Error, Result, ValidationReport};

const DEFAULT_CLOSE: &str = "EOD";
const DEFAULT_SOURCE: &str = "USER";
const DEFAULT_REF_VERSION: &str = "2026.11.28";

/// Immutable practitioner market-data and historical fixing container.
///
/// `Quotes` provides compact shorthand ergonomics (`"USD.SOFR.OIS:5Y"`, `"FX.SPOT:EURUSD"`,
/// `"GBPUSD.XCS:2Y"`, `"CDS.ACME.SNRFOR.USD.XR14:5Y"`) while wrapping an audit-grade
/// [`MarketSnapshot`] losslessly so SHA-256 content hashes, fixing vintages, overrides, and diffs
/// are preserved identically across Tier 1 and Tier 2 workflows.
#[derive(Debug, Clone, PartialEq)]
pub struct Quotes {
    snapshot: MarketSnapshot,
}

impl Quotes {
    /// Starts a builder for a close on `as_of`.
    pub fn builder(as_of: Date) -> QuotesBuilder {
        QuotesBuilder::new(as_of)
    }

    /// Constructs `Quotes` from compact `(shorthand, canonical_value)` pairs on `as_of`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] listing every malformed shorthand, non-finite value, or
    /// duplicate quote key with its `quotes[i]` index.
    pub fn from_pairs<I, K>(as_of: Date, pairs: I) -> Result<Self>
    where
        I: IntoIterator<Item = (K, f64)>,
        K: AsRef<str>,
    {
        Self::builder(as_of).quotes(pairs).build()
    }

    /// Parses compact CSV rows (`instrument,value[,unit,side]`) into `Quotes`.
    ///
    /// Accepts an optional header row (`instrument,value...`). Supported units are `decimal`
    /// (default for rates/spreads), `percent` / `%`, `bp` / `bps`, and `price`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] accumulating all row-level parsing and domain errors.
    pub fn from_csv_shorthand(as_of: Date, csv_text: &str) -> Result<Self> {
        let mut reader = csv::ReaderBuilder::new()
            .flexible(true)
            .trim(csv::Trim::All)
            .has_headers(false)
            .from_reader(csv_text.as_bytes());
        let mut builder = Self::builder(as_of);
        let mut validation = ValidationReport::new();
        let mut row_idx = 0_usize;

        for record_res in reader.records() {
            let record = match record_res {
                Ok(rec) => rec,
                Err(error) => {
                    validation.push(format!("rows[{row_idx}]"), error.to_string());
                    row_idx += 1;
                    continue;
                }
            };
            if record.is_empty() || record.iter().all(|field| field.is_empty()) {
                continue;
            }
            if row_idx == 0
                && record
                    .get(0)
                    .is_some_and(|first| first.eq_ignore_ascii_case("instrument"))
            {
                row_idx += 1;
                continue;
            }
            let inst_raw = record.get(0).unwrap_or("");
            let val_raw = record.get(1).unwrap_or("");
            let unit_raw = record.get(2).unwrap_or("");
            let side_raw = record.get(3).unwrap_or("");

            if inst_raw.is_empty() {
                validation.push(
                    format!("rows[{row_idx}].instrument"),
                    "instrument shorthand cannot be empty",
                );
            }
            let parsed_val = match val_raw.parse::<f64>() {
                Ok(val) if val.is_finite() => Some(val),
                _ => {
                    validation.push(
                        format!("rows[{row_idx}].value"),
                        format!("expected finite numeric quote value, found {val_raw:?}"),
                    );
                    None
                }
            };
            if let Some(rest) = inst_raw.strip_prefix("FIXING:") {
                let parts: Vec<&str> = rest.split(':').collect();
                match parts.as_slice() {
                    [idx_raw, date_raw] if !idx_raw.is_empty() => match date_raw.parse::<Date>() {
                        Ok(fix_date) => {
                            if let Some(value) = parsed_val {
                                let ts_str = if unit_raw.is_empty() {
                                    format!("{fix_date}T17:00:00Z")
                                } else {
                                    unit_raw.to_owned()
                                };
                                match Timestamp::new(&ts_str) {
                                    Ok(published) => {
                                        builder = builder.fixing_entry(
                                            *idx_raw,
                                            fix_date,
                                            Fixing {
                                                value,
                                                published,
                                                revised: false,
                                                sequence: None,
                                            },
                                        );
                                    }
                                    Err(err) => validation
                                        .push(format!("rows[{row_idx}].unit"), err.to_string()),
                                }
                            }
                        }
                        Err(err) => {
                            validation.push(format!("rows[{row_idx}].instrument"), err.to_string())
                        }
                    },
                    _ => validation.push(
                        format!("rows[{row_idx}].instrument"),
                        format!("expected FIXING:<INDEX>:<YYYY-MM-DD>, found {inst_raw:?}"),
                    ),
                }
                row_idx += 1;
                continue;
            }
            let parsed_unit = if unit_raw.is_empty() {
                Ok(None)
            } else {
                parse_input_unit(unit_raw).map(Some)
            };
            if let Err(msg) = &parsed_unit {
                validation.push(format!("rows[{row_idx}].unit"), msg.clone());
            }
            let shorthand_with_side = if side_raw.is_empty() {
                inst_raw.to_owned()
            } else {
                append_side_to_shorthand(inst_raw, side_raw)
            };
            if let (Some(value), Ok(opt_unit)) = (parsed_val, parsed_unit)
                && !inst_raw.is_empty()
            {
                builder = builder.push_raw_quote(
                    format!("rows[{row_idx}]"),
                    shorthand_with_side,
                    value,
                    opt_unit,
                );
            }
            row_idx += 1;
        }
        if !validation.is_empty() {
            let mut combined = validation;
            if let Err(Error::Validation(more)) = builder.build() {
                combined.extend(more);
            }
            return Err(Error::Validation(combined));
        }
        builder.build()
    }

    /// Wraps an existing validated [`MarketSnapshot`].
    pub fn from_snapshot(snapshot: MarketSnapshot) -> Self {
        Self { snapshot }
    }

    /// Deserializes and hash-verifies a versioned [`MarketSnapshot`] JSON document.
    ///
    /// # Errors
    ///
    /// Propagates JSON, schema-version, or content-hash errors.
    pub fn from_snapshot_json(json: &str) -> Result<Self> {
        Ok(Self {
            snapshot: MarketSnapshot::from_json(json)?,
        })
    }

    /// Parses canonical [`MarketSnapshot`] CSV text with ticker `mapping_text` for `as_of`.
    ///
    /// # Errors
    ///
    /// Propagates CSV and snapshot validation errors.
    pub fn from_snapshot_csv(
        as_of: AsOf,
        reference_data_version: &str,
        csv_text: &str,
        mapping_text: &str,
    ) -> Result<Self> {
        Ok(Self {
            snapshot: parse_snapshot_csv(csv_text, mapping_text, as_of, reference_data_version)?,
        })
    }

    /// Serializes the underlying [`MarketSnapshot`] to deterministic content-hashed JSON.
    ///
    /// # Errors
    ///
    /// Propagates JSON serialization errors.
    pub fn to_snapshot_json(&self) -> Result<String> {
        Ok(self.snapshot.to_json()?)
    }

    /// Borrows the underlying [`MarketSnapshot`].
    pub fn snapshot(&self) -> &MarketSnapshot {
        &self.snapshot
    }

    /// Consumes `self` and returns the underlying [`MarketSnapshot`].
    pub fn into_snapshot(self) -> MarketSnapshot {
        self.snapshot
    }

    /// Returns the snapshot valuation/close date.
    pub fn as_of_date(&self) -> Date {
        self.snapshot.as_of().date
    }

    /// Returns the SHA-256 content hash of the underlying snapshot.
    pub fn hash(&self) -> &str {
        self.snapshot.hash()
    }

    /// Number of canonical quotes stored.
    pub fn len(&self) -> usize {
        self.snapshot.quotes().count()
    }

    /// Whether no canonical quotes are stored.
    pub fn is_empty(&self) -> bool {
        self.snapshot.quotes().next().is_none()
    }

    /// Looks up a canonical quote value using compact shorthand syntax.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] when `shorthand` is malformed.
    pub fn get(&self, shorthand: &str) -> Result<Option<f64>> {
        let key = parse_shorthand_key(shorthand).map_err(|msg| {
            let mut report = ValidationReport::new();
            report.push("shorthand", msg);
            Error::Validation(report)
        })?;
        Ok(self.snapshot.quote(&key).map(|quote| quote.value))
    }

    /// Applies manual author-attributed quote overrides and updates the content hash.
    ///
    /// # Errors
    ///
    /// Propagates override validation errors.
    pub fn with_overrides(&self, overrides: &[QuoteOverride]) -> Result<Self> {
        Ok(Self {
            snapshot: self.snapshot.with_overrides(overrides)?,
        })
    }

    /// Computes canonical quote differences from `self` to `other`.
    pub fn diff(&self, other: &Self) -> SnapshotDiff {
        self.snapshot.diff(&other.snapshot)
    }
}

struct PendingQuote {
    path: String,
    shorthand: String,
    value: f64,
    unit: Option<InputUnit>,
}

struct PendingFixing {
    path: String,
    index: String,
    date: Date,
    value: f64,
    explicit: Option<Fixing>,
}

/// Fluent builder for [`Quotes`] collecting multi-issue validation reports.
pub struct QuotesBuilder {
    as_of: Date,
    close: String,
    source: String,
    observed: Option<String>,
    reference_data_version: String,
    quotes: Vec<PendingQuote>,
    fixings: Vec<PendingFixing>,
}

impl QuotesBuilder {
    fn new(as_of: Date) -> Self {
        Self {
            as_of,
            close: DEFAULT_CLOSE.to_owned(),
            source: DEFAULT_SOURCE.to_owned(),
            observed: None,
            reference_data_version: DEFAULT_REF_VERSION.to_owned(),
            quotes: Vec::new(),
            fixings: Vec::new(),
        }
    }

    /// Sets the named market close (defaults to `"EOD"`).
    pub fn close(mut self, close: impl Into<String>) -> Self {
        self.close = close.into();
        self
    }

    /// Sets the default quote source identifier (defaults to `"USER"`).
    pub fn source(mut self, source: impl Into<String>) -> Self {
        self.source = source.into();
        self
    }

    /// Sets the UTC observation timestamp (`YYYY-MM-DDTHH:MM:SSZ`); defaults to `<as_of>T17:00:00Z`.
    pub fn observed(mut self, timestamp: impl Into<String>) -> Self {
        self.observed = Some(timestamp.into());
        self
    }

    /// Aligns the snapshot's reference-data version with `reference`.
    pub fn conventions(mut self, reference: &ReferenceData) -> Self {
        self.reference_data_version = reference.version().to_owned();
        self
    }

    /// Adds one canonical quote in decimal/price units using shorthand syntax (or `"FIXING:<INDEX>:<YYYY-MM-DD>"`).
    pub fn quote(mut self, shorthand: impl Into<String>, value: f64) -> Self {
        let s = shorthand.into();
        if let Some(rest) = s.trim().strip_prefix("FIXING:") {
            let parts: Vec<&str> = rest.split(':').collect();
            if let [idx_raw, date_raw] = parts.as_slice()
                && !idx_raw.is_empty()
                && let Ok(fix_date) = date_raw.parse::<Date>()
            {
                return self.fixing(*idx_raw, fix_date, value);
            }
        }
        let index = self.quotes.len();
        self.quotes.push(PendingQuote {
            path: format!("quotes[{index}]"),
            shorthand: s,
            value,
            unit: None,
        });
        self
    }

    /// Adds one quote with an explicit input unit (`Percent`, `BasisPoints`, `Decimal`, or `Price`).
    pub fn quote_with_unit(
        mut self,
        shorthand: impl Into<String>,
        value: f64,
        unit: InputUnit,
    ) -> Self {
        let index = self.quotes.len();
        self.quotes.push(PendingQuote {
            path: format!("quotes[{index}]"),
            shorthand: shorthand.into(),
            value,
            unit: Some(unit),
        });
        self
    }

    /// Adds an ordered iterable of `(shorthand, canonical_value)` quotes.
    pub fn quotes<I, K>(mut self, entries: I) -> Self
    where
        I: IntoIterator<Item = (K, f64)>,
        K: AsRef<str>,
    {
        for (key, value) in entries {
            self = self.quote(key.as_ref(), value);
        }
        self
    }

    /// Adds a historical index fixing published at the snapshot observation timestamp.
    pub fn fixing(mut self, index: impl Into<String>, date: Date, value: f64) -> Self {
        let pos = self.fixings.len();
        self.fixings.push(PendingFixing {
            path: format!("fixings[{pos}]"),
            index: index.into(),
            date,
            value,
            explicit: None,
        });
        self
    }

    /// Adds a historical index fixing with explicit publication provenance/revision metadata.
    pub fn fixing_entry(mut self, index: impl Into<String>, date: Date, fixing: Fixing) -> Self {
        let pos = self.fixings.len();
        let value = fixing.value;
        self.fixings.push(PendingFixing {
            path: format!("fixings[{pos}]"),
            index: index.into(),
            date,
            value,
            explicit: Some(fixing),
        });
        self
    }

    fn push_raw_quote(
        mut self,
        path: String,
        shorthand: String,
        value: f64,
        unit: Option<InputUnit>,
    ) -> Self {
        self.quotes.push(PendingQuote {
            path,
            shorthand,
            value,
            unit,
        });
        self
    }

    /// Validates all inputs and constructs an immutable [`Quotes`] container.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] if any close, source, timestamp, quote, or fixing is invalid.
    pub fn build(self) -> Result<Quotes> {
        let mut report = ValidationReport::new();

        let close = match self.close.parse() {
            Ok(val) => Some(val),
            Err(error) => {
                report.push("close", format!("{error}"));
                None
            }
        };
        let source = match SourceId::new(&self.source) {
            Ok(val) => Some(val),
            Err(error) => {
                report.push("source", format!("{error}"));
                None
            }
        };
        let default_ts = format!("{}T17:00:00Z", self.as_of);
        let ts_raw = self.observed.as_deref().unwrap_or(&default_ts);
        let observed = match Timestamp::new(ts_raw) {
            Ok(val) => Some(val),
            Err(error) => {
                report.push("observed", error.to_string());
                None
            }
        };
        if self.reference_data_version.trim().is_empty() {
            report.push(
                "reference_data_version",
                "reference-data version cannot be blank",
            );
        }

        let mut parsed_quotes: Vec<(String, QuoteKey, f64, InputUnit)> = Vec::new();
        for item in &self.quotes {
            let key_res = parse_shorthand_key(&item.shorthand);
            if let Err(msg) = &key_res {
                report.push(format!("{}.instrument", item.path), msg.clone());
            }
            if !item.value.is_finite() {
                report.push(
                    format!("{}.value", item.path),
                    format!("quote value {} must be finite", item.value),
                );
            }
            if let Ok(key) = key_res
                && item.value.is_finite()
            {
                let unit = item.unit.unwrap_or_else(|| default_input_unit(key.measure));
                parsed_quotes.push((item.path.clone(), key, item.value, unit));
            }
        }

        let mut parsed_fixings: Vec<(String, IndexId, Date, Option<Fixing>, f64)> = Vec::new();
        for item in &self.fixings {
            let idx_res: std::result::Result<IndexId, _> = item.index.parse();
            if let Err(error) = &idx_res {
                report.push(format!("{}.index", item.path), error.to_string());
            }
            if !item.value.is_finite() {
                report.push(
                    format!("{}.value", item.path),
                    format!("fixing value {} must be finite", item.value),
                );
            }
            if let Ok(idx) = idx_res
                && item.value.is_finite()
            {
                parsed_fixings.push((
                    item.path.clone(),
                    idx,
                    item.date,
                    item.explicit.clone(),
                    item.value,
                ));
            }
        }

        if !report.is_empty() {
            return Err(Error::Validation(report));
        }

        let (Some(close), Some(source), Some(observed)) = (close, source, observed) else {
            return Err(Error::Validation(report));
        };

        let mut snap = SnapshotBuilder::new(AsOf {
            date: self.as_of,
            close,
        });
        for (path, key, value, unit) in parsed_quotes {
            match snap.with_quote(
                key,
                value,
                unit,
                observed.clone(),
                source.clone(),
                QuoteStatus::Live,
            ) {
                Ok(updated) => snap = updated,
                Err(error) => {
                    report.push(path, error.to_string());
                    return Err(Error::Validation(report));
                }
            }
        }
        for (path, idx, date, explicit, value) in parsed_fixings {
            let fixing = explicit.unwrap_or_else(|| Fixing {
                value,
                published: observed.clone(),
                revised: false,
                sequence: None,
            });
            match snap.with_fixing(idx, date, fixing) {
                Ok(updated) => snap = updated,
                Err(error) => {
                    report.push(path, error.to_string());
                    return Err(Error::Validation(report));
                }
            }
        }
        let built = snap.build(self.reference_data_version)?;
        Ok(Quotes { snapshot: built })
    }
}

/// Resolves a compact shorthand identifier into a canonical [`QuoteKey`].
///
/// Supported forms:
/// - `"FX.SPOT:EURUSD"` or `"FX.SPOT:EUR/USD"`
/// - `"FX.FWD:EURUSD:3M"` or `"FX.PTS:EURUSD:3M"`
/// - `"GBPUSD.XCS:2Y"` or `"XCS:GBPUSD:2Y"`
/// - `"CDS.ACME.SNRFOR.USD.XR14:5Y"` or `"CDS:ACME.SNRFOR.USD.XR14:5Y"`
/// - `"SWAPTION:USD.SOFR.OIS:1Yx5Y"` or `"SWAPTION:USD.SOFR.OIS:1Yx5Y:+50bp[:normal_vol]"`
/// - `"CAP:USD.SOFR.OIS:2Y:0.04[:normal_vol]"`
/// - `"<CONVENTION>:<TERM>[:<MEASURE>[:<SIDE>]]"` (such as `"USD.SOFR.OIS:5Y"`, `"CME.SR3:1Y"`)
pub fn parse_shorthand_key(shorthand: &str) -> std::result::Result<QuoteKey, String> {
    let trimmed = shorthand.trim();
    if trimmed.is_empty() {
        return Err("quote shorthand cannot be empty".into());
    }
    let parts: Vec<&str> = trimmed.split(':').collect();
    match parts.as_slice() {
        ["SWAPTION", conv_raw, term_raw] => {
            let term = parse_expiry_tenor_term(term_raw)?;
            build_template_key_with_strike(conv_raw, term, None, Measure::NormalVol, Side::Mid)
        }
        ["SWAPTION", conv_raw, term_raw, fourth_raw] => {
            let term = parse_expiry_tenor_term(term_raw)?;
            if let Ok(measure) = parse_measure(fourth_raw) {
                build_template_key_with_strike(conv_raw, term, None, measure, Side::Mid)
            } else {
                let strike = parse_option_strike_token(fourth_raw)?;
                build_template_key_with_strike(
                    conv_raw,
                    term,
                    strike,
                    Measure::NormalVol,
                    Side::Mid,
                )
            }
        }
        ["SWAPTION", conv_raw, term_raw, strike_raw, measure_raw] => {
            let term = parse_expiry_tenor_term(term_raw)?;
            let strike = parse_option_strike_token(strike_raw)?;
            let measure = parse_measure(measure_raw)?;
            build_template_key_with_strike(conv_raw, term, strike, measure, Side::Mid)
        }
        ["CAP" | "FLOOR" | "CAPFLOOR", conv_raw, term_raw, strike_raw] => {
            let term: Term = term_raw
                .parse()
                .map_err(|e: tenorquant_data::Error| e.to_string())?;
            let strike = parse_option_strike_token(strike_raw)?.ok_or_else(|| {
                "CAP/FLOOR quote shorthand requires an explicit numeric strike".to_owned()
            })?;
            build_template_key_with_strike(
                conv_raw,
                term,
                Some(strike),
                Measure::NormalVol,
                Side::Mid,
            )
        }
        [
            "CAP" | "FLOOR" | "CAPFLOOR",
            conv_raw,
            term_raw,
            strike_raw,
            measure_raw,
        ] => {
            let term: Term = term_raw
                .parse()
                .map_err(|e: tenorquant_data::Error| e.to_string())?;
            let strike = parse_option_strike_token(strike_raw)?.ok_or_else(|| {
                "CAP/FLOOR quote shorthand requires an explicit numeric strike".to_owned()
            })?;
            let measure = parse_measure(measure_raw)?;
            build_template_key_with_strike(conv_raw, term, Some(strike), measure, Side::Mid)
        }
        ["FX.SPOT", pair_raw] => {
            let pair = parse_currency_pair(pair_raw)?;
            build_template_key(
                &format!("FX.SPOT.{}", pair.code()),
                Term::Tenor(Tenor::Days(0)),
                Measure::FxRate,
                Side::Mid,
            )
        }
        ["FX.SPOT", pair_raw, side_raw] => {
            let pair = parse_currency_pair(pair_raw)?;
            let side = parse_side(side_raw)?;
            build_template_key(
                &format!("FX.SPOT.{}", pair.code()),
                Term::Tenor(Tenor::Days(0)),
                Measure::FxRate,
                side,
            )
        }
        ["FX.FWD", pair_raw, term_raw] => {
            let pair = parse_currency_pair(pair_raw)?;
            let term: Term = term_raw
                .parse()
                .map_err(|e: tenorquant_data::Error| e.to_string())?;
            build_template_key(
                &format!("FX.FWD.{}", pair.code()),
                term,
                Measure::FxRate,
                Side::Mid,
            )
        }
        ["FX.PTS", pair_raw, term_raw] => {
            let pair = parse_currency_pair(pair_raw)?;
            let term: Term = term_raw
                .parse()
                .map_err(|e: tenorquant_data::Error| e.to_string())?;
            build_template_key(
                &format!("FX.FWD.{}", pair.code()),
                term,
                Measure::FxPoints,
                Side::Mid,
            )
        }
        ["FX.DEP", ccy_raw, term_raw] => {
            let ccy = Currency::new(ccy_raw.trim()).map_err(|e| e.to_string())?;
            let term: Term = term_raw
                .parse()
                .map_err(|e: tenorquant_data::Error| e.to_string())?;
            build_template_key(&format!("FX.DEP.{ccy}"), term, Measure::ParRate, Side::Mid)
        }
        ["FXOPT" | "FX.OPT", pair_raw, term_raw, smile_raw] => {
            let pair = parse_currency_pair(pair_raw)?;
            let term: Term = term_raw
                .parse()
                .map_err(|e: tenorquant_data::Error| e.to_string())?;
            let conv_id = format!("FX.{}.OPT", pair.code())
                .parse()
                .map_err(|e: tenorquant_core::Error| e.to_string())?;
            let (delta, measure) = parse_fx_smile_token(smile_raw)?;
            fx_smile_key(conv_id, term, delta, measure, Side::Mid).map_err(|e| e.to_string())
        }
        ["EQ.SPOT", idx_raw] => {
            let idx: IndexId = idx_raw
                .trim()
                .parse()
                .map_err(|e: tenorquant_core::Error| e.to_string())?;
            build_template_key(
                &format!("EQ.SPOT.{idx}"),
                Term::Tenor(Tenor::Days(0)),
                Measure::Price,
                Side::Mid,
            )
        }
        ["EQ.SPOT", idx_raw, side_raw] => {
            let idx: IndexId = idx_raw
                .trim()
                .parse()
                .map_err(|e: tenorquant_core::Error| e.to_string())?;
            let side = parse_side(side_raw)?;
            build_template_key(
                &format!("EQ.SPOT.{idx}"),
                Term::Tenor(Tenor::Days(0)),
                Measure::Price,
                side,
            )
        }
        ["EQ.FWD", idx_raw, term_raw] => {
            let idx: IndexId = idx_raw
                .trim()
                .parse()
                .map_err(|e: tenorquant_core::Error| e.to_string())?;
            let term: Term = term_raw
                .parse()
                .map_err(|e: tenorquant_data::Error| e.to_string())?;
            build_template_key(&format!("EQ.FWD.{idx}"), term, Measure::Price, Side::Mid)
        }
        ["CM.FWD" | "COMMOD.FWD", idx_raw, term_raw] => {
            let idx: IndexId = idx_raw
                .trim()
                .parse()
                .map_err(|e: tenorquant_core::Error| e.to_string())?;
            let term: Term = term_raw
                .parse()
                .map_err(|e: tenorquant_data::Error| e.to_string())?;
            build_template_key(&format!("CM.FWD.{idx}"), term, Measure::Price, Side::Mid)
        }
        ["ZCINF", idx_raw, term_raw] => {
            let idx: IndexId = idx_raw
                .trim()
                .parse()
                .map_err(|e: tenorquant_core::Error| e.to_string())?;
            let term: Term = term_raw
                .parse()
                .map_err(|e: tenorquant_data::Error| e.to_string())?;
            build_template_key(&format!("ZCINF.{idx}"), term, Measure::ParRate, Side::Mid)
        }
        ["ZERO", curve_raw, term_raw] => {
            let cid = curve_raw.trim();
            if cid.is_empty() {
                return Err("ZERO quote shorthand requires a non-empty curve ID".into());
            }
            let term: Term = term_raw
                .parse()
                .map_err(|e: tenorquant_data::Error| e.to_string())?;
            build_template_key(&format!("ZERO.{cid}"), term, Measure::ZeroRate, Side::Mid)
        }
        ["DF", curve_raw, term_raw] => {
            let cid = curve_raw.trim();
            if cid.is_empty() {
                return Err("DF quote shorthand requires a non-empty curve ID".into());
            }
            let term: Term = term_raw
                .parse()
                .map_err(|e: tenorquant_data::Error| e.to_string())?;
            build_template_key(&format!("DF.{cid}"), term, Measure::Price, Side::Mid)
        }
        ["HAZARD", credit_raw, term_raw] => {
            let key = parse_credit_curve_key(credit_raw)?;
            let term: Term = term_raw
                .parse()
                .map_err(|e: tenorquant_data::Error| e.to_string())?;
            let credit_id = format!(
                "{}.{}.{}.{}",
                key.entity, key.tier, key.currency, key.doc_clause
            );
            build_template_key(
                &format!("HAZARD.{credit_id}"),
                term,
                Measure::ParRate,
                Side::Mid,
            )
        }
        ["SURV", credit_raw, term_raw] => {
            let key = parse_credit_curve_key(credit_raw)?;
            let term: Term = term_raw
                .parse()
                .map_err(|e: tenorquant_data::Error| e.to_string())?;
            let credit_id = format!(
                "{}.{}.{}.{}",
                key.entity, key.tier, key.currency, key.doc_clause
            );
            build_template_key(
                &format!("SURV.{credit_id}"),
                term,
                Measure::Price,
                Side::Mid,
            )
        }
        ["FXSTRIKE", pair_raw, term_raw, strike_raw] => {
            let pair = parse_currency_pair(pair_raw)?;
            let term: Term = term_raw
                .parse()
                .map_err(|e: tenorquant_data::Error| e.to_string())?;
            let strike = parse_option_strike_token(strike_raw)?.ok_or_else(|| {
                "FXSTRIKE quote shorthand requires an explicit positive strike".to_owned()
            })?;
            build_template_key_with_strike(
                &format!("FXSTRIKE.{}", pair.code()),
                term,
                Some(strike),
                Measure::LognormalVol,
                Side::Mid,
            )
        }
        ["EQOPT" | "EQ.OPT", conv_raw, term_raw, strike_raw] => {
            let term: Term = term_raw
                .parse()
                .map_err(|e: tenorquant_data::Error| e.to_string())?;
            let strike = parse_option_strike_token(strike_raw)?.ok_or_else(|| {
                "EQOPT quote shorthand requires an explicit positive strike".to_owned()
            })?;
            build_template_key_with_strike(
                conv_raw.trim(),
                term,
                Some(strike),
                Measure::LognormalVol,
                Side::Mid,
            )
        }
        [
            "EQOPT" | "EQ.OPT",
            conv_raw,
            term_raw,
            strike_raw,
            measure_raw,
        ] => {
            let term: Term = term_raw
                .parse()
                .map_err(|e: tenorquant_data::Error| e.to_string())?;
            let strike = parse_option_strike_token(strike_raw)?.ok_or_else(|| {
                "EQOPT quote shorthand requires an explicit positive strike".to_owned()
            })?;
            let measure = parse_measure(measure_raw)?;
            build_template_key_with_strike(conv_raw.trim(), term, Some(strike), measure, Side::Mid)
        }
        ["XCS", pair_raw, term_raw] => {
            let pair = parse_currency_pair(pair_raw)?;
            let term: Term = term_raw
                .parse()
                .map_err(|e: tenorquant_data::Error| e.to_string())?;
            build_template_key(
                &format!("{}.XCS", pair.code()),
                term,
                Measure::Spread,
                Side::Mid,
            )
        }
        ["CDS", credit_raw, term_raw] => {
            let key = parse_credit_curve_key(credit_raw)?;
            let term: Term = term_raw
                .parse()
                .map_err(|e: tenorquant_data::Error| e.to_string())?;
            build_template_key(
                &credit_convention_id(&key),
                term,
                Measure::ParRate,
                Side::Mid,
            )
        }
        ["CDS", credit_raw, term_raw, coupon_raw, measure_raw] => {
            let key = parse_credit_curve_key(credit_raw)?;
            let term: Term = term_raw
                .parse()
                .map_err(|e: tenorquant_data::Error| e.to_string())?;
            let coupon = parse_cds_coupon_token(coupon_raw)?;
            let measure = parse_measure(measure_raw)?;
            let conv_id = credit_convention_id(&key)
                .parse()
                .map_err(|e: tenorquant_core::Error| e.to_string())?;
            cds_quote_key(conv_id, term, Some(coupon), measure, Side::Mid)
                .map_err(|e| e.to_string())
        }
        [conv_raw, term_raw] => {
            let conv = normalize_convention_token(conv_raw)?;
            let term: Term = term_raw
                .parse()
                .map_err(|e: tenorquant_data::Error| e.to_string())?;
            let measure = default_measure_for_convention(&conv);
            build_template_key(&conv, term, measure, Side::Mid)
        }
        [conv_raw, term_raw, third_raw] => {
            let conv = normalize_convention_token(conv_raw)?;
            let term: Term = term_raw
                .parse()
                .map_err(|e: tenorquant_data::Error| e.to_string())?;
            if let Ok(measure) = parse_measure(third_raw) {
                build_template_key(&conv, term, measure, Side::Mid)
            } else if let Ok(side) = parse_side(third_raw) {
                let measure = default_measure_for_convention(&conv);
                build_template_key(&conv, term, measure, side)
            } else {
                Err(format!(
                    "unrecognised measure or side {third_raw:?} in quote shorthand {trimmed:?}"
                ))
            }
        }
        [conv_raw, term_raw, third_raw, fourth_raw] => {
            let conv = normalize_convention_token(conv_raw)?;
            let term: Term = term_raw
                .parse()
                .map_err(|e: tenorquant_data::Error| e.to_string())?;
            if conv.starts_with("CDS.")
                && parse_side(fourth_raw).is_err()
                && let Ok(measure) = parse_measure(fourth_raw)
            {
                let coupon = parse_cds_coupon_token(third_raw)?;
                let conv_id = conv
                    .parse()
                    .map_err(|e: tenorquant_core::Error| e.to_string())?;
                return cds_quote_key(conv_id, term, Some(coupon), measure, Side::Mid)
                    .map_err(|e| e.to_string());
            }
            let measure = parse_measure(third_raw)?;
            let side = parse_side(fourth_raw)?;
            build_template_key(&conv, term, measure, side)
        }
        _ => Err(format!(
            "quote shorthand {trimmed:?} must have form CONVENTION:TERM (e.g. USD.SOFR.OIS:5Y or FX.SPOT:EURUSD)"
        )),
    }
}

/// Formats a [`QuoteKey`] into a compact practitioner label for tables and risk vectors.
pub fn format_shorthand_key(key: &QuoteKey) -> String {
    match &key.instrument {
        InstrumentKey::Template(template) => {
            let conv = template.convention.as_str();
            if let Some(pair) = conv.strip_prefix("FX.SPOT.") {
                return format!("FX.SPOT:{pair}");
            }
            if let Some(pair) = conv.strip_prefix("FX.FWD.") {
                let prefix = if key.measure == Measure::FxPoints {
                    "FX.PTS"
                } else {
                    "FX.FWD"
                };
                return format!("{prefix}:{pair}:{}", template.term);
            }
            if let Some(ccy) = conv.strip_prefix("FX.DEP.") {
                return format!("FX.DEP:{ccy}:{}", template.term);
            }
            if let Some(idx) = conv.strip_prefix("EQ.SPOT.") {
                return format!("EQ.SPOT:{idx}");
            }
            if let Some(idx) = conv.strip_prefix("EQ.FWD.") {
                return format!("EQ.FWD:{idx}:{}", template.term);
            }
            if let Some(idx) = conv.strip_prefix("CM.FWD.") {
                return format!("CM.FWD:{idx}:{}", template.term);
            }
            if let Some(idx) = conv.strip_prefix("ZCINF.") {
                return format!("ZCINF:{idx}:{}", template.term);
            }
            if let Some(cid) = conv.strip_prefix("ZERO.") {
                return format!("ZERO:{cid}:{}", template.term);
            }
            if let Some(cid) = conv.strip_prefix("DF.") {
                return format!("DF:{cid}:{}", template.term);
            }
            if let Some(cid) = conv.strip_prefix("HAZARD.") {
                return format!("HAZARD:{cid}:{}", template.term);
            }
            if let Some(cid) = conv.strip_prefix("SURV.") {
                return format!("SURV:{cid}:{}", template.term);
            }
            if let Some(pair) = conv.strip_prefix("FXSTRIKE.")
                && let Some(strike) = template.strike
            {
                return format!("FXSTRIKE:{pair}:{}:{}", template.term, strike.value);
            }
            if let Some(rest) = conv.strip_prefix("FX.")
                && let Some(pair) = rest.strip_suffix(".OPT")
            {
                return match (key.measure, template.strike) {
                    (Measure::LognormalVol, None) => format!("FXOPT:{pair}:{}:ATM", template.term),
                    (
                        Measure::RiskReversal,
                        Some(Strike {
                            kind: StrikeKind::Delta,
                            value,
                        }),
                    ) => format!("FXOPT:{pair}:{}:{:.0}RR", template.term, value * 100.0),
                    (
                        Measure::Butterfly,
                        Some(Strike {
                            kind: StrikeKind::Delta,
                            value,
                        }),
                    ) => format!("FXOPT:{pair}:{}:{:.0}BF", template.term, value * 100.0),
                    _ => format!("FXOPT:{pair}:{}:{:?}", template.term, key.measure),
                };
            }
            if conv.starts_with("CDS.") && key.measure == Measure::Upfront {
                return match template.strike {
                    Some(strike) => format!(
                        "{conv}:{}:{:.0}bp:upfront",
                        template.term,
                        strike.value * 1e4
                    ),
                    None => format!("{conv}:{}:upfront", template.term),
                };
            }
            if matches!(template.term, Term::ExpiryTenor(_, _))
                && matches!(key.measure, Measure::NormalVol | Measure::LognormalVol)
            {
                return match template.strike {
                    None => format!("SWAPTION:{conv}:{}", template.term),
                    Some(Strike {
                        kind: StrikeKind::RelativeToAtm,
                        value,
                    }) => format!("SWAPTION:{conv}:{}:{:+.0}bp", template.term, value * 1e4),
                    Some(Strike { value, .. }) => {
                        format!("SWAPTION:{conv}:{}:{value:.4}", template.term)
                    }
                };
            }
            if conv.ends_with(".OPT")
                && let Some(strike) = template.strike
            {
                let strike_str = if (strike.value - strike.value.round()).abs() < 1e-9 {
                    format!("{:.0}", strike.value)
                } else {
                    format!("{}", strike.value)
                };
                return if key.measure == Measure::LognormalVol {
                    format!("EQOPT:{conv}:{}:{strike_str}", template.term)
                } else {
                    format!(
                        "EQOPT:{conv}:{}:{strike_str}:{:?}",
                        template.term, key.measure
                    )
                };
            }
            if let Some(strike) = template.strike
                && matches!(key.measure, Measure::NormalVol | Measure::LognormalVol)
            {
                return format!("CAP:{conv}:{}:{:.4}", template.term, strike.value);
            }
            format!("{conv}:{}", template.term)
        }
        InstrumentKey::Security(sec) => format!("SEC:{sec}:{:?}", key.measure),
    }
}

fn parse_fx_smile_token(raw: &str) -> std::result::Result<(Option<f64>, Measure), String> {
    let token = raw.trim().to_ascii_uppercase();
    if token == "ATM" {
        return Ok((None, Measure::LognormalVol));
    }
    if let Some(num_raw) = token
        .strip_suffix("DRR")
        .or_else(|| token.strip_suffix("RR"))
    {
        let pct = num_raw
            .parse::<f64>()
            .map_err(|_| format!("invalid FX risk-reversal delta {raw:?}"))?;
        return Ok((Some(pct / 100.0), Measure::RiskReversal));
    }
    if let Some(num_raw) = token
        .strip_suffix("DBF")
        .or_else(|| token.strip_suffix("BF"))
    {
        let pct = num_raw
            .parse::<f64>()
            .map_err(|_| format!("invalid FX butterfly delta {raw:?}"))?;
        return Ok((Some(pct / 100.0), Measure::Butterfly));
    }
    Err(format!(
        "unsupported FX smile token {raw:?}; expected ATM, 25RR, 25BF, 10RR, or 10BF"
    ))
}

fn parse_cds_coupon_token(raw: &str) -> std::result::Result<f64, String> {
    let lower = raw.trim().to_ascii_lowercase();
    if let Some(bp_str) = lower
        .strip_suffix("bps")
        .or_else(|| lower.strip_suffix("bp"))
    {
        let bps = bp_str
            .parse::<f64>()
            .map_err(|_| format!("invalid CDS running coupon {raw:?}"))?;
        return Ok(bps * 1e-4);
    }
    lower
        .parse::<f64>()
        .map_err(|_| format!("invalid CDS running coupon {raw:?}"))
}

fn parse_expiry_tenor_term(raw: &str) -> std::result::Result<Term, String> {
    let term: Term = raw
        .parse()
        .map_err(|e: tenorquant_data::Error| e.to_string())?;
    if !matches!(term, Term::ExpiryTenor(_, _)) {
        return Err(format!(
            "swaption term {raw:?} must have <EXPIRY>x<TENOR> form such as 1Yx5Y"
        ));
    }
    Ok(term)
}

fn parse_option_strike_token(raw: &str) -> std::result::Result<Option<Strike>, String> {
    let token = raw.trim();
    if token.eq_ignore_ascii_case("atm") {
        return Ok(None);
    }
    let lower = token.to_ascii_lowercase();
    if let Some(bp_str) = lower
        .strip_suffix("bps")
        .or_else(|| lower.strip_suffix("bp"))
    {
        let bp_clean = bp_str.strip_prefix("atm").unwrap_or(bp_str);
        let bps = bp_clean
            .parse::<f64>()
            .map_err(|_| format!("invalid basis-point strike offset {raw:?}"))?;
        let strike =
            Strike::new(StrikeKind::RelativeToAtm, bps * 1e-4).map_err(|e| e.to_string())?;
        return Ok(Some(strike));
    }
    let val = token
        .parse::<f64>()
        .map_err(|_| format!("invalid option strike {raw:?}"))?;
    let strike = Strike::new(StrikeKind::Absolute, val).map_err(|e| e.to_string())?;
    Ok(Some(strike))
}

fn normalize_convention_token(raw: &str) -> std::result::Result<String, String> {
    if raw.starts_with("CDS.") {
        let key = parse_credit_curve_key(raw)?;
        return Ok(credit_convention_id(&key));
    }
    Ok(raw.to_owned())
}

fn build_template_key(
    convention: &str,
    term: Term,
    measure: Measure,
    side: Side,
) -> std::result::Result<QuoteKey, String> {
    build_template_key_with_strike(convention, term, None, measure, side)
}

fn build_template_key_with_strike(
    convention: &str,
    term: Term,
    strike: Option<Strike>,
    measure: Measure,
    side: Side,
) -> std::result::Result<QuoteKey, String> {
    let conv_id = convention
        .parse()
        .map_err(|error: tenorquant_core::Error| error.to_string())?;
    Ok(QuoteKey {
        instrument: InstrumentKey::Template(Template {
            convention: conv_id,
            term,
            strike,
        }),
        measure,
        side,
    })
}

fn default_measure_for_convention(convention: &str) -> Measure {
    if convention == "CME.SR3"
        || convention.ends_with(".FUT")
        || convention.ends_with(".BOND")
        || convention.starts_with("EQ.SPOT.")
        || convention.starts_with("EQ.FWD.")
        || convention.starts_with("CM.FWD.")
    {
        Measure::Price
    } else if convention.ends_with(".BASIS") || convention.ends_with(".XCS") {
        Measure::Spread
    } else if convention.starts_with("FX.SPOT.") || convention.starts_with("FX.FWD.") {
        Measure::FxRate
    } else {
        Measure::ParRate
    }
}

fn default_input_unit(measure: Measure) -> InputUnit {
    if matches!(
        measure,
        Measure::Price | Measure::FxRate | Measure::FxPoints
    ) {
        InputUnit::Price
    } else {
        InputUnit::Decimal
    }
}

fn parse_input_unit(raw: &str) -> std::result::Result<InputUnit, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "decimal" | "dec" => Ok(InputUnit::Decimal),
        "percent" | "pct" | "%" => Ok(InputUnit::Percent),
        "bp" | "bps" | "basis_points" => Ok(InputUnit::BasisPoints),
        "price" | "px" => Ok(InputUnit::Price),
        other => Err(format!(
            "unsupported quote unit {other:?}; expected decimal, percent, bp, or price"
        )),
    }
}

fn parse_measure(raw: &str) -> std::result::Result<Measure, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "par_rate" | "rate" => Ok(Measure::ParRate),
        "zero_rate" => Ok(Measure::ZeroRate),
        "price" | "px" => Ok(Measure::Price),
        "yield" | "ytm" => Ok(Measure::Yield),
        "spread" => Ok(Measure::Spread),
        "upfront" => Ok(Measure::Upfront),
        "fx_rate" | "fx" => Ok(Measure::FxRate),
        "fx_points" | "pts" => Ok(Measure::FxPoints),
        "normal_vol" => Ok(Measure::NormalVol),
        "vol" | "lognormal_vol" | "volatility" => Ok(Measure::LognormalVol),
        "risk_reversal" | "rr" => Ok(Measure::RiskReversal),
        "butterfly" | "bf" => Ok(Measure::Butterfly),
        _ => Err(format!("unknown quote measure {raw:?}")),
    }
}

fn parse_side(raw: &str) -> std::result::Result<Side, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "mid" => Ok(Side::Mid),
        "bid" => Ok(Side::Bid),
        "ask" => Ok(Side::Ask),
        _ => Err(format!(
            "unknown quote side {raw:?}; expected mid, bid, or ask"
        )),
    }
}

fn append_side_to_shorthand(shorthand: &str, side: &str) -> String {
    if shorthand.starts_with("FX.SPOT:") || shorthand.starts_with("EQ.SPOT:") {
        format!("{shorthand}:{side}")
    } else {
        let parts: Vec<&str> = shorthand.split(':').collect();
        if parts.len() == 2 {
            let conv = parts[0];
            let measure_str = match default_measure_for_convention(conv) {
                Measure::Price => "price",
                Measure::Spread => "spread",
                Measure::FxRate => "fx_rate",
                _ => "par_rate",
            };
            format!("{shorthand}:{measure_str}:{side}")
        } else {
            format!("{shorthand}:{side}")
        }
    }
}

/// Unused helper guard keeping `Quote` import justified for doc links.
const _: Option<Quote> = None;
