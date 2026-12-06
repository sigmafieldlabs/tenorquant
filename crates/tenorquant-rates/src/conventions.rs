//! Typed interest-rate indices and instrument conventions.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use tenorquant_core::{
    BusinessDayConvention, CalendarId, Currency, Date, DayCount, Diagnostic, DiagnosticCode,
    Frequency, Result as CoreResult, RollConvention, Severity, Tenor,
};
use tenorquant_data::{
    ConventionId, ConventionVerification, IndexId, Lifecycle, Provenance, ReferenceDataBuilder,
    ReferenceKind,
};

use crate::{Error, Result};

/// The publication and fixing family of a rate index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum RateIndexKind {
    /// An overnight risk-free rate.
    Rfr,
    /// A term risk-free rate.
    TermRfr,
    /// An interbank offered rate.
    Ibor,
    /// A constant-maturity swap rate.
    Cms,
}

/// How an RFR is accumulated over an accrual period.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum CompoundingMethod {
    /// Compound daily rates.
    Compounding,
    /// Average daily rates arithmetically.
    Averaging,
}

/// How a spread is applied to an RFR coupon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SpreadHandling {
    /// No spread.
    None,
    /// ISDA compounding spread treatment.
    IsdaCompounding,
    /// Flat compounding spread treatment.
    FlatCompounding,
}

/// RFR fixing and observation details for an instrument convention.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RfrFixingMethod {
    /// Business-day payment delay.
    pub payment_delay_days: i32,
    /// Lookback business days, zero when absent.
    pub lookback_days: i32,
    /// Lockout business days, zero when absent.
    pub lockout_days: i32,
    /// Whether the observation period is shifted.
    pub observation_shift: bool,
    /// Compounding or averaging method.
    pub method: CompoundingMethod,
    /// Spread application method.
    pub spread_handling: SpreadHandling,
    /// Optional decimal places for daily rounded rates.
    pub daily_rounding: Option<u32>,
    /// Optional decimal places for the final compounded or averaged decimal rate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_rounding: Option<u32>,
}

/// A published interest-rate index.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RateIndex {
    /// Stable index identifier.
    pub id: IndexId,
    /// Index currency.
    pub currency: Currency,
    /// Index family.
    pub kind: RateIndexKind,
    /// Accrual day count.
    pub day_count: DayCount,
    /// Fixing calendar.
    pub calendar: CalendarId,
    /// Optional term, such as three or six months for an IBOR.
    pub tenor: Option<Tenor>,
    /// Publication lifecycle and fallback.
    pub lifecycle: Lifecycle,
    /// Official source and verification metadata.
    pub provenance: Provenance,
}

/// Conventions for a fixed/floating interest-rate swap.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct InstrumentConvention {
    /// Stable convention identifier.
    pub id: ConventionId,
    /// Floating index.
    pub index: IndexId,
    /// Business-day spot lag.
    pub spot_lag: i32,
    /// Fixed-leg payment frequency.
    pub fixed_frequency: Frequency,
    /// Floating-leg payment frequency.
    pub floating_frequency: Frequency,
    /// Fixed-leg day count.
    pub fixed_day_count: DayCount,
    /// Floating-leg day count.
    pub floating_day_count: DayCount,
    /// Accrual-date adjustment convention.
    pub business_day_convention: BusinessDayConvention,
    /// Accrual calendar.
    pub accrual_calendar: CalendarId,
    /// Payment calendar.
    pub payment_calendar: CalendarId,
    /// Business-day payment lag.
    pub payment_lag: i32,
    /// Regular schedule roll rule.
    pub roll: RollConvention,
    /// Optional RFR fixing method.
    pub rfr_fixing: Option<RfrFixingMethod>,
    /// Official source and verification metadata.
    pub provenance: Provenance,
    /// Whether the convention has been independently verified against market/venue sources.
    #[serde(default)]
    pub status: ConventionVerification,
}

/// A clearing-specific or interdealer settlement profile supplied alongside a base convention.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ClearingProfile {
    /// Stable clearing or market-profile identifier.
    pub id: ConventionId,
    /// Optional clearing house or market-venue label, such as `LCH SwapClear` or `JSCC`.
    #[serde(default)]
    pub venue: Option<String>,
    /// Optional business-day spot-lag override applied when deriving effective dates.
    #[serde(default)]
    pub spot_lag: Option<i32>,
    /// Business-day payment lag applied to swap legs and RFR payment-delay metadata.
    pub payment_lag: i32,
    /// Whether the profile has been independently verified against venue documentation.
    #[serde(default)]
    pub status: ConventionVerification,
    /// Official source and review metadata for this profile.
    pub provenance: Provenance,
}

/// Reference-data kind for clearing-specific OIS profiles.
#[derive(Debug)]
pub struct ClearingProfileCatalogue;

impl ReferenceKind for ClearingProfileCatalogue {
    type Key = ConventionId;
    type Entry = ClearingProfile;
}

/// How a futures price is derived from a rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FuturesQuote {
    /// Price equals 100 minus the annualised rate in percent.
    HundredMinusRate,
}

/// A listed rate-futures contract specification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FuturesSpec {
    /// Stable contract identifier.
    pub id: ConventionId,
    /// Underlying index.
    pub index: IndexId,
    /// Contract notional in currency units.
    pub contract_size: f64,
    /// Minimum price increment.
    pub tick_size: f64,
    /// Currency value of one tick.
    pub tick_value: f64,
    /// Price quotation rule.
    pub price_quote: FuturesQuote,
    /// Official exchange source and verification metadata.
    pub provenance: Provenance,
    /// Whether the contract specification has been independently verified.
    #[serde(default)]
    pub status: ConventionVerification,
}

