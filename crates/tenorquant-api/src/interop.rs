//! Pure-library, zero-I/O product interoperability (`AN02` / `AP01`–`AP04`): versioned
//! [`TradeEnvelope`] / [`BookEnvelope`] JSON import & export (`schema/trade-envelope.schema.json`),
//! ISDA / FINOS Common Domain Model (`CDM`) JSON subset import (`import_cdm_trade_json`), and
//! pure-Rust FpML 5.x XML subset import (`import_fpml_trade_xml`).
//!
//! Deliberately excludes any trade-booking workflow, lifecycle database, or workstation state
//! (`D22` / `ADR-0021`).

use serde::{Deserialize, Serialize};
use tenorquant_core::{Date, DayCount, Frequency};

use crate::trade::TradeKind;
use crate::{
    Book, Error, ModelTemplate, Result, StructuredTemplate, SwaptionSettlement, Trade,
    TradeMetadata, ValidationReport,
};

/// Current schema version for [`TradeEnvelope`] and [`BookEnvelope`].
pub const TRADE_ENVELOPE_SCHEMA_VERSION: u32 = 1;

/// Serializable desk, strategy, counterparty, and CSA metadata inside [`TradeEnvelope`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TradeMetadataSpec {
    /// Trading desk identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub desk: Option<String>,
    /// Strategy tag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strategy: Option<String>,
    /// Legal counterparty code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counterparty: Option<String>,
    /// CSA / collateral agreement identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub csa: Option<String>,
}

impl From<&TradeMetadata> for TradeMetadataSpec {
    fn from(m: &TradeMetadata) -> Self {
        Self {
            desk: m.desk.clone(),
            strategy: m.strategy.clone(),
            counterparty: m.counterparty.clone(),
            csa: m.csa.clone(),
        }
    }
}

impl From<TradeMetadataSpec> for TradeMetadata {
    fn from(s: TradeMetadataSpec) -> Self {
        Self {
            desk: s.desk,
            strategy: s.strategy,
            counterparty: s.counterparty,
            csa: s.csa,
        }
    }
}

