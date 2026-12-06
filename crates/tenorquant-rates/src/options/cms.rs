//! Constant-maturity swap (CMS) coupons, legs, swaps, and caps/floors via Hagan (2003) static
//! swaption replication over a [`SwaptionCube`].

use serde::{Deserialize, Serialize};
use tenorquant_core::{Currency, Date, DayCount, DayCountContext, Real, ScheduleSpec, Tenor};
use tenorquant_data::{ConventionId, ReferenceData};
use tenorquant_market::{
    Error, Market, MarketContext, OptionType, Result, VolatilityModel, forward_option_price,
    intrinsic_value,
};
use tenorquant_pricing::{Priceable, PricingResult};

use crate::options::swaption::{SwaptionCube, swaption_cube};
use crate::{FixedLeg, InstrumentConvention, Ois, OisTrade, RfrLeg};

/// Explicit integration bounds and composite Simpson quadrature settings for Hagan (2003) static
/// swaption replication of CMS coupons.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CmsReplicationConfig {
    /// Lower strike cut-off in decimal rate units (must satisfy model positivity bounds).
    pub lower_strike: f64,
    /// Upper strike cut-off in decimal rate units (`upper_strike > lower_strike`).
    pub upper_strike: f64,
    /// Positive even number of composite Simpson subintervals per integration wing.
    pub quadrature_intervals: usize,
}

impl CmsReplicationConfig {
    /// Standard normal-volatility replication settings (`[-0.02, 0.20]`, `120` Simpson subintervals per wing).
    pub fn default_normal() -> Self {
        Self {
            lower_strike: -0.02,
            upper_strike: 0.20,
            quadrature_intervals: 120,
        }
    }

    /// Standard lognormal Black-76 replication settings (`[0.0005, 0.20]`, `120` Simpson subintervals per wing).
    pub fn default_lognormal() -> Self {
        Self {
            lower_strike: 0.0005,
            upper_strike: 0.20,
            quadrature_intervals: 120,
        }
    }

    /// Validates strike cut-offs and quadrature interval parity against `model`.
    ///
    /// # Errors
    ///
    /// Returns an error for non-finite bounds, `lower_strike >= upper_strike`, odd/zero interval
    /// counts, or strikes violating lognormal / shifted-lognormal positivity.
    pub fn validate(&self, model: VolatilityModel) -> Result<()> {
        if !self.lower_strike.is_finite()
            || !self.upper_strike.is_finite()
            || self.lower_strike >= self.upper_strike
            || self.quadrature_intervals < 2
            || !self.quadrature_intervals.is_multiple_of(2)
        {
            return Err(Error::InvalidSpecification(
                "CMS replication requires finite lower_strike < upper_strike and a positive even quadrature_intervals"
                    .into(),
            ));
        }
        match model {
            VolatilityModel::Normal => {}
            VolatilityModel::Black76 => {
                if self.lower_strike <= 0.0 {
                    return Err(Error::InvalidSpecification(
                        "Black76 CMS replication requires lower_strike > 0".into(),
                    ));
                }
            }
            VolatilityModel::ShiftedBlack76 { shift } => {
                if self.lower_strike + shift <= 0.0 {
                    return Err(Error::InvalidSpecification(
                        "ShiftedBlack76 CMS replication requires lower_strike + shift > 0".into(),
                    ));
                }
            }
        }
        Ok(())
    }
}

impl Default for CmsReplicationConfig {
    fn default() -> Self {
        Self::default_normal()
    }
}

/// Payoff form of an individual [`CmsCoupon`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CmsPayoffKind {
    /// Linear CMS swaplet paying `gearing * S_T + spread`.
    Swaplet,
    /// CMS caplet paying `gearing * max(S_T - strike, 0)`.
    Caplet {
        /// Caplet strike rate as a decimal.
        strike: f64,
    },
    /// CMS floorlet paying `gearing * max(strike - S_T, 0)`.
    Floorlet {
        /// Floorlet strike rate as a decimal.
        strike: f64,
    },
}

