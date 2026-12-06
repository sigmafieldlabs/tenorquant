//! European swaptions, ATM/SABR/strike-offset swaption volatility cubes, cash-settlement
//! conventions, Bartlett SABR delta, bucketed vega, and multi-leg swaption strategies.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tenorquant_core::{Currency, Date, DayCount, DayCountContext, Dual, Real, Tenor, VariableId};
use tenorquant_data::{
    ConventionId, InstrumentKey, Measure, QuoteKey, ReferenceData, Side, Strike, StrikeKind,
    Template, Term,
};
use tenorquant_market::{
    CalibrationInstrument, Error, Market, MarketBuilder, MarketContext, MarketObjectBuilder,
    MarketObjectId, MarketObjectKind, NormalSabrSlice, OptionType, Result, SabrCalibration,
    SabrCalibrationOptions, SabrParameters, VolatilityModel, bachelier_implied_volatility,
    calibrate_normal_sabr_with_options, forward_implied_volatility, forward_option_price,
    sabr_normal_volatility, shifted_black_implied_volatility, shifted_sabr_volatility,
};
use tenorquant_pricing::{Priceable, PricingResult};

use crate::{InstrumentConvention, Ois, OisTrade};

/// Standard extension-object identifier for [`SwaptionCubeStore`].
pub const SWAPTION_CUBES_ID: &str = "RATES.SWAPTION_CUBES";

#[derive(Debug, Clone)]
enum SwaptionCubeData<T: Real> {
    Atm {
        values: Vec<Vec<T>>,
    },
    Sabr {
        slices: Vec<Vec<SabrParameters<T>>>,
        shift: f64,
    },
    StrikeOffsets {
        offsets: Vec<f64>,
        values: Vec<Vec<Vec<T>>>,
    },
}

/// Interest-rate swaption volatility cube indexed by `(option_expiry, swap_tenor, strike)`.
///
/// Supports:
/// - **ATM 2D grids** (`new_atm`): linear interpolation in swap tenor and linear in total variance
///   $\sigma^2 T$ along option expiry (clamped flat outside pillar bounds).
/// - **SABR smile cubes** (`new_sabr`): exact Hagan normal (`sabr_normal_volatility`) or shifted
///   lognormal (`shifted_sabr_volatility`) smile evaluation at surrounding `(expiry, swap_tenor)`
///   pillars followed by swap-tenor linear and expiry total-variance interpolation.
/// - **Non-parametric strike-offset cubes** (`new_strike_offsets`): 3D interpolation over
///   `(expiry, swap_tenor, strike - forward)`.
#[derive(Debug, Clone)]
pub struct SwaptionCube<T: Real> {
    valuation: Date,
    model: VolatilityModel,
    day_count: DayCount,
    expiries: Vec<f64>,
    swap_tenors: Vec<f64>,
    data: SwaptionCubeData<T>,
}

impl<T: Real> SwaptionCube<T> {
    /// Creates an ATM swaption volatility grid (`values[expiry_idx][swap_tenor_idx]`).
    ///
    /// # Errors
    ///
    /// Returns an error for empty/unsorted/non-positive axes, mismatched dimensions, or negative
    /// volatilities.
    pub fn new_atm(
        valuation: Date,
        model: VolatilityModel,
        day_count: DayCount,
        expiries: Vec<f64>,
        swap_tenors: Vec<f64>,
        values: Vec<Vec<T>>,
    ) -> Result<Self> {
        validate_cube_axes(&expiries, &swap_tenors)?;
        if values.len() != expiries.len()
            || values.iter().any(|row| row.len() != swap_tenors.len())
            || values
                .iter()
                .flatten()
                .any(|v| !v.value().is_finite() || v.value() < 0.0)
        {
            return Err(Error::InvalidSpecification(
                "ATM swaption cube values have invalid dimensions or negative volatilities".into(),
            ));
        }
        Ok(Self {
            valuation,
            model,
            day_count,
            expiries,
            swap_tenors,
            data: SwaptionCubeData::Atm { values },
        })
    }

    /// Creates a SABR-parameterised swaption volatility cube (`slices[expiry_idx][swap_tenor_idx]`).
    ///
    /// # Errors
    ///
    /// Returns an error for invalid axes, negative `shift`, or out-of-domain SABR parameters.
    pub fn new_sabr(
        valuation: Date,
        model: VolatilityModel,
        day_count: DayCount,
        expiries: Vec<f64>,
        swap_tenors: Vec<f64>,
        shift: f64,
        slices: Vec<Vec<SabrParameters<T>>>,
    ) -> Result<Self> {
        validate_cube_axes(&expiries, &swap_tenors)?;
        if !shift.is_finite()
            || shift < 0.0
            || slices.len() != expiries.len()
            || slices.iter().any(|row| row.len() != swap_tenors.len())
            || slices.iter().flatten().any(|s| {
                !s.alpha.value().is_finite()
                    || s.alpha.value() <= 0.0
                    || !(0.0..=1.0).contains(&s.beta)
                    || !s.rho.value().is_finite()
                    || s.rho.value().abs() >= 1.0
                    || !s.nu.value().is_finite()
                    || s.nu.value() < 0.0
            })
        {
            return Err(Error::InvalidSpecification(
                "SABR swaption cube has invalid dimensions, shift, or parameters".into(),
            ));
        }
        Ok(Self {
            valuation,
            model,
            day_count,
            expiries,
            swap_tenors,
            data: SwaptionCubeData::Sabr { slices, shift },
        })
    }

    /// Creates a 3D swaption cube indexed by `(expiry, swap_tenor, strike - forward)`.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid axes, unsorted `offsets`, or negative volatilities.
    pub fn new_strike_offsets(
        valuation: Date,
        model: VolatilityModel,
        day_count: DayCount,
        expiries: Vec<f64>,
        swap_tenors: Vec<f64>,
        offsets: Vec<f64>,
        values: Vec<Vec<Vec<T>>>,
    ) -> Result<Self> {
        validate_cube_axes(&expiries, &swap_tenors)?;
        if offsets.is_empty()
            || offsets.iter().any(|o| !o.is_finite())
            || offsets.windows(2).any(|w| w[0] >= w[1])
            || values.len() != expiries.len()
            || values.iter().any(|mat| {
                mat.len() != swap_tenors.len()
                    || mat.iter().any(|row| {
                        row.len() != offsets.len()
                            || row
                                .iter()
                                .any(|v| !v.value().is_finite() || v.value() < 0.0)
                    })
            })
        {
            return Err(Error::InvalidSpecification(
                "3D strike-offset swaption cube has invalid axes or volatilities".into(),
            ));
        }
        Ok(Self {
            valuation,
            model,
            day_count,
            expiries,
            swap_tenors,
            data: SwaptionCubeData::StrikeOffsets { offsets, values },
        })
    }

    /// Cube valuation date.
    pub fn valuation_date(&self) -> Date {
        self.valuation
    }

    /// Volatility quotation model (`Normal`, `Black76`, or `ShiftedBlack76`).
    pub fn model(&self) -> VolatilityModel {
        self.model
    }

    /// Day-count convention used to convert exercise dates into expiry years.
    pub fn day_count(&self) -> DayCount {
        self.day_count
    }

    /// Option expiry pillars in years.
    pub fn expiries(&self) -> &[f64] {
        &self.expiries
    }

    /// Underlying swap tenor pillars in years.
    pub fn swap_tenors(&self) -> &[f64] {
        &self.swap_tenors
    }

    /// Returns interpolated SABR parameters at `(expiry, swap_tenor)` when backed by a SABR grid.
    pub fn sabr_slice_at(
        &self,
        expiry_idx: usize,
        tenor_idx: usize,
    ) -> Option<(&SabrParameters<T>, f64)> {
        match &self.data {
            SwaptionCubeData::Sabr { slices, shift } => slices
                .get(expiry_idx)
                .and_then(|row| row.get(tenor_idx))
                .map(|p| (p, *shift)),
            _ => None,
        }
    }

