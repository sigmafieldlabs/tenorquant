//! Caplet volatility surfaces, caplet stripping, caps/floors/collars, RFR in-arrears caplets, and
//! STIR futures options.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tenorquant_core::{
    CalendarId, Currency, Date, DayCount, DayCountContext, Dual, LeastSquaresMethod, Real,
    ScheduleSpec, VariableId, brent, least_squares,
};
use tenorquant_data::{IndexId, Measure, QuoteKey};
use tenorquant_market::{
    CalibrationInstrument, Error, Market, MarketBuilder, MarketContext, MarketObjectBuilder,
    MarketObjectId, MarketObjectKind, OptionType, Result, VOLATILITY_CUBE_ID, VolatilityCubeKind,
    VolatilityId, VolatilityModel, bachelier_implied_volatility, black_implied_volatility,
    black_price, forward_option_price, forward_option_vega, intrinsic_value,
    shifted_black_implied_volatility,
};
use tenorquant_pricing::{Priceable, PricingResult};

use crate::{BondFuture, RfrCoupon, RfrFixingMethod, StirFuture, forward_rate, projected_rate};

/// Standard extension-object identifier for [`CapletSurfaceStore`].
pub const CAPLET_SURFACES_ID: &str = "RATES.CAPLET_SURFACES";

/// Optionlet volatility surface keyed by expiry time (years) and optional signed strike grid.
///
/// Unlike equity/FX lognormal surfaces, `CapletSurface` accepts signed strikes (including zero or
/// negative strikes under `VolatilityModel::Normal` or `ShiftedBlack76`) and supports flat-strike
/// term caplet curves (`strikes == None`). Expiry interpolation is linear in total variance
/// $\sigma^2 T$, clamped flat in volatility before the first pillar and after the last pillar so
/// stripped short/long caplets evaluate cleanly without panicking.
#[derive(Debug, Clone)]
pub struct CapletSurface<T: Real> {
    valuation: Date,
    model: VolatilityModel,
    day_count: DayCount,
    expiries: Vec<f64>,
    strikes: Option<Vec<f64>>,
    values: Vec<Vec<T>>,
}

impl<T: Real> CapletSurface<T> {
    /// Creates a flat-strike caplet volatility curve across ascending positive `expiries`.
    ///
    /// # Errors
    ///
    /// Returns an error for empty/unsorted/non-positive expiries, mismatched lengths, or negative
    /// volatilities.
    pub fn from_term_volatilities(
        valuation: Date,
        model: VolatilityModel,
        day_count: DayCount,
        expiries: Vec<f64>,
        volatilities: Vec<T>,
    ) -> Result<Self> {
        if expiries.len() != volatilities.len() {
            return Err(Error::InvalidSpecification(
                "caplet expiries and volatilities have different lengths".into(),
            ));
        }
        let rows = volatilities.into_iter().map(|v| vec![v]).collect();
        Self::new(valuation, model, day_count, expiries, None, rows)
    }

    /// Creates a caplet volatility surface on `expiries` and optional ascending signed `strikes`.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid dimensions, non-increasing axes, or negative volatilities.
    pub fn new(
        valuation: Date,
        model: VolatilityModel,
        day_count: DayCount,
        expiries: Vec<f64>,
        strikes: Option<Vec<f64>>,
        values: Vec<Vec<T>>,
    ) -> Result<Self> {
        let strike_len = strikes.as_ref().map_or(1, Vec::len);
        let invalid_strikes = strikes.as_ref().is_some_and(|grid| {
            grid.is_empty()
                || grid.iter().any(|s| !s.is_finite())
                || grid.windows(2).any(|w| w[0] >= w[1])
        });
        if expiries.is_empty()
            || invalid_strikes
            || expiries.iter().any(|e| !e.is_finite() || *e <= 0.0)
            || expiries.windows(2).any(|w| w[0] >= w[1])
            || values.len() != expiries.len()
            || values.iter().any(|row| row.len() != strike_len)
            || values
                .iter()
                .flatten()
                .any(|v| !v.value().is_finite() || v.value() < 0.0)
        {
            return Err(Error::InvalidSpecification(
                "invalid caplet surface dimensions, axes, or volatilities".into(),
            ));
        }
        Ok(Self {
            valuation,
            model,
            day_count,
            expiries,
            strikes,
            values,
        })
    }

    /// Surface valuation date.
    pub fn valuation_date(&self) -> Date {
        self.valuation
    }

    /// Volatility quotation model (`Normal`, `Black76`, or `ShiftedBlack76`).
    pub fn model(&self) -> VolatilityModel {
        self.model
    }

    /// Day-count convention used to convert dates into expiry years.
    pub fn day_count(&self) -> DayCount {
        self.day_count
    }

    /// Expiry pillar times in volatility years.
    pub fn expiries(&self) -> &[f64] {
        &self.expiries
    }

    /// Optional strike grid in decimal rate units.
    pub fn strikes(&self) -> Option<&[f64]> {
        self.strikes.as_deref()
    }

    /// Evaluates interpolated caplet volatility at `(expiry, strike)` with AD preserved.
    ///
    /// # Errors
    ///
    /// Returns an error for non-finite or non-positive `expiry` or square-root domain errors.
    pub fn volatility(&self, expiry: f64, strike: f64) -> Result<T> {
        if !expiry.is_finite() || expiry <= 0.0 || !strike.is_finite() {
            return Err(Error::InvalidSpecification(
                "caplet volatility query requires positive expiry and finite strike".into(),
            ));
        }
        if expiry <= self.expiries[0] {
            return self.strike_interp(0, strike);
        }
        let last = self.expiries.len() - 1;
        if expiry >= self.expiries[last] {
            return self.strike_interp(last, strike);
        }
        let right = self.expiries.partition_point(|e| *e < expiry).max(1);
        let left = right - 1;
        let t_l = self.expiries[left];
        let t_r = self.expiries[right];
        let w = (expiry - t_l) / (t_r - t_l);
        let v_l = self.strike_interp(left, strike)?;
        let v_r = self.strike_interp(right, strike)?;
        let var_l = v_l.clone() * v_l * T::from_f64(t_l);
        let var_r = v_r.clone() * v_r * T::from_f64(t_r);
        let var = var_l * T::from_f64(1.0 - w) + var_r * T::from_f64(w);
        Ok((var / T::from_f64(expiry)).sqrt()?)
    }

    fn strike_interp(&self, row_idx: usize, strike: f64) -> Result<T> {
        let row = self
            .values
            .get(row_idx)
            .ok_or_else(|| Error::InvalidSpecification("caplet row out of bounds".into()))?;
        let Some(strikes) = &self.strikes else {
            return row
                .first()
                .cloned()
                .ok_or_else(|| Error::InvalidSpecification("empty caplet row".into()));
        };
        if strikes.len() == 1 || strike <= strikes[0] {
            return Ok(row[0].clone());
        }
        let last = strikes.len() - 1;
        if strike >= strikes[last] {
            return Ok(row[last].clone());
        }
        let right = strikes.partition_point(|s| *s < strike).max(1);
        let left = right - 1;
        let weight = (strike - strikes[left]) / (strikes[right] - strikes[left]);
        Ok(
            row[left].clone() * T::from_f64(1.0 - weight)
                + row[right].clone() * T::from_f64(weight),
        )
    }
}