/// Single constant-maturity swaplet, caplet, or floorlet valued via Hagan (2003) static replication
/// (`Standard` yield-annuity ratio $G(S) = (1 + S/q)^{-\delta} / \sum_{j=1}^n \frac{1}{q}(1 + S/q)^{-j}$).
#[derive(Debug, Clone)]
pub struct CmsCoupon {
    /// Swap-rate observation date.
    pub fixing_date: Date,
    /// Coupon accrual start date.
    pub accrual_start: Date,
    /// Coupon accrual end date.
    pub accrual_end: Date,
    /// Coupon payment date.
    pub payment_date: Date,
    /// Coupon accrual day-count convention.
    pub day_count: DayCount,
    /// Positive notional in currency units.
    pub notional: f64,
    /// Settlement currency.
    pub currency: Currency,
    /// Rate multiplier (`1.0` for standard CMS coupons).
    pub gearing: f64,
    /// Additive decimal spread applied to [`CmsPayoffKind::Swaplet`].
    pub spread: f64,
    /// Reference swap starting off `fixing_date`.
    pub underlying_swap: Ois,
    /// Reference swap tenor in years used to query the [`SwaptionCube`].
    pub swap_tenor_years: f64,
    /// Convention identifier routing into [`SwaptionCube`].
    pub convention: ConventionId,
    /// Swaplet, caplet, or floorlet payoff kind.
    pub payoff: CmsPayoffKind,
    /// Explicit strike cut-offs and quadrature resolution.
    pub replication: CmsReplicationConfig,
}

