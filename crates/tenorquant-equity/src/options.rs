//! Equity-index contract specifications, official settlement rules, expiry calendars, versioned
//! `EquityDocument` catalogues, and Black surface pricing (`EQ01`, `EQ03`, `EQ04`).

use std::collections::BTreeSet;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tenorquant_core::{BusinessDayConvention, Calendar, CalendarId, Currency, Date, Real, Weekday};
use tenorquant_data::{
    ConventionId, ConventionVerification, IndexId, Provenance, ReferenceData, ReferenceDataBuilder,
    ReferenceKind,
};
use tenorquant_market::{Error, Result, VolatilitySurface, black_price};

pub use tenorquant_market::OptionType;

/// Whether an option can be exercised only at expiry or before expiry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ExerciseStyle {
    /// Exercise only at expiry.
    European,
    /// Exercise at or before expiry; not priced by the forward Black implementation.
    American,
}

/// How option exercise is settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SettlementType {
    /// Cash settlement of the option value.
    Cash,
    /// Delivery of an underlying instrument; not supported by this forward pricer.
    Physical,
}

/// A deterministic listed-contract expiry rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ExpiryRule {
    /// The third Friday, moved to the preceding business day when necessary.
    ThirdFriday,
    /// The business day immediately before the final business day of the month.
    BusinessDayBeforeLastBusinessDay,
    /// The final business day of the month (e.g. end-of-month PM contracts).
    LastBusinessDayOfMonth,
}

/// Intraday expiration session (`AM` opening print vs `PM` closing session).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum ExpirationSession {
    /// Morning opening print (e.g. standard monthly `CBOE.SPX.OPT` / `CME.ES.FUT` SOQ).
    AmOpen,
    /// Afternoon closing session (e.g. `CBOE.SPXW.PM.OPT`, `HKEX.HSI.OPT`).
    #[default]
    PmClose,
}

/// Official exchange final-settlement-price calculation rule (`EQ04`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SettlementPriceRule {
    /// Single official closing index level (e.g. Cboe `SPXW` PM-settled options).
    #[default]
    SinglePrintClose,
    /// Constituent opening-print Special Opening Quotation (`SOQ`, e.g. standard AM `SPX` / `ES`).
    SpecialOpeningQuotation,
    /// Arithmetic average of index prints sampled every `observation_seconds` across the expiry
    /// trading day, optionally rounded to `rounding_increment` index points (e.g. HKEX HSI
    /// Estimated Average Settlement `EAS` sampled at 5-minute intervals and rounded to `1.0`).
    ArithmeticIntervalAverage {
        /// Sampling interval in seconds (e.g. `300` for HKEX 5-minute intervals).
        observation_seconds: u32,
        /// Optional rounding step in index points (e.g. `Some(1.0)` for HKEX HSI EAS).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rounding_increment: Option<f64>,
    },
}

/// Computes an official arithmetic-average settlement level (such as HKEX HSI 5-minute EAS) from
/// chronologically sampled index levels on expiry day.
///
/// # Errors
///
/// Returns an error if `observations` is empty, contains non-positive/non-finite prints, or
/// `rounding_increment` is non-positive.
pub fn compute_eas_settlement_price(
    observations: &[f64],
    rounding_increment: Option<f64>,
) -> Result<f64> {
    if observations.is_empty() || observations.iter().any(|v| !v.is_finite() || *v <= 0.0) {
        return Err(Error::InvalidSpecification(
            "EAS settlement averaging requires non-empty positive finite index observations".into(),
        ));
    }
    let raw_mean = observations.iter().sum::<f64>() / (observations.len() as f64);
    match rounding_increment {
        None => Ok(raw_mean),
        Some(inc) => {
            if !inc.is_finite() || inc <= 0.0 {
                return Err(Error::InvalidSpecification(
                    "EAS rounding_increment must be positive and finite".into(),
                ));
            }
            // Round half away from zero (`floor(x + 0.5)` for positive index levels)
            Ok((raw_mean / inc + 0.5).floor() * inc)
        }
    }
}

/// Basic reference data for a published equity index.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct EquityIndex {
    /// Published index identifier.
    pub id: IndexId,
    /// Index quotation currency.
    pub currency: Currency,
    /// Calendar used for contract dates.
    pub calendar: CalendarId,
    /// Index publisher.
    pub publisher: String,
    /// Whether the index includes reinvested dividends.
    pub total_return: bool,
    /// Verification status.
    #[serde(default)]
    pub status: ConventionVerification,
    /// Source and review metadata.
    pub provenance: Provenance,
}