/// Typed store mapping [`IndexId`]s to [`CapletSurface`]s inside [`Market`].
#[derive(Debug, Clone)]
pub struct CapletSurfaceStore<T: Real> {
    surfaces: BTreeMap<IndexId, Arc<CapletSurface<T>>>,
}

impl<T: Real> Default for CapletSurfaceStore<T> {
    fn default() -> Self {
        Self {
            surfaces: BTreeMap::new(),
        }
    }
}

impl<T: Real> CapletSurfaceStore<T> {
    /// Creates an empty caplet surface store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts or replaces the surface for `index`.
    pub fn insert(&mut self, index: IndexId, surface: Arc<CapletSurface<T>>) {
        self.surfaces.insert(index, surface);
    }

    /// Looks up the surface for `index`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::MissingData`] when no surface is registered for `index`.
    pub fn get(&self, index: &IndexId) -> Result<Arc<CapletSurface<T>>> {
        self.surfaces
            .get(index)
            .cloned()
            .ok_or_else(|| Error::MissingData(format!("caplet surface for {index}")))
    }
}

/// Market-extension kind for [`CapletSurfaceStore`].
#[derive(Debug)]
pub struct CapletSurfaceStoreKind;

impl MarketObjectKind for CapletSurfaceStoreKind {
    type Object<T: Real> = CapletSurfaceStore<T>;
}

/// Resolves a [`CapletSurface`] for `index` from `market`.
///
/// # Errors
///
/// Propagates missing-store or missing-index errors.
pub fn caplet_surface<T: Real>(
    market: &Market<T>,
    index: &IndexId,
) -> Result<Arc<CapletSurface<T>>> {
    let id = MarketObjectId::<CapletSurfaceStoreKind>::new(CAPLET_SURFACES_ID)?;
    market.get(&id)?.get(index)
}

/// Scalar-generic `MK02` calibration builder for a [`CapletSurface`].
pub struct CapletSurfaceBuilder {
    index: IndexId,
    valuation: Date,
    model: VolatilityModel,
    day_count: DayCount,
    expiries: Vec<f64>,
    strikes: Option<Vec<f64>>,
    initial_values: Vec<f64>,
    variables: Vec<VariableId>,
}

/// Specification for constructing a [`CapletSurfaceBuilder`].
#[derive(Debug, Clone)]
pub struct CapletSurfaceSpec {
    /// Underlying floating rate index.
    pub index: IndexId,
    /// Surface valuation date.
    pub valuation: Date,
    /// Volatility quotation convention.
    pub model: VolatilityModel,
    /// Expiry day-count convention.
    pub day_count: DayCount,
    /// Ascending positive expiry pillars in years.
    pub expiries: Vec<f64>,
    /// Optional ascending strike pillars in decimal rate units.
    pub strikes: Option<Vec<f64>>,
}

impl CapletSurfaceBuilder {
    /// Creates a builder with one independent variable per `(expiry, strike)` node in row-major order.
    ///
    /// # Errors
    ///
    /// Returns an error if dimensions or initial values are invalid.
    pub fn new(spec: CapletSurfaceSpec, initial_values: Vec<f64>) -> Result<Self> {
        let cols = spec.strikes.as_ref().map_or(1, Vec::len);
        if spec.expiries.is_empty()
            || cols == 0
            || initial_values.len() != spec.expiries.len() * cols
        {
            return Err(Error::InvalidSpecification(
                "caplet builder dimensions do not match initial values".into(),
            ));
        }
        let rows: Vec<Vec<f64>> = initial_values.chunks(cols).map(<[f64]>::to_vec).collect();
        let _ = CapletSurface::new(
            spec.valuation,
            spec.model,
            spec.day_count,
            spec.expiries.clone(),
            spec.strikes.clone(),
            rows,
        )?;
        let mut variables = Vec::with_capacity(initial_values.len());
        for (r_idx, exp) in spec.expiries.iter().enumerate() {
            for c_idx in 0..cols {
                variables.push(VariableId::new(format!(
                    "CAPLET.VOL|{}|R{r_idx}({exp:.4})|C{c_idx}",
                    spec.index
                ))?);
            }
        }
        Ok(Self {
            index: spec.index,
            valuation: spec.valuation,
            model: spec.model,
            day_count: spec.day_count,
            expiries: spec.expiries,
            strikes: spec.strikes,
            initial_values,
            variables,
        })
    }
}

impl<T: Real> MarketObjectBuilder<T> for CapletSurfaceBuilder {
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
        let cols = self.strikes.as_ref().map_or(1, Vec::len);
        let rows: Vec<Vec<T>> = parameters.chunks(cols).map(<[T]>::to_vec).collect();
        let surface = Arc::new(CapletSurface::new(
            self.valuation,
            self.model,
            self.day_count,
            self.expiries.clone(),
            self.strikes.clone(),
            rows,
        )?);
        let id = MarketObjectId::<CapletSurfaceStoreKind>::new(CAPLET_SURFACES_ID)?;
        let idx = self.index.clone();
        market.update_object(id, CapletSurfaceStore::new, |store| {
            store.insert(idx, surface);
        });
        Ok(())
    }
}

/// Payoff structure of an interest-rate cap, floor, or zero-cost/explicit collar.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CapFloorKind {
    /// Series of caplets paying `max(R - strike, 0)`.
    Cap {
        /// Cap strike rate as a decimal.
        strike: f64,
    },
    /// Series of floorlets paying `max(strike - R, 0)`.
    Floor {
        /// Floor strike rate as a decimal.
        strike: f64,
    },
    /// Long cap at `cap_strike` and short floor at `floor_strike`.
    Collar {
        /// Long cap strike rate as a decimal.
        cap_strike: f64,
        /// Short floor strike rate as a decimal.
        floor_strike: f64,
    },
}

/// Rate observation and effective-variance timing convention for caplets/floorlets.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CapletObservation {
    /// Forward-looking term rate fixed at period fixing date (`t_fix <= accrual_start`).
    ///
    /// If `skip_first_period` is `true` (standard spot-starting IBOR cap convention), the initial
    /// period whose fixing is already known at spot is excluded.
    InAdvance {
        /// Whether to exclude the initial spot-fixed period.
        skip_first_period: bool,
    },
    /// Backward-looking in-arrears RFR caplet (Lyashenko & Mercurio 2019), carrying volatility
    /// linearly through `[accrual_start, accrual_end]` so $T_{\text{eff}} = (T_{s} - t) + \frac{1}{3}(T_{e} - T_{s})$
    /// prior to `accrual_start`, and decaying cubically inside the accrual window.
    InArrearsRfr {
        /// Daily RFR compounding/averaging convention.
        fixing: RfrFixingMethod,
    },
}