impl CmsCoupon {
    fn validate(&self) -> Result<()> {
        if !self.notional.is_finite()
            || self.notional <= 0.0
            || !self.gearing.is_finite()
            || !self.spread.is_finite()
            || self.accrual_start >= self.accrual_end
            || !self.swap_tenor_years.is_finite()
            || self.swap_tenor_years <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "invalid CMS coupon notional, gearing, spread, dates, or swap_tenor_years".into(),
            ));
        }
        if let CmsPayoffKind::Caplet { strike } | CmsPayoffKind::Floorlet { strike } = self.payoff
            && !strike.is_finite()
        {
            return Err(Error::InvalidSpecification(
                "CMS caplet/floorlet strike must be finite".into(),
            ));
        }
        Ok(())
    }

    fn swap_g_geometry(&self, context: &MarketContext) -> Result<(f64, usize, f64)> {
        let schedule = context
            .reference_data
            .make_schedule(&self.underlying_swap.fixed.schedule)?;
        let periods = schedule.periods().len();
        if periods == 0 {
            return Err(Error::InvalidSpecification(
                "CMS reference swap schedule has no periods".into(),
            ));
        }
        let eff = schedule.periods()[0].accrual_start;
        // GFunctionStandard indexes denominator periods as j = 1..=n, so payment delay delta uses
        // Act/365F year fractions on the same 1Y == 1.0 scale (matching QuantLib NumericHaganPricer).
        let tau = if self.payment_date >= eff {
            DayCount::Act365F.year_fraction(eff, self.payment_date, DayCountContext::default())?
        } else {
            -DayCount::Act365F.year_fraction(self.payment_date, eff, DayCountContext::default())?
        };
        let freq = self
            .underlying_swap
            .fixed
            .schedule
            .frequency
            .periods_per_year();
        Ok((freq, periods, freq * tau))
    }

    /// Returns the unadjusted forward par swap rate $F$ of `underlying_swap`.
    ///
    /// # Errors
    ///
    /// Propagates curve or schedule errors.
    pub fn unadjusted_forward_rate<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        self.validate()?;
        self.underlying_swap.par_rate(market, context)
    }

    /// Evaluates the payment-measure expected swap rate $\mathbb{E}^{\mathbb{Q}_p}(S_T)$ against `cube`.
    ///
    /// Uses affine-in-$F$ composite Simpson quadrature nodes on $[K_{\min}, F]$ and $[F, K_{\max}]$
    /// so first- and second-order AD (`Dual` and `Dual2`) differentiate the moving ATM split point
    /// with exact Leibniz boundary terms.
    ///
    /// # Errors
    ///
    /// Propagates replication-bound, cube, or numerical domain errors.
    pub fn convexity_adjusted_rate_with_cube<T: Real>(
        &self,
        cube: &SwaptionCube<T>,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        self.validate()?;
        self.replication.validate(cube.model())?;
        let forward = self.underlying_swap.par_rate(market, context)?;
        if self.fixing_date <= context.valuation {
            return Ok(forward);
        }
        let f_val = forward.value();
        if f_val <= self.replication.lower_strike || f_val >= self.replication.upper_strike {
            return Err(Error::InvalidSpecification(format!(
                "forward swap rate {f_val:.6} lies outside CMS replication bounds [{}, {}]",
                self.replication.lower_strike, self.replication.upper_strike
            )));
        }
        let t_exp = cube.day_count().year_fraction(
            context.valuation,
            self.fixing_date,
            DayCountContext::default(),
        )?;
        if t_exp <= 0.0 {
            return Ok(forward);
        }
        let (freq, periods, delay_delta) = self.swap_g_geometry(context)?;
        let (g_f, _, _) = g_and_derivatives(forward.clone(), freq, periods, delay_delta)?;

        let m = self.replication.quadrature_intervals;
        let k_min = T::from_f64(self.replication.lower_strike);
        let k_max = T::from_f64(self.replication.upper_strike);

        // Left wing [K_min, F]: OTM receiver swaptions (Put).
        let h_left = (forward.clone() - k_min.clone()) / T::from_f64(m as f64);
        let mut sum_left = T::from_f64(0.0);
        for i in 0..=m {
            let k_i = k_min.clone() + h_left.clone() * T::from_f64(i as f64);
            let (_, gp, gpp) = g_and_derivatives(k_i.clone(), freq, periods, delay_delta)?;
            let weight_fn =
                (T::from_f64(2.0) * gp + (k_i.clone() - forward.clone()) * gpp) / g_f.clone();
            let vol =
                cube.volatility(t_exp, self.swap_tenor_years, forward.clone(), k_i.clone())?;
            let put = forward_option_price(
                cube.model(),
                forward.clone(),
                k_i,
                T::from_f64(1.0),
                vol,
                T::from_f64(t_exp),
                OptionType::Put,
            )?;
            let simpson_w = simpson_coeff(i, m);
            sum_left = sum_left + weight_fn * put * T::from_f64(simpson_w);
        }
        let integral_left = sum_left * h_left / T::from_f64(3.0);

        // Right wing [F, K_max]: OTM payer swaptions (Call).
        let h_right = (k_max - forward.clone()) / T::from_f64(m as f64);
        let mut sum_right = T::from_f64(0.0);
        for i in 0..=m {
            let k_i = forward.clone() + h_right.clone() * T::from_f64(i as f64);
            let (_, gp, gpp) = g_and_derivatives(k_i.clone(), freq, periods, delay_delta)?;
            let weight_fn =
                (T::from_f64(2.0) * gp + (k_i.clone() - forward.clone()) * gpp) / g_f.clone();
            let vol =
                cube.volatility(t_exp, self.swap_tenor_years, forward.clone(), k_i.clone())?;
            let call = forward_option_price(
                cube.model(),
                forward.clone(),
                k_i,
                T::from_f64(1.0),
                vol,
                T::from_f64(t_exp),
                OptionType::Call,
            )?;
            let simpson_w = simpson_coeff(i, m);
            sum_right = sum_right + weight_fn * call * T::from_f64(simpson_w);
        }
        let integral_right = sum_right * h_right / T::from_f64(3.0);

        Ok(forward + integral_left + integral_right)
    }

    /// Evaluates the payment-measure expected swap rate $\mathbb{E}^{\mathbb{Q}_p}(S_T)$ from `market`.
    ///
    /// # Errors
    ///
    /// Propagates missing-cube or replication errors.
    pub fn convexity_adjusted_rate<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        let cube = swaption_cube(market, &self.convention)?;
        if cube.valuation_date() != context.valuation {
            return Err(Error::InvalidSpecification(
                "swaption cube valuation date differs from context valuation".into(),
            ));
        }
        self.convexity_adjusted_rate_with_cube(&cube, market, context)
    }

    /// Returns the pure CMS convexity adjustment $\mathbb{E}^{\mathbb{Q}_p}(S_T) - F$.
    ///
    /// # Errors
    ///
    /// Propagates missing-cube or replication errors.
    pub fn convexity_adjustment<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        let adj = self.convexity_adjusted_rate(market, context)?;
        let fwd = self.unadjusted_forward_rate(market, context)?;
        Ok(adj - fwd)
    }

    fn otm_caplet_rate<T: Real>(
        &self,
        strike: f64,
        cube: &SwaptionCube<T>,
        forward: &T,
        t_exp: f64,
        g_geom: (f64, usize, f64),
    ) -> Result<T> {
        if strike >= self.replication.upper_strike {
            return Ok(T::from_f64(0.0));
        }
        let (freq, periods, delay_delta) = g_geom;
        let (g_f, _, _) = g_and_derivatives(forward.clone(), freq, periods, delay_delta)?;
        let k_star = T::from_f64(strike);
        let (g_kstar, _, _) = g_and_derivatives(k_star.clone(), freq, periods, delay_delta)?;
        let vol_star = cube.volatility(
            t_exp,
            self.swap_tenor_years,
            forward.clone(),
            k_star.clone(),
        )?;
        let call_star = forward_option_price(
            cube.model(),
            forward.clone(),
            k_star.clone(),
            T::from_f64(1.0),
            vol_star,
            T::from_f64(t_exp),
            OptionType::Call,
        )?;
        let leading = (g_kstar / g_f.clone()) * call_star;

        let m = self.replication.quadrature_intervals;
        let step = (self.replication.upper_strike - strike) / (m as f64);
        let mut sum = T::from_f64(0.0);
        for i in 0..=m {
            let k_val = strike + step * (i as f64);
            let k_t = T::from_f64(k_val);
            let (_, gp, gpp) = g_and_derivatives(k_t.clone(), freq, periods, delay_delta)?;
            let weight_fn =
                (T::from_f64(2.0) * gp + T::from_f64(k_val - strike) * gpp) / g_f.clone();
            let vol =
                cube.volatility(t_exp, self.swap_tenor_years, forward.clone(), k_t.clone())?;
            let call = forward_option_price(
                cube.model(),
                forward.clone(),
                k_t,
                T::from_f64(1.0),
                vol,
                T::from_f64(t_exp),
                OptionType::Call,
            )?;
            sum = sum + weight_fn * call * T::from_f64(simpson_coeff(i, m));
        }
        Ok(leading + sum * T::from_f64(step / 3.0))
    }

    fn otm_floorlet_rate<T: Real>(
        &self,
        strike: f64,
        cube: &SwaptionCube<T>,
        forward: &T,
        t_exp: f64,
        g_geom: (f64, usize, f64),
    ) -> Result<T> {
        if strike <= self.replication.lower_strike {
            return Ok(T::from_f64(0.0));
        }
        let (freq, periods, delay_delta) = g_geom;
        let (g_f, _, _) = g_and_derivatives(forward.clone(), freq, periods, delay_delta)?;
        let k_star = T::from_f64(strike);
        let (g_kstar, _, _) = g_and_derivatives(k_star.clone(), freq, periods, delay_delta)?;
        let vol_star = cube.volatility(
            t_exp,
            self.swap_tenor_years,
            forward.clone(),
            k_star.clone(),
        )?;
        let put_star = forward_option_price(
            cube.model(),
            forward.clone(),
            k_star.clone(),
            T::from_f64(1.0),
            vol_star,
            T::from_f64(t_exp),
            OptionType::Put,
        )?;
        let leading = (g_kstar / g_f.clone()) * put_star;

        let m = self.replication.quadrature_intervals;
        let step = (strike - self.replication.lower_strike) / (m as f64);
        let mut sum = T::from_f64(0.0);
        for i in 0..=m {
            let k_val = self.replication.lower_strike + step * (i as f64);
            let k_t = T::from_f64(k_val);
            let (_, gp, gpp) = g_and_derivatives(k_t.clone(), freq, periods, delay_delta)?;
            let weight_fn =
                (T::from_f64(-2.0) * gp + T::from_f64(strike - k_val) * gpp) / g_f.clone();
            let vol =
                cube.volatility(t_exp, self.swap_tenor_years, forward.clone(), k_t.clone())?;
            let put = forward_option_price(
                cube.model(),
                forward.clone(),
                k_t,
                T::from_f64(1.0),
                vol,
                T::from_f64(t_exp),
                OptionType::Put,
            )?;
            sum = sum + weight_fn * put * T::from_f64(simpson_coeff(i, m));
        }
        Ok(leading + sum * T::from_f64(step / 3.0))
    }

    /// Evaluates the undiscounted expected coupon rate under $\mathbb{Q}_p$ against `cube`.
    ///
    /// Out-of-the-money caplets ($K \ge F$) and floorlets ($K \le F$) integrate OTM swaptions
    /// directly; in-the-money caplets and floorlets use exact put–call parity against
    /// $\mathbb{E}^{\mathbb{Q}_p}(S_T) - K$ so CMS put–call parity holds to machine precision.
    ///
    /// # Errors
    ///
    /// Propagates replication, cube, or curve errors.
    pub fn expected_payoff_rate_with_cube<T: Real>(
        &self,
        cube: &SwaptionCube<T>,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        self.validate()?;
        self.replication.validate(cube.model())?;
        let forward = self.underlying_swap.par_rate(market, context)?;
        let t_exp = if self.fixing_date <= context.valuation {
            0.0
        } else {
            cube.day_count().year_fraction(
                context.valuation,
                self.fixing_date,
                DayCountContext::default(),
            )?
        };
        match self.payoff {
            CmsPayoffKind::Swaplet => {
                let adj = self.convexity_adjusted_rate_with_cube(cube, market, context)?;
                Ok(adj * T::from_f64(self.gearing) + T::from_f64(self.spread))
            }
            CmsPayoffKind::Caplet { strike } => {
                if t_exp <= 0.0 {
                    return Ok(
                        intrinsic_value(forward, T::from_f64(strike), OptionType::Call)
                            * T::from_f64(self.gearing),
                    );
                }
                let g_geom = self.swap_g_geometry(context)?;
                let unit = if strike >= forward.value() {
                    self.otm_caplet_rate(strike, cube, &forward, t_exp, g_geom)?
                } else {
                    let flr = self.otm_floorlet_rate(strike, cube, &forward, t_exp, g_geom)?;
                    let adj = self.convexity_adjusted_rate_with_cube(cube, market, context)?;
                    flr + adj - T::from_f64(strike)
                };
                Ok(unit * T::from_f64(self.gearing))
            }
            CmsPayoffKind::Floorlet { strike } => {
                if t_exp <= 0.0 {
                    return Ok(
                        intrinsic_value(forward, T::from_f64(strike), OptionType::Put)
                            * T::from_f64(self.gearing),
                    );
                }
                let g_geom = self.swap_g_geometry(context)?;
                let unit = if strike <= forward.value() {
                    self.otm_floorlet_rate(strike, cube, &forward, t_exp, g_geom)?
                } else {
                    let cap = self.otm_caplet_rate(strike, cube, &forward, t_exp, g_geom)?;
                    let adj = self.convexity_adjusted_rate_with_cube(cube, market, context)?;
                    cap + T::from_f64(strike) - adj
                };
                Ok(unit * T::from_f64(self.gearing))
            }
        }
    }

    /// Evaluates the discounted currency present value of this CMS coupon.
    ///
    /// # Errors
    ///
    /// Propagates missing-cube, discounting, or replication errors.
    pub fn pv<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        self.validate()?;
        if self.payment_date < context.valuation {
            return Ok(T::from_f64(0.0));
        }
        let cube = swaption_cube(market, &self.convention)?;
        if cube.valuation_date() != context.valuation {
            return Err(Error::InvalidSpecification(
                "swaption cube valuation date differs from context valuation".into(),
            ));
        }
        let rate = self.expected_payoff_rate_with_cube(&cube, market, context)?;
        let alpha = self.day_count.year_fraction(
            self.accrual_start,
            self.accrual_end,
            DayCountContext::default(),
        )?;
        let df = market
            .discount(self.currency, self.currency)?
            .value(self.payment_date)?;
        Ok(rate * df * T::from_f64(self.notional * alpha))
    }
}

