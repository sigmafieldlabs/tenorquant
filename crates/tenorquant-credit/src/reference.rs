//! Regional CDS legal-convention catalogues, entity credit facts, official index-series metadata,
//! and credit-event auction calendars without restricted constituent data.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tenorquant_core::{CalendarId, Currency, Date, DayCount};
use tenorquant_data::{
    ConventionId, ConventionVerification, CreditTierId, DocClauseId, EntityId, IndexId, Provenance,
    ReferenceData, ReferenceDataBuilder, ReferenceKind,
};
use tenorquant_market::{Error, Result};

use crate::{CreditCurveKey, CreditEvent, CreditEventKind, StandardCdsConvention};

/// ISDA 2014 restructuring clause classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum RestructuringClause {
    /// XR14 — No Restructuring (standard North America Corporate).
    NoRestructuring,
    /// MM14 — Modified-Modified Restructuring 2014 (standard European Corporate).
    ModModR2014,
    /// MR14 — Modified Restructuring 2014.
    ModR2014,
    /// CR14 — Old/Full Restructuring 2014 (standard Japan Corporate, Asia ex-Japan, EM Sovereign).
    FullRestructuring2014,
}

/// Regional ISDA Physical Settlement Matrix legal and trading convention for standard CDS.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CdsLegalConvention {
    /// Stable convention identifier (e.g. `CDS.NA.CORP`, `CDS.EU.CORP`, `CDS.JP.CORP`).
    pub id: ConventionId,
    /// Human-readable transaction type / region name.
    pub region: String,
    /// Primary settlement and quotation currency.
    pub currency: Currency,
    /// Business-day calendar for coupon payment and upfront settlement adjustments.
    pub calendar: CalendarId,
    /// Default ISDA documentation clause code.
    pub default_doc_clause: DocClauseId,
    /// Restructuring clause rule.
    pub restructuring: RestructuringClause,
    /// Standard running coupons in basis points (e.g. `[100, 500]`).
    pub standard_coupons_bps: Vec<u32>,
    /// Conventional senior unsecured ISDA standard-model recovery rate in `[0, 1)`.
    pub senior_recovery: f64,
    /// Conventional subordinated ISDA standard-model recovery rate in `[0, 1)`.
    pub subordinated_recovery: f64,
    /// Calendar days from trade date to protection step-in (`1` under ISDA SNAC/STEC).
    pub step_in_days: i32,
    /// Business days from trade date to upfront cash settlement (`3` under ISDA SNAC/STEC).
    pub cash_settlement_days: i32,
    /// Rolling calendar-day lookback window for credit events (`60` under ISDA 2014 Definitions).
    pub credit_event_lookback_days: u32,
    /// Rolling calendar-day lookback window for succession events (`90` under ISDA 2014 Definitions).
    pub succession_lookback_days: u32,
    /// Running premium accrual day count (`Act360`).
    pub premium_day_count: DayCount,
    /// ISDA standard-model curve day count (`Act365F`).
    pub discount_day_count: DayCount,
    /// Verification status.
    #[serde(default)]
    pub status: ConventionVerification,
    /// Primary-source and verification metadata.
    pub provenance: Provenance,
}

impl CdsLegalConvention {
    /// Validates regional legal convention invariants.
    ///
    /// # Errors
    ///
    /// Returns an error for empty coupons, out-of-range recovery assumptions, or unsupported
    /// ISDA standard-model day counts.
    pub fn validate(&self) -> Result<()> {
        if self.region.trim().is_empty()
            || self.standard_coupons_bps.is_empty()
            || self.standard_coupons_bps.contains(&0)
            || !self.senior_recovery.is_finite()
            || !(0.0..1.0).contains(&self.senior_recovery)
            || !self.subordinated_recovery.is_finite()
            || !(0.0..1.0).contains(&self.subordinated_recovery)
            || self.step_in_days < 0
            || self.cash_settlement_days < 0
            || self.premium_day_count != DayCount::Act360
            || self.discount_day_count != DayCount::Act365F
        {
            return Err(Error::InvalidSpecification(format!(
                "invalid CDS legal convention {}",
                self.id
            )));
        }
        Ok(())
    }

