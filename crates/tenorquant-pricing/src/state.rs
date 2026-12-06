//! Explicit mid-life path-dependent state for structured notes and OTC derivatives (`PR01`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use tenorquant_core::Date;

/// Current schema version for [`ProductState`].
pub const PRODUCT_STATE_SCHEMA_VERSION: u32 = 1;

/// Immutable, serializable mid-life state of a structured or path-dependent product (`PR01`).
///
/// Captures accumulated payouts toward TARN/TARF targets, accumulated forward units, knock-in /
/// knock-out barrier transitions, early exercise status, and named scalar state registers (such as
/// previous snowball coupons or range-accrual day counters).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProductState {
    /// Schema version (`1`).
    pub schema_version: u32,
    /// Whether the product remains active (`false` once knocked out, terminated, or matured).
    pub alive: bool,
    /// Whether an early exercise right has been exercised.
    pub exercised: bool,
    /// Date on which early exercise or auto-redemption occurred, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exercise_date: Option<Date>,
    /// Whether a knock-in barrier has already been triggered.
    pub knocked_in: bool,
    /// Cumulative positive coupons or gains paid to date (e.g. toward a TARN or TARF cap).
    pub paid_to_date: f64,
    /// Cumulative notional or base-currency units accumulated to date.
    pub accumulated_units: f64,
    /// Deterministic map of named path-dependent scalar state variables.
    #[serde(default)]
    pub registers: BTreeMap<String, f64>,
}

impl Default for ProductState {
    fn default() -> Self {
        Self {
            schema_version: PRODUCT_STATE_SCHEMA_VERSION,
            alive: true,
            exercised: false,
            exercise_date: None,
            knocked_in: false,
            paid_to_date: 0.0,
            accumulated_units: 0.0,
            registers: BTreeMap::new(),
        }
    }
}

impl ProductState {
    /// Creates a fresh active [`ProductState`] with zero accumulated state.
    pub fn new() -> Self {
        Self::default()
    }

    /// Builder helper setting `paid_to_date`.
    pub fn with_paid_to_date(mut self, paid: f64) -> Self {
        self.paid_to_date = paid;
        self
    }

    /// Builder helper setting `accumulated_units`.
    pub fn with_accumulated_units(mut self, units: f64) -> Self {
        self.accumulated_units = units;
        self
    }

    /// Builder helper setting `knocked_in`.
    pub fn with_knocked_in(mut self, knocked_in: bool) -> Self {
        self.knocked_in = knocked_in;
        self
    }

    /// Builder helper inserting a named state register.
    pub fn with_register(mut self, name: impl Into<String>, value: f64) -> Self {
        self.registers.insert(name.into(), value);
        self
    }

    /// Marks the state as knocked out / terminated on `date`.
    pub fn mark_terminated(&mut self, date: Date) {
        self.alive = false;
        self.exercise_date = Some(date);
    }

    /// Marks the state as exercised early on `date`.
    pub fn mark_exercised(&mut self, date: Date) {
        self.exercised = true;
        self.alive = false;
        self.exercise_date = Some(date);
    }
}