/// A listed equity-index option contract specification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ListedOptionContract {
    /// Contract convention identifier.
    pub id: ConventionId,
    /// Underlying index.
    pub underlying: IndexId,
    /// Settlement currency.
    pub currency: Currency,
    /// Calendar used by the expiry rule.
    pub calendar: CalendarId,
    /// Currency amount per index point per contract.
    pub multiplier: f64,
    /// Exercise style from the contract, never inferred from the underlying.
    pub exercise_style: ExerciseStyle,
    /// Settlement type from the contract.
    pub settlement: SettlementType,
    /// Expiry rule from the contract.
    pub expiry_rule: ExpiryRule,
    /// Expiration session (`AmOpen` vs `PmClose`).
    #[serde(default)]
    pub session: ExpirationSession,
    /// Official final settlement-price determination rule.
    #[serde(default)]
    pub settlement_price_rule: SettlementPriceRule,
    /// Verification status.
    #[serde(default)]
    pub status: ConventionVerification,
    /// Exchange specification and review metadata.
    pub provenance: Provenance,
}

impl ListedOptionContract {
    /// Returns the HKEX Hang Seng Index option contract metadata (`50 HKD`, PM 5-minute EAS).
    ///
    /// # Errors
    ///
    /// Returns an error if an identifier or provenance date cannot be constructed.
    pub fn hsi(calendar: CalendarId) -> Result<Self> {
        Ok(Self {
            id: "HKEX.HSI.OPT".parse()?,
            underlying: "HSI".parse()?,
            currency: Currency::new("HKD")?,
            calendar,
            multiplier: 50.0,
            exercise_style: ExerciseStyle::European,
            settlement: SettlementType::Cash,
            expiry_rule: ExpiryRule::BusinessDayBeforeLastBusinessDay,
            session: ExpirationSession::PmClose,
            settlement_price_rule: SettlementPriceRule::ArithmeticIntervalAverage {
                observation_seconds: 300,
                rounding_increment: Some(1.0),
            },
            status: ConventionVerification::Verified,
            provenance: provenance(
                "https://www.hkex.com.hk/Products/Listed-Derivatives/Equity-Index/Hang-Seng-Index-(HSI)/Hang-Seng-Index-Options?sc_lang=en",
                "HKEX HSI contract metadata (50 HKD multiplier, 5-minute EAS rounded to whole index point).",
            )?,
        })
    }

    /// Returns the Cboe SPX standard AM-settled (`SOQ`) option contract metadata.
    ///
    /// # Errors
    ///
    /// Returns an error if an identifier or provenance date cannot be constructed.
    pub fn spx(calendar: CalendarId) -> Result<Self> {
        Ok(Self {
            id: "CBOE.SPX.OPT".parse()?,
            underlying: "SPX".parse()?,
            currency: Currency::new("USD")?,
            calendar,
            multiplier: 100.0,
            exercise_style: ExerciseStyle::European,
            settlement: SettlementType::Cash,
            expiry_rule: ExpiryRule::ThirdFriday,
            session: ExpirationSession::AmOpen,
            settlement_price_rule: SettlementPriceRule::SpecialOpeningQuotation,
            status: ConventionVerification::Verified,
            provenance: provenance(
                "https://cdn.cboe.com/resources/spx/spx-fact-sheet.pdf",
                "Cboe standard AM-settled SPX contract metadata (Special Opening Quotation); distinct from SPXW PM.",
            )?,
        })
    }

    /// Returns the Cboe `SPXW` PM-settled option contract metadata (`SinglePrintClose` at 16:00 ET).
    ///
    /// # Errors
    ///
    /// Returns an error if an identifier or provenance date cannot be constructed.
    pub fn spxw_pm(calendar: CalendarId) -> Result<Self> {
        Ok(Self {
            id: "CBOE.SPXW.PM.OPT".parse()?,
            underlying: "SPX".parse()?,
            currency: Currency::new("USD")?,
            calendar,
            multiplier: 100.0,
            exercise_style: ExerciseStyle::European,
            settlement: SettlementType::Cash,
            expiry_rule: ExpiryRule::ThirdFriday,
            session: ExpirationSession::PmClose,
            settlement_price_rule: SettlementPriceRule::SinglePrintClose,
            status: ConventionVerification::Verified,
            provenance: provenance(
                "https://cdn.cboe.com/resources/spx/spx-fact-sheet.pdf",
                "Cboe PM-settled SPXW contract metadata settled to closing S&P 500 index value.",
            )?,
        })
    }

