//! Versioned historical dividend, equity borrow/repo, and commodity futures/prompt settlement
//! datasets with SHA-256 content hashes and strict point-in-time (`as_of`) slicing (`DA02`).

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tenorquant_core::{ContractMonth, Currency, Date, UnitOfMeasure};

use crate::{Error, Provenance, Result};

/// Current schema version for [`AssetHistoryDocument`].
pub const ASSET_HISTORY_SCHEMA_VERSION: u32 = 1;

/// Realised or announced historical dividend record (`DA02` / `EQ02`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DividendHistoryEntry {
    /// Underlying stock or index identifier (e.g. `"AAPL"`, `"SPX"`, `"0700.HK"`).
    pub underlying: String,
    /// Ex-dividend date.
    pub ex_date: Date,
    /// Cash payment date (`>= ex_date`).
    pub payment_date: Date,
    /// Gross cash dividend per share or index point (`>= 0.0`).
    pub cash_amount: f64,
    /// Optional proportional yield fraction in `[0, 1)`.
    #[serde(default)]
    pub proportional_yield: f64,
    /// Payment currency.
    pub currency: Currency,
    /// Whether this distribution is an extraordinary/special dividend triggering OCC/HKEX strike adjustment.
    #[serde(default)]
    pub is_special: bool,
}

/// Historical stock/index borrow or implied-repo fee observation (`DA02` / `EQ02`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct BorrowRateObservation {
    /// Underlying stock or index identifier.
    pub underlying: String,
    /// Observation date.
    pub date: Date,
    /// Annualised borrow fee / repo spread in decimal rate units (e.g. `0.0045` = `45bp`).
    pub borrow_rate: f64,
}

/// Historical commodity spot, futures contract-month, or LME prompt settlement observation (`DA02` / `CM01`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CommodityPriceObservation {
    /// Commodity or contract identifier (e.g. `"NYMEX.CL.FUT"`, `"WTI.CUSHING"`, `"LME.CA.3M"`).
    pub commodity_id: String,
    /// Trade / publication date.
    pub observation_date: Date,
    /// Optional contract month for listed monthly futures (`None` for spot or rolling LME 3M).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract_month: Option<ContractMonth>,
    /// Optional explicit prompt / delivery date (`>= observation_date`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_date: Option<Date>,
    /// Official settlement price in `currency` per `unit`.
    pub settlement_price: f64,
    /// Physical unit of measure for `settlement_price`.
    pub unit: UnitOfMeasure,
    /// Quotation currency.
    pub currency: Currency,
    /// Optional daily traded volume in contracts/lots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume: Option<f64>,
    /// Optional end-of-day open interest in contracts/lots.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_interest: Option<f64>,
}

/// Versioned JSON document persisting dividend, borrow, and commodity price histories (`schema/asset-history.schema.json`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AssetHistoryDocument {
    /// Schema version (`1`).
    pub schema_version: u32,
    /// Dataset identifier.
    pub dataset_id: String,
    /// Dataset provenance.
    pub provenance: Provenance,
    /// Chronological dividend history entries.
    #[serde(default)]
    pub dividends: Vec<DividendHistoryEntry>,
    /// Chronological borrow-rate observations.
    #[serde(default)]
    pub borrow_rates: Vec<BorrowRateObservation>,
    /// Chronological commodity settlement observations.
    #[serde(default)]
    pub commodity_prices: Vec<CommodityPriceObservation>,
    /// Deterministic SHA-256 content hash computed with `hash == ""`.
    pub hash: String,
}

/// Validated, content-hashed asset-history container with causal `as_of` filtering (`DA02`).
#[derive(Debug, Clone, PartialEq)]
pub struct AssetHistoryDataset {
    doc: AssetHistoryDocument,
}

fn hex_sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