    /// Validates both calendar total-variance monotonicity across `expiries` and Breeden-Litzenberger
    /// butterfly call-price convexity ($\partial^2 C / \partial K^2 \ge 0$, catching negative Hagan
    /// density in low-strike/long-expiry wings) over `forwards` (`[expiry_idx][tenor_idx]`) and
    /// ascending `strike_offsets`.
    ///
    /// # Errors
    ///
    /// Returns an error when dimensions mismatch, calendar total variance decreases, or butterfly
    /// convexity is negative beyond numerical tolerance (`1e-11`).
    pub fn validate_arbitrage(&self, forwards: &[Vec<f64>], strike_offsets: &[f64]) -> Result<()> {
        if forwards.len() != self.expiries.len()
            || forwards.iter().any(|r| r.len() != self.swap_tenors.len())
            || strike_offsets.len() < 3
            || strike_offsets.windows(2).any(|w| w[0] >= w[1])
        {
            return Err(Error::InvalidSpecification(
                "validate_arbitrage requires matching forward grid and >= 3 ascending strike_offsets"
                    .into(),
            ));
        }
        // 1. Calendar total-variance check along moneyness offsets for every swap tenor.
        for c_idx in 0..self.swap_tenors.len() {
            let ten = self.swap_tenors[c_idx];
            for offset in strike_offsets {
                let mut prev_var = 0.0_f64;
                for (r_idx, exp) in self.expiries.iter().enumerate() {
                    let f = forwards[r_idx][c_idx];
                    let k = f + *offset;
                    let v = self
                        .volatility(*exp, ten, T::from_f64(f), T::from_f64(k))?
                        .value();
                    let var = v * v * *exp;
                    if var + 1e-12 < prev_var {
                        return Err(Error::InvalidSpecification(format!(
                            "swaption calendar arbitrage at expiry_idx {r_idx}, tenor_idx {c_idx}, offset {offset}"
                        )));
                    }
                    prev_var = var;
                }
            }
        }
        // 2. Butterfly call-price convexity (Breeden-Litzenberger non-negative density) check.
        for (r_idx, exp) in self.expiries.iter().enumerate() {
            for (c_idx, ten) in self.swap_tenors.iter().enumerate() {
                let f = forwards[r_idx][c_idx];
                let mut calls = Vec::with_capacity(strike_offsets.len());
                for offset in strike_offsets {
                    let k = f + *offset;
                    let v = self
                        .volatility(*exp, *ten, T::from_f64(f), T::from_f64(k))?
                        .value();
                    let call =
                        forward_option_price(self.model, f, k, 1.0, v, *exp, OptionType::Call)?;
                    calls.push((k, call));
                }
                for w in calls.windows(3) {
                    let dk_left = w[1].0 - w[0].0;
                    let dk_right = w[2].0 - w[1].0;
                    let slope_left = (w[1].1 - w[0].1) / dk_left;
                    let slope_right = (w[2].1 - w[1].1) / dk_right;
                    if slope_right - slope_left < -1e-11 {
                        return Err(Error::InvalidSpecification(format!(
                            "negative Breeden-Litzenberger density (butterfly arbitrage) at expiry {exp}, tenor {ten}, strike {:.6}",
                            w[1].0
                        )));
                    }
                }
            }
        }
        Ok(())
    }

    /// Evaluates swaption volatility at `(expiry, swap_tenor, forward, strike)` with AD preserved.
    ///
    /// # Errors
    ///
    /// Returns an error for non-positive `expiry` / `swap_tenor` or SABR domain errors.
    pub fn volatility(&self, expiry: f64, swap_tenor: f64, forward: T, strike: T) -> Result<T> {
        if !expiry.is_finite()
            || expiry <= 0.0
            || !swap_tenor.is_finite()
            || swap_tenor <= 0.0
            || !forward.value().is_finite()
            || !strike.value().is_finite()
        {
            return Err(Error::InvalidSpecification(
                "swaption cube query requires positive expiry/swap_tenor and finite rates".into(),
            ));
        }
        if expiry <= self.expiries[0] {
            return self.interp_swap_tenor(0, expiry, swap_tenor, &forward, &strike);
        }
        let last_e = self.expiries.len() - 1;
        if expiry >= self.expiries[last_e] {
            return self.interp_swap_tenor(last_e, expiry, swap_tenor, &forward, &strike);
        }
        let right = self.expiries.partition_point(|e| *e < expiry).max(1);
        let left = right - 1;
        let t_l = self.expiries[left];
        let t_r = self.expiries[right];
        let w = (expiry - t_l) / (t_r - t_l);
        let v_l = self.interp_swap_tenor(left, t_l, swap_tenor, &forward, &strike)?;
        let v_r = self.interp_swap_tenor(right, t_r, swap_tenor, &forward, &strike)?;
        let var_l = v_l.clone() * v_l * T::from_f64(t_l);
        let var_r = v_r.clone() * v_r * T::from_f64(t_r);
        let var = var_l * T::from_f64(1.0 - w) + var_r * T::from_f64(w);
        Ok((var / T::from_f64(expiry)).sqrt()?)
    }

    fn interp_swap_tenor(
        &self,
        exp_idx: usize,
        eval_time: f64,
        swap_tenor: f64,
        forward: &T,
        strike: &T,
    ) -> Result<T> {
        if self.swap_tenors.len() == 1 || swap_tenor <= self.swap_tenors[0] {
            return self.node_vol(exp_idx, 0, eval_time, forward, strike);
        }
        let last_t = self.swap_tenors.len() - 1;
        if swap_tenor >= self.swap_tenors[last_t] {
            return self.node_vol(exp_idx, last_t, eval_time, forward, strike);
        }
        let right = self.swap_tenors.partition_point(|s| *s < swap_tenor).max(1);
        let left = right - 1;
        let w = (swap_tenor - self.swap_tenors[left])
            / (self.swap_tenors[right] - self.swap_tenors[left]);
        let v_l = self.node_vol(exp_idx, left, eval_time, forward, strike)?;
        let v_r = self.node_vol(exp_idx, right, eval_time, forward, strike)?;
        Ok(v_l * T::from_f64(1.0 - w) + v_r * T::from_f64(w))
    }

    fn node_vol(
        &self,
        exp_idx: usize,
        ten_idx: usize,
        eval_time: f64,
        forward: &T,
        strike: &T,
    ) -> Result<T> {
        match &self.data {
            SwaptionCubeData::Atm { values } => Ok(values[exp_idx][ten_idx].clone()),
            SwaptionCubeData::Sabr { slices, shift } => {
                let params = slices[exp_idx][ten_idx].clone();
                let t = T::from_f64(eval_time);
                match self.model {
                    VolatilityModel::Normal => Ok(sabr_normal_volatility(
                        params,
                        forward.clone(),
                        strike.clone(),
                        *shift,
                        t,
                    )?),
                    VolatilityModel::Black76 => Ok(shifted_sabr_volatility(
                        params,
                        forward.clone(),
                        strike.clone(),
                        *shift,
                        t,
                    )?),
                    VolatilityModel::ShiftedBlack76 { shift: model_shift } => {
                        Ok(shifted_sabr_volatility(
                            params,
                            forward.clone(),
                            strike.clone(),
                            shift.max(model_shift),
                            t,
                        )?)
                    }
                }
            }
            SwaptionCubeData::StrikeOffsets { offsets, values } => {
                let slice = &values[exp_idx][ten_idx];
                let diff = strike.clone() - forward.clone();
                let d_val = diff.value();
                if offsets.len() == 1 || d_val <= offsets[0] {
                    return Ok(slice[0].clone());
                }
                let last = offsets.len() - 1;
                if d_val >= offsets[last] {
                    return Ok(slice[last].clone());
                }
                let right = offsets.partition_point(|o| *o < d_val).max(1);
                let left = right - 1;
                let width = offsets[right] - offsets[left];
                let w = (diff - T::from_f64(offsets[left])) / T::from_f64(width);
                Ok(slice[left].clone() * (T::from_f64(1.0) - w.clone()) + slice[right].clone() * w)
            }
        }
    }
}

