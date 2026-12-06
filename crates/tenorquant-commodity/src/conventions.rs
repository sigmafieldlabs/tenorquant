//! Commodity spot/price indices, listed futures and option contract specifications, prompt/expiry
//! date calendars (`NYMEX WTI`, `ICE Brent`, `NYMEX Henry Hub`, `COMEX`, `LME`), and versioned
//! `CommodityDocument` catalogues (`CM01`).

use std::collections::BTreeSet;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tenorquant_core::{
    BusinessDayConvention, Calendar, CalendarId, ContractMonth, Currency, Date, LmePromptRule,
    Quantity, UnitOfMeasure, resolve_lme_prompt_date,
};
use tenorquant_data::{
    ConventionId, ConventionVerification, IndexId, Provenance, ReferenceData, ReferenceDataBuilder,
    ReferenceKind,
};
use tenorquant_market::{Error, Result};
use tenorquant_pricing::AssetSettlementType;

/// Exercise style for listed or OTC commodity options (`CM01` / `CM04`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum CommodityExerciseStyle {
    /// Exercise only at expiration.
    European,
    /// Exercise at or prior to expiration.
    American,
}

/// Physical commodity sector / supervisory hedging-set family (`CM01` / `AN04` `SA-CCR`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum CommoditySector {
    /// Crude oil, refined products, natural gas, coal (`SA-CCR` hedging set `"ENERGY"`, `SF = 18%`).
    Energy,
    /// Gold, silver, platinum, palladium (`SA-CCR` hedging set `"PRECIOUS_METALS"`, `SF = 18%`).
    PreciousMetals,
    /// Base & industrial metals (`LME` copper, aluminium, zinc, nickel; `SF = 18%`).
    IndustrialMetals,
    /// Grains, oilseeds, livestock, softs (`SA-CCR` hedging set `"AGRICULTURAL"`, `SF = 18%`).
    Agriculture,
    /// Wholesale electric power (`SA-CCR` `"ENERGY"` electricity sub-class, `SF = 40%`).
    Electricity,
    /// Carbon allowances and environmental certificates (`SF = 18%`).
    CarbonEmissions,
}

impl CommoditySector {
    /// BCBS 279 (`SA-CCR`) commodity hedging-set code.
    pub fn saccr_hedging_set(self) -> &'static str {
        match self {
            Self::Energy | Self::Electricity => "ENERGY",
            Self::PreciousMetals | Self::IndustrialMetals => "METALS",
            Self::Agriculture => "AGRICULTURAL",
            Self::CarbonEmissions => "OTHER_COMMODITIES",
        }
    }

    /// BCBS 279 (`SA-CCR`) commodity sub-type label (`"ELECTRICITY"` triggers the `40%` supervisory factor).
    pub fn saccr_subtype(self, index_id: &str) -> String {
        match self {
            Self::Electricity => format!("ELECTRICITY:{index_id}"),
            _ => index_id.to_string(),
        }
    }
}

/// Deterministic exchange expiration / prompt-date rule for commodity futures (`CM01`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PromptDateRule {
    /// CME NYMEX Light Sweet Crude Oil (`CL`): 3 business days prior to the 25th calendar day of
    /// the month preceding the delivery month; if the 25th is not a business day, 4 business days
    /// prior to the 25th (`== 3` business days prior to the preceding business day).
    NymexWti,
    /// ICE Futures Europe Brent Crude (`BRN`): last business day of the second month preceding the
    /// delivery month.
    IceBrent,
    /// CME NYMEX Henry Hub Natural Gas (`NG`): 3 business days prior to the first calendar day of
    /// the delivery month.
    NymexHenryHub,
    /// Last business day of the month preceding the delivery month (e.g. NYMEX `RBOB` / `ULSD`).
    LastBusinessDayPrecedingMonth,
    /// CME COMEX Metals (`GC`): third-to-last business day of the delivery month.
    ComexMetals,
    /// Monthly LME Third-Wednesday prompt on joint `UK.LME` + `US.SETTLEMENT` calendars.
    LmeThirdWednesday,
}

fn step_back_business_days(cal: &Calendar, start: Date, steps: u32) -> Result<Date> {
    let mut cur = start;
    let mut remaining = steps;
    while remaining > 0 {
        cur = cur.add_days(-1)?;
        cal.validate_coverage(cur)?;
        if cal.is_business_day(cur)? {
            remaining -= 1;
        }
    }
    Ok(cur)
}