    /// Projects this legal convention onto [`StandardCdsConvention`].
    pub fn to_standard_cds_convention(&self) -> StandardCdsConvention {
        StandardCdsConvention {
            calendar: self.calendar.clone(),
            currency: self.currency,
            premium_day_count: self.premium_day_count,
            discount_day_count: self.discount_day_count,
            cash_settlement_days: self.cash_settlement_days,
        }
    }
}

/// Non-proprietary reference-entity credit facts (excluding licensed RED identifiers).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct EntityCreditFact {
    /// Internal or open reference-entity identifier.
    pub entity: EntityId,
    /// Full legal or descriptive entity name.
    pub legal_name: String,
    /// Broad industry or sovereign sector.
    pub sector: String,
    /// Applicable regional ISDA legal convention.
    pub legal_convention: ConventionId,
    /// Preferred benchmark seniority tier (e.g. `SNRFOR`).
    pub preferred_tier: CreditTierId,
    /// Preferred documentation clause (e.g. `XR14`, `MM14`, `CR14`).
    pub preferred_doc_clause: DocClauseId,
    /// Primary CDS trading currency.
    pub primary_currency: Currency,
    /// Verification status.
    #[serde(default)]
    pub status: ConventionVerification,
    /// Source and review metadata.
    pub provenance: Provenance,
}

impl EntityCreditFact {
    /// Validates entity fact fields.
    ///
    /// # Errors
    ///
    /// Returns an error if `legal_name` or `sector` is empty.
    pub fn validate(&self) -> Result<()> {
        if self.legal_name.trim().is_empty() || self.sector.trim().is_empty() {
            return Err(Error::InvalidSpecification(format!(
                "entity credit fact {} has empty legal_name or sector",
                self.entity
            )));
        }
        Ok(())
    }

    /// Returns the entity's default [`CreditCurveKey`].
    pub fn default_curve_key(&self) -> CreditCurveKey {
        CreditCurveKey {
            entity: self.entity.clone(),
            tier: self.preferred_tier.clone(),
            doc_clause: self.preferred_doc_clause.clone(),
            currency: self.primary_currency,
        }
    }
}

/// Public methodology metadata for an official CDS index series (such as CDX or iTraxx),
/// deliberately omitting restricted constituent rosters and weights.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CreditIndexSeriesSpec {
    /// Index family identifier (e.g. `CDX.NA.IG`, `CDX.NA.HY`, `ITRAXX.EUROPE`).
    pub family: IndexId,
    /// Positive integer series number (e.g. `42`, `43`).
    pub series: u32,
    /// On-the-run roll effective date (typically March 20 or September 20).
    pub effective_date: Date,
    /// Standard 5-year scheduled maturity date (June 20 or December 20).
    pub maturity_5y: Date,
    /// Optional standard 10-year scheduled maturity date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maturity_10y: Option<Date>,
    /// Semi-annual roll months (`[3, 9]`).
    pub roll_months: [u32; 2],
    /// Initial number of equally weighted constituents at series launch (e.g. `125` or `100`).
    pub initial_constituents: u32,
    /// Fixed running coupon as a decimal (e.g. `0.01` for 100bp, `0.05` for 500bp).
    pub running_coupon: f64,
    /// Conventional index recovery rate in `[0, 1)`.
    pub conventional_recovery: f64,
    /// Regional legal convention governing index trades.
    pub legal_convention: ConventionId,
    /// Index currency.
    pub currency: Currency,
    /// Verification status.
    #[serde(default)]
    pub status: ConventionVerification,
    /// Public index-methodology provenance.
    pub provenance: Provenance,
}

