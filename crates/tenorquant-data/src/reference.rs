//! Immutable typed reference data with caller-controlled overlays and extension catalogues.

use std::any::{Any, TypeId};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tenorquant_core::{
    BusinessDayConvention, Calendar, CalendarId, Currency, Date, DayCount, Schedule,
    ScheduleConventions, SchedulePolicy, ScheduleSpec, StrongId, make_schedule,
    make_schedule_with_conventions, make_schedule_with_policy,
};

use crate::{Error, Result};

/// An identifier for any published index.
pub type IndexId = StrongId<IndexIdTag>;
/// Type tag for [`IndexId`].
#[derive(Debug)]
pub struct IndexIdTag;
/// An identifier for an instrument convention.
pub type ConventionId = StrongId<ConventionIdTag>;
/// Type tag for [`ConventionId`].
#[derive(Debug)]
pub struct ConventionIdTag;
/// An identifier for a legal entity.
pub type EntityId = StrongId<EntityIdTag>;
/// Type tag for [`EntityId`].
#[derive(Debug)]
pub struct EntityIdTag;
/// An identifier for a credit seniority tier.
pub type CreditTierId = StrongId<CreditTierIdTag>;
/// Type tag for [`CreditTierId`].
#[derive(Debug)]
pub struct CreditTierIdTag;
/// An identifier for a credit documentation clause.
pub type DocClauseId = StrongId<DocClauseIdTag>;
/// Type tag for [`DocClauseId`].
#[derive(Debug)]
pub struct DocClauseIdTag;

/// Source and review metadata attached to every built-in reference entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Provenance {
    /// Document, administrator, exchange, or reference-generator URL.
    pub source: String,
    /// The date on which the entry was generated or reviewed.
    pub verified: Date,
    /// Optional scope and maintenance notes.
    pub notes: Option<String>,
}

/// A calendar and its provenance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CalendarEntry {
    /// The immutable calendar.
    pub calendar: Calendar,
    /// Its source and verification metadata.
    pub provenance: Provenance,
}

/// Currency facts held outside the compact currency code type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CurrencyInfo {
    /// The currency code.
    pub currency: Currency,
    /// Decimal places used for conventional minor-unit rounding.
    pub minor_units: u8,
    /// Source and verification metadata.
    pub provenance: Provenance,
}

/// Money-market conventions for a plain deposit in one currency.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MoneyMarketConvention {
    /// The currency.
    pub currency: Currency,
    /// Accrual day-count convention.
    pub day_count: DayCount,
    /// Business-day spot lag.
    pub spot_lag: i32,
    /// Settlement calendar identifier.
    pub calendar: CalendarId,
    /// Source and verification metadata.
    pub provenance: Provenance,
}

/// A currency pair with an unambiguous base and quote currency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CurrencyPair {
    /// Base currency.
    pub base: Currency,
    /// Quote currency.
    pub quote: Currency,
}

impl CurrencyPair {
    /// Creates a pair with different base and quote currencies.
    ///
    /// # Errors
    ///
    /// Returns an error when base and quote are identical.
    pub fn new(base: Currency, quote: Currency) -> Result<Self> {
        if base == quote {
            return Err(Error::InvalidData(
                "currency-pair base and quote must differ".into(),
            ));
        }
        Ok(Self { base, quote })
    }

    /// Returns the six-letter market code, such as `EURUSD`.
    pub fn code(self) -> String {
        format!("{}{}", self.base.code(), self.quote.code())
    }
}

/// Whether USD holidays affect a pair's settlement calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum UsdHolidayRule {
    /// Ignore USD holidays when adjusting FX settlement.
    Ignore,
    /// Include USD holidays when adjusting FX settlement.
    Include,
}

/// Verification status of a reference-data convention.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ConventionVerification {
    /// The convention has not been independently verified for production use.
    #[default]
    Provisional,
    /// The convention has been independently checked against the cited market references.
    Verified,
}