    /// Resolves a contract expiry for `year` and `month` using the declared calendar.
    ///
    /// # Errors
    ///
    /// Returns an error for a calendar-ID mismatch, out-of-coverage expiry, invalid month, or a
    /// calendar/date failure.
    pub fn expiry_date(&self, year: i32, month: u32, calendar: &Calendar) -> Result<Date> {
        if calendar.id() != &self.calendar {
            return Err(Error::InvalidSpecification(format!(
                "contract {} requires calendar {}, received {}",
                self.id,
                self.calendar,
                calendar.id()
            )));
        }
        resolve_expiry_by_rule(self.expiry_rule, year, month, calendar)
    }

    /// Resolves a contract expiry using a calendar looked up in reference data.
    ///
    /// # Errors
    ///
    /// Propagates missing-calendar, expiry-rule, and coverage errors.
    pub fn expiry_date_with_reference_data(
        &self,
        year: i32,
        month: u32,
        reference_data: &ReferenceData,
    ) -> Result<Date> {
        let calendar = reference_data.calendar(&self.calendar)?;
        self.expiry_date(year, month, calendar)
    }

    pub(crate) fn validate_pricing(&self) -> Result<()> {
        if !self.multiplier.is_finite()
            || self.multiplier <= 0.0
            || self.exercise_style != ExerciseStyle::European
            || self.settlement != SettlementType::Cash
        {
            return Err(Error::InvalidSpecification(
                "only positive-multiplier European cash-settled index options are supported".into(),
            ));
        }
        Ok(())
    }
}

/// Listed equity-index futures contract specification (`EQ03`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ListedFutureContract {
    /// Contract convention identifier (e.g. `CME.ES.FUT`, `HKEX.HSI.FUT`).
    pub id: ConventionId,
    /// Underlying equity index.
    pub underlying: IndexId,
    /// Quotation and margin currency.
    pub currency: Currency,
    /// Exchange trading calendar.
    pub calendar: CalendarId,
    /// Currency amount per index point per contract (`50.0` for CME E-mini S&P 500 and HKEX HSI).
    pub multiplier: f64,
    /// Minimum price fluctuation in index points (`0.25` for ES, `1.0` for HSI).
    pub tick_size: f64,
    /// Monthly/quarterly expiry rule.
    pub expiry_rule: ExpiryRule,
    /// Expiration session (`AmOpen` vs `PmClose`).
    #[serde(default)]
    pub session: ExpirationSession,
    /// Official final settlement-price determination rule.
    #[serde(default)]
    pub settlement_price_rule: SettlementPriceRule,
    /// Verification status.
    #[serde(default)]
    pub status: ConventionVerification,
    /// Exchange specification provenance.
    pub provenance: Provenance,
}

impl ListedFutureContract {
    /// Validates positive finite multiplier and tick size.
    ///
    /// # Errors
    ///
    /// Returns an error if `multiplier <= 0` or `tick_size <= 0`.
    pub fn validate(&self) -> Result<()> {
        if !self.multiplier.is_finite()
            || self.multiplier <= 0.0
            || !self.tick_size.is_finite()
            || self.tick_size <= 0.0
        {
            return Err(Error::InvalidSpecification(format!(
                "invalid listed future contract {}",
                self.id
            )));
        }
        Ok(())
    }

    /// Resolves a contract expiry for `(year, month)` on `reference_data`.
    ///
    /// # Errors
    ///
    /// Propagates missing-calendar or coverage errors.
    pub fn expiry_date_with_reference_data(
        &self,
        year: i32,
        month: u32,
        reference_data: &ReferenceData,
    ) -> Result<Date> {
        let cal = reference_data.calendar(&self.calendar)?;
        resolve_expiry_by_rule(self.expiry_rule, year, month, cal)
    }
}