impl PromptDateRule {
    /// Resolves the last trading / prompt date for `contract_month` under `calendar` (and optional
    /// `usd_settlement` calendar for LME joint prompt rules).
    ///
    /// # Errors
    ///
    /// Propagates calendar coverage or date arithmetic errors.
    pub fn resolve_expiry(
        self,
        contract_month: ContractMonth,
        calendar: &Calendar,
        usd_settlement: Option<&Calendar>,
    ) -> Result<Date> {
        match self {
            Self::NymexWti => {
                let prev = contract_month.offset_months(-1)?;
                let d25 = Date::from_ymd(prev.year, u32::from(prev.month), 25)?;
                calendar.validate_coverage(d25)?;
                let anchor = if calendar.is_business_day(d25)? {
                    d25
                } else {
                    calendar.adjust(d25, BusinessDayConvention::Preceding)?
                };
                Ok(step_back_business_days(calendar, anchor, 3)?)
            }
            Self::IceBrent => {
                let two_prior = contract_month.offset_months(-2)?;
                let eom = two_prior.last_day()?;
                Ok(calendar.adjust(eom, BusinessDayConvention::Preceding)?)
            }
            Self::NymexHenryHub => {
                let first_deliv = contract_month.first_day()?;
                Ok(step_back_business_days(calendar, first_deliv, 3)?)
            }
            Self::LastBusinessDayPrecedingMonth => {
                let prev = contract_month.offset_months(-1)?;
                let eom = prev.last_day()?;
                Ok(calendar.adjust(eom, BusinessDayConvention::Preceding)?)
            }
            Self::ComexMetals => {
                let eom = contract_month.last_day()?;
                let last_bday = calendar.adjust(eom, BusinessDayConvention::Preceding)?;
                Ok(step_back_business_days(calendar, last_bday, 2)?)
            }
            Self::LmeThirdWednesday => {
                let anchor = contract_month.first_day()?;
                Ok(resolve_lme_prompt_date(
                    anchor,
                    LmePromptRule::ThirdWednesday { contract_month },
                    calendar,
                    usd_settlement,
                )?)
            }
        }
    }
}

/// Published physical or benchmark commodity index (`CM01`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CommodityIndex {
    /// Canonical index identifier (e.g. `"WTI"`, `"BRENT"`, `"HENRY_HUB"`, `"LME_COPPER"`).
    pub id: IndexId,
    /// Human-readable benchmark description.
    pub name: String,
    /// Commodity sector classification.
    pub sector: CommoditySector,
    /// Quotation currency.
    pub currency: Currency,
    /// Standard quotation unit (`$/unit`, e.g. `Barrel`, `MmBtu`, `MetricTon`, `TroyOunce`).
    pub unit: UnitOfMeasure,
    /// Publication / pricing business-day calendar.
    pub pricing_calendar: CalendarId,
    /// Physical or cash settlement convention.
    pub settlement_type: AssetSettlementType,
    /// Verification status.
    pub verification: ConventionVerification,
    /// Rulebook provenance.
    pub provenance: Provenance,
}

/// Listed commodity futures contract specification (`CM01`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CommodityFutureContract {
    /// Contract convention identifier (e.g. `"NYMEX.CL.FUT"`, `"ICE.BRN.FUT"`, `"LME.CA.3M"`).
    pub id: ConventionId,
    /// Underlying commodity benchmark index.
    pub underlying_index: IndexId,
    /// Exchange venue code.
    pub exchange: String,
    /// Quotation and margin currency.
    pub currency: Currency,
    /// Physical lot size per contract (`Quantity`, e.g. `1000 Barrel` or `42000 Gallon`).
    pub contract_size: Quantity,
    /// Minimum price fluctuation (`> 0`).
    pub tick_size: f64,
    /// Expiration / prompt-date rule.
    pub prompt_rule: PromptDateRule,
    /// Exchange trading calendar.
    pub pricing_calendar: CalendarId,
    /// Settlement / variation-margin convention.
    pub settlement_type: AssetSettlementType,
    /// Verification status.
    pub verification: ConventionVerification,
    /// Rulebook provenance.
    pub provenance: Provenance,
}

impl CommodityFutureContract {
    /// Validates contract-size finiteness, positivity, and tick size.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] when contract size or tick size is non-positive.
    pub fn validate(&self) -> Result<()> {
        if !self.contract_size.amount.is_finite()
            || self.contract_size.amount <= 0.0
            || !self.tick_size.is_finite()
            || self.tick_size <= 0.0
            || self.exchange.trim().is_empty()
        {
            return Err(Error::InvalidSpecification(format!(
                "invalid CommodityFutureContract {}",
                self.id
            )));
        }
        Ok(())
    }

