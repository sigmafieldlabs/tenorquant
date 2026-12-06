//! FX option quotation conventions, expiry cuts, and versioned FX convention catalogues (`FX01`).
//!
//! Follows Reiswich & Wystup (2010), "FX Volatility Smile Construction", *Wilmott Journal* 2(2),
//! 58–69, and Clark (2011), *Foreign Exchange Option Pricing*.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tenorquant_core::{CalendarId, Currency, Date, DayCount, Tenor};
use tenorquant_data::{
    ConventionId, ConventionVerification, CurrencyPair, Provenance, ReferenceData,
    ReferenceDataBuilder, ReferenceKind,
};
use tenorquant_market::{Error, Result, fx_settlement_date};

/// Named interbank FX option expiry cut-off time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FxExpiryCut {
    /// 10:00 New York (`NY_1000`, standard G10 interbank cut).
    Ny1000,
    /// 14:15 CET/CEST Frankfurt (`ECB_1415`, ECB reference cut).
    Ecb1415,
    /// 15:00 Tokyo (`TOK_1500`, Tokyo onshore cut).
    Tok1500,
    /// 16:00 London (`WMR_1600`, WM/Refinitiv benchmark cut).
    Wmr1600,
}

impl FxExpiryCut {
    /// Human-readable cut description.
    pub fn label(self) -> &'static str {
        match self {
            Self::Ny1000 => "10:00 New York",
            Self::Ecb1415 => "14:15 Frankfurt",
            Self::Tok1500 => "15:00 Tokyo",
            Self::Wmr1600 => "16:00 London",
        }
    }
}

/// FX option delta quotation convention (Reiswich & Wystup 2010, Section 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FxDeltaType {
    /// Unadjusted spot delta `φ D_f Φ(φ d_1)` (premium paid in domestic/quote currency, e.g. EURUSD <= 1Y).
    Spot,
    /// Unadjusted forward/driftless delta `φ Φ(φ d_1)` (premium paid in domestic/quote currency, e.g. EURUSD > 1Y).
    Forward,
    /// Premium-adjusted spot delta `φ D_f (K / F) Φ(φ d_2)` (premium paid in foreign/base currency, e.g. USDJPY <= 1Y).
    SpotPremiumAdjusted,
    /// Premium-adjusted forward delta `φ (K / F) Φ(φ d_2)` (premium paid in foreign/base currency, e.g. USDJPY > 1Y).
    ForwardPremiumAdjusted,
}

impl FxDeltaType {
    /// Whether this delta convention includes the base-currency premium adjustment `(K / F) Φ(φ d_2)`.
    pub fn is_premium_adjusted(self) -> bool {
        matches!(
            self,
            Self::SpotPremiumAdjusted | Self::ForwardPremiumAdjusted
        )
    }

    /// Whether this delta convention multiplies by the foreign discount factor `D_f`.
    pub fn is_spot_discounted(self) -> bool {
        matches!(self, Self::Spot | Self::SpotPremiumAdjusted)
    }
}

/// FX at-the-money strike convention (Reiswich & Wystup 2010, Section 2.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FxAtmType {
    /// At-the-money forward `K = F`.
    Forward,
    /// Delta-neutral straddle (`K = F exp(+0.5 σ^2 T)` unadjusted, `K = F exp(-0.5 σ^2 T)` premium-adjusted).
    DeltaNeutralStraddle,
    /// Spot-strike `K = S`.
    Spot,
}

/// FX butterfly / strangle broker quotation convention (Reiswich & Wystup 2010, Section 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FxButterflyConvention {
    /// Smile (2-vol) butterfly: `0.5 * (σ_C(Δ) + σ_P(Δ)) - σ_ATM = σ_BF`.
    Smile,
    /// Market (1-vol broker strangle) butterfly: strangle struck at flat vol `σ_ATM + σ_BF` equals
    /// sum of smile-priced call and put at those strikes.
    MarketStrangle,
}

/// Interbank FX option quotation convention for one currency pair across short and long tenors.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FxOptionConvention {
    /// Convention identifier (e.g. `FX.EURUSD.OPT`, `FX.USDJPY.OPT`).
    pub id: ConventionId,
    /// Underlying currency pair (`base` = foreign, `quote` = domestic).
    pub pair: CurrencyPair,
    /// Premium currency (`pair.quote` for USD-quoted pairs like EURUSD; `pair.base` for USD-base pairs like USDJPY).
    pub premium_currency: Currency,
    /// Standard expiry cut-off time.
    pub cut: FxExpiryCut,
    /// Calendar used to validate/roll option expiry dates.
    pub expiry_calendar: CalendarId,
    /// Volatility time day-count convention (standard FX interbank is `Act365F`).
    pub volatility_day_count: DayCount,
    /// Tenor boundary up to which `short_delta_type` applies (conventionally `1Y`; strictly longer tenors use `long_delta_type`).
    pub short_end_cutoff: Tenor,
    /// Delta convention at or inside `short_end_cutoff` (typically `Spot` or `SpotPremiumAdjusted`).
    pub short_delta_type: FxDeltaType,
    /// Delta convention beyond `short_end_cutoff` (typically `Forward` or `ForwardPremiumAdjusted`).
    pub long_delta_type: FxDeltaType,
    /// ATM strike convention up to `short_end_cutoff` (`DeltaNeutralStraddle` for G10).
    pub atm_type: FxAtmType,
    /// Broker butterfly convention.
    pub butterfly_convention: FxButterflyConvention,
    /// Verification status.
    #[serde(default)]
    pub status: ConventionVerification,
    /// Primary-source and verification metadata.
    pub provenance: Provenance,
}