impl CreditIndexSeriesSpec {
    /// Validates series dates, constituent count, coupon, and recovery invariants.
    ///
    /// # Errors
    ///
    /// Returns an error if any field violates index series invariants.
    pub fn validate(&self) -> Result<()> {
        if self.series == 0
            || self.initial_constituents == 0
            || self.maturity_5y <= self.effective_date
            || self.maturity_10y.is_some_and(|m10| m10 <= self.maturity_5y)
            || !self.running_coupon.is_finite()
            || self.running_coupon <= 0.0
            || !self.conventional_recovery.is_finite()
            || !(0.0..1.0).contains(&self.conventional_recovery)
            || self.roll_months[0] == 0
            || self.roll_months[0] > 12
            || self.roll_months[1] == 0
            || self.roll_months[1] > 12
        {
            return Err(Error::InvalidSpecification(format!(
                "invalid credit index series spec {} S{}",
                self.family, self.series
            )));
        }
        Ok(())
    }
}

/// Credit-event trigger category for an ISDA Determinations Committee auction record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum AuctionEventTrigger {
    /// Bankruptcy credit event.
    Bankruptcy,
    /// Failure to Pay credit event.
    FailureToPay,
    /// Restructuring credit event (`Mod-R` / `Mod-Mod-R` bucketed auction).
    Restructuring,
    /// Governmental Intervention (financials).
    GovernmentalIntervention,
}

/// Scheduled or completed ISDA credit-event auction calendar entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CreditAuctionRecord {
    /// Stable event/auction identifier.
    pub event_id: String,
    /// Affected reference entity.
    pub entity: EntityId,
    /// Governing regional legal convention.
    pub legal_convention: ConventionId,
    /// Credit-event trigger classification.
    pub trigger: AuctionEventTrigger,
    /// DC credit-event determination date.
    pub determination_date: Date,
    /// Scheduled or completed auction date (`>= determination_date`).
    pub auction_date: Date,
    /// Cash-settlement date (`>= auction_date`).
    pub cash_settlement_date: Date,
    /// Final auction recovery price in `[0, 1)` once fixed (`None` while pending).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_price: Option<f64>,
    /// Verification status.
    #[serde(default)]
    pub status: ConventionVerification,
    /// Auction administrator / DC statement provenance.
    pub provenance: Provenance,
}

impl CreditAuctionRecord {
    /// Validates chronological ordering of determination, auction, and settlement dates, and
    /// bounds on `final_price`.
    ///
    /// # Errors
    ///
    /// Returns an error if dates are reversed or `final_price` lies outside `[0, 1)`.
    pub fn validate(&self) -> Result<()> {
        if self.event_id.trim().is_empty()
            || self.auction_date < self.determination_date
            || self.cash_settlement_date < self.auction_date
            || self
                .final_price
                .is_some_and(|p| !p.is_finite() || !(0.0..1.0).contains(&p))
        {
            return Err(Error::InvalidSpecification(format!(
                "invalid credit auction record {}",
                self.event_id
            )));
        }
        Ok(())
    }

    /// Converts a completed auction record (with `final_price` fixed) into an executable
    /// [`CreditEvent`] for [`crate::CreditEventBook`].
    ///
    /// # Errors
    ///
    /// Returns an error if `final_price` is not yet determined.
    pub fn to_credit_event(&self) -> Result<CreditEvent> {
        self.validate()?;
        let recovery = self.final_price.ok_or_else(|| {
            Error::InvalidSpecification(format!(
                "credit auction {} has no final_price yet",
                self.event_id
            ))
        })?;
        Ok(CreditEvent {
            id: self.event_id.clone(),
            entity: self.entity.clone(),
            determination_date: self.determination_date,
            settlement_date: self.cash_settlement_date,
            kind: CreditEventKind::AuctionSettlement,
            recovery_rate: Some(recovery),
            sequence: None,
        })
    }
}

/// [`ReferenceKind`] catalogue for [`CdsLegalConvention`].
#[derive(Debug)]
pub struct CdsLegalConventionCatalogue;

