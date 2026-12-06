//! Shared numerical pricing engines (`PR03`): Closed-Form, Fang–Oosterlee `CosEngine`,
//! Carr–Madan `CarrMadanEngine`, recombining `TrinomialTreeEngine`, 1D Crank–Nicolson/Rannacher
//! `Pde1DEngine`, 2D ADI `Pde2DEngine`, and `MonteCarloEngine` (with two-pass Longstaff–Schwartz
//! `Lsmc` and checkpointed `AdjointTape` pathwise Greeks).

mod fourier;
mod mc;
mod pde1d;
mod pde2d;
mod tree;

use serde::{Deserialize, Serialize};
use tenorquant_core::Real;
use tenorquant_market::{Error, OptionType, Result, intrinsic_value};

use crate::{EngineKind, EngineSpec, Model};

pub use fourier::{CarrMadanEngine, CosEngine};
pub use mc::{LsmcResult, MonteCarloAdjointResult, MonteCarloEngine, MonteCarloResult};
pub use pde1d::Pde1DEngine;
pub use pde2d::Pde2DEngine;
pub use tree::TrinomialTreeEngine;

/// Exercise right schedule for options, Bermudan swaptions, and callable structures (`PR03`).
#[derive(Debug, Clone, PartialEq)]
pub enum ExerciseStyle {
    /// Exercise only at final maturity `T > 0`.
    European {
        /// Maturity in years.
        maturity: f64,
    },
    /// Discrete early exercise on strictly ascending `exercise_times` (`> 0`, ending at maturity).
    Bermudan {
        /// Exercise times in years.
        exercise_times: Vec<f64>,
    },
    /// Continuous / every-slice early exercise up to `maturity`.
    American {
        /// Final maturity in years.
        maturity: f64,
    },
}

impl ExerciseStyle {
    /// Final maturity $T$ in years.
    pub fn maturity(&self) -> f64 {
        match self {
            Self::European { maturity } | Self::American { maturity } => *maturity,
            Self::Bermudan { exercise_times } => exercise_times.last().copied().unwrap_or(0.0),
        }
    }
}

/// Knock direction of a barrier condition (`PR03` / `FX05`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum BarrierDirection {
    /// Triggered when spot/rate moves at or below `level`.
    Down,
    /// Triggered when spot/rate moves at or above `level`.
    Up,
}

/// Knock-in vs knock-out classification (`PR03` / `FX05`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum BarrierKnock {
    /// Contract extinguishes (with optional cash `rebate`) upon barrier breach.
    Out,
    /// Contract activates upon barrier breach.
    In,
}

/// Barrier monitoring convention (`PR03` / `FX05`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BarrierMonitoring {
    /// Continuous monitoring across `[0, T]`.
    Continuous,
    /// Discrete monitoring on strictly ascending observation times in years.
    Discrete {
        /// Observation times in years.
        times: Vec<f64>,
    },
}

/// Single or double barrier specification (`PR03` / `FX05`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct BarrierSpec {
    /// Knock-out or knock-in behavior.
    pub knock: BarrierKnock,
    /// Optional lower barrier `L` (`S_t <= L`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lower_level: Option<f64>,
    /// Optional upper barrier `U` (`S_t >= U`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upper_level: Option<f64>,
    /// Cash rebate paid when knocked out (`0.0` default).
    #[serde(default)]
    pub rebate: f64,
    /// Continuous vs discrete monitoring schedule.
    pub monitoring: BarrierMonitoring,
}

impl BarrierSpec {
    /// Constructs a single knock-out or knock-in barrier.
    pub fn single(
        direction: BarrierDirection,
        knock: BarrierKnock,
        level: f64,
        rebate: f64,
        monitoring: BarrierMonitoring,
    ) -> Self {
        match direction {
            BarrierDirection::Down => Self {
                knock,
                lower_level: Some(level),
                upper_level: None,
                rebate,
                monitoring,
            },
            BarrierDirection::Up => Self {
                knock,
                lower_level: None,
                upper_level: Some(level),
                rebate,
                monitoring,
            },
        }
    }

    /// Checks whether `spot` breaches the barrier (`spot <= lower` or `spot >= upper`).
    pub fn is_breached(&self, spot: f64) -> bool {
        if let Some(lo) = self.lower_level
            && spot <= lo
        {
            return true;
        }
        if let Some(hi) = self.upper_level
            && spot >= hi
        {
            return true;
        }
        false
    }
}

/// Vanilla or barrier option specification evaluated across [`EngineSpec`] engines (`PR03`).
#[derive(Debug, Clone)]
pub struct VanillaOptionSpec<T: Real> {
    /// Option call/put payoff direction.
    pub option_type: OptionType,
    /// Strike price $K$.
    pub strike: T,
    /// Contract notional multiplier (`1.0` for unit option).
    pub notional: f64,
    /// European, Bermudan, or American exercise schedule.
    pub exercise: ExerciseStyle,
    /// Optional single or double barrier.
    pub barrier: Option<BarrierSpec>,
}

impl<T: Real> VanillaOptionSpec<T> {
    /// Constructs a unit-notional European call or put.
    pub fn european(option_type: OptionType, strike: T, maturity: f64) -> Self {
        Self {
            option_type,
            strike,
            notional: 1.0,
            exercise: ExerciseStyle::European { maturity },
            barrier: None,
        }
    }