impl Priceable for CmsCoupon {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        Ok(PricingResult::new(self.pv(market, context)?))
    }
}

fn simpson_coeff(i: usize, m: usize) -> f64 {
    if i == 0 || i == m {
        1.0
    } else if i % 2 == 1 {
        4.0
    } else {
        2.0
    }
}

fn g_and_derivatives<T: Real>(
    x: T,
    freq: f64,
    periods: usize,
    delay_delta: f64,
) -> Result<(T, T, T)> {
    let q = T::from_f64(freq);
    let u = T::from_f64(1.0) + x / q.clone();
    if u.value() <= 0.0 {
        return Err(Error::InvalidSpecification(
            "CMS G(x) function requires 1 + x / freq > 0 across replication strikes".into(),
        ));
    }
    let n_val = u.clone().powf(-delay_delta)?;
    let n_p = u.clone().powf(-delay_delta - 1.0)? * T::from_f64(-delay_delta / freq);
    let n_pp = u.clone().powf(-delay_delta - 2.0)?
        * T::from_f64(delay_delta * (delay_delta + 1.0) / (freq * freq));

    let mut s0 = T::from_f64(0.0);
    let mut s0_p = T::from_f64(0.0);
    let mut s0_pp = T::from_f64(0.0);
    let inv_u = T::from_f64(1.0) / u;
    let mut u_neg_j = inv_u.clone();
    for j in 1..=periods {
        let jf = j as f64;
        let u_neg_j1 = u_neg_j.clone() * inv_u.clone();
        let u_neg_j2 = u_neg_j1.clone() * inv_u.clone();
        s0 = s0 + u_neg_j.clone() * T::from_f64(1.0 / freq);
        s0_p = s0_p + u_neg_j1 * T::from_f64(-jf / (freq * freq));
        s0_pp = s0_pp + u_neg_j2 * T::from_f64(jf * (jf + 1.0) / (freq * freq * freq));
        u_neg_j = u_neg_j * inv_u.clone();
    }

    let g = n_val.clone() / s0.clone();
    let gp = (n_p * s0.clone() - n_val * s0_p.clone()) / (s0.clone() * s0.clone());
    let gpp = (n_pp - T::from_f64(2.0) * gp.clone() * s0_p - g.clone() * s0_pp) / s0;
    Ok((g, gp, gpp))
}

