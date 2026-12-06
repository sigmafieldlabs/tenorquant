//! Explicit valuation and data-policy context shared by market and pricing calls.

use std::sync::Arc;

use tenorquant_core::{Date, Logger};
use tenorquant_data::ReferenceData;

/// Behaviour when a required historical fixing is unavailable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingFixingPolicy {
    /// Return a missing-fixing error.
    Error,
    /// Forecast from the relevant curve and include a warning diagnostic.
    ForecastWithWarning,
}

/// Explicit inputs shared by a market or pricing calculation.
#[derive(Clone)]
pub struct MarketContext {
    /// Valuation date.
    pub valuation: Date,
    /// Immutable reference data used to resolve conventions.
    pub reference_data: Arc<ReferenceData>,
    /// Operational logger; silent by default.
    pub logger: Logger,
    /// Behaviour for absent historical fixings.
    pub missing_fixing_policy: MissingFixingPolicy,
}

impl MarketContext {
    /// Creates a context with a silent logger and strict missing-fixing errors.
    pub fn new(valuation: Date, reference_data: Arc<ReferenceData>) -> Self {
        Self {
            valuation,
            reference_data,
            logger: Logger::default(),
            missing_fixing_policy: MissingFixingPolicy::Error,
        }
    }

    /// Returns a context with a different logger.
    pub fn with_logger(mut self, logger: Logger) -> Self {
        self.logger = logger;
        self
    }

    /// Returns a context with a different missing-fixing policy.
    pub fn with_missing_fixing_policy(mut self, policy: MissingFixingPolicy) -> Self {
        self.missing_fixing_policy = policy;
        self
    }
}