fn validate_cube_axes(expiries: &[f64], swap_tenors: &[f64]) -> Result<()> {
    if expiries.is_empty()
        || swap_tenors.is_empty()
        || expiries.iter().any(|e| !e.is_finite() || *e <= 0.0)
        || swap_tenors.iter().any(|s| !s.is_finite() || *s <= 0.0)
        || expiries.windows(2).any(|w| w[0] >= w[1])
        || swap_tenors.windows(2).any(|w| w[0] >= w[1])
    {
        return Err(Error::InvalidSpecification(
            "swaption cube expiries and swap_tenors must be non-empty, positive, and strictly increasing"
                .into(),
        ));
    }
    Ok(())
}

/// Typed store mapping [`ConventionId`]s to [`SwaptionCube`]s inside [`Market`].
#[derive(Debug, Clone)]
pub struct SwaptionCubeStore<T: Real> {
    cubes: BTreeMap<ConventionId, Arc<SwaptionCube<T>>>,
}

impl<T: Real> Default for SwaptionCubeStore<T> {
    fn default() -> Self {
        Self {
            cubes: BTreeMap::new(),
        }
    }
}

impl<T: Real> SwaptionCubeStore<T> {
    /// Creates an empty swaption cube store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts or replaces the cube for `convention`.
    pub fn insert(&mut self, convention: ConventionId, cube: Arc<SwaptionCube<T>>) {
        self.cubes.insert(convention, cube);
    }

    /// Looks up the cube for `convention`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::MissingData`] when no cube is registered for `convention`.
    pub fn get(&self, convention: &ConventionId) -> Result<Arc<SwaptionCube<T>>> {
        self.cubes
            .get(convention)
            .cloned()
            .ok_or_else(|| Error::MissingData(format!("swaption cube for {convention}")))
    }
}

/// Market-extension kind for [`SwaptionCubeStore`].
#[derive(Debug)]
pub struct SwaptionCubeStoreKind;

impl MarketObjectKind for SwaptionCubeStoreKind {
    type Object<T: Real> = SwaptionCubeStore<T>;
}

/// Resolves a [`SwaptionCube`] for `convention` from `market`.
///
/// # Errors
///
/// Propagates missing-store or missing-convention errors.
pub fn swaption_cube<T: Real>(
    market: &Market<T>,
    convention: &ConventionId,
) -> Result<Arc<SwaptionCube<T>>> {
    let id = MarketObjectId::<SwaptionCubeStoreKind>::new(SWAPTION_CUBES_ID)?;
    market.get(&id)?.get(convention)
}

/// Specification for constructing an ATM [`SwaptionAtmCubeBuilder`].
#[derive(Debug, Clone)]
pub struct SwaptionAtmCubeSpec {
    /// Underlying swap convention (such as `USD.SOFR.OIS`).
    pub convention: ConventionId,
    /// Cube valuation date.
    pub valuation: Date,
    /// Volatility quotation convention.
    pub model: VolatilityModel,
    /// Expiry day-count convention.
    pub day_count: DayCount,
    /// Ascending positive option expiries in years.
    pub expiries: Vec<f64>,
    /// Ascending positive swap tenors in years.
    pub swap_tenors: Vec<f64>,
}

/// Scalar-generic `MK02` builder for an ATM [`SwaptionCube`].
pub struct SwaptionAtmCubeBuilder {
    spec: SwaptionAtmCubeSpec,
    initial_values: Vec<f64>,
    variables: Vec<VariableId>,
}

impl SwaptionAtmCubeBuilder {
    /// Creates an ATM swaption cube builder with row-major `(expiry, swap_tenor)` variables.
    ///
    /// # Errors
    ///
    /// Returns an error if axes or initial values are invalid.
    pub fn new(spec: SwaptionAtmCubeSpec, initial_values: Vec<f64>) -> Result<Self> {
        let cols = spec.swap_tenors.len();
        if spec.expiries.is_empty()
            || cols == 0
            || initial_values.len() != spec.expiries.len() * cols
        {
            return Err(Error::InvalidSpecification(
                "ATM swaption cube builder dimensions do not match initial values".into(),
            ));
        }
        let rows: Vec<Vec<f64>> = initial_values.chunks(cols).map(<[f64]>::to_vec).collect();
        let _ = SwaptionCube::new_atm(
            spec.valuation,
            spec.model,
            spec.day_count,
            spec.expiries.clone(),
            spec.swap_tenors.clone(),
            rows,
        )?;
        let mut variables = Vec::with_capacity(initial_values.len());
        for (r_idx, exp) in spec.expiries.iter().enumerate() {
            for (c_idx, ten) in spec.swap_tenors.iter().enumerate() {
                variables.push(VariableId::new(format!(
                    "SWAPTION.ATM|{}|E{r_idx}({exp:.4})|T{c_idx}({ten:.4})",
                    spec.convention
                ))?);
            }
        }
        Ok(Self {
            spec,
            initial_values,
            variables,
        })
    }
}

impl<T: Real> MarketObjectBuilder<T> for SwaptionAtmCubeBuilder {
    fn variables(&self) -> &[VariableId] {
        &self.variables
    }

    fn initial_values(&self) -> &[f64] {
        &self.initial_values
    }

    fn build(
        &self,
        parameters: &[T],
        market: &mut MarketBuilder<T>,
        _context: &MarketContext,
    ) -> Result<()> {
        let cols = self.spec.swap_tenors.len();
        let rows: Vec<Vec<T>> = parameters.chunks(cols).map(<[T]>::to_vec).collect();
        let cube = Arc::new(SwaptionCube::new_atm(
            self.spec.valuation,
            self.spec.model,
            self.spec.day_count,
            self.spec.expiries.clone(),
            self.spec.swap_tenors.clone(),
            rows,
        )?);
        let id = MarketObjectId::<SwaptionCubeStoreKind>::new(SWAPTION_CUBES_ID)?;
        let conv = self.spec.convention.clone();
        market.update_object(id, SwaptionCubeStore::new, |store| {
            store.insert(conv, cube);
        });
        Ok(())
    }
}

/// Specification for constructing a SABR [`SwaptionSabrCubeBuilder`].
#[derive(Debug, Clone)]
pub struct SwaptionSabrCubeSpec {
    /// Underlying swap convention.
    pub convention: ConventionId,
    /// Cube valuation date.
    pub valuation: Date,
    /// Volatility quotation convention.
    pub model: VolatilityModel,
    /// Expiry day-count convention.
    pub day_count: DayCount,
    /// Ascending positive option expiries in years.
    pub expiries: Vec<f64>,
    /// Ascending positive swap tenors in years.
    pub swap_tenors: Vec<f64>,
    /// Fixed SABR backbone $\beta \in [0, 1]$.
    pub beta: f64,
    /// Non-negative rate shift applied when $\beta > 0$ or under shifted Black-76.
    pub shift: f64,
    /// Strict correlation bound `rho_limit` in `(0, 1)` (defaults to `0.999`).
    pub rho_limit: f64,
}

/// Scalar-generic `MK02` builder for a SABR-parameterised [`SwaptionCube`].
pub struct SwaptionSabrCubeBuilder {
    spec: SwaptionSabrCubeSpec,
    initial_values: Vec<f64>,
    variables: Vec<VariableId>,
}