/// Schedule and payoff inputs for constructing a multi-period [`CmsLeg`].
#[derive(Debug, Clone)]
pub struct CmsLegSpec {
    /// Coupon accrual, fixing, and payment schedule.
    pub schedule: ScheduleSpec,
    /// Constant-maturity swap tenor observed on each fixing date (such as `10Y`).
    pub cms_swap_tenor: Tenor,
    /// Positive leg notional in currency units.
    pub notional: f64,
    /// Coupon day-count convention.
    pub day_count: DayCount,
    /// Leg currency.
    pub currency: Currency,
    /// Rate gearing (`1.0` for standard CMS legs).
    pub gearing: f64,
    /// Additive decimal spread (applied when `payoff` is `Swaplet`).
    pub spread: f64,
    /// Swaplet, caplet, or floorlet payoff kind.
    pub payoff: CmsPayoffKind,
    /// Static-replication bounds and quadrature settings.
    pub replication: CmsReplicationConfig,
}

/// Multi-period constant-maturity swap, cap, or floor leg.
#[derive(Debug, Clone)]
pub struct CmsLeg {
    /// Chronological CMS coupons.
    pub coupons: Vec<CmsCoupon>,
    /// Leg currency.
    pub currency: Currency,
}

impl CmsLeg {
    /// Builds a [`CmsLeg`] from `spec` and a reference [`InstrumentConvention`].
    ///
    /// # Errors
    ///
    /// Returns an error for invalid notional/tenors or schedule/swap generation errors.
    pub fn from_schedule(
        spec: CmsLegSpec,
        convention: &InstrumentConvention,
        reference: &ReferenceData,
    ) -> Result<Self> {
        let schedule = reference.make_schedule(&spec.schedule)?;
        let mut coupons = Vec::with_capacity(schedule.periods().len());
        for period in schedule.periods() {
            let ref_swap = Ois::from_convention(
                convention,
                OisTrade {
                    date: period.fixing,
                    tenor: spec.cms_swap_tenor,
                    fixed_rate: 0.0,
                    notional: spec.notional,
                    currency: spec.currency,
                    pay_fixed: true,
                },
                reference,
            )?;
            let swap_sched = reference.make_schedule(&ref_swap.fixed.schedule)?;
            let eff = swap_sched
                .periods()
                .first()
                .map(|p| p.accrual_start)
                .ok_or_else(|| Error::InvalidSpecification("empty CMS reference swap".into()))?;
            let mat = swap_sched
                .periods()
                .last()
                .map(|p| p.accrual_end)
                .ok_or_else(|| Error::InvalidSpecification("empty CMS reference swap".into()))?;
            let swap_tenor_years =
                DayCount::Act365F.year_fraction(eff, mat, DayCountContext::default())?;
            coupons.push(CmsCoupon {
                fixing_date: period.fixing,
                accrual_start: period.accrual_start,
                accrual_end: period.accrual_end,
                payment_date: period.payment,
                day_count: spec.day_count,
                notional: spec.notional,
                currency: spec.currency,
                gearing: spec.gearing,
                spread: spec.spread,
                underlying_swap: ref_swap,
                swap_tenor_years,
                convention: convention.id.clone(),
                payoff: spec.payoff,
                replication: spec.replication,
            });
        }
        Ok(Self {
            coupons,
            currency: spec.currency,
        })
    }