    /// Resolves the last trading / prompt date for `contract_month` using `reference_data`.
    ///
    /// # Errors
    ///
    /// Returns an error if `pricing_calendar` is missing or outside coverage.
    pub fn expiry_date(
        &self,
        contract_month: ContractMonth,
        reference_data: &ReferenceData,
    ) -> Result<Date> {
        let cal = reference_data
            .calendar(&self.pricing_calendar)
            .map_err(|e| Error::InvalidSpecification(e.to_string()))?;
        let usd_cal = CalendarId::new("US.SETTLEMENT")
            .ok()
            .and_then(|id| reference_data.calendar(&id).ok());
        self.prompt_rule
            .resolve_expiry(contract_month, cal, usd_cal)
    }

    /// Converts `contract_size` into the underlying [`CommodityIndex`]'s quotation unit so
    /// per-contract monetary value equals `price_per_index_unit * index_unit_lot_size`.
    ///
    /// # Errors
    ///
    /// Propagates dimensional conversion errors (e.g. `42,000 Gallon` -> `1,000 Barrel`).
    pub fn lot_size_in_index_unit(&self, index: &CommodityIndex) -> Result<f64> {
        Ok(self.contract_size.convert_to(index.unit)?.amount)
    }
}

/// Listed or cleared commodity option contract specification (`CM01` / `CM04`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CommodityOptionContract {
    /// Option convention identifier (e.g. `"NYMEX.LO.OPT"`, `"NYMEX.APO.WTI"`).
    pub id: ConventionId,
    /// Underlying futures contract convention.
    pub underlying_future: ConventionId,
    /// Exchange venue code.
    pub exchange: String,
    /// Exercise style (`European` or `American`).
    pub exercise_style: CommodityExerciseStyle,
    /// Business days prior to underlying futures expiration (`3` for `NYMEX.LO.OPT`, `0` for APO).
    pub option_expiry_days_prior: u32,
    /// `true` for Asian / Calendar-Month Average Price Options (`APO`).
    pub is_average_price: bool,
    /// Verification status.
    pub verification: ConventionVerification,
    /// Rulebook provenance.
    pub provenance: Provenance,
}

impl CommodityOptionContract {
    /// Resolves option expiration date for `contract_month`.
    ///
    /// For Average Price Options (`is_average_price == true`), expiration falls on the last pricing
    /// business day of `contract_month`; for regular futures options, expiration is
    /// `option_expiry_days_prior` business days before the underlying futures expiration.
    ///
    /// # Errors
    ///
    /// Propagates missing convention or calendar errors.
    pub fn expiry_date(
        &self,
        contract_month: ContractMonth,
        reference_data: &ReferenceData,
    ) -> Result<Date> {
        let fut = commodity_future_contract(reference_data, &self.underlying_future)?;
        let cal = reference_data
            .calendar(&fut.pricing_calendar)
            .map_err(|e| Error::InvalidSpecification(e.to_string()))?;
        if self.is_average_price {
            let eom = contract_month.last_day()?;
            return Ok(cal.adjust(eom, BusinessDayConvention::Preceding)?);
        }
        let fut_exp = fut.expiry_date(contract_month, reference_data)?;
        if self.option_expiry_days_prior == 0 {
            Ok(fut_exp)
        } else {
            step_back_business_days(cal, fut_exp, self.option_expiry_days_prior)
        }
    }
}

/// [`ReferenceKind`] catalogue for [`CommodityIndex`].
#[derive(Debug)]
pub struct CommodityIndexCatalogue;

impl ReferenceKind for CommodityIndexCatalogue {
    type Key = IndexId;
    type Entry = CommodityIndex;
}

/// [`ReferenceKind`] catalogue for [`CommodityFutureContract`].
#[derive(Debug)]
pub struct CommodityFutureCatalogue;

impl ReferenceKind for CommodityFutureCatalogue {
    type Key = ConventionId;
    type Entry = CommodityFutureContract;
}

/// [`ReferenceKind`] catalogue for [`CommodityOptionContract`].
#[derive(Debug)]
pub struct CommodityOptionCatalogue;

impl ReferenceKind for CommodityOptionCatalogue {
    type Key = ConventionId;
    type Entry = CommodityOptionContract;
}

/// Versioned JSON document bundling commodity indices, listed futures, and option contracts (`CM01/AP06`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CommodityDocument {
    /// Schema version (`1`).
    pub schema_version: u32,
    /// Commodity benchmark indices.
    pub indices: Vec<CommodityIndex>,
    /// Listed commodity futures contracts.
    #[serde(default)]
    pub future_contracts: Vec<CommodityFutureContract>,
    /// Listed / cleared commodity option contracts.
    #[serde(default)]
    pub option_contracts: Vec<CommodityOptionContract>,
}