impl SwaptionSabrCubeBuilder {
    /// Creates a SABR swaption cube builder from row-major initial `SabrParameters<f64>` slices.
    ///
    /// Each slice contributes three solver variables `(ALPHA, RHO.RAW, NU)` where `rho` is mapped
    /// smoothly through `rho_limit * tanh(RHO.RAW)` so solver steps never leave `(-rho_limit, rho_limit)`.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid axes, invalid `rho_limit`, or out-of-domain initial slices.
    pub fn new(spec: SwaptionSabrCubeSpec, initial_slices: &[Vec<SabrParameters>]) -> Result<Self> {
        validate_cube_axes(&spec.expiries, &spec.swap_tenors)?;
        if !spec.rho_limit.is_finite() || spec.rho_limit <= 0.0 || spec.rho_limit >= 1.0 {
            return Err(Error::InvalidSpecification(
                "SABR swaption builder rho_limit must lie strictly in (0, 1)".into(),
            ));
        }
        if initial_slices.len() != spec.expiries.len()
            || initial_slices
                .iter()
                .any(|row| row.len() != spec.swap_tenors.len())
        {
            return Err(Error::InvalidSpecification(
                "SABR swaption builder initial_slices dimensions do not match axes".into(),
            ));
        }
        let mut initial_values =
            Vec::with_capacity(spec.expiries.len() * spec.swap_tenors.len() * 3);
        let mut variables = Vec::with_capacity(initial_values.capacity());
        for (r_idx, row) in initial_slices.iter().enumerate() {
            for (c_idx, slice) in row.iter().enumerate() {
                if slice.alpha <= 0.0
                    || !slice.alpha.is_finite()
                    || slice.nu < 0.0
                    || !slice.nu.is_finite()
                    || slice.rho.abs() >= spec.rho_limit
                {
                    return Err(Error::InvalidSpecification(format!(
                        "invalid initial SABR parameters at ({r_idx}, {c_idx})"
                    )));
                }
                let raw_rho = 0.5
                    * ((1.0 + slice.rho / spec.rho_limit) / (1.0 - slice.rho / spec.rho_limit))
                        .ln();
                initial_values.push(slice.alpha);
                initial_values.push(raw_rho);
                initial_values.push(slice.nu);
                let prefix = format!("SWAPTION.SABR|{}|E{r_idx}|T{c_idx}", spec.convention);
                variables.push(VariableId::new(format!("{prefix}|ALPHA"))?);
                variables.push(VariableId::new(format!("{prefix}|RHO.RAW"))?);
                variables.push(VariableId::new(format!("{prefix}|NU"))?);
            }
        }
        Ok(Self {
            spec,
            initial_values,
            variables,
        })
    }
}

impl<T: Real> MarketObjectBuilder<T> for SwaptionSabrCubeBuilder {
    fn variables(&self) -> &[VariableId] {
        &self.variables
    }

    fn initial_values(&self) -> &[f64] {
        &self.initial_values
    }

    fn build(
        &self,
        parameters: &[T],
        market: &mut MarketBuilder<T>,
        _context: &MarketContext,
    ) -> Result<()> {
        let cols = self.spec.swap_tenors.len();
        let mut slices = Vec::with_capacity(self.spec.expiries.len());
        let mut idx = 0_usize;
        for _ in 0..self.spec.expiries.len() {
            let mut row = Vec::with_capacity(cols);
            for _ in 0..cols {
                let alpha = parameters[idx].clone();
                let raw_rho = parameters[idx + 1].clone();
                let nu = parameters[idx + 2].clone();
                idx += 3;
                row.push(SabrParameters {
                    alpha,
                    beta: self.spec.beta,
                    rho: bounded_tanh(raw_rho, self.spec.rho_limit),
                    nu,
                });
            }
            slices.push(row);
        }
        let cube = Arc::new(SwaptionCube::new_sabr(
            self.spec.valuation,
            self.spec.model,
            self.spec.day_count,
            self.spec.expiries.clone(),
            self.spec.swap_tenors.clone(),
            self.spec.shift,
            slices,
        )?);
        let id = MarketObjectId::<SwaptionCubeStoreKind>::new(SWAPTION_CUBES_ID)?;
        let conv = self.spec.convention.clone();
        market.update_object(id, SwaptionCubeStore::new, |store| {
            store.insert(conv, cube);
        });
        Ok(())
    }
}

fn bounded_tanh<T: Real>(raw: T, limit: f64) -> T {
    let twice = raw.clone() + raw;
    if twice.value() >= 0.0 {
        let e = (-twice).exp();
        (T::from_f64(1.0) - e.clone()) / (T::from_f64(1.0) + e) * T::from_f64(limit)
    } else {
        let e = twice.exp();
        (e.clone() - T::from_f64(1.0)) / (e + T::from_f64(1.0)) * T::from_f64(limit)
    }
}

/// Smile observations for one `(expiry, swap_tenor)` node in [`calibrate_sabr_swaption_cube`].
#[derive(Debug, Clone)]
pub struct SabrSwaptionSliceInput {
    /// Forward par swap rate as a decimal.
    pub forward: f64,
    /// Strike grid in decimal rate units.
    pub strikes: Vec<f64>,
    /// Observed normal (Bachelier) volatilities matching `strikes`.
    pub normal_volatilities: Vec<f64>,
    /// Initial SABR guess `(alpha, beta, rho, nu)`.
    pub initial: SabrParameters,
}

/// Calibrates a normal SABR [`SwaptionCube`] slice-by-slice across `(expiries × swap_tenors)`.
///
/// # Errors
///
/// Returns an error for mismatched grid dimensions or slice calibration failure.
pub fn calibrate_sabr_swaption_cube(
    valuation: Date,
    day_count: DayCount,
    expiries: Vec<f64>,
    swap_tenors: Vec<f64>,
    shift: f64,
    inputs: &[Vec<SabrSwaptionSliceInput>],
    options: SabrCalibrationOptions,
) -> Result<(SwaptionCube<f64>, Vec<Vec<SabrCalibration>>)> {
    validate_cube_axes(&expiries, &swap_tenors)?;
    if inputs.len() != expiries.len() || inputs.iter().any(|r| r.len() != swap_tenors.len()) {
        return Err(Error::InvalidSpecification(
            "SABR swaption slice inputs do not match (expiries x swap_tenors)".into(),
        ));
    }
    let mut param_grid = Vec::with_capacity(expiries.len());
    let mut fits = Vec::with_capacity(expiries.len());
    for (r_idx, exp) in expiries.iter().enumerate() {
        let mut p_row = Vec::with_capacity(swap_tenors.len());
        let mut f_row = Vec::with_capacity(swap_tenors.len());
        for c_idx in 0..swap_tenors.len() {
            let item = &inputs[r_idx][c_idx];
            let fit = calibrate_normal_sabr_with_options(
                NormalSabrSlice {
                    beta: item.initial.beta,
                    shift,
                    forward: item.forward,
                    strikes: &item.strikes,
                    time: *exp,
                    volatilities: &item.normal_volatilities,
                },
                item.initial.clone(),
                options,
            )?;
            p_row.push(fit.parameters.clone());
            f_row.push(fit);
        }
        param_grid.push(p_row);
        fits.push(f_row);
    }
    let cube = SwaptionCube::new_sabr(
        valuation,
        VolatilityModel::Normal,
        day_count,
        expiries,
        swap_tenors,
        shift,
        param_grid,
    )?;
    Ok((cube, fits))
}

/// Settlement and annuity-measure convention for a European swaption (ISDA 2006 / 2021).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SwaptionSettlement {
    /// Physical entry into the underlying forward-starting swap (`annuity = FixedLeg::annuity`).
    Physical,
    /// ISDA 2021 Collateralized Cash Price settlement on `exercise_date + settlement_lag_days`,
    /// discounting future fixed-leg periods on the collateral OIS discount curve.
    CollateralizedCashPrice {
        /// Business days between `exercise_date` and cash-settlement payment date.
        settlement_lag_days: i32,
    },
    /// Legacy ISDA 2006 Par-Yield-Curve cash settlement discounting the fixed-leg annuity at the
    /// forward par swap rate $S$:
    /// $A_{\text{ParYield}}(S) = D(t_{\text{settle}}) \sum_{j=1}^m N_j \alpha_j (1 + S/f)^{-f \cdot \tau_{\text{fix}}(t_{\text{eff}}, p_j)}$.
    ParYieldCurve {
        /// Business days between `exercise_date` and cash-settlement payment date.
        settlement_lag_days: i32,
    },
}

/// Strike convention for a European swaption.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SwaptionStrike {
    /// Fixed absolute strike rate (decimal).
    Absolute(f64),
    /// Floating at-the-money forward swap rate (`K = S`), used for ATM calibration instruments.
    Atm,
    /// Offset in decimal rate units relative to ATM (`K = S + offset`).
    RelativeToAtm(f64),
}