/// Settlement and quotation conventions for a currency pair.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CurrencyPairConvention {
    /// Base currency.
    pub base: Currency,
    /// Quote currency.
    pub quote: Currency,
    /// Business-day spot lag.
    pub spot_lag: i32,
    /// Settlement calendars used by the pair.
    pub settlement_calendars: Vec<CalendarId>,
    /// Whether USD holidays affect settlement.
    pub usd_holiday_rule: UsdHolidayRule,
    /// Pip size in quote-currency units.
    pub pip_size: f64,
    /// Scaling applied to forward points in quote-currency units.
    pub forward_point_scale: f64,
    /// Source and verification metadata.
    pub provenance: Provenance,
    /// Whether the convention has been independently verified.
    #[serde(default)]
    pub status: ConventionVerification,
}

/// A published FX fixing index and its fixing calendar/time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FxFixingIndex {
    /// Fixing index identifier.
    pub id: IndexId,
    /// Currency pair fixed by the index.
    pub pair: CurrencyPair,
    /// Fixing time in the administrator's named local time zone.
    pub fixing_time: String,
    /// Fixing calendar.
    pub calendar: CalendarId,
    /// Administrator-specific adjustment of the requested fixing date.
    #[serde(default)]
    pub adjustment: BusinessDayConvention,
    /// Source and verification metadata.
    pub provenance: Provenance,
    /// Whether the fixing convention has been independently verified.
    #[serde(default)]
    pub status: ConventionVerification,
}

/// An index transition to compounded RFR plus a fixed spread adjustment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FallbackRule {
    /// Replacement index.
    pub index: IndexId,
    /// Spread adjustment as a decimal rate.
    pub spread_adjustment: f64,
}

/// The publication lifecycle of an index or convention.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Lifecycle {
    /// Currently published and available.
    Active,
    /// Ceased or ceasing on a date, with an optional replacement rule.
    Ceased {
        /// Cessation date.
        date: Date,
        /// Optional fallback definition.
        fallback: Option<FallbackRule>,
    },
}

/// A typed extension catalogue. Asset-class crates define a zero-sized kind and associated types.
pub trait ReferenceKind: 'static + Send + Sync {
    /// The catalogue key type.
    type Key: Clone + Ord + Send + Sync + 'static;
    /// The immutable entry type.
    type Entry: Send + Sync + 'static;
}

struct Catalogue<K: ReferenceKind> {
    entries: BTreeMap<K::Key, Arc<K::Entry>>,
}

/// The JSON representation of built-in reference data.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReferenceDataDocument {
    /// Format version, currently 1.
    pub schema_version: u32,
    /// Reference-data release version recorded by every snapshot.
    pub version: String,
    /// Built-in currency entries.
    pub currencies: Vec<CurrencyInfo>,
    /// Built-in calendar entries.
    pub calendars: Vec<CalendarEntry>,
    /// Built-in money-market conventions.
    pub money_market: Vec<MoneyMarketConvention>,
    /// Currency-pair conventions.
    #[serde(default)]
    pub currency_pairs: Vec<CurrencyPairConvention>,
    /// Published FX fixing indices.
    #[serde(default)]
    pub fx_fixings: Vec<FxFixingIndex>,
}

/// An immutable reference-data catalogue with typed extension storage.
#[derive(Clone)]
pub struct ReferenceData {
    version: String,
    currencies: BTreeMap<Currency, CurrencyInfo>,
    calendars: BTreeMap<CalendarId, Arc<CalendarEntry>>,
    money_market: BTreeMap<Currency, MoneyMarketConvention>,
    currency_pairs: BTreeMap<CurrencyPair, CurrencyPairConvention>,
    fx_fixings: BTreeMap<IndexId, FxFixingIndex>,
    extensions: BTreeMap<TypeId, Arc<dyn Any + Send + Sync>>,
}

impl fmt::Debug for ReferenceData {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ReferenceData")
            .field("version", &self.version)
            .field("currencies", &self.currencies.len())
            .field("calendars", &self.calendars.len())
            .field("money_market", &self.money_market.len())
            .field("extension_kinds", &self.extensions.len())
            .finish()
    }
}