/// Interest-rate cap, floor, or collar on a forward-looking term index or backward-looking RFR.
#[derive(Debug, Clone)]
pub struct CapFloor {
    /// Underlying coupon schedule.
    pub schedule: ScheduleSpec,
    /// Positive notional in currency units.
    pub notional: f64,
    /// Underlying floating index.
    pub index: IndexId,
    /// Fixing publication calendar.
    pub calendar: CalendarId,
    /// Coupon accrual day count.
    pub day_count: DayCount,
    /// Valuation and settlement currency.
    pub currency: Currency,
    /// Cap, floor, or collar strike specification.
    pub kind: CapFloorKind,
    /// Forward-looking vs Lyashenko-Mercurio in-arrears RFR observation convention.
    pub observation: CapletObservation,
    /// Long (`true`) or short (`false`) option position.
    pub long: bool,
    /// Calibration quote key (`Measure::NormalVol`, `Measure::LognormalVol`, or `Measure::Price`).
    pub quote_key: QuoteKey,
}

impl CapFloor {
    fn validate(&self) -> Result<()> {
        if !self.notional.is_finite() || self.notional <= 0.0 {
            return Err(Error::InvalidSpecification(
                "cap/floor notional must be positive and finite".into(),
            ));
        }
        match self.kind {
            CapFloorKind::Cap { strike } | CapFloorKind::Floor { strike } => {
                if !strike.is_finite() {
                    return Err(Error::InvalidSpecification(
                        "cap/floor strike must be finite".into(),
                    ));
                }
            }
            CapFloorKind::Collar {
                cap_strike,
                floor_strike,
            } => {
                if !cap_strike.is_finite() || !floor_strike.is_finite() || floor_strike > cap_strike
                {
                    return Err(Error::InvalidSpecification(
                        "collar requires finite floor_strike <= cap_strike".into(),
                    ));
                }
            }
        }
        Ok(())
    }

    /// Evaluates per-period optionlet PVs in chronological schedule order using `surface`.
    ///
    /// # Errors
    ///
    /// Propagates schedule, curve, fixing, or option-pricing errors.
    pub fn caplet_pvs_with_surface<T: Real>(
        &self,
        surface: &CapletSurface<T>,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<Vec<T>> {
        self.validate()?;
        let schedule = context.reference_data.make_schedule(&self.schedule)?;
        let discount = market.discount(self.currency, self.currency)?;
        let vol_dc = surface.day_count();
        let sign = if self.long { 1.0 } else { -1.0 };
        let mut pvs = Vec::new();

        for (idx, period) in schedule.periods().iter().enumerate() {
            if matches!(
                self.observation,
                CapletObservation::InAdvance {
                    skip_first_period: true
                }
            ) && idx == 0
            {
                continue;
            }
            if period.payment < context.valuation {
                continue;
            }
            let alpha = self.day_count.year_fraction(
                period.accrual_start,
                period.accrual_end,
                DayCountContext::default(),
            )?;
            let df = discount.value(period.payment)?;

            let (fwd, eff_time) = match &self.observation {
                CapletObservation::InAdvance { .. } => {
                    let fwd = if let Some(fix) = market.fixings().get(&self.index, period.fixing) {
                        T::from_f64(fix.value)
                    } else {
                        forward_rate(
                            market,
                            &self.index,
                            period.accrual_start,
                            period.accrual_end,
                            self.day_count,
                        )?
                    };
                    let t_fix = if period.fixing <= context.valuation {
                        0.0
                    } else {
                        vol_dc.year_fraction(
                            context.valuation,
                            period.fixing,
                            DayCountContext::default(),
                        )?
                    };
                    (fwd, t_fix)
                }
                CapletObservation::InArrearsRfr { fixing } => {
                    let coupon = RfrCoupon {
                        index: self.index.clone(),
                        calendar: self.calendar.clone(),
                        accrual_start: period.accrual_start,
                        accrual_end: period.accrual_end,
                        day_count: self.day_count,
                        spread: 0.0,
                        fixing: fixing.clone(),
                    };
                    let fwd = projected_rate(&coupon, market, context)?;
                    let t_eff = rfr_effective_expiry(
                        context.valuation,
                        period.accrual_start,
                        period.accrual_end,
                        vol_dc,
                    )?;
                    (fwd, t_eff)
                }
            };

            let caplet_value = match self.kind {
                CapFloorKind::Cap { strike } => {
                    self.single_optionlet(surface, fwd, strike, df, eff_time, OptionType::Call)?
                }
                CapFloorKind::Floor { strike } => {
                    self.single_optionlet(surface, fwd, strike, df, eff_time, OptionType::Put)?
                }
                CapFloorKind::Collar {
                    cap_strike,
                    floor_strike,
                } => {
                    let long_cap = self.single_optionlet(
                        surface,
                        fwd.clone(),
                        cap_strike,
                        df.clone(),
                        eff_time,
                        OptionType::Call,
                    )?;
                    let short_flr = self.single_optionlet(
                        surface,
                        fwd,
                        floor_strike,
                        df,
                        eff_time,
                        OptionType::Put,
                    )?;
                    long_cap - short_flr
                }
            };
            pvs.push(caplet_value * T::from_f64(sign * self.notional * alpha));
        }
        Ok(pvs)
    }

    fn single_optionlet<T: Real>(
        &self,
        surface: &CapletSurface<T>,
        forward: T,
        strike: f64,
        discount_factor: T,
        eff_time: f64,
        option_type: OptionType,
    ) -> Result<T> {
        let vol = if eff_time <= 0.0 {
            T::from_f64(0.0)
        } else {
            surface.volatility(eff_time, strike)?
        };
        Ok(forward_option_price(
            surface.model(),
            forward,
            T::from_f64(strike),
            discount_factor,
            vol,
            T::from_f64(eff_time),
            option_type,
        )?)
    }

    /// Evaluates per-period optionlet PVs using the [`CapletSurface`] registered in `market`.
    ///
    /// # Errors
    ///
    /// Propagates missing-surface or pricing errors.
    pub fn caplet_pvs<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<Vec<T>> {
        let surface = caplet_surface(market, &self.index)?;
        if surface.valuation_date() != context.valuation {
            return Err(Error::InvalidSpecification(
                "caplet surface valuation date differs from context valuation".into(),
            ));
        }
        self.caplet_pvs_with_surface(&surface, market, context)
    }

    /// Prices the cap, floor, or collar in its currency.
    ///
    /// # Errors
    ///
    /// Propagates missing-surface, curve, or domain errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        let mut total = T::from_f64(0.0);
        for pv in self.caplet_pvs(market, context)? {
            total = total + pv;
        }
        Ok(PricingResult::new(total))
    }