fn resolve_expiry_by_rule(
    rule: ExpiryRule,
    year: i32,
    month: u32,
    calendar: &Calendar,
) -> Result<Date> {
    let expiry = match rule {
        ExpiryRule::ThirdFriday => calendar.adjust(
            Date::nth_weekday(year, month, Weekday::Friday, 3)?,
            BusinessDayConvention::Preceding,
        )?,
        ExpiryRule::BusinessDayBeforeLastBusinessDay => {
            let next_month = if month == 12 {
                Date::from_ymd(year + 1, 1, 1)?
            } else {
                Date::from_ymd(year, month + 1, 1)?
            };
            let last_calendar_day = next_month.add_days(-1)?;
            let last_business =
                calendar.adjust(last_calendar_day, BusinessDayConvention::Preceding)?;
            calendar.previous_business_day(last_business)?
        }
        ExpiryRule::LastBusinessDayOfMonth => {
            let next_month = if month == 12 {
                Date::from_ymd(year + 1, 1, 1)?
            } else {
                Date::from_ymd(year, month + 1, 1)?
            };
            let last_calendar_day = next_month.add_days(-1)?;
            calendar.adjust(last_calendar_day, BusinessDayConvention::Preceding)?
        }
    };
    calendar.validate_coverage(expiry)?;
    Ok(expiry)
}

/// Basic reference data for a single listed equity stock (`EQ01`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SingleStock {
    /// Canonical underlying identifier (e.g. `"AAPL"`, `"MSFT"`, `"0700.HK"`).
    pub id: IndexId,
    /// Exchange ticker symbol.
    pub ticker: String,
    /// ISO 10383 Market Identifier Code (e.g. `"XNAS"`, `"XNYS"`, `"XHKG"`).
    pub exchange_mic: String,
    /// Quotation currency.
    pub currency: Currency,
    /// Exchange trading calendar.
    pub calendar: CalendarId,
    /// Standard cash equity settlement lag in business days (`1` for US `T+1`, `2` for HKEX `T+2`).
    pub settlement_lag_days: u32,
    /// Standard round-lot share count (`100` US OCC / `100` HKEX Tencent).
    pub lot_size: u32,
    /// Verification status.
    #[serde(default)]
    pub status: ConventionVerification,
    /// Provenance metadata.
    pub provenance: Provenance,
}

impl SingleStock {
    /// Validates non-empty ticker/MIC and positive `lot_size`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] on invalid metadata.
    pub fn validate(&self) -> Result<()> {
        if self.ticker.trim().is_empty()
            || self.exchange_mic.trim().is_empty()
            || self.lot_size == 0
        {
            return Err(Error::InvalidSpecification(format!(
                "invalid single stock convention {}",
                self.id
            )));
        }
        Ok(())
    }
}

/// Constituent weight entry inside an [`IndexConstituentBasket`] (`EQ01` / `EQ07`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct IndexConstituent {
    /// Constituent stock identifier in [`SingleStockCatalogue`].
    pub stock_id: IndexId,
    /// Portfolio / index capitalisation weight in `(0, 1]`.
    pub weight: f64,
    /// Optional free-float adjusted share count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free_float_shares: Option<f64>,
}

/// Constituent basket specification for index decomposition and dispersion analytics (`EQ01` / `EQ07`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct IndexConstituentBasket {
    /// Parent index identifier.
    pub index_id: IndexId,
    /// Positive index divisor (`> 0`).
    pub divisor: f64,
    /// Non-empty constituent weights summing to `1.0` within `1e-5`.
    pub constituents: Vec<IndexConstituent>,
}

impl IndexConstituentBasket {
    /// Validates divisor, constituent uniqueness, and normalized weights.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if weights do not sum to `1.0` or `divisor <= 0`.
    pub fn validate(&self) -> Result<()> {
        if !self.divisor.is_finite() || self.divisor <= 0.0 || self.constituents.is_empty() {
            return Err(Error::InvalidSpecification(format!(
                "invalid constituent basket for {}",
                self.index_id
            )));
        }
        let mut seen = BTreeSet::new();
        let mut w_sum = 0.0_f64;
        for c in &self.constituents {
            if !c.weight.is_finite() || c.weight <= 0.0 || !seen.insert(c.stock_id.clone()) {
                return Err(Error::InvalidSpecification(format!(
                    "invalid or duplicate constituent {} in {}",
                    c.stock_id, self.index_id
                )));
            }
            w_sum += c.weight;
        }
        if (w_sum - 1.0).abs() > 1e-5 {
            return Err(Error::InvalidSpecification(format!(
                "constituent basket {} weights sum to {w_sum}, expected 1.0",
                self.index_id
            )));
        }
        Ok(())
    }
}

