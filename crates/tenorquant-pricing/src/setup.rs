//! Explicit pricing setups mapping product categories and trade IDs to models and numerical
//! engines (`PR01`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use tenorquant_core::StrongId;
use tenorquant_market::{Error, Result};

/// Current schema version for [`PricingSetup`].
pub const PRICING_SETUP_SCHEMA_VERSION: u32 = 1;

/// Type tag for [`ModelId`].
#[derive(Debug)]
pub struct ModelIdTag;

/// Strongly typed stochastic or pricing model identifier (`PR01` / `PR03`).
pub type ModelId = StrongId<ModelIdTag>;

/// Serializable basis specification for Longstaff–Schwartz Monte Carlo regression (`PR01` / `PR03`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LsmcBasisSpec {
    /// Standard monomials up to `degree`.
    Monomial {
        /// Maximum polynomial degree (`>= 1`).
        degree: usize,
    },
    /// Probabilist/Laguerre polynomials up to `degree`.
    Laguerre {
        /// Maximum Laguerre order (`>= 1`).
        degree: usize,
    },
    /// Exponentially damped Laguerre basis up to `degree` (Longstaff & Schwartz 2001).
    WeightedLaguerre {
        /// Maximum damped Laguerre order (`>= 1`).
        degree: usize,
    },
}

/// Explicit numerical engine configuration (`PR01` / `PR03`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "engine", rename_all = "snake_case")]
pub enum EngineSpec {
    /// Exact closed-form or semi-analytic formula (e.g. Black, Bachelier, Jamshidian, Reiner–Rubinstein).
    ClosedForm,
    /// Fang & Oosterlee (2008) Fourier-cosine expansion engine.
    Cos {
        /// Number of cosine series terms `N >= 16` (default `128`).
        expansion_terms: usize,
        /// Cumulant truncation range multiple `L > 0` (default `10.0`).
        truncation_std_devs: f64,
    },
    /// Carr & Madan (1999) damped Fourier integration engine.
    CarrMadan {
        /// Number of quadrature frequencies `N >= 32` (default `256`).
        grid_points: usize,
        /// Damping exponent `alpha > 0` (default `1.25`).
        damping_alpha: f64,
        /// Frequency step `eta > 0` (default `0.15`).
        frequency_step: f64,
    },
    /// 1D recombining trinomial tree engine for European, Bermudan, American, and barrier payoffs.
    TrinomialTree {
        /// Number of time slices `>= 4` (default `100`).
        steps: usize,
    },
    /// 1D Crank–Nicolson finite-difference PDE engine with Rannacher initial damping steps.
    Pde1D {
        /// Number of interior spatial grid nodes `>= 20` (default `160`).
        space_steps: usize,
        /// Number of time steps `>= 8` (default `80`).
        time_steps: usize,
        /// Spatial half-width in model standard deviations (`> 0`, default `5.5`).
        std_devs: f64,
        /// Number of initial fully implicit (`theta = 1`) Rannacher half-steps (default `2`).
        rannacher_steps: usize,
    },
    /// 2D Alternating Direction Implicit (ADI) Hundsdorfer–Verwer finite-difference PDE engine.
    Pde2D {
        /// Number of spatial nodes along factor 1 (`>= 12`, default `50`).
        x_steps: usize,
        /// Number of spatial nodes along factor 2 (`>= 12`, default `30`).
        y_steps: usize,
        /// Number of ADI time steps (`>= 6`, default `40`).
        time_steps: usize,
        /// Spatial half-width in standard deviations (`> 0`, default `4.5`).
        std_devs: f64,
        /// ADI implicitness parameter `theta in [0.5, 1.0]` (default `0.5 + 0.5*(1 - sqrt(3)/3)` or `0.5`).
        theta: f64,
    },
    /// Seeded pseudo-random (`Pcg64`) or quasi-random (`SobolGenerator` + `BrownianBridge`) Monte Carlo engine.
    MonteCarlo {
        /// Number of simulated paths (`>= 16`).
        paths: usize,
        /// Deterministic 64-bit seed (`Pcg64` seed or Sobol digital-scramble seed).
        seed: u64,
        /// Whether to use `SobolGenerator` (`true`) instead of `Pcg64` (`false`).
        quasi_random: bool,
        /// Whether to pair each path with its antithetic shock `-Z`.
        antithetic: bool,
        /// Whether to construct Wiener increments via `BrownianBridge`.
        brownian_bridge: bool,
        /// Optional Longstaff–Schwartz regression basis for Bermudan/American exercise.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lsmc_basis: Option<LsmcBasisSpec>,
        /// Optional Savine–Andreasen ramp half-width `epsilon > 0` for smoothed pathwise AD.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        smoothing_half_width: Option<f64>,
    },
}