    /// Solves the flat volatility under `model` and `vol_day_count` that reproduces `target_pv`.
    ///
    /// # Errors
    ///
    /// Returns an error for a collar, non-positive position, or out-of-bounds `target_pv`.
    pub fn implied_volatility(
        &self,
        target_pv: f64,
        model: VolatilityModel,
        vol_day_count: DayCount,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<f64> {
        if matches!(self.kind, CapFloorKind::Collar { .. }) || !self.long {
            return Err(Error::InvalidSpecification(
                "cap/floor flat implied volatility requires a long single-strike Cap or Floor"
                    .into(),
            ));
        }
        let zero_surf = CapletSurface::from_term_volatilities(
            context.valuation,
            model,
            vol_day_count,
            vec![1.0],
            vec![0.0],
        )?;
        let intrinsic: f64 = self
            .caplet_pvs_with_surface(&zero_surf, market, context)?
            .into_iter()
            .sum();
        if target_pv + 1e-12 < intrinsic {
            return Err(Error::InvalidSpecification(
                "target cap/floor PV is below discounted intrinsic value".into(),
            ));
        }
        if (target_pv - intrinsic).abs() <= 1e-12 {
            return Ok(0.0);
        }
        let price_at = |vol: f64| -> tenorquant_core::Result<f64> {
            let surf = CapletSurface::from_term_volatilities(
                context.valuation,
                model,
                vol_day_count,
                vec![1.0],
                vec![vol],
            )
            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
            let sum: f64 = self
                .caplet_pvs_with_surface(&surf, market, context)
                .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?
                .into_iter()
                .sum();
            Ok(sum - target_pv)
        };
        let mut upper = match model {
            VolatilityModel::Normal => 0.05,
            VolatilityModel::Black76 | VolatilityModel::ShiftedBlack76 { .. } => 1.0,
        };
        for _ in 0..14 {
            if price_at(upper)? >= 0.0 {
                return Ok(brent(0.0, upper, 1e-12, 128, price_at)?.root);
            }
            upper *= 2.0;
        }
        Err(Error::NotConverged(
            "could not bracket flat cap/floor implied volatility".into(),
        ))
    }
    /// Evaluates the AD-generic flat implied volatility of this cap/floor under `model` against
    /// its model PV on `market`, preserving `Dual` and `Dual2` derivatives across stages.
    ///
    /// # Errors
    ///
    /// Returns an error for collars, short positions, or implied-volatility inversion failures.
    pub fn flat_implied_volatility_ad<T: Real>(
        &self,
        model: VolatilityModel,
        vol_day_count: DayCount,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        let (strike, option_type) = match self.kind {
            CapFloorKind::Cap { strike } if self.long => (strike, OptionType::Call),
            CapFloorKind::Floor { strike } if self.long => (strike, OptionType::Put),
            _ => {
                return Err(Error::InvalidSpecification(
                    "AD flat implied volatility requires a long single-strike Cap or Floor".into(),
                ));
            }
        };
        let target_pv = self.price(market, context)?.pv().clone();
        let schedule = context.reference_data.make_schedule(&self.schedule)?;
        let discount = market.discount(self.currency, self.currency)?;
        let mut active: Vec<(T, T, f64, f64)> = Vec::new();

        for (idx, period) in schedule.periods().iter().enumerate() {
            if matches!(
                self.observation,
                CapletObservation::InAdvance {
                    skip_first_period: true
                }
            ) && idx == 0
            {
                continue;
            }
            if period.payment < context.valuation {
                continue;
            }
            let alpha = self.day_count.year_fraction(
                period.accrual_start,
                period.accrual_end,
                DayCountContext::default(),
            )?;
            let df = discount.value(period.payment)?;
            let (fwd, eff_time) = match &self.observation {
                CapletObservation::InAdvance { .. } => {
                    let fwd = if let Some(fix) = market.fixings().get(&self.index, period.fixing) {
                        T::from_f64(fix.value)
                    } else {
                        forward_rate(
                            market,
                            &self.index,
                            period.accrual_start,
                            period.accrual_end,
                            self.day_count,
                        )?
                    };
                    let t_fix = if period.fixing <= context.valuation {
                        0.0
                    } else {
                        vol_dc_nonneg(vol_day_count, context.valuation, period.fixing)?
                    };
                    (fwd, t_fix)
                }
                CapletObservation::InArrearsRfr { fixing } => {
                    let coupon = RfrCoupon {
                        index: self.index.clone(),
                        calendar: self.calendar.clone(),
                        accrual_start: period.accrual_start,
                        accrual_end: period.accrual_end,
                        day_count: self.day_count,
                        spread: 0.0,
                        fixing: fixing.clone(),
                    };
                    let fwd = projected_rate(&coupon, market, context)?;
                    let t_eff = rfr_effective_expiry(
                        context.valuation,
                        period.accrual_start,
                        period.accrual_end,
                        vol_day_count,
                    )?;
                    (fwd, t_eff)
                }
            };
            active.push((fwd, df, eff_time, self.notional * alpha));
        }

        let primal_pv = target_pv.value();
        let primal_eval = |vol: f64| -> tenorquant_core::Result<f64> {
            let mut sum = 0.0;
            for (fwd, df, eff_t, weight) in &active {
                let unit = forward_option_price(
                    model,
                    fwd.value(),
                    strike,
                    df.value(),
                    vol,
                    *eff_t,
                    option_type,
                )?;
                sum += unit * *weight;
            }
            Ok(sum - primal_pv)
        };
        let at_zero = primal_eval(0.0)?;
        if at_zero.abs() <= 1e-13 {
            return Ok(T::from_f64(0.0));
        }
        if at_zero > 1e-12 {
            return Err(Error::InvalidSpecification(
                "cap/floor model PV is below discounted intrinsic value".into(),
            ));
        }
        let mut upper = match model {
            VolatilityModel::Normal => 0.05,
            VolatilityModel::Black76 | VolatilityModel::ShiftedBlack76 { .. } => 1.0,
        };
        let mut root_opt = None;
        for _ in 0..14 {
            if primal_eval(upper)? >= 0.0 {
                root_opt = Some(brent(0.0, upper, 1e-13, 128, primal_eval)?.root);
                break;
            }
            upper *= 2.0;
        }
        let sigma_0 = root_opt.ok_or_else(|| {
            Error::NotConverged("failed to bracket AD flat cap/floor implied volatility".into())
        })?;

        let mut vol = T::from_f64(sigma_0);
        for _ in 0..2 {
            let mut pv_acc = T::from_f64(0.0);
            let mut vega_acc = T::from_f64(0.0);
            for (fwd, df, eff_t, weight) in &active {
                let unit_p = forward_option_price(
                    model,
                    fwd.clone(),
                    T::from_f64(strike),
                    df.clone(),
                    vol.clone(),
                    T::from_f64(*eff_t),
                    option_type,
                )?;
                let unit_v = forward_option_vega(
                    model,
                    fwd.clone(),
                    T::from_f64(strike),
                    df.clone(),
                    vol.clone(),
                    T::from_f64(*eff_t),
                )?;
                pv_acc = pv_acc + unit_p * T::from_f64(*weight);
                vega_acc = vega_acc + unit_v * T::from_f64(*weight);
            }
            if vega_acc.value().abs() <= 1e-16 {
                break;
            }
            vol = vol - (pv_acc - target_pv.clone()) / vega_acc;
        }
        Ok(vol)
    }
}

fn vol_dc_nonneg(dc: DayCount, start: Date, end: Date) -> Result<f64> {
    if end <= start {
        return Ok(0.0);
    }
    Ok(dc.year_fraction(start, end, DayCountContext::default())?)
}

impl Priceable for CapFloor {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        CapFloor::price(self, market, context)
    }
}