impl AssetHistoryDataset {
    /// Builds and content-hashes a validated [`AssetHistoryDataset`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidData`] if any price/dividend/rate is non-finite or dates are invalid.
    pub fn build(
        dataset_id: impl Into<String>,
        provenance: Provenance,
        mut dividends: Vec<DividendHistoryEntry>,
        mut borrow_rates: Vec<BorrowRateObservation>,
        mut commodity_prices: Vec<CommodityPriceObservation>,
    ) -> Result<Self> {
        let id = dataset_id.into();
        if id.trim().is_empty() {
            return Err(Error::InvalidData(
                "AssetHistoryDataset dataset_id cannot be empty".into(),
            ));
        }
        for d in &dividends {
            if d.underlying.trim().is_empty()
                || d.payment_date < d.ex_date
                || !d.cash_amount.is_finite()
                || d.cash_amount < 0.0
                || !d.proportional_yield.is_finite()
                || !(0.0..1.0).contains(&d.proportional_yield)
            {
                return Err(Error::InvalidData(format!(
                    "invalid dividend history entry for {} on {}",
                    d.underlying, d.ex_date
                )));
            }
        }
        for b in &borrow_rates {
            if b.underlying.trim().is_empty() || !b.borrow_rate.is_finite() {
                return Err(Error::InvalidData(format!(
                    "invalid borrow observation for {} on {}",
                    b.underlying, b.date
                )));
            }
        }
        for c in &commodity_prices {
            if c.commodity_id.trim().is_empty()
                || !c.settlement_price.is_finite()
                || c.settlement_price <= 0.0
                || c.prompt_date.is_some_and(|p| p < c.observation_date)
                || c.volume.is_some_and(|v| !v.is_finite() || v < 0.0)
                || c.open_interest
                    .is_some_and(|oi| !oi.is_finite() || oi < 0.0)
            {
                return Err(Error::InvalidData(format!(
                    "invalid commodity observation for {} on {}",
                    c.commodity_id, c.observation_date
                )));
            }
        }

        dividends.sort_by(|a, b| {
            a.ex_date
                .cmp(&b.ex_date)
                .then_with(|| a.underlying.cmp(&b.underlying))
        });
        borrow_rates.sort_by(|a, b| {
            a.date
                .cmp(&b.date)
                .then_with(|| a.underlying.cmp(&b.underlying))
        });
        commodity_prices.sort_by(|a, b| {
            a.observation_date
                .cmp(&b.observation_date)
                .then_with(|| a.commodity_id.cmp(&b.commodity_id))
                .then_with(|| a.contract_month.cmp(&b.contract_month))
        });

        let mut doc = AssetHistoryDocument {
            schema_version: ASSET_HISTORY_SCHEMA_VERSION,
            dataset_id: id,
            provenance,
            dividends,
            borrow_rates,
            commodity_prices,
            hash: String::new(),
        };
        let canonical = serde_json::to_vec(&doc).map_err(|e| Error::Json(e.to_string()))?;
        doc.hash = hex_sha256(&canonical);
        Ok(Self { doc })
    }

    /// Parses, validates, and verifies the SHA-256 content hash of an [`AssetHistoryDocument`] JSON string.
    ///
    /// # Errors
    ///
    /// Returns an error on malformed JSON, unsupported schema version, or hash mismatch.
    pub fn from_json(json: &str) -> Result<Self> {
        let mut raw: AssetHistoryDocument =
            serde_json::from_str(json).map_err(|e| Error::Json(e.to_string()))?;
        if raw.schema_version != ASSET_HISTORY_SCHEMA_VERSION {
            return Err(Error::InvalidData(format!(
                "unsupported asset-history schema_version {} (expected {})",
                raw.schema_version, ASSET_HISTORY_SCHEMA_VERSION
            )));
        }
        let supplied_hash = std::mem::take(&mut raw.hash);
        let canonical = serde_json::to_vec(&raw).map_err(|e| Error::Json(e.to_string()))?;
        let expected_hash = hex_sha256(&canonical);
        if supplied_hash != expected_hash {
            return Err(Error::InvalidData(format!(
                "asset-history hash mismatch: expected {expected_hash}, found {supplied_hash}"
            )));
        }
        Self::build(
            raw.dataset_id,
            raw.provenance,
            raw.dividends,
            raw.borrow_rates,
            raw.commodity_prices,
        )
    }

    /// Serializes this dataset to pretty-printed JSON.
    ///
    /// # Errors
    ///
    /// Propagates JSON serialization errors.
    pub fn to_json(&self) -> Result<String> {
        serde_json::to_string_pretty(&self.doc).map_err(|e| Error::Json(e.to_string()))
    }

    /// Deterministic SHA-256 content hash.
    pub fn hash(&self) -> &str {
        &self.doc.hash
    }

    /// Underlying versioned document.
    pub fn document(&self) -> &AssetHistoryDocument {
        &self.doc
    }

    /// Returns a strictly causal point-in-time slice containing only observations on or before `cutoff`.
    ///
    /// # Errors
    ///
    /// Propagates dataset construction errors.
    pub fn as_of(&self, cutoff: Date) -> Result<Self> {
        let divs = self
            .doc
            .dividends
            .iter()
            .filter(|d| d.ex_date <= cutoff)
            .cloned()
            .collect();
        let borrows = self
            .doc
            .borrow_rates
            .iter()
            .filter(|b| b.date <= cutoff)
            .cloned()
            .collect();
        let comms = self
            .doc
            .commodity_prices
            .iter()
            .filter(|c| c.observation_date <= cutoff)
            .cloned()
            .collect();
        Self::build(
            format!("{}@{}", self.doc.dataset_id, cutoff),
            self.doc.provenance.clone(),
            divs,
            borrows,
            comms,
        )
    }

    /// Extracts ordered `(observation_date, settlement_price)` pairs for a specific `(commodity_id, contract_month)`.
    pub fn contract_series(
        &self,
        commodity_id: &str,
        contract_month: Option<ContractMonth>,
    ) -> Vec<(Date, f64)> {
        self.doc
            .commodity_prices
            .iter()
            .filter(|c| c.commodity_id == commodity_id && c.contract_month == contract_month)
            .map(|c| (c.observation_date, c.settlement_price))
            .collect()
    }
}