/// Trade inputs for convention-driven European swaption construction.
#[derive(Debug, Clone)]
pub struct SwaptionTrade {
    /// Trade / valuation anchor date from which `expiry_tenor` rolls.
    pub trade_date: Date,
    /// Option expiry tenor (such as `1Y`).
    pub expiry_tenor: Tenor,
    /// Underlying swap tenor (such as `5Y`).
    pub swap_tenor: Tenor,
    /// Positive notional in currency units.
    pub notional: f64,
    /// Strike specification (`Absolute`, `Atm`, or `RelativeToAtm`).
    pub strike: SwaptionStrike,
    /// Payer (`true`, call on swap rate) or Receiver (`false`, put on swap rate).
    pub payer: bool,
    /// Long (`true`) or short (`false`) option position.
    pub long: bool,
    /// Physical or cash-settlement convention.
    pub settlement: SwaptionSettlement,
}

/// Detailed scalar-generic valuation breakdown for a [`Swaption`].
#[derive(Debug, Clone)]
pub struct SwaptionValuation<T: Real> {
    /// Signed option present value in currency units.
    pub pv: T,
    /// Forward par swap rate $S$ of the underlying swap.
    pub forward_rate: T,
    /// Effective decimal strike $K$.
    pub strike_rate: T,
    /// Settlement annuity $A$ (incorporating notional) discounted to valuation date.
    pub annuity: T,
    /// Interpolated annualised volatility $\sigma$ from the swaption cube.
    pub volatility: T,
    /// Option expiry time in volatility day-count years.
    pub expiry_years: f64,
}

/// European payer or receiver swaption on an [`Ois`] underlying swap.
#[derive(Debug, Clone)]
pub struct Swaption {
    /// Forward-starting underlying swap (`underlying.pay_fixed` determines Payer vs Receiver).
    pub underlying: Ois,
    /// European exercise date (`valuation <= exercise_date <= swap_effective_date`).
    pub exercise_date: Date,
    /// Underlying swap tenor in years used to query the swaption cube's tenor axis.
    pub swap_tenor_years: f64,
    /// Convention identifier routing into [`SwaptionCubeStore`].
    pub convention: ConventionId,
    /// Strike convention (`Absolute`, `Atm`, or `RelativeToAtm`).
    pub strike: SwaptionStrike,
    /// Settlement convention (`Physical`, `CollateralizedCashPrice`, or `ParYieldCurve`).
    pub settlement: SwaptionSettlement,
    /// Long (`true`) or short (`false`) option position.
    pub long: bool,
    /// Calibration quote key.
    pub quote_key: QuoteKey,
}

impl Swaption {
    /// Constructs a European swaption from an [`InstrumentConvention`] and [`SwaptionTrade`].
    ///
    /// Rolls `exercise_date` from `trade_date + expiry_tenor` on `convention.accrual_calendar`
    /// using `convention.business_day_convention`, then builds the forward-starting [`Ois`] from
    /// `exercise_date` (`spot = exercise_date + spot_lag`, `termination = spot + swap_tenor`).
    ///
    /// # Errors
    ///
    /// Returns an error for non-positive notional/tenors, calendar errors, or invalid strikes.
    pub fn from_convention(
        convention: &InstrumentConvention,
        trade: SwaptionTrade,
        currency: Currency,
        reference: &ReferenceData,
    ) -> Result<Self> {
        let cal = reference.calendar(&convention.accrual_calendar)?;
        let raw_exercise = trade.expiry_tenor.add_to(trade.trade_date)?;
        let exercise_date = cal.adjust(raw_exercise, convention.business_day_convention)?;
        let fixed_rate = match trade.strike {
            SwaptionStrike::Absolute(k) => k,
            SwaptionStrike::Atm => 0.0,
            SwaptionStrike::RelativeToAtm(dk) => dk,
        };
        let underlying = Ois::from_convention(
            convention,
            OisTrade {
                date: exercise_date,
                tenor: trade.swap_tenor,
                fixed_rate,
                notional: trade.notional,
                currency,
                pay_fixed: trade.payer,
            },
            reference,
        )?;
        let schedule = reference.make_schedule(&underlying.fixed.schedule)?;
        let eff = schedule
            .periods()
            .first()
            .map(|p| p.accrual_start)
            .ok_or_else(|| Error::InvalidSpecification("swaption swap has no periods".into()))?;
        let mat = schedule
            .periods()
            .last()
            .map(|p| p.accrual_end)
            .ok_or_else(|| Error::InvalidSpecification("swaption swap has no periods".into()))?;
        let swap_tenor_years =
            DayCount::Act365F.year_fraction(eff, mat, DayCountContext::default())?;
        let strike_meta = match trade.strike {
            SwaptionStrike::Absolute(k) => Some(
                Strike::new(StrikeKind::Absolute, k)
                    .map_err(|e| Error::InvalidSpecification(e.to_string()))?,
            ),
            SwaptionStrike::Atm => None,
            SwaptionStrike::RelativeToAtm(dk) => Some(
                Strike::new(StrikeKind::RelativeToAtm, dk)
                    .map_err(|e| Error::InvalidSpecification(e.to_string()))?,
            ),
        };
        let quote_key = QuoteKey {
            instrument: InstrumentKey::Template(Template {
                convention: convention.id.clone(),
                term: Term::ExpiryTenor(
                    Box::new(Term::Tenor(trade.expiry_tenor)),
                    Box::new(Term::Tenor(trade.swap_tenor)),
                ),
                strike: strike_meta,
            }),
            measure: Measure::NormalVol,
            side: Side::Mid,
        };
        Ok(Self {
            underlying,
            exercise_date,
            swap_tenor_years,
            convention: convention.id.clone(),
            strike: trade.strike,
            settlement: trade.settlement,
            long: trade.long,
            quote_key,
        })
    }

    /// Replaces the calibration quote key.
    pub fn with_quote_key(mut self, quote_key: QuoteKey) -> Self {
        self.quote_key = quote_key;
        self
    }

    /// Resolves the cash-settlement date when `settlement` is cash-settled.
    ///
    /// # Errors
    ///
    /// Returns an error for negative settlement lag or missing payment calendar.
    pub fn cash_settlement_date(&self, context: &MarketContext) -> Result<Option<Date>> {
        match self.settlement {
            SwaptionSettlement::Physical => Ok(None),
            SwaptionSettlement::CollateralizedCashPrice {
                settlement_lag_days,
            }
            | SwaptionSettlement::ParYieldCurve {
                settlement_lag_days,
            } => {
                if settlement_lag_days < 0 {
                    return Err(Error::InvalidSpecification(
                        "swaption cash settlement_lag_days must be non-negative".into(),
                    ));
                }
                let pay_cal = context
                    .reference_data
                    .calendar(&self.underlying.fixed.schedule.payment_calendar)?;
                Ok(Some(pay_cal.add_business_days(
                    self.exercise_date,
                    settlement_lag_days,
                )?))
            }
        }
    }

    /// Evaluates the settlement annuity $A$ (discounted to `context.valuation`, including notional).
    ///
    /// # Errors
    ///
    /// Propagates schedule, calendar, discounting, or domain errors.
    pub fn settlement_annuity<T: Real>(
        &self,
        forward_rate: &T,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        match self.settlement {
            SwaptionSettlement::Physical => self.underlying.fixed.annuity(market, context),
            SwaptionSettlement::CollateralizedCashPrice { .. } => {
                let _ = self.cash_settlement_date(context)?;
                self.underlying.fixed.annuity(market, context)
            }
            SwaptionSettlement::ParYieldCurve { .. } => {
                let settle_date = self.cash_settlement_date(context)?.ok_or_else(|| {
                    Error::InvalidSpecification("missing cash settle date".into())
                })?;
                let ccy = self.underlying.fixed.currency;
                let discount = market.discount(ccy, ccy)?;
                let df_settle = discount.value(settle_date)?;
                let schedule = context
                    .reference_data
                    .make_schedule(&self.underlying.fixed.schedule)?;
                let eff = schedule
                    .periods()
                    .first()
                    .map(|p| p.accrual_start)
                    .ok_or_else(|| Error::InvalidSpecification("empty swap schedule".into()))?;
                let freq = self.underlying.fixed.schedule.frequency.periods_per_year();
                let base = T::from_f64(1.0) + forward_rate.clone() / T::from_f64(freq);
                if base.value() <= 0.0 {
                    return Err(Error::InvalidSpecification(
                        "ParYieldCurve cash annuity requires 1 + S / freq > 0".into(),
                    ));
                }
                let mut sum = T::from_f64(0.0);
                for period in schedule.periods() {
                    let alpha = self.underlying.fixed.day_count.year_fraction(
                        period.accrual_start,
                        period.accrual_end,
                        DayCountContext {
                            schedule: Some(&schedule),
                            calendar: None,
                        },
                    )?;
                    let tau_pay = self.underlying.fixed.day_count.year_fraction(
                        eff,
                        period.payment,
                        DayCountContext::default(),
                    )?;
                    let notional = self.underlying.fixed.notional_on(period.accrual_start);
                    let disc_par = base.clone().powf(-freq * tau_pay)?;
                    sum = sum + disc_par * T::from_f64(notional * alpha);
                }
                Ok(df_settle * sum)
            }
        }
    }