    /// Evaluates undiscounted intrinsic payoff `notional * max(sign * (spot - K), 0)`.
    pub fn intrinsic(&self, spot: T) -> T {
        intrinsic_value(spot, self.strike.clone(), self.option_type) * T::from_f64(self.notional)
    }
}

/// Dispatches a [`VanillaOptionSpec`] to the exact numerical engine requested by `engine_spec` on
/// `model` (`PR03`).
///
/// Knock-In barriers on PDE and Tree engines are priced via exact In–Out parity
/// ($V_{\mathrm{KI}} + V_{\mathrm{KO}(R=0)} = V_{\mathrm{Vanilla}}$ plus rebate adjustment when `rebate == 0`).
///
/// # Errors
///
/// Returns an error if `engine_spec` is invalid or unsupported by `model` or `spec`.
pub fn price_vanilla_with_engine<T: Real>(
    model: &dyn Model<T>,
    spec: &VanillaOptionSpec<T>,
    engine_spec: &EngineSpec,
) -> Result<T> {
    engine_spec.validate()?;
    let maturity = spec.exercise.maturity();
    if !maturity.is_finite() || maturity <= 0.0 {
        return Err(Error::InvalidSpecification(
            "VanillaOptionSpec maturity must be positive".into(),
        ));
    }

    // Handle Knock-In via exact In-Out parity for PDE / Tree engines when rebate == 0.0
    if let Some(bar) = &spec.barrier
        && bar.knock == BarrierKnock::In
        && !matches!(engine_spec, EngineSpec::MonteCarlo { .. })
    {
        if bar.rebate.abs() > 1e-12 {
            return Err(Error::InvalidSpecification(
                "non-zero Knock-In rebate requires MonteCarloEngine or dedicated touch adjustment"
                    .into(),
            ));
        }
        let mut vanilla_spec = spec.clone();
        vanilla_spec.barrier = None;
        let mut ko_bar = bar.clone();
        ko_bar.knock = BarrierKnock::Out;
        let mut ko_spec = spec.clone();
        ko_spec.barrier = Some(ko_bar);
        let v_van = price_vanilla_with_engine(model, &vanilla_spec, engine_spec)?;
        let v_ko = price_vanilla_with_engine(model, &ko_spec, engine_spec)?;
        return Ok(v_van - v_ko);
    }

    match engine_spec {
        EngineSpec::ClosedForm => {
            if !model.supports(EngineKind::ClosedForm)
                || spec.barrier.is_some()
                || !matches!(spec.exercise, ExerciseStyle::European { .. })
            {
                return Err(Error::InvalidSpecification(format!(
                    "ClosedForm engine is inapplicable to {:?} / barrier={} on model {}",
                    spec.exercise,
                    spec.barrier.is_some(),
                    model.id()
                )));
            }
            Ok(
                model.closed_form_vanilla(maturity, spec.strike.clone(), spec.option_type)?
                    * T::from_f64(spec.notional),
            )
        }
        EngineSpec::Cos {
            expansion_terms,
            truncation_std_devs,
        } => {
            if spec.barrier.is_some() || !matches!(spec.exercise, ExerciseStyle::European { .. }) {
                return Err(Error::InvalidSpecification(
                    "CosEngine supports European barrier-free options".into(),
                ));
            }
            let engine = CosEngine {
                expansion_terms: *expansion_terms,
                truncation_std_devs: *truncation_std_devs,
            };
            Ok(
                engine.price_european(model, maturity, spec.strike.clone(), spec.option_type)?
                    * T::from_f64(spec.notional),
            )
        }
        EngineSpec::CarrMadan {
            grid_points,
            damping_alpha,
            frequency_step,
        } => {
            if spec.barrier.is_some() || !matches!(spec.exercise, ExerciseStyle::European { .. }) {
                return Err(Error::InvalidSpecification(
                    "CarrMadanEngine supports European barrier-free options".into(),
                ));
            }
            let engine = CarrMadanEngine {
                grid_points: *grid_points,
                damping_alpha: *damping_alpha,
                frequency_step: *frequency_step,
            };
            Ok(
                engine.price_european(model, maturity, spec.strike.clone(), spec.option_type)?
                    * T::from_f64(spec.notional),
            )
        }
        EngineSpec::TrinomialTree { steps } => {
            let engine = TrinomialTreeEngine { steps: *steps };
            engine.price_vanilla(model, spec)
        }
        EngineSpec::Pde1D {
            space_steps,
            time_steps,
            std_devs,
            rannacher_steps,
        } => {
            let engine = Pde1DEngine {
                space_steps: *space_steps,
                time_steps: *time_steps,
                std_devs: *std_devs,
                rannacher_steps: *rannacher_steps,
            };
            engine.price_vanilla(model, spec)
        }
        EngineSpec::Pde2D {
            x_steps,
            y_steps,
            time_steps,
            std_devs,
            theta,
        } => {
            let engine = Pde2DEngine {
                x_steps: *x_steps,
                y_steps: *y_steps,
                time_steps: *time_steps,
                std_devs: *std_devs,
                theta: *theta,
            };
            engine.price_vanilla(model, spec)
        }
        EngineSpec::MonteCarlo { .. } => {
            let engine = MonteCarloEngine::from_spec(engine_spec)?;
            engine.price_vanilla_generic(model, spec)
        }
    }
}