impl ReferenceData {
    /// Parses built-in reference data from versioned JSON text.
    ///
    /// # Errors
    ///
    /// Returns an error for malformed JSON, an unsupported schema, or invalid entries.
    pub fn from_json(text: &str) -> Result<Self> {
        let document: ReferenceDataDocument =
            serde_json::from_str(text).map_err(|error| Error::Json(error.to_string()))?;
        if document.schema_version != 1 {
            return Err(Error::InvalidData(format!(
                "unsupported reference-data schema {}",
                document.schema_version
            )));
        }
        let mut builder = ReferenceDataBuilder::new(document.version)?;
        for entry in document.currencies {
            builder = builder.with_currency(entry)?;
        }
        for entry in document.calendars {
            builder = builder.with_calendar(entry)?;
        }
        for entry in document.money_market {
            builder = builder.with_money_market(entry)?;
        }
        for entry in document.currency_pairs {
            builder = builder.with_currency_pair(entry)?;
        }
        for entry in document.fx_fixings {
            builder = builder.with_fx_fixing(entry)?;
        }
        builder.build()
    }

    /// Serialises built-in reference data to versioned JSON. Extension kinds own their formats.
    ///
    /// # Errors
    ///
    /// Returns an error if JSON encoding fails.
    pub fn to_json(&self) -> Result<String> {
        let document = ReferenceDataDocument {
            schema_version: 1,
            version: self.version.clone(),
            currencies: self.currencies.values().cloned().collect(),
            calendars: self
                .calendars
                .values()
                .map(|entry| (**entry).clone())
                .collect(),
            money_market: self.money_market.values().cloned().collect(),
            currency_pairs: self.currency_pairs.values().cloned().collect(),
            fx_fixings: self.fx_fixings.values().cloned().collect(),
        };
        serde_json::to_string(&document).map_err(|error| Error::Json(error.to_string()))
    }

    /// Returns the reference-data release version.
    pub fn version(&self) -> &str {
        &self.version
    }

    /// Returns a new builder containing this catalogue, ready for overlay entries.
    pub fn overlay(&self) -> ReferenceDataBuilder {
        ReferenceDataBuilder {
            version: self.version.clone(),
            currencies: self.currencies.clone(),
            calendars: self.calendars.clone(),
            money_market: self.money_market.clone(),
            currency_pairs: self.currency_pairs.clone(),
            fx_fixings: self.fx_fixings.clone(),
            extensions: self.extensions.clone(),
        }
    }

    /// Finds currency information.
    ///
    /// # Errors
    ///
    /// Returns an error naming an unknown currency.
    pub fn currency(&self, currency: Currency) -> Result<&CurrencyInfo> {
        self.currencies
            .get(&currency)
            .ok_or_else(|| Error::MissingData(format!("currency {currency}")))
    }

    /// Finds a calendar by identifier.
    ///
    /// # Errors
    ///
    /// Returns an error naming an unknown calendar.
    pub fn calendar(&self, id: &CalendarId) -> Result<&Calendar> {
        self.calendars
            .get(id)
            .map(|entry| &entry.calendar)
            .ok_or_else(|| Error::MissingData(format!("calendar {id}")))
    }

    /// Finds money-market conventions for a currency.
    ///
    /// # Errors
    ///
    /// Returns an error naming an unknown currency.
    pub fn money_market(&self, currency: Currency) -> Result<&MoneyMarketConvention> {
        self.money_market
            .get(&currency)
            .ok_or_else(|| Error::MissingData(format!("money-market convention for {currency}")))
    }

    /// Finds conventions for a currency pair.
    ///
    /// # Errors
    ///
    /// Returns an error for an unknown pair.
    pub fn currency_pair(&self, pair: &CurrencyPair) -> Result<&CurrencyPairConvention> {
        self.currency_pairs
            .get(pair)
            .ok_or_else(|| Error::MissingData(format!("currency pair {}", pair.code())))
    }

    /// Finds an FX fixing index by identifier.
    ///
    /// # Errors
    ///
    /// Returns an error for an unknown fixing index.
    pub fn fx_fixing(&self, id: &IndexId) -> Result<&FxFixingIndex> {
        self.fx_fixings
            .get(id)
            .ok_or_else(|| Error::MissingData(format!("FX fixing index {id}")))
    }

