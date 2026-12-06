//! Asset-neutral BCBS 279 (`SA-CCR`) trade-attribute interface (`PR01` / `AN04`).
//!
//! Allows asset-class packs (`rates`, `fx`, `credit`, `equity`, `commodity`) to expose standardised
//! supervisory trade descriptors without `tenorquant-analytics` importing any pack type.

use serde::{Deserialize, Serialize};
use tenorquant_market::{Market, MarketContext, Result};

/// Regulatory asset-class classification under BCBS 279 (`SA-CCR`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SaCcrAssetClass {
    /// Interest-rate derivatives (`SF = 0.50%`, 3 maturity buckets per currency hedging set).
    InterestRate,
    /// Foreign-exchange derivatives (`SF = 4.0%`, one hedging set per currency pair).
    ForeignExchange,
    /// Single-name credit derivatives (`SF` by rating `0.38%..6.0%`, `rho = 0.50`).
    CreditSingleName,
    /// Credit index derivatives (`IG SF = 0.38%` / `SG SF = 1.06%`, `rho = 0.80`).
    CreditIndex,
    /// Single-name equity derivatives (`SF = 32%`, `rho = 0.50`).
    EquitySingleName,
    /// Equity index derivatives (`SF = 20%`, `rho = 0.80`).
    EquityIndex,
    /// Commodity derivatives (`Electricity SF = 40%`, `Other SF = 18%`, `rho = 0.40`).
    Commodity,
}

/// Supervisory credit rating / index quality bucket under BCBS 279 Table 2 (`SA-CCR`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum SaCcrCreditQuality {
    /// `AAA` or `AA` single-name (`SF = 0.0038`).
    AaOrBetter,
    /// `A` single-name (`SF = 0.0042`).
    SingleA,
    /// `BBB` single-name (`SF = 0.0054`).
    Bbb,
    /// `BB` single-name (`SF = 0.0106`).
    Bb,
    /// `B` single-name (`SF = 0.0160`).
    SingleB,
    /// `CCC` single-name (`SF = 0.0600`).
    Ccc,
    /// Investment-grade credit index (`SF = 0.0038`).
    IndexInvestmentGrade,
    /// Speculative-grade credit index (`SF = 0.0106`).
    IndexSpeculativeGrade,
}

impl SaCcrCreditQuality {
    /// BCBS 279 Table 2 supervisory factor `SF`.
    pub fn supervisory_factor(self) -> f64 {
        match self {
            Self::AaOrBetter | Self::IndexInvestmentGrade => 0.0038,
            Self::SingleA => 0.0042,
            Self::Bbb => 0.0054,
            Self::Bb | Self::IndexSpeculativeGrade => 0.0106,
            Self::SingleB => 0.0160,
            Self::Ccc => 0.0600,
        }
    }
}

/// Standardized BCBS 279 trade-level inputs consumed by the `AN04` `SA-CCR` calculator.
///
/// All monetary quantities (`notional`, `current_mtm`) are expressed in the netting set's reporting currency.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SaCcrTradeAttributes {
    /// Stable trade identifier.
    pub trade_id: String,
    /// BCBS 279 supervisory asset class.
    pub asset_class: SaCcrAssetClass,
    /// Hedging-set key (e.g. `"USD"` for IR, `"EURUSD"` for FX, `"ENERGY"` for Commodity).
    pub hedging_set: String,
    /// Reference entity, credit index, equity issuer, or commodity sub-type key (used for Credit/Equity/Commodity).
    #[serde(default)]
    pub entity_or_subtype: String,
    /// Optional credit rating / index quality bucket (required for `CreditSingleName` and `CreditIndex`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credit_quality: Option<SaCcrCreditQuality>,
    /// Trade notional in reporting-currency units (before supervisory duration `SD` for IR/Credit).
    pub notional: f64,
    /// Supervisory delta $\delta_i \in [-1, 1]$ (`+1` long primary risk factor / payer / protection buyer, `-1` short, or Black-76 option delta).
    pub supervisory_delta: f64,
    /// Start time $S_i \ge 0$ in years from valuation (`0.0` for spot-starting swaps/CDS).
    pub start_years: f64,
    /// End / underlying maturity time $E_i > S_i$ in years from valuation.
    pub end_years: f64,
    /// Latest trade expiry / maturity $M_i > 0$ in years used in the unmargined maturity factor.
    pub maturity_years: f64,
    /// Current mark-to-market value $V_i$ in reporting-currency units.
    pub current_mtm: f64,
}

impl SaCcrTradeAttributes {
    /// BCBS 279 paragraph 157 supervisory duration $\mathrm{SD}_i = \frac{e^{-0.05 S_i} - e^{-0.05 E_i}}{0.05}$
    /// (floored at 10 business days `10 / 250 = 0.04` years when $E_i - S_i < 0.04$).
    pub fn supervisory_duration(&self) -> f64 {
        let s = self.start_years.max(0.0);
        let e = self.end_years.max(s + 10.0 / 250.0);
        ((-0.05 * s).exp() - (-0.05 * e).exp()) / 0.05
    }

    /// BCBS 279 adjusted notional $d_i$ (`notional * SD` for IR and Credit; `notional` for FX, Equity, Commodity).
    pub fn adjusted_notional(&self) -> f64 {
        match self.asset_class {
            SaCcrAssetClass::InterestRate
            | SaCcrAssetClass::CreditSingleName
            | SaCcrAssetClass::CreditIndex => self.notional.abs() * self.supervisory_duration(),
            SaCcrAssetClass::ForeignExchange
            | SaCcrAssetClass::EquitySingleName
            | SaCcrAssetClass::EquityIndex
            | SaCcrAssetClass::Commodity => self.notional.abs(),
        }
    }
}

/// Trait implemented by asset-class products to project themselves into [`SaCcrTradeAttributes`] (`PR01` / `AN04`).
pub trait SaCcrDecomposable {
    /// Projects this trade into BCBS 279 [`SaCcrTradeAttributes`] in the product's native currency
    /// (converted to reporting currency by the caller when needed).
    ///
    /// # Errors
    ///
    /// Propagates valuation or date/curve errors.
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes>;
}