impl EngineSpec {
    /// Validates numerical engine hyperparameters before pricing begins.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] when grid sizes, step counts, or parameters are out of range.
    pub fn validate(&self) -> Result<()> {
        match self {
            Self::ClosedForm => Ok(()),
            Self::Cos {
                expansion_terms,
                truncation_std_devs,
            } => {
                if *expansion_terms < 8
                    || !truncation_std_devs.is_finite()
                    || *truncation_std_devs <= 0.0
                {
                    return Err(Error::InvalidSpecification(
                        "CosEngine requires expansion_terms >= 8 and positive truncation_std_devs"
                            .into(),
                    ));
                }
                Ok(())
            }
            Self::CarrMadan {
                grid_points,
                damping_alpha,
                frequency_step,
            } => {
                if *grid_points < 16
                    || !damping_alpha.is_finite()
                    || *damping_alpha <= 0.0
                    || !frequency_step.is_finite()
                    || *frequency_step <= 0.0
                {
                    return Err(Error::InvalidSpecification(
                        "CarrMadanEngine requires grid_points >= 16 and positive damping_alpha/frequency_step"
                            .into(),
                    ));
                }
                Ok(())
            }
            Self::TrinomialTree { steps } => {
                if *steps < 2 {
                    return Err(Error::InvalidSpecification(
                        "TrinomialTreeEngine requires steps >= 2".into(),
                    ));
                }
                Ok(())
            }
            Self::Pde1D {
                space_steps,
                time_steps,
                std_devs,
                ..
            } => {
                if *space_steps < 10 || *time_steps < 2 || !std_devs.is_finite() || *std_devs <= 0.0
                {
                    return Err(Error::InvalidSpecification(
                        "Pde1DEngine requires space_steps >= 10, time_steps >= 2, and positive std_devs"
                            .into(),
                    ));
                }
                Ok(())
            }
            Self::Pde2D {
                x_steps,
                y_steps,
                time_steps,
                std_devs,
                theta,
            } => {
                if *x_steps < 8
                    || *y_steps < 8
                    || *time_steps < 2
                    || !std_devs.is_finite()
                    || *std_devs <= 0.0
                    || !theta.is_finite()
                    || !(0.5..=1.0).contains(theta)
                {
                    return Err(Error::InvalidSpecification(
                        "Pde2DEngine requires x_steps >= 8, y_steps >= 8, time_steps >= 2, std_devs > 0, and theta in [0.5, 1.0]"
                            .into(),
                    ));
                }
                Ok(())
            }
            Self::MonteCarlo {
                paths,
                smoothing_half_width,
                ..
            } => {
                if *paths < 2 {
                    return Err(Error::InvalidSpecification(
                        "MonteCarloEngine requires paths >= 2".into(),
                    ));
                }
                if let Some(hw) = smoothing_half_width
                    && (!hw.is_finite() || *hw <= 0.0)
                {
                    return Err(Error::InvalidSpecification(
                        "MonteCarloEngine smoothing_half_width must be finite and positive".into(),
                    ));
                }
                Ok(())
            }
        }
    }
}