    /// Resolves schedule calendar identifiers and generates a schedule.
    ///
    /// # Errors
    ///
    /// Propagates unknown-calendar and schedule errors.
    pub fn make_schedule(&self, spec: &ScheduleSpec) -> Result<Schedule> {
        let accrual = self.calendar(&spec.accrual_calendar)?;
        let payment = self.calendar(&spec.payment_calendar)?;
        Ok(make_schedule(spec, accrual, payment)?)
    }

    /// Resolves calendars and generates a schedule with explicit coverage/collapse policies.
    ///
    /// # Errors
    ///
    /// Propagates unknown-calendar, schedule, coverage, and collapsed-period errors.
    pub fn make_schedule_with_policy(
        &self,
        spec: &ScheduleSpec,
        policy: SchedulePolicy,
    ) -> Result<Schedule> {
        let accrual = self.calendar(&spec.accrual_calendar)?;
        let payment = self.calendar(&spec.payment_calendar)?;
        Ok(make_schedule_with_policy(spec, accrual, payment, policy)?)
    }

    /// Resolves calendars and generates a schedule with independent business-day conventions.
    ///
    /// # Errors
    ///
    /// Propagates unknown-calendar, convention, coverage, and collapsed-period errors.
    pub fn make_schedule_with_conventions(
        &self,
        spec: &ScheduleSpec,
        conventions: ScheduleConventions,
        policy: SchedulePolicy,
    ) -> Result<Schedule> {
        let accrual = self.calendar(&spec.accrual_calendar)?;
        let payment = self.calendar(&spec.payment_calendar)?;
        Ok(make_schedule_with_conventions(
            spec,
            accrual,
            payment,
            conventions,
            policy,
        )?)
    }

    /// Finds an entry in a typed extension catalogue.
    ///
    /// # Errors
    ///
    /// Returns an error when the catalogue or key is absent.
    pub fn get<K: ReferenceKind>(&self, key: &K::Key) -> Result<Arc<K::Entry>> {
        self.extensions
            .get(&TypeId::of::<K>())
            .and_then(|catalogue| catalogue.downcast_ref::<Catalogue<K>>())
            .and_then(|catalogue| catalogue.entries.get(key))
            .cloned()
            .ok_or_else(|| {
                Error::MissingData(format!("missing entry in {}", std::any::type_name::<K>()))
            })
    }
}

/// A mutable builder used only while constructing or overlaying reference data.
pub struct ReferenceDataBuilder {
    version: String,
    currencies: BTreeMap<Currency, CurrencyInfo>,
    calendars: BTreeMap<CalendarId, Arc<CalendarEntry>>,
    money_market: BTreeMap<Currency, MoneyMarketConvention>,
    currency_pairs: BTreeMap<CurrencyPair, CurrencyPairConvention>,
    fx_fixings: BTreeMap<IndexId, FxFixingIndex>,
    extensions: BTreeMap<TypeId, Arc<dyn Any + Send + Sync>>,
}

impl ReferenceDataBuilder {
    /// Creates an empty builder with a non-empty release version.
    ///
    /// # Errors
    ///
    /// Returns an error for an empty or non-canonical version.
    pub fn new(version: impl Into<String>) -> Result<Self> {
        let version = version.into();
        if version.is_empty() || version.trim() != version {
            return Err(Error::InvalidData("reference-data version is empty".into()));
        }
        Ok(Self {
            version,
            currencies: BTreeMap::new(),
            calendars: BTreeMap::new(),
            money_market: BTreeMap::new(),
            currency_pairs: BTreeMap::new(),
            fx_fixings: BTreeMap::new(),
            extensions: BTreeMap::new(),
        })
    }

    /// Inserts or replaces a currency entry.
    ///
    /// # Errors
    ///
    /// Returns an error for empty provenance or an excessive minor-unit count.
    pub fn with_currency(mut self, entry: CurrencyInfo) -> Result<Self> {
        validate_provenance(&entry.provenance)?;
        if entry.minor_units > 8 {
            return Err(Error::InvalidData(format!(
                "minor units {} exceed 8 for {}",
                entry.minor_units, entry.currency
            )));
        }
        self.currencies.insert(entry.currency, entry);
        Ok(self)
    }

