//! Volatility models, interpolation, and typed market objects.

mod black;
mod dynamics;
mod free_sabr;
mod sabr;
mod ssvi;

use std::collections::BTreeMap;

use tenorquant_core::StrongId;
use tenorquant_core::{Date, Real};

use crate::{Error, MarketObjectKind, Result};

pub use black::{
    OptionType, VolatilityModel, bachelier_implied_volatility, bachelier_price,
    black_implied_volatility, black_price, forward_implied_volatility, forward_option_price,
    forward_option_vega, intrinsic_value, shifted_black_implied_volatility, shifted_black_price,
};
pub use dynamics::{
    SmileArbitrageReport, SmileDynamics, SmileSection, VolSurface, check_smile_butterfly_arbitrage,
    evaluate_with_smile_dynamics,
};
pub use free_sabr::{
    ArbitrageFreeSabr, ArbitrageFreeSabrConfig, ArbitrageFreeSabrSolution,
    calibrate_arbitrage_free_sabr,
};
pub use sabr::{
    NormalSabrSlice, SabrCalibration, SabrCalibrationOptions, SabrParameters,
    calibrate_normal_sabr, calibrate_normal_sabr_with_options, calibrate_sabr,
    calibrate_sabr_with_options, sabr_normal_volatility, sabr_volatility, shifted_sabr_volatility,
};
pub use ssvi::{SsviCalibration, SsviParameters, calibrate_ssvi, ssvi_total_variance};

/// Identifier for a volatility surface or cube.
pub type VolatilityId = StrongId<VolatilityIdTag>;
/// Type tag for volatility identifiers.
#[derive(Debug)]
pub struct VolatilityIdTag;

/// A strike/expiry grid of lognormal volatilities.
#[derive(Debug, Clone)]
pub struct VolatilitySurface<T: Real> {
    valuation: Date,
    expiries: Vec<f64>,
    strikes: Vec<f64>,
    values: Vec<Vec<T>>,
    dynamics: SmileDynamics,
}

impl<T: Real> VolatilitySurface<T> {
    /// Creates a surface from ascending positive expiries and ascending positive strikes.
    ///
    /// `values[expiry_index][strike_index]` is lognormal annualised volatility.
    ///
    /// # Errors
    ///
    /// Returns an error for mismatched dimensions, unsorted nodes, non-positive nodes, or
    /// negative/non-finite volatilities.
    pub fn new(
        valuation: Date,
        expiries: Vec<f64>,
        strikes: Vec<f64>,
        values: Vec<Vec<T>>,
    ) -> Result<Self> {
        if expiries.is_empty()
            || strikes.is_empty()
            || expiries
                .iter()
                .any(|value| !value.is_finite() || *value <= 0.0)
            || strikes
                .iter()
                .any(|value| !value.is_finite() || *value <= 0.0)
            || expiries.windows(2).any(|pair| pair[0] >= pair[1])
            || strikes.windows(2).any(|pair| pair[0] >= pair[1])
            || values.len() != expiries.len()
            || values.iter().any(|row| row.len() != strikes.len())
            || values
                .iter()
                .flatten()
                .any(|value| !value.value().is_finite() || value.value() < 0.0)
        {
            return Err(Error::InvalidSpecification(
                "invalid volatility surface dimensions, nodes, or values".into(),
            ));
        }
        Ok(Self {
            valuation,
            expiries,
            strikes,
            values,
            dynamics: SmileDynamics::StickyStrike,
        })
    }

    /// Overrides the declared [`SmileDynamics`] on this surface.
    pub fn with_dynamics(mut self, dynamics: SmileDynamics) -> Self {
        self.dynamics = dynamics;
        self
    }

    /// Returns the declared [`SmileDynamics`].
    pub fn dynamics(&self) -> SmileDynamics {
        self.dynamics
    }

    /// Returns the surface valuation date.
    pub fn valuation_date(&self) -> Date {
        self.valuation
    }

    /// Returns lognormal volatility by bilinear interpolation in `(expiry, strike)` with generic
    /// strike differentiation (`T: Real`).
    ///
    /// # Errors
    ///
    /// Returns an error outside the grid or for an invalid interpolation domain.
    pub fn value_generic(&self, expiry: f64, strike: T) -> Result<T> {
        let (expiry_left, expiry_right, expiry_weight) = bracket(&self.expiries, expiry)?;
        let (strike_left, strike_right, _) = bracket(&self.strikes, strike.value())?;
        let k_left = self.strikes[strike_left];
        let k_right = self.strikes[strike_right];
        let strike_weight = (strike - T::from_f64(k_left)) / T::from_f64(k_right - k_left);
        let one_minus_sw = T::from_f64(1.0) - strike_weight.clone();
        let ll = self.values[expiry_left][strike_left].clone();
        let lr = self.values[expiry_left][strike_right].clone();
        let rl = self.values[expiry_right][strike_left].clone();
        let rr = self.values[expiry_right][strike_right].clone();
        let lower = ll * one_minus_sw.clone() + lr * strike_weight.clone();
        let upper = rl * one_minus_sw + rr * strike_weight;
        Ok(lower * T::from_f64(1.0 - expiry_weight) + upper * T::from_f64(expiry_weight))
    }