/// [`ReferenceKind`] catalogue for [`SingleStock`].
#[derive(Debug)]
pub struct SingleStockCatalogue;

impl ReferenceKind for SingleStockCatalogue {
    type Key = IndexId;
    type Entry = SingleStock;
}

/// [`ReferenceKind`] catalogue for [`IndexConstituentBasket`].
#[derive(Debug)]
pub struct IndexConstituentBasketCatalogue;

impl ReferenceKind for IndexConstituentBasketCatalogue {
    type Key = IndexId;
    type Entry = IndexConstituentBasket;
}

/// [`ReferenceKind`] catalogue for [`EquityIndex`].
#[derive(Debug)]
pub struct EquityIndexCatalogue;

impl ReferenceKind for EquityIndexCatalogue {
    type Key = IndexId;
    type Entry = EquityIndex;
}

/// [`ReferenceKind`] catalogue for [`ListedOptionContract`].
#[derive(Debug)]
pub struct ListedOptionContractCatalogue;

impl ReferenceKind for ListedOptionContractCatalogue {
    type Key = ConventionId;
    type Entry = ListedOptionContract;
}

/// [`ReferenceKind`] catalogue for [`ListedFutureContract`].
#[derive(Debug)]
pub struct ListedFutureContractCatalogue;

impl ReferenceKind for ListedFutureContractCatalogue {
    type Key = ConventionId;
    type Entry = ListedFutureContract;
}

/// Versioned JSON document bundling equity indices, single stocks, constituent baskets, listed
/// option contracts, and listed futures contracts (`EQ01/EQ03/EQ04/AP05`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct EquityDocument {
    /// Format version, currently `1`.
    pub schema_version: u32,
    /// Published equity indices.
    pub indices: Vec<EquityIndex>,
    /// Single-stock specifications.
    #[serde(default)]
    pub stocks: Vec<SingleStock>,
    /// Optional index constituent baskets.
    #[serde(default)]
    pub constituent_baskets: Vec<IndexConstituentBasket>,
    /// Listed equity-index and single-stock option contracts.
    #[serde(default)]
    pub option_contracts: Vec<ListedOptionContract>,
    /// Listed equity-index and single-stock futures contracts.
    #[serde(default)]
    pub future_contracts: Vec<ListedFutureContract>,
}

impl EquityDocument {
    /// Parses and validates an [`EquityDocument`] from JSON text.
    ///
    /// # Errors
    ///
    /// Returns an error for malformed JSON, unsupported schema, duplicate IDs, or unknown
    /// underlying indices.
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

    /// Validates uniqueness, multipliers, and underlying cross-references.
    ///
    /// # Errors
    ///
    /// Returns an error if invariants fail.
    pub fn validate(&self) -> Result<()> {
        if self.schema_version != 1 {
            return Err(Error::InvalidSpecification(format!(
                "unsupported equity document schema {}",
                self.schema_version
            )));
        }
        let mut underlying_ids = BTreeSet::new();
        for idx in &self.indices {
            if idx.publisher.trim().is_empty() || !underlying_ids.insert(idx.id.clone()) {
                return Err(Error::InvalidSpecification(format!(
                    "invalid or duplicate equity index {}",
                    idx.id
                )));
            }
        }
        let mut stock_ids = BTreeSet::new();
        for stk in &self.stocks {
            stk.validate()?;
            if !stock_ids.insert(stk.id.clone()) || !underlying_ids.insert(stk.id.clone()) {
                return Err(Error::InvalidSpecification(format!(
                    "duplicate single stock id {}",
                    stk.id
                )));
            }
        }
        for bsk in &self.constituent_baskets {
            bsk.validate()?;
            for c in &bsk.constituents {
                if !stock_ids.contains(&c.stock_id) {
                    return Err(Error::InvalidSpecification(format!(
                        "constituent basket {} references unknown stock {}",
                        bsk.index_id, c.stock_id
                    )));
                }
            }
        }
        let mut contract_ids = BTreeSet::new();
        for opt in &self.option_contracts {
            if !opt.multiplier.is_finite()
                || opt.multiplier <= 0.0
                || !underlying_ids.contains(&opt.underlying)
                || !contract_ids.insert(opt.id.clone())
            {
                return Err(Error::InvalidSpecification(format!(
                    "invalid or duplicate listed option contract {}",
                    opt.id
                )));
            }
        }
        for fut in &self.future_contracts {
            fut.validate()?;
            if !underlying_ids.contains(&fut.underlying) || !contract_ids.insert(fut.id.clone()) {
                return Err(Error::InvalidSpecification(format!(
                    "invalid or duplicate listed future contract {}",
                    fut.id
                )));
            }
        }
        Ok(())
    }