    /// Evaluates full valuation details against an explicit `cube`.
    ///
    /// # Errors
    ///
    /// Returns an error if `exercise_date < context.valuation`, swap effective date precedes
    /// `exercise_date`, or pricing fails.
    pub fn valuation_with_cube<T: Real>(
        &self,
        cube: &SwaptionCube<T>,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<SwaptionValuation<T>> {
        if self.exercise_date < context.valuation {
            return Err(Error::InvalidSpecification(
                "swaption exercise_date precedes valuation date".into(),
            ));
        }
        if self.swap_tenor_years <= 0.0 || !self.swap_tenor_years.is_finite() {
            return Err(Error::InvalidSpecification(
                "swaption swap_tenor_years must be positive and finite".into(),
            ));
        }
        let forward = self.underlying.par_rate(market, context)?;
        let strike_rate = match self.strike {
            SwaptionStrike::Absolute(k) => T::from_f64(k),
            SwaptionStrike::Atm => forward.clone(),
            SwaptionStrike::RelativeToAtm(dk) => forward.clone() + T::from_f64(dk),
        };
        let annuity = self.settlement_annuity(&forward, market, context)?;
        let expiry_years = if self.exercise_date == context.valuation {
            0.0
        } else {
            cube.day_count().year_fraction(
                context.valuation,
                self.exercise_date,
                DayCountContext::default(),
            )?
        };
        let volatility = if expiry_years <= 0.0 {
            T::from_f64(0.0)
        } else {
            cube.volatility(
                expiry_years,
                self.swap_tenor_years,
                forward.clone(),
                strike_rate.clone(),
            )?
        };
        let option_type = if self.underlying.pay_fixed {
            OptionType::Call
        } else {
            OptionType::Put
        };
        let raw_pv = forward_option_price(
            cube.model(),
            forward.clone(),
            strike_rate.clone(),
            annuity.clone(),
            volatility.clone(),
            T::from_f64(expiry_years),
            option_type,
        )?;
        let sign = if self.long { 1.0 } else { -1.0 };
        Ok(SwaptionValuation {
            pv: raw_pv * T::from_f64(sign),
            forward_rate: forward,
            strike_rate,
            annuity,
            volatility,
            expiry_years,
        })
    }

    /// Evaluates full valuation details using the [`SwaptionCube`] registered in `market`.
    ///
    /// # Errors
    ///
    /// Propagates missing-cube, valuation-date-mismatch, or pricing errors.
    pub fn valuation<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<SwaptionValuation<T>> {
        let cube = swaption_cube(market, &self.convention)?;
        if cube.valuation_date() != context.valuation {
            return Err(Error::InvalidSpecification(
                "swaption cube valuation date differs from context valuation".into(),
            ));
        }
        self.valuation_with_cube(&cube, market, context)
    }

    /// Prices the swaption in its underlying currency.
    ///
    /// # Errors
    ///
    /// Propagates missing-cube or pricing errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        Ok(PricingResult::new(self.valuation(market, context)?.pv))
    }

    /// Inverts an observed currency `pv` into annualised swaption implied volatility under `model`.
    ///
    /// # Errors
    ///
    /// Returns an error when `long == false`, `exercise_date <= valuation`, or `pv` violates
    /// no-arbitrage bounds.
    pub fn implied_volatility(
        &self,
        pv: f64,
        model: VolatilityModel,
        vol_day_count: DayCount,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<f64> {
        if !self.long || self.exercise_date <= context.valuation {
            return Err(Error::InvalidSpecification(
                "swaption implied volatility requires long = true and future exercise_date".into(),
            ));
        }
        let forward = self.underlying.par_rate(market, context)?;
        let strike = match self.strike {
            SwaptionStrike::Absolute(k) => k,
            SwaptionStrike::Atm => forward,
            SwaptionStrike::RelativeToAtm(dk) => forward + dk,
        };
        let annuity = self.settlement_annuity(&forward, market, context)?;
        let t_exp = vol_day_count.year_fraction(
            context.valuation,
            self.exercise_date,
            DayCountContext::default(),
        )?;
        let opt_type = if self.underlying.pay_fixed {
            OptionType::Call
        } else {
            OptionType::Put
        };
        match model {
            VolatilityModel::Normal => Ok(bachelier_implied_volatility(
                pv, forward, strike, annuity, t_exp, opt_type,
            )?),
            VolatilityModel::Black76 => Ok(shifted_black_implied_volatility(
                pv, forward, strike, 0.0, annuity, t_exp, opt_type,
            )?),
            VolatilityModel::ShiftedBlack76 { shift } => Ok(shifted_black_implied_volatility(
                pv, forward, strike, shift, annuity, t_exp, opt_type,
            )?),
        }
    }

    /// Computes Bartlett (2006) SABR-consistent forward-swap-rate delta for a SABR slice.
    ///
    /// Under SABR dynamics $dF_t = \alpha_t (F_t + s)^\beta dW_t$, $d\alpha_t = \nu \alpha_t dZ_t$
    /// with $d\langle W, Z\rangle_t = \rho dt$, the expected move in $\alpha$ per unit move in $F$ is
    /// $\delta\alpha / \delta F = \rho \nu / (F + s)^\beta$, yielding
    /// $\Delta_{\text{Bartlett}} = \left.\partial V/\partial F\right|_{\alpha,\rho,\nu} + (\partial V/\partial \alpha)\cdot \rho\nu/(F + s)^\beta$.
    ///
    /// # Errors
    ///
    /// Returns an error for expired swaptions or invalid SABR parameters.
    pub fn bartlett_delta(
        &self,
        sabr: &SabrParameters,
        shift: f64,
        model: VolatilityModel,
        vol_day_count: DayCount,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<BartlettDelta> {
        if self.exercise_date <= context.valuation {
            return Err(Error::InvalidSpecification(
                "Bartlett delta requires exercise_date > valuation".into(),
            ));
        }
        let forward = self.underlying.par_rate(market, context)?;
        let strike = match self.strike {
            SwaptionStrike::Absolute(k) => k,
            SwaptionStrike::Atm => forward,
            SwaptionStrike::RelativeToAtm(dk) => forward + dk,
        };
        let annuity = self.settlement_annuity(&forward, market, context)?;
        let t_exp = vol_day_count.year_fraction(
            context.valuation,
            self.exercise_date,
            DayCountContext::default(),
        )?;
        let opt_type = if self.underlying.pay_fixed {
            OptionType::Call
        } else {
            OptionType::Put
        };
        let sign = if self.long { 1.0 } else { -1.0 };
        let f_var = VariableId::new("BARTLETT.FWD")?;
        let a_var = VariableId::new("BARTLETT.ALPHA")?;

        // 1. Sticky-strike delta: sigma held fixed at SABR(F0, K).
        let base_vol = eval_sabr_vol(
            model,
            SabrParameters {
                alpha: sabr.alpha,
                beta: sabr.beta,
                rho: sabr.rho,
                nu: sabr.nu,
            },
            forward,
            strike,
            shift,
            t_exp,
        )?;
        let f_dual = Dual::variable(f_var.clone(), forward);
        let sticky_pv = forward_option_price(
            model,
            f_dual.clone(),
            Dual::from_f64(strike),
            Dual::from_f64(annuity),
            Dual::from_f64(base_vol),
            Dual::from_f64(t_exp),
            opt_type,
        )? * Dual::from_f64(sign);
        let sticky_strike_delta = sticky_pv.derivative(&f_var);

        // 2. Hagan delta (dV/dF with alpha, rho, nu held fixed) and SABR alpha vega (dV/dalpha).
        let a_dual = Dual::variable(a_var.clone(), sabr.alpha);
        let sabr_vol_dual = eval_sabr_vol(
            model,
            SabrParameters {
                alpha: a_dual,
                beta: sabr.beta,
                rho: Dual::from_f64(sabr.rho),
                nu: Dual::from_f64(sabr.nu),
            },
            f_dual,
            Dual::from_f64(strike),
            shift,
            Dual::from_f64(t_exp),
        )?;
        let hagan_pv = forward_option_price(
            model,
            Dual::variable(f_var.clone(), forward),
            Dual::from_f64(strike),
            Dual::from_f64(annuity),
            sabr_vol_dual,
            Dual::from_f64(t_exp),
            opt_type,
        )? * Dual::from_f64(sign);
        let hagan_delta = hagan_pv.derivative(&f_var);
        let sabr_vega_alpha = hagan_pv.derivative(&a_var);

        let backbone = if sabr.beta == 0.0 {
            1.0
        } else {
            let shifted_f = forward + shift;
            if shifted_f <= 0.0 {
                return Err(Error::InvalidSpecification(
                    "Bartlett delta with beta > 0 requires forward + shift > 0".into(),
                ));
            }
            shifted_f.powf(sabr.beta)
        };
        let d_alpha_d_f = (sabr.rho * sabr.nu) / backbone;
        let vanna_alpha_adjustment = sabr_vega_alpha * d_alpha_d_f;

        Ok(BartlettDelta {
            sticky_strike_delta,
            hagan_delta,
            vanna_alpha_adjustment,
            bartlett_delta: hagan_delta + vanna_alpha_adjustment,
            sabr_vega_alpha,
        })
    }
}

fn eval_sabr_vol<T: Real>(
    model: VolatilityModel,
    params: SabrParameters<T>,
    forward: T,
    strike: T,
    shift: f64,
    time: T,
) -> Result<T> {
    match model {
        VolatilityModel::Normal => Ok(sabr_normal_volatility(
            params, forward, strike, shift, time,
        )?),
        VolatilityModel::Black76 => Ok(shifted_sabr_volatility(
            params, forward, strike, shift, time,
        )?),
        VolatilityModel::ShiftedBlack76 { shift: m_shift } => Ok(shifted_sabr_volatility(
            params,
            forward,
            strike,
            shift.max(m_shift),
            time,
        )?),
    }
}

/// Bartlett (2006) SABR forward-swap-rate delta decomposition (currency PV per `1.0` decimal rate move;
/// multiply by `1e-4` for 1bp DV01).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BartlettDelta {
    /// Classical sticky-strike delta $\left.\partial V/\partial F\right|_{\sigma}$.
    pub sticky_strike_delta: f64,
    /// Hagan SABR delta $\left.\partial V/\partial F\right|_{\alpha,\rho,\nu}$ including backbone slope.
    pub hagan_delta: f64,
    /// Correlation-induced vanna adjustment $(\partial V/\partial \alpha)\cdot \rho\nu/(F + s)^\beta$.
    pub vanna_alpha_adjustment: f64,
    /// Full Bartlett SABR delta `hagan_delta + vanna_alpha_adjustment`.
    pub bartlett_delta: f64,
    /// Sensitivity to SABR initial volatility $\partial V / \partial \alpha$.
    pub sabr_vega_alpha: f64,
}

impl Priceable for Swaption {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        Swaption::price(self, market, context)
    }
}

