//! Versioned cashflow projection tables shared across generic legs and structured notes (`PR01`).

use serde::{Deserialize, Serialize};
use tenorquant_core::{Currency, Date};

/// Current schema version for [`CashflowTable`].
pub const CASHFLOW_SCHEMA_VERSION: u32 = 1;

/// Economic classification of a projected or realized cashflow row (`PR01`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum CashflowKind {
    /// Deterministic fixed-rate coupon.
    FixedCoupon,
    /// Projected or fixed floating-rate coupon.
    FloatingCoupon,
    /// Path- or payoff-dependent structured coupon.
    StructuredCoupon,
    /// Initial, interim, or final notional exchange.
    NotionalExchange,
    /// Final or auto-redemption principal repayment.
    Redemption,
    /// Upfront or periodic fee.
    Fee,
}

/// One row of a [`CashflowTable`] (`PR01`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CashflowRow {
    /// Scheduled cash payment date.
    pub payment_date: Date,
    /// Optional accrual period start date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accrual_start: Option<Date>,
    /// Optional accrual period end date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accrual_end: Option<Date>,
    /// Optional observation or fixing date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixing_date: Option<Date>,
    /// Payment currency.
    pub currency: Currency,
    /// Reference notional for coupon rows (`0.0` for pure fees or standalone exchanges).
    pub notional: f64,
    /// Annualized coupon rate or payoff factor when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_or_factor: Option<f64>,
    /// Undiscounted cashflow amount in `currency`.
    pub amount: f64,
    /// Discount factor from `payment_date` to valuation (`0.0` for already-paid historical flows).
    pub discount_factor: f64,
    /// Present value in the reporting currency as of valuation.
    pub present_value: f64,
    /// Cashflow classification.
    pub kind: CashflowKind,
    /// Whether `payment_date <= valuation_date` (realized / settled).
    pub is_realized: bool,
}

/// Versioned cashflow projection report for legs, swaps, and structured notes (`PR01`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CashflowTable {
    /// Schema version (`1`).
    pub schema_version: u32,
    /// Valuation date used to classify realized vs future flows and discount present values.
    pub valuation_date: Date,
    /// Reporting currency of `total_pv` and row present values.
    pub reporting_currency: Currency,
    /// Chronologically ordered cashflow rows.
    pub rows: Vec<CashflowRow>,
    /// Sum of future discounted present values in `reporting_currency`.
    pub total_pv: f64,
}

impl CashflowTable {
    /// Builds a version-1 [`CashflowTable`] from `rows`, summing row present values.
    pub fn new(valuation_date: Date, reporting_currency: Currency, rows: Vec<CashflowRow>) -> Self {
        let total_pv = rows.iter().map(|r| r.present_value).sum();
        Self {
            schema_version: CASHFLOW_SCHEMA_VERSION,
            valuation_date,
            reporting_currency,
            rows,
            total_pv,
        }
    }
}