    /// Registers all indices, single stocks, constituent baskets, option contracts, and future
    /// contracts into `builder`.
    pub fn register(&self, builder: &mut ReferenceDataBuilder) {
        for idx in &self.indices {
            builder.with_extension::<EquityIndexCatalogue>(idx.id.clone(), idx.clone());
        }
        for stk in &self.stocks {
            builder.with_extension::<SingleStockCatalogue>(stk.id.clone(), stk.clone());
        }
        for bsk in &self.constituent_baskets {
            builder.with_extension::<IndexConstituentBasketCatalogue>(
                bsk.index_id.clone(),
                bsk.clone(),
            );
        }
        for opt in &self.option_contracts {
            builder.with_extension::<ListedOptionContractCatalogue>(opt.id.clone(), opt.clone());
        }
        for fut in &self.future_contracts {
            builder.with_extension::<ListedFutureContractCatalogue>(fut.id.clone(), fut.clone());
        }
    }
}

/// Parses a standard futures contract-month code (`F/G/H/J/K/M/N/Q/U/V/X/Z` + 2-digit year, e.g.
/// `"H27"` -> `(2027, 3)`, `"Z26"` -> `(2026, 12)`).
///
/// # Errors
///
/// Returns an error if `code` is not 3 ASCII characters with a valid month letter and 2 digits.
pub fn parse_contract_month_code(code: &str) -> Result<(i32, u32)> {
    let bytes = code.trim().as_bytes();
    if bytes.len() != 3 {
        return Err(Error::InvalidSpecification(format!(
            "contract month {code:?} must have form <MONTH_LETTER><YY> such as H27"
        )));
    }
    let month = match bytes[0].to_ascii_uppercase() {
        b'F' => 1,
        b'G' => 2,
        b'H' => 3,
        b'J' => 4,
        b'K' => 5,
        b'M' => 6,
        b'N' => 7,
        b'Q' => 8,
        b'U' => 9,
        b'V' => 10,
        b'X' => 11,
        b'Z' => 12,
        _ => {
            return Err(Error::InvalidSpecification(format!(
                "invalid contract month code letter in {code:?}"
            )));
        }
    };
    let yy_str = std::str::from_utf8(&bytes[1..3])
        .map_err(|_| Error::InvalidSpecification(format!("invalid year digits in {code:?}")))?;
    let yy: i32 = yy_str
        .parse()
        .map_err(|_| Error::InvalidSpecification(format!("invalid year digits in {code:?}")))?;
    Ok((2000 + yy, month))
}

/// Resolves an [`EquityIndex`] from [`ReferenceData`].
///
/// # Errors
///
/// Returns an error if `id` is absent.
pub fn equity_index(reference_data: &ReferenceData, id: &IndexId) -> Result<Arc<EquityIndex>> {
    reference_data
        .get::<EquityIndexCatalogue>(id)
        .map_err(|err| Error::MissingData(err.to_string()))
}

/// Resolves a [`SingleStock`] from [`ReferenceData`].
///
/// # Errors
///
/// Returns an error if `id` is absent.
pub fn single_stock(reference_data: &ReferenceData, id: &IndexId) -> Result<Arc<SingleStock>> {
    reference_data
        .get::<SingleStockCatalogue>(id)
        .map_err(|err| Error::MissingData(err.to_string()))
}