impl ReferenceKind for CdsLegalConventionCatalogue {
    type Key = ConventionId;
    type Entry = CdsLegalConvention;
}

/// [`ReferenceKind`] catalogue for [`EntityCreditFact`].
#[derive(Debug)]
pub struct EntityCreditFactCatalogue;

impl ReferenceKind for EntityCreditFactCatalogue {
    type Key = EntityId;
    type Entry = EntityCreditFact;
}

/// [`ReferenceKind`] catalogue for [`CreditIndexSeriesSpec`] keyed by `(family, series)`.
#[derive(Debug)]
pub struct CreditIndexSeriesCatalogue;

impl ReferenceKind for CreditIndexSeriesCatalogue {
    type Key = (IndexId, u32);
    type Entry = CreditIndexSeriesSpec;
}

/// [`ReferenceKind`] catalogue for [`CreditAuctionRecord`] keyed by `event_id`.
#[derive(Debug)]
pub struct CreditAuctionCatalogue;

impl ReferenceKind for CreditAuctionCatalogue {
    type Key = String;
    type Entry = CreditAuctionRecord;
}

/// Versioned JSON document bundling regional CDS legal conventions, entity facts, official index
/// series metadata, and auction records.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CreditDocument {
    /// Format version, currently `1`.
    pub schema_version: u32,
    /// Regional ISDA CDS legal conventions.
    pub legal_conventions: Vec<CdsLegalConvention>,
    /// Non-proprietary entity credit facts.
    #[serde(default)]
    pub entities: Vec<EntityCreditFact>,
    /// Official public CDS index series metadata.
    #[serde(default)]
    pub index_series: Vec<CreditIndexSeriesSpec>,
    /// Credit-event auction calendar records.
    #[serde(default)]
    pub auctions: Vec<CreditAuctionRecord>,
}

impl CreditDocument {
    /// Parses and validates a versioned [`CreditDocument`] from JSON text.
    ///
    /// # Errors
    ///
    /// Returns an error for malformed JSON, unsupported `schema_version`, duplicate keys, unknown
    /// referenced legal conventions, or invalid entries.
    pub fn from_json(text: &str) -> Result<Self> {
        let doc: Self = serde_json::from_str(text)
            .map_err(|err| Error::InvalidSpecification(err.to_string()))?;
        doc.validate()?;
        Ok(doc)
    }

    /// Encodes the validated document as JSON text.
    ///
    /// # Errors
    ///
    /// Propagates validation or JSON serialization errors.
    pub fn to_json(&self) -> Result<String> {
        self.validate()?;
        serde_json::to_string(self).map_err(|err| Error::InvalidSpecification(err.to_string()))
    }

    /// Validates all cross-references and entry invariants.
    ///
    /// # Errors
    ///
    /// Returns an error if `schema_version != 1`, keys collide, or a referenced `legal_convention`
    /// is missing.
    pub fn validate(&self) -> Result<()> {
        if self.schema_version != 1 {
            return Err(Error::InvalidSpecification(format!(
                "unsupported credit document schema {}",
                self.schema_version
            )));
        }
        let mut legal_ids = std::collections::BTreeSet::new();
        for entry in &self.legal_conventions {
            entry.validate()?;
            if !legal_ids.insert(entry.id.clone()) {
                return Err(Error::InvalidSpecification(format!(
                    "duplicate CDS legal convention {}",
                    entry.id
                )));
            }
        }
        let mut entity_ids = std::collections::BTreeSet::new();
        for entity in &self.entities {
            entity.validate()?;
            if !legal_ids.contains(&entity.legal_convention) {
                return Err(Error::InvalidSpecification(format!(
                    "entity {} references unknown legal convention {}",
                    entity.entity, entity.legal_convention
                )));
            }
            if !entity_ids.insert(entity.entity.clone()) {
                return Err(Error::InvalidSpecification(format!(
                    "duplicate entity credit fact {}",
                    entity.entity
                )));
            }
        }
        let mut series_keys = std::collections::BTreeSet::new();
        for series in &self.index_series {
            series.validate()?;
            if !legal_ids.contains(&series.legal_convention) {
                return Err(Error::InvalidSpecification(format!(
                    "index series {} S{} references unknown legal convention {}",
                    series.family, series.series, series.legal_convention
                )));
            }
            if !series_keys.insert((series.family.clone(), series.series)) {
                return Err(Error::InvalidSpecification(format!(
                    "duplicate index series {} S{}",
                    series.family, series.series
                )));
            }
        }
        let mut auction_ids = std::collections::BTreeSet::new();
        for auction in &self.auctions {
            auction.validate()?;
            if !legal_ids.contains(&auction.legal_convention) {
                return Err(Error::InvalidSpecification(format!(
                    "auction {} references unknown legal convention {}",
                    auction.event_id, auction.legal_convention
                )));
            }
            if !auction_ids.insert(auction.event_id.clone()) {
                return Err(Error::InvalidSpecification(format!(
                    "duplicate auction event_id {}",
                    auction.event_id
                )));
            }
        }
        Ok(())
    }