impl<T: Real> CalibrationInstrument<T> for CapFloor {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        let surface = caplet_surface(market, &self.index)?;
        match self.quote_key.measure {
            Measure::Price => Ok(CapFloor::price(self, market, context)?.pv().clone()),
            Measure::NormalVol => self.flat_implied_volatility_ad(
                VolatilityModel::Normal,
                surface.day_count(),
                market,
                context,
            ),
            Measure::LognormalVol => {
                let log_model = match surface.model() {
                    VolatilityModel::Black76 | VolatilityModel::ShiftedBlack76 { .. } => {
                        surface.model()
                    }
                    VolatilityModel::Normal => VolatilityModel::Black76,
                };
                self.flat_implied_volatility_ad(log_model, surface.day_count(), market, context)
            }
            other => Err(Error::InvalidSpecification(format!(
                "unsupported CapFloor calibration measure {other}"
            ))),
        }
    }
}

fn rfr_effective_expiry(
    valuation: Date,
    accrual_start: Date,
    accrual_end: Date,
    vol_dc: DayCount,
) -> Result<f64> {
    if valuation >= accrual_end {
        return Ok(0.0);
    }
    let tau = vol_dc.year_fraction(accrual_start, accrual_end, DayCountContext::default())?;
    if tau <= 0.0 {
        return Ok(0.0);
    }
    if valuation <= accrual_start {
        let t_start = vol_dc.year_fraction(valuation, accrual_start, DayCountContext::default())?;
        Ok(t_start + tau / 3.0)
    } else {
        let rem = vol_dc.year_fraction(valuation, accrual_end, DayCountContext::default())?;
        Ok((rem * rem * rem) / (3.0 * tau * tau))
    }
}

/// One term cap/floor volatility benchmark quote used for caplet stripping.
#[derive(Debug, Clone)]
pub struct TermCapQuote {
    /// Term cap or floor contract ordered by increasing maturity.
    pub instrument: CapFloor,
    /// Quoted flat volatility under the stripping `VolatilityModel`.
    pub flat_volatility: f64,
}

/// Strips a term caplet [`CapletSurface`] sequentially from ordered [`TermCapQuote`]s.
///
/// Each benchmark `j` solves for the caplet volatility at the final active optionlet expiry of
/// `quotes[j].instrument` using Brent root-finding, reproducing every input term cap/floor price
/// within machine tolerance.
///
/// # Errors
///
/// Returns an error for empty/unsorted benchmarks, negative volatilities, or non-monotone total
/// variance preventing a positive incremental caplet volatility.
pub fn strip_caplet_volatilities(
    quotes: &[TermCapQuote],
    model: VolatilityModel,
    vol_day_count: DayCount,
    market: &Market<f64>,
    context: &MarketContext,
) -> Result<CapletSurface<f64>> {
    if quotes.is_empty() {
        return Err(Error::InvalidSpecification(
            "caplet stripping requires at least one term cap/floor quote".into(),
        ));
    }
    let index = quotes[0].instrument.index.clone();
    let mut expiries: Vec<f64> = Vec::with_capacity(quotes.len());
    let mut stripped_vols: Vec<f64> = Vec::with_capacity(quotes.len());

    for (q_idx, item) in quotes.iter().enumerate() {
        if item.instrument.index != index
            || !item.flat_volatility.is_finite()
            || item.flat_volatility < 0.0
        {
            return Err(Error::InvalidSpecification(format!(
                "invalid term cap quote at index {q_idx}"
            )));
        }
        let flat_surface = CapletSurface::from_term_volatilities(
            context.valuation,
            model,
            vol_day_count,
            vec![1.0],
            vec![item.flat_volatility],
        )?;
        let target_pv: f64 = item
            .instrument
            .caplet_pvs_with_surface(&flat_surface, market, context)?
            .into_iter()
            .sum();
        let last_expiry = final_optionlet_expiry(&item.instrument, vol_day_count, context)?;
        if let Some(prev_exp) = expiries.last()
            && last_expiry <= *prev_exp
        {
            return Err(Error::InvalidSpecification(
                "term cap quotes must have strictly increasing final optionlet expiries".into(),
            ));
        }

        let objective = |candidate_vol: f64| -> tenorquant_core::Result<f64> {
            let mut trial_exp = expiries.clone();
            trial_exp.push(last_expiry);
            let mut trial_vols = stripped_vols.clone();
            trial_vols.push(candidate_vol);
            let surf = CapletSurface::from_term_volatilities(
                context.valuation,
                model,
                vol_day_count,
                trial_exp,
                trial_vols,
            )
            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
            let pv: f64 = item
                .instrument
                .caplet_pvs_with_surface(&surf, market, context)
                .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?
                .into_iter()
                .sum();
            Ok(pv - target_pv)
        };

        let at_zero = objective(0.0)?;
        if at_zero > 1e-12 {
            return Err(Error::InvalidSpecification(format!(
                "calendar arbitrage in term cap quote {q_idx}: prior caplets exceed target PV"
            )));
        }
        let solved_vol = if at_zero.abs() <= 1e-12 {
            0.0
        } else {
            let mut upper = (item.flat_volatility * 2.5).max(0.02);
            let mut found = None;
            for _ in 0..14 {
                if objective(upper)? >= 0.0 {
                    found = Some(brent(0.0, upper, 1e-13, 128, objective)?.root);
                    break;
                }
                upper *= 2.0;
            }
            found.ok_or_else(|| {
                Error::NotConverged(format!("failed to strip caplet at quote {q_idx}"))
            })?
        };
        expiries.push(last_expiry);
        stripped_vols.push(solved_vol);
    }

    CapletSurface::from_term_volatilities(
        context.valuation,
        model,
        vol_day_count,
        expiries,
        stripped_vols,
    )
}