/// Resolves `(currency, calendar_id, is_single_stock)` for either a registered [`EquityIndex`] or
/// a registered [`SingleStock`] (`EQ01` / `EQ02`).
///
/// # Errors
///
/// Returns [`Error::MissingData`] if `id` is neither an index nor a single stock.
pub fn equity_underlying_currency_and_calendar(
    reference_data: &ReferenceData,
    id: &IndexId,
) -> Result<(Currency, CalendarId, bool)> {
    if let Ok(idx) = reference_data.get::<EquityIndexCatalogue>(id) {
        return Ok((idx.currency, idx.calendar.clone(), false));
    }
    if let Ok(stk) = reference_data.get::<SingleStockCatalogue>(id) {
        return Ok((stk.currency, stk.calendar.clone(), true));
    }
    Err(Error::MissingData(format!(
        "equity underlying {id} not found in EquityIndexCatalogue or SingleStockCatalogue"
    )))
}

/// Resolves a [`ListedOptionContract`] from [`ReferenceData`].
///
/// # Errors
///
/// Returns an error if `id` is absent.
pub fn listed_option_contract(
    reference_data: &ReferenceData,
    id: &ConventionId,
) -> Result<Arc<ListedOptionContract>> {
    reference_data
        .get::<ListedOptionContractCatalogue>(id)
        .map_err(|err| Error::MissingData(err.to_string()))
}

/// Resolves a [`ListedFutureContract`] from [`ReferenceData`].
///
/// # Errors
///
/// Returns an error if `id` is absent.
pub fn listed_future_contract(
    reference_data: &ReferenceData,
    id: &ConventionId,
) -> Result<Arc<ListedFutureContract>> {
    reference_data
        .get::<ListedFutureContractCatalogue>(id)
        .map_err(|err| Error::MissingData(err.to_string()))
}

/// Prices a European cash-settled index option on a forward using Black-76.
///
/// `forward` and `strike` are index points, `discount_factor` is the settlement-currency discount
/// factor, `time` is volatility time in years, and the result is currency per contract including
/// the contract multiplier. No dividend or borrow assumption is inferred; the forward is an input.
///
/// # Errors
///
/// Returns an error for unsupported contract style/settlement or invalid Black inputs.
pub fn price_european_index_option<T: Real>(
    contract: &ListedOptionContract,
    forward: T,
    strike: T,
    discount_factor: T,
    volatility: T,
    time: T,
    option_type: OptionType,
) -> Result<T> {
    contract.validate_pricing()?;
    Ok(black_price(
        forward,
        strike,
        discount_factor,
        volatility,
        time,
        option_type,
    )? * T::from_f64(contract.multiplier))
}

/// A strike/expiry volatility surface associated with one listed contract.
#[derive(Debug, Clone)]
pub struct ListedOptionSurface<T: Real> {
    contract: ListedOptionContract,
    surface: VolatilitySurface<T>,
}

impl<T: Real> ListedOptionSurface<T> {
    /// Creates a surface and checks its non-decreasing total-variance calendar condition.
    ///
    /// # Errors
    ///
    /// Propagates surface construction and calendar-arbitrage errors.
    pub fn new(contract: ListedOptionContract, surface: VolatilitySurface<T>) -> Result<Self> {
        contract.validate_pricing()?;
        surface.validate_calendar_arbitrage()?;
        Ok(Self { contract, surface })
    }

    /// Returns the contract specification.
    pub fn contract(&self) -> &ListedOptionContract {
        &self.contract
    }

    /// Returns annualised volatility at an expiry and strike.
    ///
    /// # Errors
    ///
    /// Propagates interpolation-domain errors.
    pub fn volatility(&self, expiry: f64, strike: f64) -> Result<T> {
        self.surface.value(expiry, strike)
    }

    /// Prices one option using interpolated surface volatility and the contract multiplier.
    ///
    /// # Errors
    ///
    /// Propagates interpolation and Black pricing errors.
    pub fn price(
        &self,
        expiry: f64,
        forward: T,
        strike: T,
        discount_factor: T,
        option_type: OptionType,
    ) -> Result<T> {
        let volatility = self.volatility(expiry, strike.value())?;
        price_european_index_option(
            &self.contract,
            forward,
            strike,
            discount_factor,
            volatility,
            T::from_f64(expiry),
            option_type,
        )
    }
}

fn provenance(source: &str, notes: &str) -> Result<Provenance> {
    Ok(Provenance {
        source: source.into(),
        verified: Date::from_ymd(2026, 11, 21)?,
        notes: Some(notes.into()),
    })
}