impl<T: Real> CalibrationInstrument<T> for Swaption {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        let cube = swaption_cube(market, &self.convention)?;
        let val = self.valuation_with_cube(&cube, market, context)?;
        match self.quote_key.measure {
            Measure::Price => Ok(val.pv),
            Measure::NormalVol => {
                if cube.model() == VolatilityModel::Normal {
                    Ok(val.volatility)
                } else {
                    let opt_type = if self.underlying.pay_fixed {
                        OptionType::Call
                    } else {
                        OptionType::Put
                    };
                    Ok(forward_implied_volatility(
                        VolatilityModel::Normal,
                        val.pv,
                        val.forward_rate,
                        val.strike_rate,
                        val.annuity,
                        T::from_f64(val.expiry_years),
                        opt_type,
                    )?)
                }
            }
            Measure::LognormalVol => {
                if matches!(
                    cube.model(),
                    VolatilityModel::Black76 | VolatilityModel::ShiftedBlack76 { .. }
                ) {
                    Ok(val.volatility)
                } else {
                    let opt_type = if self.underlying.pay_fixed {
                        OptionType::Call
                    } else {
                        OptionType::Put
                    };
                    Ok(forward_implied_volatility(
                        VolatilityModel::Black76,
                        val.pv,
                        val.forward_rate,
                        val.strike_rate,
                        val.annuity,
                        T::from_f64(val.expiry_years),
                        opt_type,
                    )?)
                }
            }
            other => Err(Error::InvalidSpecification(format!(
                "unsupported Swaption calibration measure {other}"
            ))),
        }
    }
}

/// One bucketed `(expiry, swap_tenor)` volatility sensitivity entry.
#[derive(Debug, Clone, PartialEq)]
pub struct SwaptionBucketVega {
    /// Expiry pillar in years.
    pub expiry: f64,
    /// Swap tenor pillar in years.
    pub swap_tenor: f64,
    /// Analytical PV change per `+1bp` (`+0.0001`) move in the pillar volatility.
    pub vega_per_bp: f64,
}

/// Computes exact analytical bucketed `(expiry × swap_tenor)` ATM-grid vega (`PV / +1bp`) for any
/// [`Priceable`] rate option (such as a [`Swaption`], [`SwaptionStrategy`], or CMS trade).
///
/// Seeds fresh automatic-differentiation variables on `convention`'s [`SwaptionCube`] while
/// holding all curves and other market objects constant.
///
/// # Errors
///
/// Returns an error if `convention` is missing from `market` or is not an ATM volatility grid.
pub fn swaption_bucket_vega<P: Priceable>(
    product: &P,
    convention: &ConventionId,
    market: &Market<Dual>,
    context: &MarketContext,
) -> Result<Vec<SwaptionBucketVega>> {
    let base_cube = swaption_cube(market, convention)?;
    let SwaptionCubeData::Atm { values } = &base_cube.data else {
        return Err(Error::InvalidSpecification(
            "swaption_bucket_vega requires an ATM-grid SwaptionCube".into(),
        ));
    };
    let mut dual_rows = Vec::with_capacity(values.len());
    let mut meta = Vec::new();
    for (r_idx, (exp, row)) in base_cube.expiries().iter().zip(values).enumerate() {
        let mut d_row = Vec::with_capacity(row.len());
        for (c_idx, (ten, val)) in base_cube.swap_tenors().iter().zip(row).enumerate() {
            let var = VariableId::new(format!("BUCKET.VEGA|{r_idx}|{c_idx}"))?;
            d_row.push(Dual::variable(var.clone(), val.value()));
            meta.push((*exp, *ten, var));
        }
        dual_rows.push(d_row);
    }
    let dual_cube = Arc::new(SwaptionCube::new_atm(
        base_cube.valuation_date(),
        base_cube.model(),
        base_cube.day_count(),
        base_cube.expiries().to_vec(),
        base_cube.swap_tenors().to_vec(),
        dual_rows,
    )?);
    let id = MarketObjectId::<SwaptionCubeStoreKind>::new(SWAPTION_CUBES_ID)?;
    let conv_clone = convention.clone();
    let mut builder = market.to_builder();
    builder.update_object(id, SwaptionCubeStore::new, |store| {
        store.insert(conv_clone, dual_cube);
    });
    let seeded_market = builder.build()?;
    let pv_dual = product.price(&seeded_market, context)?.pv().clone();
    Ok(meta
        .into_iter()
        .map(|(expiry, swap_tenor, var)| SwaptionBucketVega {
            expiry,
            swap_tenor,
            vega_per_bp: pv_dual.derivative(&var) * 1e-4,
        })
        .collect())
}