/// Strips smooth caplet volatilities across `quotes` with second-difference curvature penalty
/// `smoothing_weight >= 0.0`.
///
/// When `smoothing_weight == 0.0`, recovers the exact stripped caplet curve; positive weights trade
/// small repricing residuals against second-difference volatility smoothness.
///
/// # Errors
///
/// Propagates validation or least-squares non-convergence errors.
pub fn strip_smooth_caplet_volatilities(
    quotes: &[TermCapQuote],
    model: VolatilityModel,
    vol_day_count: DayCount,
    smoothing_weight: f64,
    market: &Market<f64>,
    context: &MarketContext,
) -> Result<CapletSurface<f64>> {
    if !smoothing_weight.is_finite() || smoothing_weight < 0.0 {
        return Err(Error::InvalidSpecification(
            "caplet smoothing_weight must be finite and non-negative".into(),
        ));
    }
    let initial = strip_caplet_volatilities(quotes, model, vol_day_count, market, context)?;
    if smoothing_weight == 0.0 || initial.expiries().len() < 3 {
        return Ok(initial);
    }
    let expiries = initial.expiries().to_vec();
    let init_vols: Vec<f64> = expiries
        .iter()
        .map(|e| initial.volatility(*e, 0.0))
        .collect::<Result<_>>()?;
    let mut precomputed_caps: Vec<(f64, f64, Vec<PrecomputedCaplet>)> =
        Vec::with_capacity(quotes.len());
    for q in quotes {
        let flat = CapletSurface::from_term_volatilities(
            context.valuation,
            model,
            vol_day_count,
            vec![1.0],
            vec![q.flat_volatility],
        )?;
        let target: f64 = q
            .instrument
            .caplet_pvs_with_surface(&flat, market, context)?
            .into_iter()
            .sum();
        let caplets = extract_caplets(&q.instrument, vol_day_count, market, context)?;
        precomputed_caps.push((target, q.instrument.notional, caplets));
    }

    let vars: Vec<VariableId> = (0..expiries.len())
        .map(|i| VariableId::new(format!("SMOOTH.CAPLET.{i}")))
        .collect::<tenorquant_core::Result<_>>()?;
    let log_init: Vec<f64> = init_vols.iter().map(|v| v.max(1e-6).ln()).collect();
    let sqrt_lambda = smoothing_weight.sqrt();

    let solved = least_squares(
        LeastSquaresMethod::LevenbergMarquardt,
        &log_init,
        &vars,
        Default::default(),
        |raw| {
            let vols: Vec<Dual> = raw
                .iter()
                .zip(&vars)
                .map(|(val, var)| Dual::variable(var.clone(), *val).exp())
                .collect();
            let surf = CapletSurface::from_term_volatilities(
                context.valuation,
                model,
                vol_day_count,
                expiries.clone(),
                vols.clone(),
            )
            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
            let mut residuals = Vec::with_capacity(precomputed_caps.len() + vols.len());
            for (target, notional, caplets) in &precomputed_caps {
                let mut pv = Dual::from_f64(0.0);
                for c in caplets {
                    let vol = if c.eff_time <= 0.0 {
                        Dual::from_f64(0.0)
                    } else {
                        surf.volatility(c.eff_time, c.strike)
                            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?
                    };
                    let unit = forward_option_price(
                        model,
                        Dual::from_f64(c.forward),
                        Dual::from_f64(c.strike),
                        Dual::from_f64(c.df),
                        vol,
                        Dual::from_f64(c.eff_time),
                        c.option_type,
                    )?;
                    pv = pv + unit * Dual::from_f64(c.signed_notional_alpha);
                }
                residuals.push((pv - Dual::from_f64(*target)) / Dual::from_f64(*notional));
            }
            for w in vols.windows(3) {
                let d2 = w[0].clone() - Dual::from_f64(2.0) * w[1].clone() + w[2].clone();
                residuals.push(d2 * Dual::from_f64(sqrt_lambda));
            }
            Ok(residuals)
        },
    )?;

    let fitted: Vec<f64> = solved.parameters.into_iter().map(f64::exp).collect();
    CapletSurface::from_term_volatilities(context.valuation, model, vol_day_count, expiries, fitted)
}

struct PrecomputedCaplet {
    forward: f64,
    strike: f64,
    df: f64,
    eff_time: f64,
    signed_notional_alpha: f64,
    option_type: OptionType,
}

fn extract_caplets(
    cap: &CapFloor,
    vol_dc: DayCount,
    market: &Market<f64>,
    context: &MarketContext,
) -> Result<Vec<PrecomputedCaplet>> {
    cap.validate()?;
    let (strike, option_type) = match cap.kind {
        CapFloorKind::Cap { strike } => (strike, OptionType::Call),
        CapFloorKind::Floor { strike } => (strike, OptionType::Put),
        CapFloorKind::Collar { .. } => {
            return Err(Error::InvalidSpecification(
                "caplet stripping requires single-strike Cap or Floor quotes".into(),
            ));
        }
    };
    let schedule = context.reference_data.make_schedule(&cap.schedule)?;
    let discount = market.discount(cap.currency, cap.currency)?;
    let sign = if cap.long { 1.0 } else { -1.0 };
    let mut out = Vec::new();
    for (idx, period) in schedule.periods().iter().enumerate() {
        if matches!(
            cap.observation,
            CapletObservation::InAdvance {
                skip_first_period: true
            }
        ) && idx == 0
        {
            continue;
        }
        if period.payment < context.valuation {
            continue;
        }
        let alpha = cap.day_count.year_fraction(
            period.accrual_start,
            period.accrual_end,
            DayCountContext::default(),
        )?;
        let df = discount.value(period.payment)?;
        let (forward, eff_time) = match &cap.observation {
            CapletObservation::InAdvance { .. } => {
                let fwd = if let Some(fix) = market.fixings().get(&cap.index, period.fixing) {
                    fix.value
                } else {
                    forward_rate(
                        market,
                        &cap.index,
                        period.accrual_start,
                        period.accrual_end,
                        cap.day_count,
                    )?
                };
                let t_fix = if period.fixing <= context.valuation {
                    0.0
                } else {
                    vol_dc.year_fraction(
                        context.valuation,
                        period.fixing,
                        DayCountContext::default(),
                    )?
                };
                (fwd, t_fix)
            }
            CapletObservation::InArrearsRfr { fixing } => {
                let coupon = RfrCoupon {
                    index: cap.index.clone(),
                    calendar: cap.calendar.clone(),
                    accrual_start: period.accrual_start,
                    accrual_end: period.accrual_end,
                    day_count: cap.day_count,
                    spread: 0.0,
                    fixing: fixing.clone(),
                };
                let fwd = projected_rate(&coupon, market, context)?;
                let t_eff = rfr_effective_expiry(
                    context.valuation,
                    period.accrual_start,
                    period.accrual_end,
                    vol_dc,
                )?;
                (fwd, t_eff)
            }
        };
        out.push(PrecomputedCaplet {
            forward,
            strike,
            df,
            eff_time,
            signed_notional_alpha: sign * cap.notional * alpha,
            option_type,
        });
    }
    Ok(out)
}