    /// Returns lognormal volatility by bilinear interpolation, without extrapolation.
    ///
    /// # Errors
    ///
    /// Returns an error outside the grid or for an invalid interpolation domain.
    pub fn value(&self, expiry: f64, strike: f64) -> Result<T> {
        let (expiry_left, expiry_right, expiry_weight) = bracket(&self.expiries, expiry)?;
        let (strike_left, strike_right, strike_weight) = bracket(&self.strikes, strike)?;
        let ll = self.values[expiry_left][strike_left].clone();
        let lr = self.values[expiry_left][strike_right].clone();
        let rl = self.values[expiry_right][strike_left].clone();
        let rr = self.values[expiry_right][strike_right].clone();
        let lower = ll * T::from_f64(1.0 - strike_weight) + lr * T::from_f64(strike_weight);
        let upper = rl * T::from_f64(1.0 - strike_weight) + rr * T::from_f64(strike_weight);
        Ok(lower * T::from_f64(1.0 - expiry_weight) + upper * T::from_f64(expiry_weight))
    }

    /// Checks that total variance is non-decreasing with expiry for every strike.
    ///
    /// # Errors
    ///
    /// Returns an error when a negative calendar-arbitrage increment exceeds `1e-12`.
    pub fn validate_calendar_arbitrage(&self) -> Result<()> {
        for strike_index in 0..self.strikes.len() {
            for expiry_index in 1..self.expiries.len() {
                let previous = self.values[expiry_index - 1][strike_index].value()
                    * self.values[expiry_index - 1][strike_index].value()
                    * self.expiries[expiry_index - 1];
                let current = self.values[expiry_index][strike_index].value()
                    * self.values[expiry_index][strike_index].value()
                    * self.expiries[expiry_index];
                if current + 1e-12 < previous {
                    return Err(Error::InvalidSpecification(format!(
                        "calendar arbitrage at strike index {strike_index}, expiry index {expiry_index}"
                    )));
                }
            }
        }
        Ok(())
    }
}

impl<T: Real> VolSurface<T> for VolatilitySurface<T> {
    fn model(&self) -> VolatilityModel {
        VolatilityModel::Black76
    }

    fn dynamics(&self) -> SmileDynamics {
        self.dynamics
    }

    fn volatility_at(&self, expiry_years: f64, _forward: T, strike: T) -> Result<T> {
        self.value_generic(expiry_years, strike)
    }
}

/// Volatility surfaces keyed by underlying identifier.
#[derive(Debug, Clone)]
pub struct VolatilityCube<T: Real> {
    surfaces: BTreeMap<VolatilityId, VolatilitySurface<T>>,
}

impl<T: Real> Default for VolatilityCube<T> {
    fn default() -> Self {
        Self {
            surfaces: BTreeMap::new(),
        }
    }
}

impl<T: Real> VolatilityCube<T> {
    /// Creates an empty volatility cube.
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts or replaces one underlying surface.
    pub fn insert(&mut self, id: VolatilityId, surface: VolatilitySurface<T>) {
        self.surfaces.insert(id, surface);
    }

    /// Returns one underlying surface.
    ///
    /// # Errors
    ///
    /// Returns an error when the underlying is absent.
    pub fn get(&self, id: &VolatilityId) -> Result<&VolatilitySurface<T>> {
        self.surfaces
            .get(id)
            .ok_or_else(|| Error::MissingData(format!("volatility surface for {id}")))
    }

    /// Returns volatility for an underlying, expiry, and strike.
    ///
    /// # Errors
    ///
    /// Propagates missing-underlying and interpolation errors.
    pub fn value(&self, id: &VolatilityId, expiry: f64, strike: f64) -> Result<T> {
        self.get(id)?.value(expiry, strike)
    }
}

/// Extension kind for [`VolatilityCube`].
#[derive(Debug)]
pub struct VolatilityCubeKind;

impl MarketObjectKind for VolatilityCubeKind {
    type Object<T: Real> = VolatilityCube<T>;
}

/// Standard market-object ID for a volatility cube.
pub const VOLATILITY_CUBE_ID: &str = "VOLATILITY.CUBE";

fn bracket(nodes: &[f64], value: f64) -> Result<(usize, usize, f64)> {
    if nodes.len() < 2 || !value.is_finite() || value < nodes[0] || value > nodes[nodes.len() - 1] {
        return Err(Error::InvalidSpecification(
            "volatility interpolation is outside the grid".into(),
        ));
    }
    let right = nodes.partition_point(|node| *node < value).max(1);
    if right >= nodes.len() {
        return Ok((nodes.len() - 2, nodes.len() - 1, 1.0));
    }
    let left = right - 1;
    let width = nodes[right] - nodes[left];
    if width <= 0.0 {
        return Err(Error::InvalidSpecification(
            "volatility interpolation nodes are not increasing".into(),
        ));
    }
    Ok((left, right, (value - nodes[left]) / width))
}