    /// Returns discounted leg annuity $\sum_i N_i \alpha_i D(t_0, p_i)$ across unpaid coupons.
    ///
    /// # Errors
    ///
    /// Propagates day-count and discounting errors.
    pub fn annuity<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        let discount = market.discount(self.currency, self.currency)?;
        let mut sum = T::from_f64(0.0);
        for c in &self.coupons {
            if c.payment_date < context.valuation {
                continue;
            }
            let alpha = c.day_count.year_fraction(
                c.accrual_start,
                c.accrual_end,
                DayCountContext::default(),
            )?;
            sum = sum + discount.value(c.payment_date)? * T::from_f64(c.notional * alpha);
        }
        Ok(sum)
    }

    /// Evaluates total discounted present value across all coupons on the leg.
    ///
    /// # Errors
    ///
    /// Propagates coupon replication and discounting errors.
    pub fn pv<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        let mut total = T::from_f64(0.0);
        for coupon in &self.coupons {
            if coupon.currency != self.currency {
                return Err(Error::InvalidSpecification(
                    "CMS leg coupons must share the leg currency".into(),
                ));
            }
            total = total + coupon.pv(market, context)?;
        }
        Ok(total)
    }
}

/// Funding leg paired against a [`CmsLeg`] in a [`CmsSwap`].
#[derive(Debug, Clone)]
pub enum CmsFundingLeg {
    /// Fixed-rate coupon leg.
    Fixed(FixedLeg),
    /// Overnight RFR floating leg (with spread).
    Rfr(RfrLeg),
}