/// Analytical SABR parameter sensitivities for one `(expiry, swap_tenor)` slice.
#[derive(Debug, Clone, PartialEq)]
pub struct SabrSliceRisk {
    /// Option expiry pillar in years.
    pub expiry: f64,
    /// Swap tenor pillar in years.
    pub swap_tenor: f64,
    /// Analytical $\partial V / \partial \alpha$ (scaled per `+1bp` move in $\alpha$, i.e. $\times 10^{-4}$).
    pub d_alpha_per_bp: f64,
    /// Analytical $\partial V / \partial \rho$ (scaled per `+0.01` correlation move).
    pub d_rho_per_pct: f64,
    /// Analytical $\partial V / \partial \nu$ (scaled per `+0.01` vol-of-vol move).
    pub d_nu_per_pct: f64,
}

/// Computes exact analytical SABR parameter risks $(\partial V/\partial \alpha, \partial V/\partial \rho, \partial V/\partial \nu)$
/// across every `(expiry × swap_tenor)` slice of a SABR [`SwaptionCube`].
///
/// # Errors
///
/// Returns an error if `convention` is missing from `market` or is not backed by a SABR grid.
pub fn sabr_parameter_risk<P: Priceable>(
    product: &P,
    convention: &ConventionId,
    market: &Market<Dual>,
    context: &MarketContext,
) -> Result<Vec<SabrSliceRisk>> {
    let base_cube = swaption_cube(market, convention)?;
    let SwaptionCubeData::Sabr { slices, shift } = &base_cube.data else {
        return Err(Error::InvalidSpecification(
            "sabr_parameter_risk requires a SABR-grid SwaptionCube".into(),
        ));
    };
    let mut dual_slices = Vec::with_capacity(slices.len());
    let mut meta = Vec::new();
    for (r_idx, (exp, row)) in base_cube.expiries().iter().zip(slices).enumerate() {
        let mut d_row = Vec::with_capacity(row.len());
        for (c_idx, (ten, s)) in base_cube.swap_tenors().iter().zip(row).enumerate() {
            let v_a = VariableId::new(format!("SABR.RISK|{r_idx}|{c_idx}|A"))?;
            let v_r = VariableId::new(format!("SABR.RISK|{r_idx}|{c_idx}|R"))?;
            let v_n = VariableId::new(format!("SABR.RISK|{r_idx}|{c_idx}|N"))?;
            d_row.push(SabrParameters {
                alpha: Dual::variable(v_a.clone(), s.alpha.value()),
                beta: s.beta,
                rho: Dual::variable(v_r.clone(), s.rho.value()),
                nu: Dual::variable(v_n.clone(), s.nu.value()),
            });
            meta.push((*exp, *ten, v_a, v_r, v_n));
        }
        dual_slices.push(d_row);
    }
    let dual_cube = Arc::new(SwaptionCube::new_sabr(
        base_cube.valuation_date(),
        base_cube.model(),
        base_cube.day_count(),
        base_cube.expiries().to_vec(),
        base_cube.swap_tenors().to_vec(),
        *shift,
        dual_slices,
    )?);
    let id = MarketObjectId::<SwaptionCubeStoreKind>::new(SWAPTION_CUBES_ID)?;
    let conv_clone = convention.clone();
    let mut builder = market.to_builder();
    builder.update_object(id, SwaptionCubeStore::new, |store| {
        store.insert(conv_clone, dual_cube);
    });
    let seeded_market = builder.build()?;
    let pv_dual = product.price(&seeded_market, context)?.pv().clone();
    Ok(meta
        .into_iter()
        .map(|(expiry, swap_tenor, v_a, v_r, v_n)| SabrSliceRisk {
            expiry,
            swap_tenor,
            d_alpha_per_bp: pv_dual.derivative(&v_a) * 1e-4,
            d_rho_per_pct: pv_dual.derivative(&v_r) * 1e-2,
            d_nu_per_pct: pv_dual.derivative(&v_n) * 1e-2,
        })
        .collect())
}

/// Multi-leg European swaption package (straddle, strangle, or risk reversal).
#[derive(Debug, Clone)]
pub struct SwaptionStrategy {
    /// Component swaptions priced and summed in a common currency.
    pub legs: Vec<Swaption>,
}

impl SwaptionStrategy {
    /// Long (or short) straddle combining a payer and receiver swaption at the same exercise and strike.
    ///
    /// # Errors
    ///
    /// Returns an error if `base` has mismatched currency or invalid structure.
    pub fn straddle(base: &Swaption, long: bool) -> Self {
        let mut payer = base.clone();
        payer.underlying.pay_fixed = true;
        payer.long = long;
        let mut receiver = base.clone();
        receiver.underlying.pay_fixed = false;
        receiver.long = long;
        Self {
            legs: vec![payer, receiver],
        }
    }

    /// Strangle combining an OTM payer at `payer_strike` and OTM receiver at `receiver_strike`.
    ///
    /// # Errors
    ///
    /// Returns an error if `receiver_strike > payer_strike` or strikes are non-finite.
    pub fn strangle(
        base: &Swaption,
        receiver_strike: f64,
        payer_strike: f64,
        long: bool,
    ) -> Result<Self> {
        if !receiver_strike.is_finite()
            || !payer_strike.is_finite()
            || receiver_strike > payer_strike
        {
            return Err(Error::InvalidSpecification(
                "swaption strangle requires finite receiver_strike <= payer_strike".into(),
            ));
        }
        let mut payer = base.clone();
        payer.underlying.pay_fixed = true;
        payer.underlying.fixed.fixed_rate = payer_strike;
        payer.strike = SwaptionStrike::Absolute(payer_strike);
        payer.long = long;

        let mut receiver = base.clone();
        receiver.underlying.pay_fixed = false;
        receiver.underlying.fixed.fixed_rate = receiver_strike;
        receiver.strike = SwaptionStrike::Absolute(receiver_strike);
        receiver.long = long;

        Ok(Self {
            legs: vec![payer, receiver],
        })
    }

    /// Risk reversal: long payer at `payer_strike` and short receiver at `receiver_strike` (reversed when `long_payer == false`).
    ///
    /// # Errors
    ///
    /// Returns an error if strikes are non-finite.
    pub fn risk_reversal(
        base: &Swaption,
        receiver_strike: f64,
        payer_strike: f64,
        long_payer: bool,
    ) -> Result<Self> {
        if !receiver_strike.is_finite() || !payer_strike.is_finite() {
            return Err(Error::InvalidSpecification(
                "swaption risk reversal requires finite strikes".into(),
            ));
        }
        let mut payer = base.clone();
        payer.underlying.pay_fixed = true;
        payer.underlying.fixed.fixed_rate = payer_strike;
        payer.strike = SwaptionStrike::Absolute(payer_strike);
        payer.long = long_payer;

        let mut receiver = base.clone();
        receiver.underlying.pay_fixed = false;
        receiver.underlying.fixed.fixed_rate = receiver_strike;
        receiver.strike = SwaptionStrike::Absolute(receiver_strike);
        receiver.long = !long_payer;

        Ok(Self {
            legs: vec![payer, receiver],
        })
    }

    /// Prices all legs of the strategy and sums their present values.
    ///
    /// # Errors
    ///
    /// Returns an error for an empty strategy, mismatched leg currencies, or leg pricing errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        let Some(first) = self.legs.first() else {
            return Err(Error::InvalidSpecification(
                "swaption strategy must contain at least one leg".into(),
            ));
        };
        let ccy = first.underlying.fixed.currency;
        let mut total = T::from_f64(0.0);
        for leg in &self.legs {
            if leg.underlying.fixed.currency != ccy {
                return Err(Error::InvalidSpecification(
                    "swaption strategy legs must share one currency".into(),
                ));
            }
            total = total + leg.price(market, context)?.pv().clone();
        }
        Ok(PricingResult::new(total))
    }
}

impl Priceable for SwaptionStrategy {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        SwaptionStrategy::price(self, market, context)
    }
}