fn final_optionlet_expiry(
    cap: &CapFloor,
    vol_dc: DayCount,
    context: &MarketContext,
) -> Result<f64> {
    let schedule = context.reference_data.make_schedule(&cap.schedule)?;
    let last = schedule
        .periods()
        .last()
        .ok_or_else(|| Error::InvalidSpecification("cap schedule has no periods".into()))?;
    match &cap.observation {
        CapletObservation::InAdvance { .. } => {
            if last.fixing <= context.valuation {
                return Err(Error::InvalidSpecification(
                    "final caplet fixing is not in the future".into(),
                ));
            }
            Ok(vol_dc.year_fraction(context.valuation, last.fixing, DayCountContext::default())?)
        }
        CapletObservation::InArrearsRfr { .. } => rfr_effective_expiry(
            context.valuation,
            last.accrual_start,
            last.accrual_end,
            vol_dc,
        ),
    }
}

/// Margining and discounting convention for listed STIR futures options.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum FuturesMarginStyle {
    /// Upfront equity-style premium discounted from `expiry_date` to valuation date.
    DiscountedUpfront,
    /// Futures-style daily variation margining (undiscounted expected payoff, `DF = 1`).
    FuturesMargined,
}

/// European option on a listed short-term interest-rate future (`P = 100 * (1 - R)`).
///
/// A Call on futures price `P > price_strike` corresponds to a Put (floorlet) on implied rate
/// `R < 1 - price_strike / 100`, while a Put on futures price corresponds to a Call (caplet) on
/// implied rate.
#[derive(Debug, Clone)]
pub struct StirFutureOption {
    /// Underlying STIR futures contract.
    pub future: StirFuture,
    /// Option expiry date (`valuation <= expiry_date <= future.accrual_end`).
    pub expiry_date: Date,
    /// Strike in futures price points (such as `96.00` for a `4.00%` rate strike).
    pub price_strike: f64,
    /// Call or Put on the futures price `P`.
    pub option_type: OptionType,
    /// Contract currency.
    pub currency: Currency,
    /// Notional value of `1.00` futures price point (e.g. `$2,500` for 3M `$1M` CME SR3 = `25/bp * 100`).
    pub point_value: f64,
    /// Upfront discounting vs futures-style margining convention.
    pub margin_style: FuturesMarginStyle,
    /// Long (`true`) or short (`false`) option position.
    pub long: bool,
}

impl StirFutureOption {
    /// Prices the STIR futures option using the [`CapletSurface`] registered for `future.index`.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid strikes/point values, missing surface/curves, or expired contracts.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        if !self.price_strike.is_finite()
            || self.price_strike <= 0.0
            || self.price_strike >= 200.0
            || !self.point_value.is_finite()
            || self.point_value <= 0.0
            || self.expiry_date < context.valuation
        {
            return Err(Error::InvalidSpecification(
                "invalid STIR futures option strike, point_value, or expiry_date".into(),
            ));
        }
        let surface = caplet_surface(market, &self.future.index)?;
        let rate_strike = 1.0 - self.price_strike / 100.0;
        let futures_price = self.future.price(market, context)?;
        let implied_rate = (T::from_f64(100.0) - futures_price) / T::from_f64(100.0);
        let rate_option_type = match self.option_type {
            OptionType::Call => OptionType::Put,
            OptionType::Put => OptionType::Call,
        };
        let t_exp = if self.expiry_date == context.valuation {
            0.0
        } else {
            surface.day_count().year_fraction(
                context.valuation,
                self.expiry_date,
                DayCountContext::default(),
            )?
        };
        let vol = if t_exp <= 0.0 {
            T::from_f64(0.0)
        } else {
            surface.volatility(t_exp, rate_strike)?
        };
        let df = match self.margin_style {
            FuturesMarginStyle::DiscountedUpfront => market
                .discount(self.currency, self.currency)?
                .value(self.expiry_date)?,
            FuturesMarginStyle::FuturesMargined => T::from_f64(1.0),
        };
        let unit_rate_opt = forward_option_price(
            surface.model(),
            implied_rate,
            T::from_f64(rate_strike),
            df,
            vol,
            T::from_f64(t_exp),
            rate_option_type,
        )?;
        let sign = if self.long { 1.0 } else { -1.0 };
        // 1.00 decimal rate move == 100.0 futures price points.
        Ok(PricingResult::new(
            unit_rate_opt * T::from_f64(sign * 100.0 * self.point_value),
        ))
    }

    /// Solves implied volatility from an observed option `pv` in currency units.
    ///
    /// # Errors
    ///
    /// Propagates pricing or implied-volatility bounds errors.
    pub fn implied_volatility(
        &self,
        pv: f64,
        model: VolatilityModel,
        vol_day_count: DayCount,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<f64> {
        if !self.long {
            return Err(Error::InvalidSpecification(
                "STIR option implied volatility requires long = true".into(),
            ));
        }
        let rate_strike = 1.0 - self.price_strike / 100.0;
        let futures_price = self.future.price(market, context)?;
        let implied_rate = (100.0 - futures_price) / 100.0;
        let rate_option_type = match self.option_type {
            OptionType::Call => OptionType::Put,
            OptionType::Put => OptionType::Call,
        };
        let t_exp = vol_dc_positive(vol_day_count, context.valuation, self.expiry_date)?;
        let df = match self.margin_style {
            FuturesMarginStyle::DiscountedUpfront => market
                .discount(self.currency, self.currency)?
                .value(self.expiry_date)?,
            FuturesMarginStyle::FuturesMargined => 1.0,
        };
        let unit_price = pv / (100.0 * self.point_value);
        match model {
            VolatilityModel::Normal => Ok(bachelier_implied_volatility(
                unit_price,
                implied_rate,
                rate_strike,
                df,
                t_exp,
                rate_option_type,
            )?),
            VolatilityModel::Black76 => Ok(shifted_black_implied_volatility(
                unit_price,
                implied_rate,
                rate_strike,
                0.0,
                df,
                t_exp,
                rate_option_type,
            )?),
            VolatilityModel::ShiftedBlack76 { shift } => Ok(shifted_black_implied_volatility(
                unit_price,
                implied_rate,
                rate_strike,
                shift,
                df,
                t_exp,
                rate_option_type,
            )?),
        }
    }
}

fn vol_dc_positive(dc: DayCount, start: Date, end: Date) -> Result<f64> {
    if end <= start {
        return Err(Error::InvalidSpecification(
            "implied volatility requires expiry_date > valuation".into(),
        ));
    }
    Ok(dc.year_fraction(start, end, DayCountContext::default())?)
}

impl Priceable for StirFutureOption {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        StirFutureOption::price(self, market, context)
    }
}

/// Exercise style for listed futures options (such as CME Treasury or Eurex Bund futures options).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FuturesExerciseStyle {
    /// European exercise at `expiry_date` only (closed-form Black-76).
    European,
    /// American early exercise up to `expiry_date` evaluated on a zero-drift Cox-Ross-Rubinstein
    /// futures binomial tree with `tree_steps` time steps.
    American {
        /// Positive number of binomial tree steps (for example `128`).
        tree_steps: usize,
    },
}