    /// Inserts or replaces a calendar entry.
    ///
    /// # Errors
    ///
    /// Returns an error for empty provenance.
    pub fn with_calendar(mut self, entry: CalendarEntry) -> Result<Self> {
        validate_provenance(&entry.provenance)?;
        self.calendars
            .insert(entry.calendar.id().clone(), Arc::new(entry));
        Ok(self)
    }

    /// Inserts or replaces a money-market convention.
    ///
    /// # Errors
    ///
    /// Returns an error for empty provenance or a negative spot lag.
    pub fn with_money_market(mut self, entry: MoneyMarketConvention) -> Result<Self> {
        validate_provenance(&entry.provenance)?;
        if entry.spot_lag < 0 {
            return Err(Error::InvalidData(format!(
                "negative spot lag for {}",
                entry.currency
            )));
        }
        self.money_market.insert(entry.currency, entry);
        Ok(self)
    }

    /// Inserts or replaces a currency-pair convention.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid spot lag, pip size, or empty provenance.
    pub fn with_currency_pair(mut self, entry: CurrencyPairConvention) -> Result<Self> {
        validate_provenance(&entry.provenance)?;
        if entry.spot_lag < 0 || entry.pip_size <= 0.0 || entry.forward_point_scale <= 0.0 {
            return Err(Error::InvalidData(
                "invalid currency-pair convention".into(),
            ));
        }
        self.currency_pairs
            .insert(CurrencyPair::new(entry.base, entry.quote)?, entry);
        Ok(self)
    }

    /// Inserts or replaces an FX fixing index.
    ///
    /// # Errors
    ///
    /// Returns an error for empty fixing time or provenance.
    pub fn with_fx_fixing(mut self, entry: FxFixingIndex) -> Result<Self> {
        validate_provenance(&entry.provenance)?;
        if entry.fixing_time.is_empty() || entry.fixing_time.trim() != entry.fixing_time {
            return Err(Error::InvalidData("FX fixing time is empty".into()));
        }
        self.fx_fixings.insert(entry.id.clone(), entry);
        Ok(self)
    }

    /// Inserts or replaces an entry in a typed extension catalogue.
    pub fn with_extension<K: ReferenceKind>(&mut self, key: K::Key, entry: K::Entry) {
        let mut entries = self
            .extensions
            .get(&TypeId::of::<K>())
            .and_then(|catalogue| catalogue.downcast_ref::<Catalogue<K>>())
            .map(|catalogue| catalogue.entries.clone())
            .unwrap_or_default();
        entries.insert(key, Arc::new(entry));
        self.extensions
            .insert(TypeId::of::<K>(), Arc::new(Catalogue::<K> { entries }));
    }

    /// Builds an immutable catalogue.
    ///
    /// # Errors
    ///
    /// Returns an error if any calendar referenced by money-market data is missing.
    pub fn build(self) -> Result<ReferenceData> {
        for convention in self.money_market.values() {
            if !self.calendars.contains_key(&convention.calendar) {
                return Err(Error::MissingData(format!(
                    "calendar {} referenced by {}",
                    convention.calendar, convention.currency
                )));
            }
        }
        for convention in self.currency_pairs.values() {
            for calendar in &convention.settlement_calendars {
                if !self.calendars.contains_key(calendar) {
                    return Err(Error::MissingData(format!(
                        "calendar {calendar} referenced by a currency pair"
                    )));
                }
            }
        }
        for fixing in self.fx_fixings.values() {
            if !self.calendars.contains_key(&fixing.calendar) {
                return Err(Error::MissingData(format!(
                    "calendar {} referenced by FX fixing {}",
                    fixing.calendar, fixing.id
                )));
            }
        }
        Ok(ReferenceData {
            version: self.version,
            currencies: self.currencies,
            calendars: self.calendars,
            money_market: self.money_market,
            currency_pairs: self.currency_pairs,
            fx_fixings: self.fx_fixings,
            extensions: self.extensions,
        })
    }
}

fn validate_provenance(provenance: &Provenance) -> Result<()> {
    if provenance.source.is_empty() || provenance.source.trim() != provenance.source {
        return Err(Error::InvalidData("reference-data source is empty".into()));
    }
    Ok(())
}