impl CmsFundingLeg {
    /// Funding leg currency.
    pub fn currency(&self) -> Currency {
        match self {
            Self::Fixed(leg) => leg.currency,
            Self::Rfr(leg) => leg.currency,
        }
    }

    /// Funding leg present value.
    ///
    /// # Errors
    ///
    /// Propagates leg pricing errors.
    pub fn pv<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        match self {
            Self::Fixed(leg) => leg.pv(market, context),
            Self::Rfr(leg) => leg.pv(market, context),
        }
    }
}

/// Constant-maturity swap exchanging a [`CmsLeg`] against a fixed or RFR funding leg.
#[derive(Debug, Clone)]
pub struct CmsSwap {
    /// Constant-maturity swap leg.
    pub cms_leg: CmsLeg,
    /// Fixed or RFR funding leg in the same currency.
    pub funding_leg: CmsFundingLeg,
    /// Whether the holder pays the CMS leg and receives the funding leg (`true`) or receives CMS and pays funding (`false`).
    pub pay_cms: bool,
}

impl CmsSwap {
    /// Solves the fair fixed rate on `funding_leg` (when `CmsFundingLeg::Fixed`) or fair additive
    /// spread (when `CmsFundingLeg::Rfr` with `SpreadHandling::FlatCompounding`).
    ///
    /// # Errors
    ///
    /// Returns an error for mismatched currencies, zero funding annuity, or pricing errors.
    pub fn fair_funding_rate_or_spread<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        if self.cms_leg.currency != self.funding_leg.currency() {
            return Err(Error::InvalidSpecification(
                "CMS swap legs must share one currency".into(),
            ));
        }
        let cms_pv = self.cms_leg.pv(market, context)?;
        match &self.funding_leg {
            CmsFundingLeg::Fixed(fixed) => {
                let annuity = fixed.annuity(market, context)?;
                if annuity.value().abs() <= 1e-14 {
                    return Err(Error::InvalidSpecification(
                        "CMS fixed funding annuity is zero".into(),
                    ));
                }
                Ok(cms_pv / annuity)
            }
            CmsFundingLeg::Rfr(rfr) => {
                let mut zero_spread = rfr.clone();
                zero_spread.spread = 0.0;
                let base_pv = zero_spread.pv(market, context)?;
                let annuity = rfr.annuity(market, context)?;
                if annuity.value().abs() <= 1e-14 {
                    return Err(Error::InvalidSpecification(
                        "CMS RFR funding annuity is zero".into(),
                    ));
                }
                Ok((cms_pv - base_pv) / annuity)
            }
        }
    }

    /// Prices the CMS swap in its currency.
    ///
    /// # Errors
    ///
    /// Returns an error for currency mismatch or leg pricing failures.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        if self.cms_leg.currency != self.funding_leg.currency() {
            return Err(Error::InvalidSpecification(
                "CMS swap legs must share one currency".into(),
            ));
        }
        let cms_pv = self.cms_leg.pv(market, context)?;
        let fund_pv = self.funding_leg.pv(market, context)?;
        Ok(PricingResult::new(if self.pay_cms {
            fund_pv - cms_pv
        } else {
            cms_pv - fund_pv
        }))
    }
}

impl Priceable for CmsSwap {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        CmsSwap::price(self, market, context)
    }
}

/// Multi-period CMS cap or CMS floor priced by static swaption replication.
#[derive(Debug, Clone)]
pub struct CmsCapFloor {
    /// Underlying CMS caplet or floorlet leg.
    pub leg: CmsLeg,
    /// Long (`true`) or short (`false`) option position.
    pub long: bool,
}

impl CmsCapFloor {
    /// Prices the CMS cap or floor in `leg.currency`.
    ///
    /// # Errors
    ///
    /// Propagates CMS leg replication and discounting errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        let sign = if self.long { 1.0 } else { -1.0 };
        Ok(PricingResult::new(
            self.leg.pv(market, context)? * T::from_f64(sign),
        ))
    }
}

impl Priceable for CmsCapFloor {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        CmsCapFloor::price(self, market, context)
    }
}