/// Reference-data kind for rate indices.
#[derive(Debug)]
pub struct RateIndexCatalogue;
impl ReferenceKind for RateIndexCatalogue {
    type Key = IndexId;
    type Entry = RateIndex;
}

/// Reference-data kind for instrument conventions.
#[derive(Debug)]
pub struct InstrumentConventionCatalogue;
impl ReferenceKind for InstrumentConventionCatalogue {
    type Key = ConventionId;
    type Entry = InstrumentConvention;
}

/// Reference-data kind for futures specifications.
#[derive(Debug)]
pub struct FuturesSpecCatalogue;
impl ReferenceKind for FuturesSpecCatalogue {
    type Key = ConventionId;
    type Entry = FuturesSpec;
}

/// The versioned JSON representation of rates reference data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RatesDocument {
    /// Format version, currently 1.
    pub schema_version: u32,
    /// Rate indices.
    pub indices: Vec<RateIndex>,
    /// Swap conventions.
    pub instruments: Vec<InstrumentConvention>,
    /// Futures specifications.
    pub futures: Vec<FuturesSpec>,
    /// Optional clearing-specific OIS payment-lag profiles.
    #[serde(default)]
    pub clearing_profiles: Vec<ClearingProfile>,
}

impl RatesDocument {
    /// Parses rates conventions from JSON.
    ///
    /// # Errors
    ///
    /// Returns an error for malformed JSON or an unsupported schema.
    pub fn from_json(text: &str) -> Result<Self> {
        let document: Self =
            serde_json::from_str(text).map_err(|error| Error::Json(error.to_string()))?;
        if document.schema_version != 1 {
            return Err(Error::InvalidConvention(format!(
                "unsupported rates schema {}",
                document.schema_version
            )));
        }
        document.validate()?;
        Ok(document)
    }

    /// Registers every entry in typed extension catalogues without changing the base crate.
    pub fn register(self, builder: &mut ReferenceDataBuilder) {
        for index in self.indices {
            builder.with_extension::<RateIndexCatalogue>(index.id.clone(), index);
        }
        for convention in self.instruments {
            builder
                .with_extension::<InstrumentConventionCatalogue>(convention.id.clone(), convention);
        }
        for future in self.futures {
            builder.with_extension::<FuturesSpecCatalogue>(future.id.clone(), future);
        }
        for profile in self.clearing_profiles {
            builder.with_extension::<ClearingProfileCatalogue>(profile.id.clone(), profile);
        }
    }

    fn validate(&self) -> Result<()> {
        for index in &self.indices {
            if index.provenance.source.is_empty() {
                return Err(Error::InvalidConvention(format!(
                    "missing source for {}",
                    index.id
                )));
            }
        }
        for convention in &self.instruments {
            if convention.spot_lag < 0 || convention.payment_lag < 0 {
                return Err(Error::InvalidConvention(format!(
                    "negative lag in {}",
                    convention.id
                )));
            }
            if convention.provenance.source.is_empty() {
                return Err(Error::InvalidConvention(format!(
                    "missing source for {}",
                    convention.id
                )));
            }
            if !self
                .indices
                .iter()
                .any(|index| index.id == convention.index)
            {
                return Err(Error::InvalidConvention(format!(
                    "unknown index {} in {}",
                    convention.index, convention.id
                )));
            }
        }
        for future in &self.futures {
            if future.contract_size <= 0.0 || future.tick_size <= 0.0 || future.tick_value <= 0.0 {
                return Err(Error::InvalidConvention(format!(
                    "non-positive futures specification in {}",
                    future.id
                )));
            }
            if !self.indices.iter().any(|index| index.id == future.index) {
                return Err(Error::InvalidConvention(format!(
                    "unknown index {} in {}",
                    future.index, future.id
                )));
            }
        }
        let mut profile_ids = BTreeSet::new();
        for profile in &self.clearing_profiles {
            if !profile_ids.insert(&profile.id) {
                return Err(Error::InvalidConvention(format!(
                    "duplicate clearing profile {}",
                    profile.id
                )));
            }
            if profile.payment_lag < 0
                || profile.spot_lag.is_some_and(|lag| lag < 0)
                || profile
                    .venue
                    .as_ref()
                    .is_some_and(|venue| venue.is_empty() || venue.trim() != venue)
                || profile.provenance.source.is_empty()
                || profile.provenance.source.trim() != profile.provenance.source
            {
                return Err(Error::InvalidConvention(format!(
                    "invalid clearing profile {}",
                    profile.id
                )));
            }
        }
        Ok(())
    }
}

/// Returns a diagnostic when an index uses a fallback on `as_of`.
///
/// # Errors
///
/// Returns an error if the stable diagnostic code cannot be constructed.
pub fn fallback_diagnostic(index: &RateIndex, as_of: Date) -> CoreResult<Option<Diagnostic>> {
    let Lifecycle::Ceased { date, fallback } = &index.lifecycle else {
        return Ok(None);
    };
    if as_of < *date {
        return Ok(None);
    }
    let message = match fallback {
        Some(rule) => format!(
            "{} ceased on {}; use {} plus spread adjustment {}",
            index.id, date, rule.index, rule.spread_adjustment
        ),
        None => format!("{} ceased on {}; no fallback is configured", index.id, date),
    };
    Ok(Some(Diagnostic::new(
        Severity::Warning,
        DiagnosticCode::new("rates.lifecycle.fallback")?,
        message,
        Some(index.id.to_string()),
    )))
}