/// Exchange-traded option on a deliverable [`BondFuture`] (such as CME ZN/ZB or Eurex FGBL).
///
/// Queries lognormal price volatility from [`VOLATILITY_CUBE_ID`] under `volatility_id` at
/// `(expiry_years, price_strike)` and evaluates the option against [`BondFuture::fair_futures_price`].
#[derive(Debug, Clone)]
pub struct BondFutureOption {
    /// Underlying bond futures contract (`expiry_date <= future.delivery_date`).
    pub future: BondFuture,
    /// Volatility surface identifier inside [`VOLATILITY_CUBE_ID`].
    pub volatility_id: VolatilityId,
    /// Option expiry date.
    pub expiry_date: Date,
    /// Strike in 100-face futures price points (such as `110.0`).
    pub price_strike: f64,
    /// Call or Put on the bond futures price.
    pub option_type: OptionType,
    /// Expiry day-count convention (defaults in practice to `DayCount::Act365F`).
    pub vol_day_count: DayCount,
    /// European vs American exercise style per exchange specification.
    pub exercise_style: FuturesExerciseStyle,
    /// Upfront discounting (CME style) vs futures-style variation margining (Eurex style).
    pub margin_style: FuturesMarginStyle,
    /// Long (`true`) or short (`false`) option position.
    pub long: bool,
}

impl BondFutureOption {
    /// Prices the bond futures option in `future.bond.currency` units (`notional / 100 * unit_price`).
    ///
    /// # Errors
    ///
    /// Returns an error for invalid dates/strikes, missing volatility surface, or tree step count `0`.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        if !self.price_strike.is_finite()
            || self.price_strike <= 0.0
            || self.expiry_date < context.valuation
            || self.expiry_date > self.future.delivery_date
        {
            return Err(Error::InvalidSpecification(
                "invalid bond futures option strike or expiry_date".into(),
            ));
        }
        let forward_price = self.future.fair_futures_price(market, context)?;
        let ccy = self.future.bond.currency;
        let df = match self.margin_style {
            FuturesMarginStyle::DiscountedUpfront => {
                market.discount(ccy, ccy)?.value(self.expiry_date)?
            }
            FuturesMarginStyle::FuturesMargined => T::from_f64(1.0),
        };
        let t_exp = if self.expiry_date == context.valuation {
            0.0
        } else {
            self.vol_day_count.year_fraction(
                context.valuation,
                self.expiry_date,
                DayCountContext::default(),
            )?
        };
        let vol = if t_exp <= 0.0 {
            T::from_f64(0.0)
        } else {
            let cube_id = MarketObjectId::<VolatilityCubeKind>::new(VOLATILITY_CUBE_ID)?;
            market
                .get(&cube_id)?
                .value(&self.volatility_id, t_exp, self.price_strike)?
        };
        let unit = match self.exercise_style {
            FuturesExerciseStyle::European => black_price(
                forward_price,
                T::from_f64(self.price_strike),
                df,
                vol,
                T::from_f64(t_exp),
                self.option_type,
            )?,
            FuturesExerciseStyle::American { tree_steps } => crr_futures_american(
                forward_price,
                self.price_strike,
                df,
                vol,
                t_exp,
                self.option_type,
                tree_steps,
            )?,
        };
        let sign = if self.long { 1.0 } else { -1.0 };
        Ok(PricingResult::new(
            unit * T::from_f64(sign * self.future.notional / 100.0),
        ))
    }

    /// Solves Black-76 implied volatility for a European bond futures option from currency `pv`.
    ///
    /// # Errors
    ///
    /// Returns an error if `exercise_style` is not `European`, `long == false`, or bounds fail.
    pub fn implied_volatility(
        &self,
        pv: f64,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<f64> {
        if self.exercise_style != FuturesExerciseStyle::European || !self.long {
            return Err(Error::InvalidSpecification(
                "closed-form bond futures implied volatility requires a long European option"
                    .into(),
            ));
        }
        let forward_price = self.future.fair_futures_price(market, context)?;
        let ccy = self.future.bond.currency;
        let df = match self.margin_style {
            FuturesMarginStyle::DiscountedUpfront => {
                market.discount(ccy, ccy)?.value(self.expiry_date)?
            }
            FuturesMarginStyle::FuturesMargined => 1.0,
        };
        let t_exp = vol_dc_positive(self.vol_day_count, context.valuation, self.expiry_date)?;
        let unit_price = pv / (self.future.notional / 100.0);
        Ok(black_implied_volatility(
            unit_price,
            forward_price,
            self.price_strike,
            df,
            t_exp,
            self.option_type,
        )?)
    }
}

fn crr_futures_american<T: Real>(
    forward: T,
    strike: f64,
    total_df: T,
    volatility: T,
    time: f64,
    option_type: OptionType,
    steps: usize,
) -> Result<T> {
    if steps == 0 {
        return Err(Error::InvalidSpecification(
            "American futures tree requires tree_steps >= 1".into(),
        ));
    }
    let k_t = T::from_f64(strike);
    if time <= 0.0 || volatility.value() <= 0.0 {
        return Ok(total_df * intrinsic_value(forward, k_t, option_type));
    }
    let dt = time / (steps as f64);
    let sqrt_dt = dt.sqrt();
    let u = (volatility * T::from_f64(sqrt_dt)).exp();
    let d = T::from_f64(1.0) / u.clone();
    let p = (T::from_f64(1.0) - d.clone()) / (u.clone() - d.clone());
    if p.value() <= 0.0 || p.value() >= 1.0 {
        return Err(Error::InvalidSpecification(
            "CRR futures risk-neutral probability left (0, 1); increase tree_steps".into(),
        ));
    }
    let q = T::from_f64(1.0) - p.clone();
    let step_df = total_df.powf(1.0 / (steps as f64))?;

    let mut values = Vec::with_capacity(steps + 1);
    for j in 0..=steps {
        let up_pow = u.clone().powf(j as f64)?;
        let dn_pow = d.clone().powf((steps - j) as f64)?;
        let node_fwd = forward.clone() * up_pow * dn_pow;
        values.push(intrinsic_value(node_fwd, k_t.clone(), option_type));
    }
    for step in (0..steps).rev() {
        for j in 0..=step {
            let cont = step_df.clone()
                * (p.clone() * values[j + 1].clone() + q.clone() * values[j].clone());
            let up_pow = u.clone().powf(j as f64)?;
            let dn_pow = d.clone().powf((step - j) as f64)?;
            let node_fwd = forward.clone() * up_pow * dn_pow;
            let exercise = intrinsic_value(node_fwd, k_t.clone(), option_type);
            values[j] = if exercise.value() > cont.value() {
                exercise
            } else {
                cont
            };
        }
    }
    Ok(values.remove(0))
}

impl Priceable for BondFutureOption {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        BondFutureOption::price(self, market, context)
    }
}