    /// Registers every legal convention, entity fact, index series, and auction record into a
    /// [`ReferenceDataBuilder`].
    pub fn register(&self, builder: &mut ReferenceDataBuilder) {
        for entry in &self.legal_conventions {
            builder.with_extension::<CdsLegalConventionCatalogue>(entry.id.clone(), entry.clone());
        }
        for entity in &self.entities {
            builder
                .with_extension::<EntityCreditFactCatalogue>(entity.entity.clone(), entity.clone());
        }
        for series in &self.index_series {
            builder.with_extension::<CreditIndexSeriesCatalogue>(
                (series.family.clone(), series.series),
                series.clone(),
            );
        }
        for auction in &self.auctions {
            builder.with_extension::<CreditAuctionCatalogue>(
                auction.event_id.clone(),
                auction.clone(),
            );
        }
    }
}

/// Resolves a [`CdsLegalConvention`] from [`ReferenceData`].
///
/// # Errors
///
/// Returns an error if `id` is absent.
pub fn cds_legal_convention(
    reference_data: &ReferenceData,
    id: &ConventionId,
) -> Result<Arc<CdsLegalConvention>> {
    reference_data
        .get::<CdsLegalConventionCatalogue>(id)
        .map_err(|err| Error::MissingData(err.to_string()))
}

/// Resolves an [`EntityCreditFact`] from [`ReferenceData`].
///
/// # Errors
///
/// Returns an error if `entity` is absent.
pub fn entity_credit_fact(
    reference_data: &ReferenceData,
    entity: &EntityId,
) -> Result<Arc<EntityCreditFact>> {
    reference_data
        .get::<EntityCreditFactCatalogue>(entity)
        .map_err(|err| Error::MissingData(err.to_string()))
}

/// Resolves a [`CreditIndexSeriesSpec`] from [`ReferenceData`].
///
/// # Errors
///
/// Returns an error if `(family, series)` is absent.
pub fn credit_index_series(
    reference_data: &ReferenceData,
    family: &IndexId,
    series: u32,
) -> Result<Arc<CreditIndexSeriesSpec>> {
    reference_data
        .get::<CreditIndexSeriesCatalogue>(&(family.clone(), series))
        .map_err(|err| Error::MissingData(err.to_string()))
}

/// Resolves a [`CreditAuctionRecord`] from [`ReferenceData`].
///
/// # Errors
///
/// Returns an error if `event_id` is absent.
pub fn credit_auction_record(
    reference_data: &ReferenceData,
    event_id: &str,
) -> Result<Arc<CreditAuctionRecord>> {
    reference_data
        .get::<CreditAuctionCatalogue>(&event_id.to_owned())
        .map_err(|err| Error::MissingData(err.to_string()))
}