/// Pair of (`ModelId`, `EngineSpec`) assigned to a product category or specific trade (`PR01`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProductModelAssignment {
    /// Identifier of the calibrated model in [`crate::ModelStore`].
    pub model_id: ModelId,
    /// Numerical engine specification.
    pub engine: EngineSpec,
}

/// Versioned pricing setup mapping product categories and optional trade-level overrides to explicit
/// (`ModelId`, `EngineSpec`) choices (`PR01`).
///
/// Prevents silent model or engine fallbacks: if neither a trade override nor a category rule
/// exists, [`PricingSetup::resolve`] returns a structured [`Error::MissingData`] error.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PricingSetup {
    /// Schema version (`1`).
    pub schema_version: u32,
    /// Human-readable setup label (e.g. `"rates-hw1f-tree"`, `"fx-heston-pde2d"`).
    pub name: String,
    /// Category-level `(ModelId, EngineSpec)` assignments keyed by canonical product category.
    pub category_assignments: BTreeMap<String, ProductModelAssignment>,
    /// Optional per-trade `(ModelId, EngineSpec)` overrides keyed by trade ID.
    #[serde(default)]
    pub trade_overrides: BTreeMap<String, ProductModelAssignment>,
}

impl PricingSetup {
    /// Creates an empty named [`PricingSetup`].
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            schema_version: PRICING_SETUP_SCHEMA_VERSION,
            name: name.into(),
            category_assignments: BTreeMap::new(),
            trade_overrides: BTreeMap::new(),
        }
    }

    /// Assigns `(model_id, engine)` to `category`.
    pub fn with_category(
        mut self,
        category: impl Into<String>,
        model_id: ModelId,
        engine: EngineSpec,
    ) -> Self {
        self.category_assignments
            .insert(category.into(), ProductModelAssignment { model_id, engine });
        self
    }

    /// Overrides `(model_id, engine)` for a specific `trade_id`.
    pub fn with_trade_override(
        mut self,
        trade_id: impl Into<String>,
        model_id: ModelId,
        engine: EngineSpec,
    ) -> Self {
        self.trade_overrides
            .insert(trade_id.into(), ProductModelAssignment { model_id, engine });
        self
    }

    /// Validates schema version, non-empty setup name, and every contained [`EngineSpec`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] on invalid schema version or engine parameters.
    pub fn validate(&self) -> Result<()> {
        if self.schema_version != PRICING_SETUP_SCHEMA_VERSION {
            return Err(Error::InvalidSpecification(format!(
                "unsupported PricingSetup schema_version {} (expected {})",
                self.schema_version, PRICING_SETUP_SCHEMA_VERSION
            )));
        }
        if self.name.trim().is_empty() {
            return Err(Error::InvalidSpecification(
                "PricingSetup name must not be empty".into(),
            ));
        }
        for assignment in self.category_assignments.values() {
            assignment.engine.validate()?;
        }
        for assignment in self.trade_overrides.values() {
            assignment.engine.validate()?;
        }
        Ok(())
    }

    /// Resolves `(ModelId, EngineSpec)` for `(trade_id, category)`, checking `trade_overrides` first
    /// and falling back to `category_assignments` (never guessing an unconfigured model).
    ///
    /// # Errors
    ///
    /// Returns [`Error::MissingData`] if neither `trade_id` nor `category` is configured.
    pub fn resolve(
        &self,
        trade_id: Option<&str>,
        category: &str,
    ) -> Result<&ProductModelAssignment> {
        if let Some(tid) = trade_id
            && let Some(found) = self.trade_overrides.get(tid)
        {
            return Ok(found);
        }
        self.category_assignments.get(category).ok_or_else(|| {
            Error::MissingData(format!(
                "PricingSetup {:?} has no assignment for category {:?} (trade {:?})",
                self.name, category, trade_id
            ))
        })
    }
}