impl FxOptionConvention {
    /// Validates convention fields (`premium_currency` must equal `pair.base` or `pair.quote`).
    ///
    /// # Errors
    ///
    /// Returns an error if `premium_currency` is neither currency of `pair`.
    pub fn validate(&self) -> Result<()> {
        if self.premium_currency != self.pair.base && self.premium_currency != self.pair.quote {
            return Err(Error::InvalidSpecification(format!(
                "FX option convention {} premium_currency {} must be {} or {}",
                self.id, self.premium_currency, self.pair.base, self.pair.quote
            )));
        }
        Ok(())
    }

    /// Selects the active [`FxDeltaType`] for an expiry `date` given `valuation` date.
    ///
    /// # Errors
    ///
    /// Propagates tenor arithmetic errors.
    pub fn delta_type_for_expiry(&self, valuation: Date, expiry: Date) -> Result<FxDeltaType> {
        let cutoff_date = self.short_end_cutoff.add_to(valuation)?;
        if expiry <= cutoff_date {
            Ok(self.short_delta_type)
        } else {
            Ok(self.long_delta_type)
        }
    }

    /// Resolves `(expiry_date, delivery_date)` for an FX option `tenor` from `trade_date`:
    /// first computes `spot_date`, advances `delivery` by `tenor` on the pair settlement calendar,
    /// and backs off `spot_lag` business days (or advances `trade_date` by `tenor` and settles
    /// `spot_lag` business days later). Here we follow standard spot-lag delivery from `expiry`:
    /// `expiry` is `tenor` from `trade_date` adjusted by Following on `expiry_calendar`, and
    /// `delivery` is the pair's spot settlement date from `expiry`.
    ///
    /// # Errors
    ///
    /// Propagates calendar or FX pair convention errors.
    pub fn dates_for_tenor(
        &self,
        trade_date: Date,
        tenor: Tenor,
        reference_data: &ReferenceData,
    ) -> Result<(Date, Date)> {
        let exp_cal = reference_data.calendar(&self.expiry_calendar)?;
        let unadj_expiry = match tenor {
            Tenor::Overnight => exp_cal.next_business_day(trade_date)?,
            other => other.add_to(trade_date)?,
        };
        let expiry = exp_cal.adjust(
            unadj_expiry,
            tenorquant_core::BusinessDayConvention::ModifiedFollowing,
        )?;
        let delivery = fx_settlement_date(reference_data, &self.pair, expiry)?;
        Ok((expiry, delivery))
    }
}

/// [`ReferenceKind`] catalogue for [`FxOptionConvention`].
#[derive(Debug)]
pub struct FxOptionConventionCatalogue;

impl ReferenceKind for FxOptionConventionCatalogue {
    type Key = ConventionId;
    type Entry = FxOptionConvention;
}

/// Versioned JSON document bundling FX option conventions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FxDocument {
    /// Format version, currently `1`.
    pub schema_version: u32,
    /// FX option conventions.
    pub option_conventions: Vec<FxOptionConvention>,
}

impl FxDocument {
    /// Parses and validates a versioned [`FxDocument`] from JSON text.
    ///
    /// # Errors
    ///
    /// Returns an error for malformed JSON, unsupported `schema_version`, duplicate IDs, or
    /// invalid convention entries.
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

    /// Validates schema version, uniqueness, and convention invariants.
    ///
    /// # Errors
    ///
    /// Returns an error if `schema_version != 1`, IDs collide, or any entry is invalid.
    pub fn validate(&self) -> Result<()> {
        if self.schema_version != 1 {
            return Err(Error::InvalidSpecification(format!(
                "unsupported FX document schema {}",
                self.schema_version
            )));
        }
        let mut ids = std::collections::BTreeSet::new();
        for conv in &self.option_conventions {
            conv.validate()?;
            if !ids.insert(conv.id.clone()) {
                return Err(Error::InvalidSpecification(format!(
                    "duplicate FX option convention {}",
                    conv.id
                )));
            }
        }
        Ok(())
    }

    /// Registers all FX option conventions into `builder`.
    pub fn register(&self, builder: &mut ReferenceDataBuilder) {
        for conv in &self.option_conventions {
            builder.with_extension::<FxOptionConventionCatalogue>(conv.id.clone(), conv.clone());
        }
    }
}

/// Looks up an [`FxOptionConvention`] in [`ReferenceData`].
///
/// # Errors
///
/// Returns an error if `id` is absent.
pub fn fx_option_convention(
    reference_data: &ReferenceData,
    id: &ConventionId,
) -> Result<Arc<FxOptionConvention>> {
    reference_data
        .get::<FxOptionConventionCatalogue>(id)
        .map_err(|err| Error::MissingData(err.to_string()))
}