/// Versioned economic payload inside a [`TradeEnvelope`] (`AN02` / `ADR-0021`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TradePayloadSpec {
    /// Overnight indexed swap (`"USD.SOFR.OIS"`, `"EUR.ESTR.OIS"`, etc.).
    Ois {
        /// Convention ID.
        convention: String,
        /// Tenor string (`"5Y"`, `"10Y"`).
        tenor: String,
        /// Principal notional.
        notional: f64,
        /// Fixed rate (`None` = par at market valuation).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fixed_rate: Option<f64>,
        /// Pay-fixed (`true`) vs receive-fixed (`false`).
        pay_fixed: bool,
        /// Optional trade date override.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
        /// Optional CCP clearing profile ID.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clearing_profile: Option<String>,
    },
    /// Forward rate agreement.
    Fra {
        /// Convention ID.
        convention: String,
        /// Start tenor (`"3M"`).
        start_tenor: String,
        /// Length tenor (`"3M"`).
        length_tenor: String,
        /// Principal notional.
        notional: f64,
        /// Fixed FRA rate.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fixed_rate: Option<f64>,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Fixed-rate bond.
    FixedBond {
        /// Currency code.
        currency: String,
        /// Issue date.
        issue_date: Date,
        /// Maturity date.
        maturity_date: Date,
        /// Annual coupon rate.
        coupon_rate: f64,
        /// Face notional.
        notional: f64,
        /// Coupon frequency.
        frequency: Frequency,
        /// Accrual day count.
        day_count: DayCount,
    },
    /// Deliverable FX forward.
    FxForward {
        /// Currency pair (`"EURUSD"` or `"EUR/USD"`).
        pair: String,
        /// Settlement date or tenor (`"6M"`, `"2026-07-15"`).
        settlement_or_tenor: String,
        /// Base-currency notional.
        base_notional: f64,
        /// Contracted forward rate (`None` = par outright).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fixed_forward: Option<f64>,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Deliverable FX swap.
    FxSwap {
        /// Currency pair.
        pair: String,
        /// Near leg tenor.
        near_tenor: String,
        /// Far leg tenor.
        far_tenor: String,
        /// Base-currency notional.
        base_notional: f64,
        /// Near exchange rate.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        near_rate: Option<f64>,
        /// Far exchange rate.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        far_rate: Option<f64>,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Interdealer RFR/RFR cross-currency swap.
    CrossCurrencySwap {
        /// Base-currency OIS convention (`"EUR.ESTR.OIS"`).
        base_ois_convention: String,
        /// Quote-currency OIS convention (`"USD.SOFR.OIS"`).
        quote_ois_convention: String,
        /// Swap tenor (`"5Y"`).
        tenor: String,
        /// Base-currency notional.
        base_notional: f64,
        /// Base-leg spread (`None` = par basis).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base_spread: Option<f64>,
        /// Initial FX rate (`None` = current spot).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        initial_fx_rate: Option<f64>,
        /// Pay base leg (`true`) vs receive base leg (`false`).
        pay_base: bool,
        /// Clearing/interdealer settlement profile.
        clearing_profile: String,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// ISDA standard quarterly IMM single-name CDS.
    StandardCds {
        /// Canonical credit key (`"ACME.SNRFOR.USD.XR14"`).
        credit_id: String,
        /// Maturity date or tenor (`"5Y"`).
        maturity_or_tenor: String,
        /// Protected notional.
        notional: f64,
        /// Running coupon decimal (`0.01` = 100bp).
        coupon: f64,
        /// Assumed recovery rate in `[0, 1)`.
        recovery_rate: f64,
        /// Protection buyer (`true`) vs seller (`false`).
        protection_buyer: bool,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// European swaption.
    Swaption {
        /// Underlying OIS convention.
        convention: String,
        /// Option expiry tenor (`"1Y"`).
        expiry_tenor: String,
        /// Underlying swap tenor (`"5Y"`).
        swap_tenor: String,
        /// Underlying notional.
        notional: f64,
        /// Strike rate (`None` = ATM).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        strike: Option<f64>,
        /// Payer (`true`) vs receiver (`false`).
        payer: bool,
        /// Long (`true`) vs short (`false`).
        long: bool,
        /// Settlement convention.
        settlement: SwaptionSettlement,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// European FX vanilla option.
    FxOption {
        /// Currency pair.
        pair: String,
        /// Expiry date or tenor (`"6M"`).
        expiry_or_tenor: String,
        /// Strike FX rate.
        strike: f64,
        /// Base-currency notional.
        base_notional: f64,
        /// Call (`true`) vs Put (`false`) on base currency.
        call: bool,
        /// Optional settlement currency override.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settlement_currency: Option<String>,
        /// Optional flat volatility override.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        volatility: Option<f64>,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// OTC cash-settled equity/single-stock forward (`EQ03` / `AP05`).
    IndexForward {
        /// Equity index or single-stock identifier (`"SPX"`, `"AAPL"`).
        index: String,
        /// Expiry date or tenor (`"6M"`, `"2027-06-18"`).
        expiry_or_tenor: String,
        /// Forward strike price.
        strike: f64,
        /// Multiplier / share count (`> 0`).
        multiplier: f64,
        /// Long (`true`) vs short (`false`).
        long: bool,
        /// Optional cash settlement date override.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        settlement_date: Option<Date>,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Exchange-listed equity-index future (`EQ03` / `AP05`).
    IndexFuture {
        /// Contract specification ID (`"CME.ES.FUT"`, `"HKEX.HSI.FUT"`).
        contract_id: String,
        /// Expiry date or contract-month code (`"Z27"`).
        expiry_or_month: String,
        /// Trade futures price (`> 0`).
        quoted_price: f64,
        /// Number of contracts (`> 0`).
        contracts: f64,
        /// Long (`true`) vs short (`false`).
        long: bool,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Exchange-listed European equity-index option (`EQ04` / `AP05`).
    IndexOption {
        /// Contract specification ID (`"CBOE.SPX.OPT"`, `"HKEX.HSI.OPT"`).
        contract_id: String,
        /// Expiry date or contract-month code.
        expiry_or_month: String,
        /// Option strike (`> 0`).
        strike: f64,
        /// Call (`true`) vs Put (`false`).
        call: bool,
        /// Number of contracts (`> 0`).
        contracts: f64,
        /// Long (`true`) vs short (`false`).
        long: bool,
        /// Optional flat Black-76 volatility override.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        volatility: Option<f64>,
        /// Optional trade date.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trade_date: Option<Date>,
    },
    /// Structured rates, FX, credit, equity, commodity, or hybrid template (`AP02`–`AP07`).
    Structured {
        /// Structured product template.
        template: Box<StructuredTemplate>,
        /// Associated model templates.
        #[serde(default)]
        models: Vec<ModelTemplate>,
    },
}

/// Versioned single-trade portability envelope (`schema/trade-envelope.schema.json`, `AN02`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TradeEnvelope {
    /// Schema version (`1`).
    pub schema_version: u32,
    /// Unique trade identifier.
    pub trade_id: String,
    /// Position quantity multiplier (`1.0` default).
    pub quantity: f64,
    /// Optional explicit reporting-currency conversion pair (`"EUR/USD"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversion_pair: Option<String>,
    /// Desk, strategy, counterparty, and CSA tags.
    #[serde(default)]
    pub metadata: TradeMetadataSpec,
    /// Economic product payload.
    pub payload: TradePayloadSpec,
}

impl TradeEnvelope {
    /// Serializes this [`TradeEnvelope`] to pretty-printed JSON.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] if serialization fails.
    pub fn to_json(&self) -> Result<String> {
        serde_json::to_string_pretty(self).map_err(|e| {
            let mut r = ValidationReport::new();
            r.push("trade_envelope", e.to_string());
            Error::Validation(r)
        })
    }

    /// Exports a convention-backed [`Trade`] into a portable [`TradeEnvelope`].
    ///
    /// Type-erased `Trade::from_instrument` custom closures cannot be serialized without a
    /// [`StructuredTemplate`] and return [`Error::Validation`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] if `trade` wraps an opaque custom Rust closure.
    pub fn from_trade(trade: &Trade) -> Result<Self> {
        let payload = match trade.kind() {
            TradeKind::Ois {
                convention,
                tenor,
                notional,
                fixed_rate,
                pay_fixed,
                trade_date,
                clearing_profile,
            } => TradePayloadSpec::Ois {
                convention: convention.clone(),
                tenor: tenor.clone(),
                notional: *notional,
                fixed_rate: *fixed_rate,
                pay_fixed: *pay_fixed,
                trade_date: *trade_date,
                clearing_profile: clearing_profile.clone(),
            },
            TradeKind::Fra {
                convention,
                start_tenor,
                length_tenor,
                notional,
                fixed_rate,
                trade_date,
            } => TradePayloadSpec::Fra {
                convention: convention.clone(),
                start_tenor: start_tenor.clone(),
                length_tenor: length_tenor.clone(),
                notional: *notional,
                fixed_rate: *fixed_rate,
                trade_date: *trade_date,
            },
            TradeKind::FixedBond {
                currency,
                issue_date,
                maturity_date,
                coupon_rate,
                notional,
                frequency,
                day_count,
            } => TradePayloadSpec::FixedBond {
                currency: currency.clone(),
                issue_date: *issue_date,
                maturity_date: *maturity_date,
                coupon_rate: *coupon_rate,
                notional: *notional,
                frequency: *frequency,
                day_count: *day_count,
            },
            TradeKind::FxForward {
                pair,
                settlement_or_tenor,
                base_notional,
                fixed_forward,
                trade_date,
            } => TradePayloadSpec::FxForward {
                pair: pair.clone(),
                settlement_or_tenor: settlement_or_tenor.clone(),
                base_notional: *base_notional,
                fixed_forward: *fixed_forward,
                trade_date: *trade_date,
            },
            TradeKind::FxSwap {
                pair,
                near_tenor,
                far_tenor,
                base_notional,
                near_rate,
                far_rate,
                trade_date,
            } => TradePayloadSpec::FxSwap {
                pair: pair.clone(),
                near_tenor: near_tenor.clone(),
                far_tenor: far_tenor.clone(),
                base_notional: *base_notional,
                near_rate: *near_rate,
                far_rate: *far_rate,
                trade_date: *trade_date,
            },
            TradeKind::CrossCurrencySwap {
                base_ois_convention,
                quote_ois_convention,
                tenor,
                base_notional,
                base_spread,
                initial_fx_rate,
                pay_base,
                clearing_profile,
                trade_date,
            } => TradePayloadSpec::CrossCurrencySwap {
                base_ois_convention: base_ois_convention.clone(),
                quote_ois_convention: quote_ois_convention.clone(),
                tenor: tenor.clone(),
                base_notional: *base_notional,
                base_spread: *base_spread,
                initial_fx_rate: *initial_fx_rate,
                pay_base: *pay_base,
                clearing_profile: clearing_profile.clone(),
                trade_date: *trade_date,
            },
            TradeKind::StandardCds {
                credit_id,
                maturity_or_tenor,
                notional,
                coupon,
                recovery_rate,
                protection_buyer,
                trade_date,
            } => TradePayloadSpec::StandardCds {
                credit_id: credit_id.clone(),
                maturity_or_tenor: maturity_or_tenor.clone(),
                notional: *notional,
                coupon: *coupon,
                recovery_rate: *recovery_rate,
                protection_buyer: *protection_buyer,
                trade_date: *trade_date,
            },
            TradeKind::Swaption {
                convention,
                expiry_tenor,
                swap_tenor,
                notional,
                strike,
                payer,
                long,
                settlement,
                trade_date,
            } => TradePayloadSpec::Swaption {
                convention: convention.clone(),
                expiry_tenor: expiry_tenor.clone(),
                swap_tenor: swap_tenor.clone(),
                notional: *notional,
                strike: *strike,
                payer: *payer,
                long: *long,
                settlement: *settlement,
                trade_date: *trade_date,
            },
            TradeKind::FxOption {
                pair,
                expiry_or_tenor,
                strike,
                base_notional,
                call,
                settlement_currency,
                volatility,
                trade_date,
            } => TradePayloadSpec::FxOption {
                pair: pair.clone(),
                expiry_or_tenor: expiry_or_tenor.clone(),
                strike: *strike,
                base_notional: *base_notional,
                call: *call,
                settlement_currency: settlement_currency.clone(),
                volatility: *volatility,
                trade_date: *trade_date,
            },
            TradeKind::IndexForward {
                index,
                expiry_or_tenor,
                strike,
                multiplier,
                long,
                settlement_date,
                trade_date,
            } => TradePayloadSpec::IndexForward {
                index: index.clone(),
                expiry_or_tenor: expiry_or_tenor.clone(),
                strike: *strike,
                multiplier: *multiplier,
                long: *long,
                settlement_date: *settlement_date,
                trade_date: *trade_date,
            },
            TradeKind::IndexFuture {
                contract_id,
                expiry_or_month,
                quoted_price,
                contracts,
                long,
                trade_date,
            } => TradePayloadSpec::IndexFuture {
                contract_id: contract_id.clone(),
                expiry_or_month: expiry_or_month.clone(),
                quoted_price: *quoted_price,
                contracts: *contracts,
                long: *long,
                trade_date: *trade_date,
            },
            TradeKind::IndexOption {
                contract_id,
                expiry_or_month,
                strike,
                call,
                contracts,
                long,
                volatility,
                trade_date,
            } => TradePayloadSpec::IndexOption {
                contract_id: contract_id.clone(),
                expiry_or_month: expiry_or_month.clone(),
                strike: *strike,
                call: *call,
                contracts: *contracts,
                long: *long,
                volatility: *volatility,
                trade_date: *trade_date,
            },
            TradeKind::Custom {
                structured: Some(boxed),
                ..
            } => TradePayloadSpec::Structured {
                template: Box::new(boxed.0.clone()),
                models: boxed.1.clone(),
            },
            _ => {
                let mut r = ValidationReport::new();
                r.push(
                    "trade.kind",
                    format!(
                        "trade {:?} uses an unserializable custom or specialised TradeKind; use TradePayloadSpec::Structured for custom payoffs",
                        trade.id()
                    ),
                );
                return Err(Error::Validation(r));
            }
        };

        Ok(Self {
            schema_version: TRADE_ENVELOPE_SCHEMA_VERSION,
            trade_id: trade.id().to_owned(),
            quantity: trade.quantity(),
            conversion_pair: trade
                .conversion()
                .map(|p| format!("{}/{}", p.base, p.quote)),
            metadata: TradeMetadataSpec::from(trade.metadata()),
            payload,
        })
    }

    /// Validates schema version and converts this [`TradeEnvelope`] into an immutable [`Trade`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::Validation`] if `schema_version != 1`, `trade_id` is empty, `quantity` is
    /// non-finite, or payload validation fails.
    pub fn into_trade(self) -> Result<Trade> {
        let mut report = ValidationReport::new();
        if self.schema_version != TRADE_ENVELOPE_SCHEMA_VERSION {
            report.push(
                "schema_version",
                format!(
                    "unsupported TradeEnvelope schema_version {} (expected {})",
                    self.schema_version, TRADE_ENVELOPE_SCHEMA_VERSION
                ),
            );
        }
        if self.trade_id.trim().is_empty() {
            report.push("trade_id", "trade_id cannot be empty");
        }
        if !self.quantity.is_finite() {
            report.push("quantity", "quantity must be finite");
        }
        let conv = match &self.conversion_pair {
            Some(s) => match crate::conventions::parse_currency_pair(s) {
                Ok(p) => Some(p),
                Err(msg) => {
                    report.push("conversion_pair", msg);
                    None
                }
            },
            None => None,
        };
        if !report.is_empty() {
            return Err(Error::Validation(report));
        }

        let meta = TradeMetadata::from(self.metadata);
        let id = self.trade_id;
        let qty = self.quantity;

        match self.payload {
            TradePayloadSpec::Structured { template, models } => {
                let built = Trade::structured(*template, models)?.build()?;
                Ok(Trade::from_parts(
                    id,
                    qty,
                    conv,
                    Vec::new(),
                    meta,
                    built.kind().clone(),
                ))
            }
            other => {
                let kind = match other {
                    TradePayloadSpec::Ois {
                        convention,
                        tenor,
                        notional,
                        fixed_rate,
                        pay_fixed,
                        trade_date,
                        clearing_profile,
                    } => TradeKind::Ois {
                        convention,
                        tenor,
                        notional,
                        fixed_rate,
                        pay_fixed,
                        trade_date,
                        clearing_profile,
                    },
                    TradePayloadSpec::Fra {
                        convention,
                        start_tenor,
                        length_tenor,
                        notional,
                        fixed_rate,
                        trade_date,
                    } => TradeKind::Fra {
                        convention,
                        start_tenor,
                        length_tenor,
                        notional,
                        fixed_rate,
                        trade_date,
                    },
                    TradePayloadSpec::FixedBond {
                        currency,
                        issue_date,
                        maturity_date,
                        coupon_rate,
                        notional,
                        frequency,
                        day_count,
                    } => TradeKind::FixedBond {
                        currency,
                        issue_date,
                        maturity_date,
                        coupon_rate,
                        notional,
                        frequency,
                        day_count,
                    },
                    TradePayloadSpec::FxForward {
                        pair,
                        settlement_or_tenor,
                        base_notional,
                        fixed_forward,
                        trade_date,
                    } => TradeKind::FxForward {
                        pair,
                        settlement_or_tenor,
                        base_notional,
                        fixed_forward,
                        trade_date,
                    },
                    TradePayloadSpec::FxSwap {
                        pair,
                        near_tenor,
                        far_tenor,
                        base_notional,
                        near_rate,
                        far_rate,
                        trade_date,
                    } => TradeKind::FxSwap {
                        pair,
                        near_tenor,
                        far_tenor,
                        base_notional,
                        near_rate,
                        far_rate,
                        trade_date,
                    },
                    TradePayloadSpec::CrossCurrencySwap {
                        base_ois_convention,
                        quote_ois_convention,
                        tenor,
                        base_notional,
                        base_spread,
                        initial_fx_rate,
                        pay_base,
                        clearing_profile,
                        trade_date,
                    } => TradeKind::CrossCurrencySwap {
                        base_ois_convention,
                        quote_ois_convention,
                        tenor,
                        base_notional,
                        base_spread,
                        initial_fx_rate,
                        pay_base,
                        clearing_profile,
                        trade_date,
                    },
                    TradePayloadSpec::StandardCds {
                        credit_id,
                        maturity_or_tenor,
                        notional,
                        coupon,
                        recovery_rate,
                        protection_buyer,
                        trade_date,
                    } => TradeKind::StandardCds {
                        credit_id,
                        maturity_or_tenor,
                        notional,
                        coupon,
                        recovery_rate,
                        protection_buyer,
                        trade_date,
                    },
                    TradePayloadSpec::Swaption {
                        convention,
                        expiry_tenor,
                        swap_tenor,
                        notional,
                        strike,
                        payer,
                        long,
                        settlement,
                        trade_date,
                    } => TradeKind::Swaption {
                        convention,
                        expiry_tenor,
                        swap_tenor,
                        notional,
                        strike,
                        payer,
                        long,
                        settlement,
                        trade_date,
                    },
                    TradePayloadSpec::FxOption {
                        pair,
                        expiry_or_tenor,
                        strike,
                        base_notional,
                        call,
                        settlement_currency,
                        volatility,
                        trade_date,
                    } => TradeKind::FxOption {
                        pair,
                        expiry_or_tenor,
                        strike,
                        base_notional,
                        call,
                        settlement_currency,
                        volatility,
                        trade_date,
                    },
                    TradePayloadSpec::IndexForward {
                        index,
                        expiry_or_tenor,
                        strike,
                        multiplier,
                        long,
                        settlement_date,
                        trade_date,
                    } => TradeKind::IndexForward {
                        index,
                        expiry_or_tenor,
                        strike,
                        multiplier,
                        long,
                        settlement_date,
                        trade_date,
                    },
                    TradePayloadSpec::IndexFuture {
                        contract_id,
                        expiry_or_month,
                        quoted_price,
                        contracts,
                        long,
                        trade_date,
                    } => TradeKind::IndexFuture {
                        contract_id,
                        expiry_or_month,
                        quoted_price,
                        contracts,
                        long,
                        trade_date,
                    },
                    TradePayloadSpec::IndexOption {
                        contract_id,
                        expiry_or_month,
                        strike,
                        call,
                        contracts,
                        long,
                        volatility,
                        trade_date,
                    } => TradeKind::IndexOption {
                        contract_id,
                        expiry_or_month,
                        strike,
                        call,
                        contracts,
                        long,
                        volatility,
                        trade_date,
                    },
                    TradePayloadSpec::Structured { .. } => {
                        return Err(Error::Validation(ValidationReport::new()));
                    }
                };
                Ok(Trade::from_parts(id, qty, conv, Vec::new(), meta, kind))
            }
        }
    }
}

/// Versioned multi-trade [`Book`] envelope (`AN02`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct BookEnvelope {
    /// Schema version (`1`).
    pub schema_version: u32,
    /// Ordered trade envelopes.
    pub trades: Vec<TradeEnvelope>,
}

/// Exports a single [`Trade`] to pretty-printed versioned [`TradeEnvelope`] JSON (`AN02`).
///
/// # Errors
///
/// Propagates validation or serialization errors.
pub fn export_trade_json(trade: &Trade) -> Result<String> {
    let env = TradeEnvelope::from_trade(trade)?;
    serde_json::to_string_pretty(&env).map_err(|e| {
        let mut r = ValidationReport::new();
        r.push("trade_envelope", e.to_string());
        Error::Validation(r)
    })
}

/// Imports and validates a single [`Trade`] from [`TradeEnvelope`] JSON (`AN02`).
///
/// # Errors
///
/// Returns [`Error::Validation`] on malformed JSON, unsupported schema version, or invalid fields.
pub fn import_trade_json(json: &str) -> Result<Trade> {
    let env: TradeEnvelope = serde_json::from_str(json).map_err(|e| {
        let mut r = ValidationReport::new();
        r.push("trade_envelope", e.to_string());
        Error::Validation(r)
    })?;
    env.into_trade()
}

/// Exports an entire [`Book`] to pretty-printed versioned [`BookEnvelope`] JSON (`AN02`).
///
/// # Errors
///
/// Propagates trade export errors.
pub fn export_book_json(book: &Book) -> Result<String> {
    let mut trades = Vec::with_capacity(book.len());
    for t in book.trades() {
        trades.push(TradeEnvelope::from_trade(t)?);
    }
    let env = BookEnvelope {
        schema_version: TRADE_ENVELOPE_SCHEMA_VERSION,
        trades,
    };
    serde_json::to_string_pretty(&env).map_err(|e| {
        let mut r = ValidationReport::new();
        r.push("book_envelope", e.to_string());
        Error::Validation(r)
    })
}

/// Imports and validates an entire [`Book`] from [`BookEnvelope`] JSON (`AN02`).
///
/// # Errors
///
/// Returns [`Error::Validation`] on malformed JSON, schema mismatch, or duplicate trade IDs.
pub fn import_book_json(json: &str) -> Result<Book> {
    let env: BookEnvelope = serde_json::from_str(json).map_err(|e| {
        let mut r = ValidationReport::new();
        r.push("book_envelope", e.to_string());
        Error::Validation(r)
    })?;
    if env.schema_version != TRADE_ENVELOPE_SCHEMA_VERSION {
        let mut r = ValidationReport::new();
        r.push(
            "schema_version",
            format!(
                "unsupported BookEnvelope schema_version {} (expected {})",
                env.schema_version, TRADE_ENVELOPE_SCHEMA_VERSION
            ),
        );
        return Err(Error::Validation(r));
    }
    let mut out = Vec::with_capacity(env.trades.len());
    for te in env.trades {
        out.push(te.into_trade()?);
    }
    Book::new(out)
}

// ---------------------------------------------------------------------------
// ISDA / FINOS Common Domain Model (`CDM`) JSON Subset Importer (`AN02`)
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CdmTradeDocument {
    trade_id: String,
    #[serde(default)]
    trade_date: Option<Date>,
    #[serde(default)]
    counterparty: Option<String>,
    payout: CdmPayoutSpec,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "payoutType", rename_all = "camelCase")]
enum CdmPayoutSpec {
    #[serde(rename_all = "camelCase")]
    InterestRateSwap {
        convention: String,
        tenor: String,
        notional: f64,
        fixed_rate: f64,
        pay_fixed: bool,
    },
    #[serde(rename_all = "camelCase")]
    CrossCurrencySwap {
        base_ois_convention: String,
        quote_ois_convention: String,
        tenor: String,
        base_notional: f64,
        base_spread: f64,
        pay_base: bool,
    },
    #[serde(rename_all = "camelCase")]
    FxForward {
        pair: String,
        settlement_or_tenor: String,
        base_notional: f64,
        forward_rate: f64,
    },
    #[serde(rename_all = "camelCase")]
    CreditDefaultSwap {
        credit_id: String,
        maturity_or_tenor: String,
        notional: f64,
        running_coupon: f64,
        #[serde(default = "default_cds_recovery")]
        recovery_rate: f64,
        protection_buyer: bool,
    },
}

fn default_cds_recovery() -> f64 {
    0.40
}

/// Imports a validated [`Trade`] from an ISDA / FINOS Common Domain Model (`CDM`) JSON subset
/// document (`AN02`), covering `interestRateSwap`, `crossCurrencySwap`, `fxForward`, and
/// `creditDefaultSwap` payouts with zero external I/O or booking side-effects.
///
/// # Errors
///
/// Returns [`Error::Validation`] on malformed JSON, empty `tradeId`, non-positive notionals, or
/// unsupported payout structures.
pub fn import_cdm_trade_json(cdm_json: &str) -> Result<Trade> {
    if cdm_json.len() > 1_048_576 {
        let mut r = ValidationReport::new();
        r.push("cdm_json", "CDM JSON payload exceeds 1 MiB safety limit");
        return Err(Error::Validation(r));
    }
    let doc: CdmTradeDocument = serde_json::from_str(cdm_json).map_err(|e| {
        let mut r = ValidationReport::new();
        r.push("cdm_json", e.to_string());
        Error::Validation(r)
    })?;

    if doc.trade_id.trim().is_empty() {
        let mut r = ValidationReport::new();
        r.push("tradeId", "CDM tradeId cannot be empty");
        return Err(Error::Validation(r));
    }

    let meta = TradeMetadataSpec {
        desk: None,
        strategy: None,
        counterparty: doc.counterparty,
        csa: None,
    };

    let payload = match doc.payout {
        CdmPayoutSpec::InterestRateSwap {
            convention,
            tenor,
            notional,
            fixed_rate,
            pay_fixed,
        } => {
            if !notional.is_finite() || notional <= 0.0 || !fixed_rate.is_finite() {
                let mut r = ValidationReport::new();
                r.push(
                    "payout",
                    "IRS notional must be positive and fixedRate finite",
                );
                return Err(Error::Validation(r));
            }
            TradePayloadSpec::Ois {
                convention,
                tenor,
                notional,
                fixed_rate: Some(fixed_rate),
                pay_fixed,
                trade_date: doc.trade_date,
                clearing_profile: None,
            }
        }
        CdmPayoutSpec::CrossCurrencySwap {
            base_ois_convention,
            quote_ois_convention,
            tenor,
            base_notional,
            base_spread,
            pay_base,
        } => {
            if !base_notional.is_finite() || base_notional <= 0.0 || !base_spread.is_finite() {
                let mut r = ValidationReport::new();
                r.push(
                    "payout",
                    "XCS baseNotional must be positive and baseSpread finite",
                );
                return Err(Error::Validation(r));
            }
            TradePayloadSpec::CrossCurrencySwap {
                base_ois_convention,
                quote_ois_convention,
                tenor,
                base_notional,
                base_spread: Some(base_spread),
                initial_fx_rate: None,
                pay_base,
                clearing_profile: "INTERDEALER.RFR.XCS.2D".into(),
                trade_date: doc.trade_date,
            }
        }
        CdmPayoutSpec::FxForward {
            pair,
            settlement_or_tenor,
            base_notional,
            forward_rate,
        } => {
            if !base_notional.is_finite()
                || base_notional <= 0.0
                || !forward_rate.is_finite()
                || forward_rate <= 0.0
            {
                let mut r = ValidationReport::new();
                r.push(
                    "payout",
                    "FX forward baseNotional and forwardRate must be positive",
                );
                return Err(Error::Validation(r));
            }
            TradePayloadSpec::FxForward {
                pair,
                settlement_or_tenor,
                base_notional,
                fixed_forward: Some(forward_rate),
                trade_date: doc.trade_date,
            }
        }
        CdmPayoutSpec::CreditDefaultSwap {
            credit_id,
            maturity_or_tenor,
            notional,
            running_coupon,
            recovery_rate,
            protection_buyer,
        } => {
            if !notional.is_finite()
                || notional <= 0.0
                || !running_coupon.is_finite()
                || running_coupon < 0.0
                || !(0.0..1.0).contains(&recovery_rate)
            {
                let mut r = ValidationReport::new();
                r.push(
                    "payout",
                    "invalid CDS notional, runningCoupon, or recoveryRate",
                );
                return Err(Error::Validation(r));
            }
            TradePayloadSpec::StandardCds {
                credit_id,
                maturity_or_tenor,
                notional,
                coupon: running_coupon,
                recovery_rate,
                protection_buyer,
                trade_date: doc.trade_date,
            }
        }
    };

    TradeEnvelope {
        schema_version: TRADE_ENVELOPE_SCHEMA_VERSION,
        trade_id: doc.trade_id,
        quantity: 1.0,
        conversion_pair: None,
        metadata: meta,
        payload,
    }
    .into_trade()
}

// ---------------------------------------------------------------------------
// Pure-Rust Fuzz-Safe FpML 5.x XML Subset Importer (`AN02`)
// ---------------------------------------------------------------------------

fn extract_xml_tag<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start_pos = xml.find(&open)? + open.len();
    let rest = xml.get(start_pos..)?;
    let end_rel = rest.find(&close)?;
    rest.get(..end_rel).map(str::trim)
}

fn fpml_err(field: &str, msg: impl Into<String>) -> Error {
    let mut r = ValidationReport::new();
    r.push(field, msg);
    Error::Validation(r)
}

/// Imports a validated [`Trade`] from an FpML 5.x XML subset document (`<swap>`, `<fxSingleLeg>`,
/// or `<creditDefaultSwap>`) using a bounded pure-Rust tag scanner (`AN02`).
///
/// # Errors
///
/// Returns [`Error::Validation`] on oversized/malformed XML, missing required FpML elements, or
/// invalid numeric/date fields.
pub fn import_fpml_trade_xml(fpml_xml: &str) -> Result<Trade> {
    if fpml_xml.len() > 1_048_576 {
        return Err(fpml_err("fpml_xml", "FpML XML exceeds 1 MiB safety limit"));
    }
    let Some(trade_block) = extract_xml_tag(fpml_xml, "trade") else {
        return Err(fpml_err(
            "trade",
            "missing <trade>...</trade> element in FpML XML",
        ));
    };
    let trade_id = extract_xml_tag(trade_block, "tradeId")
        .filter(|s| !s.is_empty())
        .ok_or_else(|| fpml_err("tradeId", "missing or empty <tradeId>"))?
        .to_owned();
    let trade_date = match extract_xml_tag(trade_block, "tradeDate") {
        Some(ds) => Some(
            ds.parse::<Date>()
                .map_err(|e| fpml_err("tradeDate", e.to_string()))?,
        ),
        None => None,
    };

    let payload = if let Some(swap_blk) = extract_xml_tag(trade_block, "swap") {
        let conv = extract_xml_tag(swap_blk, "convention")
            .ok_or_else(|| fpml_err("swap.convention", "missing <convention>"))?
            .to_owned();
        let tenor = extract_xml_tag(swap_blk, "tenor")
            .ok_or_else(|| fpml_err("swap.tenor", "missing <tenor>"))?
            .to_owned();
        let notional: f64 = extract_xml_tag(swap_blk, "notional")
            .ok_or_else(|| fpml_err("swap.notional", "missing <notional>"))?
            .parse()
            .map_err(|_| fpml_err("swap.notional", "invalid <notional> float"))?;
        let fixed_rate: f64 = extract_xml_tag(swap_blk, "fixedRate")
            .ok_or_else(|| fpml_err("swap.fixedRate", "missing <fixedRate>"))?
            .parse()
            .map_err(|_| fpml_err("swap.fixedRate", "invalid <fixedRate> float"))?;
        let pay_fixed = match extract_xml_tag(swap_blk, "payFixed") {
            Some("true" | "1") | None => true,
            Some("false" | "0") => false,
            Some(other) => {
                return Err(fpml_err(
                    "swap.payFixed",
                    format!("invalid boolean {other:?}"),
                ));
            }
        };
        if !notional.is_finite() || notional <= 0.0 || !fixed_rate.is_finite() {
            return Err(fpml_err(
                "swap",
                "swap notional must be positive and fixedRate finite",
            ));
        }
        TradePayloadSpec::Ois {
            convention: conv,
            tenor,
            notional,
            fixed_rate: Some(fixed_rate),
            pay_fixed,
            trade_date,
            clearing_profile: None,
        }
    } else if let Some(fx_blk) = extract_xml_tag(trade_block, "fxSingleLeg") {
        let pair = extract_xml_tag(fx_blk, "currencyPair")
            .ok_or_else(|| fpml_err("fxSingleLeg.currencyPair", "missing <currencyPair>"))?
            .to_owned();
        let value_date = extract_xml_tag(fx_blk, "valueDate")
            .ok_or_else(|| fpml_err("fxSingleLeg.valueDate", "missing <valueDate>"))?
            .to_owned();
        let base_notional: f64 = extract_xml_tag(fx_blk, "baseNotional")
            .ok_or_else(|| fpml_err("fxSingleLeg.baseNotional", "missing <baseNotional>"))?
            .parse()
            .map_err(|_| fpml_err("fxSingleLeg.baseNotional", "invalid float"))?;
        let rate: f64 = extract_xml_tag(fx_blk, "exchangeRate")
            .ok_or_else(|| fpml_err("fxSingleLeg.exchangeRate", "missing <exchangeRate>"))?
            .parse()
            .map_err(|_| fpml_err("fxSingleLeg.exchangeRate", "invalid float"))?;
        if !base_notional.is_finite() || base_notional <= 0.0 || !rate.is_finite() || rate <= 0.0 {
            return Err(fpml_err(
                "fxSingleLeg",
                "baseNotional and exchangeRate must be positive",
            ));
        }
        TradePayloadSpec::FxForward {
            pair,
            settlement_or_tenor: value_date,
            base_notional,
            fixed_forward: Some(rate),
            trade_date,
        }
    } else if let Some(cds_blk) = extract_xml_tag(trade_block, "creditDefaultSwap") {
        let credit_id = extract_xml_tag(cds_blk, "referenceEntity")
            .ok_or_else(|| {
                fpml_err(
                    "creditDefaultSwap.referenceEntity",
                    "missing <referenceEntity>",
                )
            })?
            .to_owned();
        let mat = extract_xml_tag(cds_blk, "scheduledTerminationDate")
            .ok_or_else(|| {
                fpml_err(
                    "creditDefaultSwap.scheduledTerminationDate",
                    "missing <scheduledTerminationDate>",
                )
            })?
            .to_owned();
        let notional: f64 = extract_xml_tag(cds_blk, "notional")
            .ok_or_else(|| fpml_err("creditDefaultSwap.notional", "missing <notional>"))?
            .parse()
            .map_err(|_| fpml_err("creditDefaultSwap.notional", "invalid float"))?;
        let coupon: f64 = extract_xml_tag(cds_blk, "fixedRate")
            .ok_or_else(|| fpml_err("creditDefaultSwap.fixedRate", "missing <fixedRate>"))?
            .parse()
            .map_err(|_| fpml_err("creditDefaultSwap.fixedRate", "invalid float"))?;
        let buyer = match extract_xml_tag(cds_blk, "protectionBuyer") {
            Some("true" | "1") | None => true,
            Some("false" | "0") => false,
            Some(other) => {
                return Err(fpml_err(
                    "creditDefaultSwap.protectionBuyer",
                    format!("invalid boolean {other:?}"),
                ));
            }
        };
        if !notional.is_finite() || notional <= 0.0 || !coupon.is_finite() || coupon < 0.0 {
            return Err(fpml_err(
                "creditDefaultSwap",
                "notional must be positive and fixedRate non-negative",
            ));
        }
        TradePayloadSpec::StandardCds {
            credit_id,
            maturity_or_tenor: mat,
            notional,
            coupon,
            recovery_rate: 0.40,
            protection_buyer: buyer,
            trade_date,
        }
    } else {
        return Err(fpml_err(
            "trade",
            "unsupported FpML product element (expected <swap>, <fxSingleLeg>, or <creditDefaultSwap>)",
        ));
    };

    TradeEnvelope {
        schema_version: TRADE_ENVELOPE_SCHEMA_VERSION,
        trade_id,
        quantity: 1.0,
        conversion_pair: None,
        metadata: TradeMetadataSpec::default(),
        payload,
    }
    .into_trade()
}

// ---------------------------------------------------------------------------
// Thin JSON Pass-Through Entrypoints for WASM & Python Bindings (`AN02`/`AN04`)
// ---------------------------------------------------------------------------

/// Validates a versioned [`tenorquant_analytics::CrifDocument`] JSON payload and returns its total
/// initial margin under [`tenorquant_analytics::SimmParameterSet::public_illustrative`] (`AN04`).
///
/// # Errors
///
/// Returns [`Error::Validation`] if `crif_json` is malformed or fails SIMM validation.
pub fn compute_simm_public_json(crif_json: &str) -> Result<f64> {
    if crif_json.len() > 1_048_576 {
        let mut r = ValidationReport::new();
        r.push("crif_json", "CRIF JSON exceeds 1 MiB safety limit");
        return Err(Error::Validation(r));
    }
    let doc: tenorquant_analytics::CrifDocument = serde_json::from_str(crif_json).map_err(|e| {
        let mut r = ValidationReport::new();
        r.push("crif_json", e.to_string());
        Error::Validation(r)
    })?;
    let res = tenorquant_analytics::compute_simm(
        &doc,
        &tenorquant_analytics::SimmParameterSet::public_illustrative(),
    )
    .map_err(|e| {
        let mut r = ValidationReport::new();
        r.push("simm", e.to_string());
        Error::Validation(r)
    })?;
    Ok(res.total_initial_margin)
}

/// Validates and imports a single [`Trade`] from `"envelope"`, `"cdm"`, or `"fpml"` text and
/// returns its canonical versioned [`TradeEnvelope`] JSON (`AN02`).
///
/// # Errors
///
/// Returns [`Error::Validation`] on unknown `format` or invalid trade payload.
pub fn validate_trade_import_json(format: &str, payload: &str) -> Result<String> {
    let trade = match format.trim().to_ascii_lowercase().as_str() {
        "envelope" => import_trade_json(payload)?,
        "cdm" => import_cdm_trade_json(payload)?,
        "fpml" => import_fpml_trade_xml(payload)?,
        other => {
            let mut r = ValidationReport::new();
            r.push(
                "format",
                format!(
                    "unsupported trade import format {other:?}; expected 'envelope', 'cdm', or 'fpml'"
                ),
            );
            return Err(Error::Validation(r));
        }
    };
    export_trade_json(&trade)
}