impl CommodityDocument {
    /// Parses and validates a [`CommodityDocument`] from JSON text.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] on malformed JSON, unsupported schema, duplicates,
    /// or incompatible dimensional units between a future and its underlying index.
    pub fn from_json(text: &str) -> Result<Self> {
        let doc: Self = serde_json::from_str(text)
            .map_err(|err| Error::InvalidSpecification(err.to_string()))?;
        doc.validate()?;
        Ok(doc)
    }

    /// Encodes this validated document to JSON text.
    ///
    /// # Errors
    ///
    /// Propagates validation or serialization errors.
    pub fn to_json(&self) -> Result<String> {
        self.validate()?;
        serde_json::to_string(self).map_err(|err| Error::InvalidSpecification(err.to_string()))
    }

    /// Validates schema version, unique identifiers, and unit dimensional compatibility.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if invariants fail.
    pub fn validate(&self) -> Result<()> {
        if self.schema_version != 1 {
            return Err(Error::InvalidSpecification(format!(
                "unsupported commodity document schema {}",
                self.schema_version
            )));
        }
        let mut idx_map = std::collections::BTreeMap::new();
        for idx in &self.indices {
            if idx.name.trim().is_empty() || idx_map.insert(idx.id.clone(), idx).is_some() {
                return Err(Error::InvalidSpecification(format!(
                    "invalid or duplicate commodity index {}",
                    idx.id
                )));
            }
        }
        let mut fut_ids = BTreeSet::new();
        for fut in &self.future_contracts {
            fut.validate()?;
            if !fut_ids.insert(fut.id.clone()) {
                return Err(Error::InvalidSpecification(format!(
                    "duplicate commodity future {}",
                    fut.id
                )));
            }
            let idx = idx_map.get(&fut.underlying_index).ok_or_else(|| {
                Error::InvalidSpecification(format!(
                    "commodity future {} references unknown index {}",
                    fut.id, fut.underlying_index
                ))
            })?;
            fut.lot_size_in_index_unit(idx)?;
        }
        let mut opt_ids = BTreeSet::new();
        for opt in &self.option_contracts {
            if opt.exchange.trim().is_empty() || !opt_ids.insert(opt.id.clone()) {
                return Err(Error::InvalidSpecification(format!(
                    "invalid or duplicate commodity option {}",
                    opt.id
                )));
            }
            if !fut_ids.contains(&opt.underlying_future) {
                return Err(Error::InvalidSpecification(format!(
                    "commodity option {} references unknown future {}",
                    opt.id, opt.underlying_future
                )));
            }
        }
        Ok(())
    }

    /// Installs all commodity indices, futures, and options into `builder`.
    ///
    /// # Errors
    ///
    /// Propagates validation errors.
    pub fn install(&self, builder: &mut ReferenceDataBuilder) -> Result<()> {
        self.validate()?;
        for idx in &self.indices {
            builder.with_extension::<CommodityIndexCatalogue>(idx.id.clone(), idx.clone());
        }
        for fut in &self.future_contracts {
            builder.with_extension::<CommodityFutureCatalogue>(fut.id.clone(), fut.clone());
        }
        for opt in &self.option_contracts {
            builder.with_extension::<CommodityOptionCatalogue>(opt.id.clone(), opt.clone());
        }
        Ok(())
    }
}

/// Looks up a [`CommodityIndex`] in `reference_data`.
///
/// # Errors
///
/// Returns [`Error::MissingData`] when `id` is not registered.
pub fn commodity_index(
    reference_data: &ReferenceData,
    id: &IndexId,
) -> Result<Arc<CommodityIndex>> {
    reference_data
        .get::<CommodityIndexCatalogue>(id)
        .map_err(|err| Error::MissingData(err.to_string()))
}

/// Looks up a [`CommodityFutureContract`] in `reference_data`.
///
/// # Errors
///
/// Returns [`Error::MissingData`] when `id` is not registered.
pub fn commodity_future_contract(
    reference_data: &ReferenceData,
    id: &ConventionId,
) -> Result<Arc<CommodityFutureContract>> {
    reference_data
        .get::<CommodityFutureCatalogue>(id)
        .map_err(|err| Error::MissingData(err.to_string()))
}

/// Looks up a [`CommodityOptionContract`] in `reference_data`.
///
/// # Errors
///
/// Returns [`Error::MissingData`] when `id` is not registered.
pub fn commodity_option_contract(
    reference_data: &ReferenceData,
    id: &ConventionId,
) -> Result<Arc<CommodityOptionContract>> {
    reference_data
        .get::<CommodityOptionCatalogue>(id)
        .map_err(|err| Error::MissingData(err.to_string()))
}
