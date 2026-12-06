//! Contract-month commodity volatility surfaces, European/American futures options, unseasoned and
//! seasoned Turnbull–Wakeman Average Price Options (`APO`) with geometric-average control-variate
//! Monte Carlo cross-check, and Kirk (1995) / exact conditioned Gauss–Hermite spread options (`CM04`).

use std::collections::BTreeMap;
use std::sync::Arc;

use tenorquant_core::{
    ContractMonth, Date, DayCount, DayCountContext, Pcg64, Quantity, Real,
    integrate_standard_normal, inverse_normal_cdf,
};
use tenorquant_data::ConventionId;
use tenorquant_market::{
    Error, Market, MarketContext, MarketObjectId, MarketObjectKind, OptionType, Result,
    black_price, intrinsic_value,
};
use tenorquant_pricing::{
    DiscreteDividendOptionInput, Priceable, PricingResult, price_discrete_dividend_pde1d,
    price_discrete_dividend_tree,
};

use crate::{
    CommodityExerciseStyle, commodity_forward_curve, commodity_future_contract, commodity_index,
    commodity_option_contract,
};

/// Market extension-object identifier for [`CommodityVolSurfaceStore`].
pub const COMMODITY_VOL_SURFACES_ID: &str = "COMMODITY.VOL_SURFACES";

fn year_frac_365(start: Date, end: Date) -> Result<f64> {
    Ok(DayCount::Act365F.year_fraction(start, end, DayCountContext::default())?)
}

/// Per-contract-month log-moneyness volatility smile slice (`CM04`).
///
/// Parameterises total Black-76 implied volatility at contract month `contract_month` via
/// $\sigma(k) = \sqrt{\max\!\left(\sigma_{\mathrm{atm}}^2 + 2 \sigma_{\mathrm{atm}} \psi k + c k^2,\; 10^{-8}\right)}$
/// where $k = \ln(K / F_m)$ is forward log-moneyness.
#[derive(Debug, Clone, PartialEq)]
pub struct ContractMonthVolSlice<T: Real> {
    /// Contract month (`F27..Z30`).
    pub contract_month: ContractMonth,
    /// Option expiration date.
    pub option_expiry: Date,
    /// At-the-money Black-76 implied volatility $\sigma_{\mathrm{atm}} > 0$.
    pub atm_vol: T,
    /// Linear log-moneyness skew slope $\psi$ (`0.0` for flat).
    pub skew: T,
    /// Non-negative smile curvature $c \ge 0$ (`0.0` for flat).
    pub curvature: T,
}

impl<T: Real> ContractMonthVolSlice<T> {
    /// Evaluates implied volatility at forward log-moneyness `k = ln(strike / forward)`.
    ///
    /// # Errors
    ///
    /// Propagates square-root errors.
    pub fn implied_vol_at_log_moneyness(&self, k: T) -> Result<T> {
        let var_atm = self.atm_vol.clone() * self.atm_vol.clone();
        let lin = T::from_f64(2.0) * self.atm_vol.clone() * self.skew.clone() * k.clone();
        let quad = self.curvature.clone() * k.clone() * k;
        let var = (var_atm + lin + quad).max(T::from_f64(1e-8));
        Ok(var.sqrt()?)
    }
}

/// Contract-month commodity volatility surface (`CM04`).
#[derive(Debug, Clone)]
pub struct ContractMonthVolSurface<T: Real> {
    convention_id: ConventionId,
    valuation: Date,
    slices: Vec<ContractMonthVolSlice<T>>,
}

impl<T: Real> ContractMonthVolSurface<T> {
    /// Constructs a validated [`ContractMonthVolSurface`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `slices` is empty, unordered, or has non-positive
    /// ATM volatility or negative curvature.
    pub fn new(
        convention_id: ConventionId,
        valuation: Date,
        mut slices: Vec<ContractMonthVolSlice<T>>,
    ) -> Result<Self> {
        if slices.is_empty() {
            return Err(Error::InvalidSpecification(format!(
                "ContractMonthVolSurface {convention_id} requires at least one slice"
            )));
        }
        slices.sort_by_key(|s| s.contract_month);
        for (i, s) in slices.iter().enumerate() {
            if !s.atm_vol.value().is_finite()
                || s.atm_vol.value() <= 0.0
                || !s.skew.value().is_finite()
                || !s.curvature.value().is_finite()
                || s.curvature.value() < 0.0
                || s.option_expiry <= valuation
            {
                return Err(Error::InvalidSpecification(format!(
                    "invalid vol slice {} on {convention_id}",
                    s.contract_month
                )));
            }
            if i > 0 {
                let prev = &slices[i - 1];
                if s.contract_month == prev.contract_month || s.option_expiry <= prev.option_expiry
                {
                    return Err(Error::InvalidSpecification(format!(
                        "slices on {convention_id} must have strictly increasing contract months and expiries"
                    )));
                }
            }
        }
        Ok(Self {
            convention_id,
            valuation,
            slices,
        })
    }

    /// Option contract convention identifier.
    pub fn convention_id(&self) -> &ConventionId {
        &self.convention_id
    }

    /// Evaluates Black-76 implied volatility for `(contract_month, option_expiry, forward, strike)`.
    ///
    /// Uses exact contract-month slice hit when available, or total-variance interpolation across
    /// option expiry year fractions at constant log-moneyness $k = \ln(K / F)$.
    ///
    /// # Errors
    ///
    /// Propagates non-positive `forward`/`strike` or date errors.
    pub fn implied_vol(
        &self,
        contract_month: ContractMonth,
        option_expiry: Date,
        forward: T,
        strike: T,
    ) -> Result<T> {
        if forward.value() <= 0.0 || strike.value() <= 0.0 {
            return Err(Error::InvalidSpecification(
                "ContractMonthVolSurface::implied_vol requires positive forward and strike".into(),
            ));
        }
        let k = (strike / forward).ln()?;
        if let Ok(idx) = self
            .slices
            .binary_search_by_key(&contract_month, |s| s.contract_month)
        {
            return self.slices[idx].implied_vol_at_log_moneyness(k);
        }
        if option_expiry <= self.slices[0].option_expiry || self.slices.len() == 1 {
            return self.slices[0].implied_vol_at_log_moneyness(k);
        }
        let last = &self.slices[self.slices.len() - 1];
        if option_expiry >= last.option_expiry {
            return last.implied_vol_at_log_moneyness(k);
        }
        let mut hi = 1usize;
        while hi + 1 < self.slices.len() && self.slices[hi].option_expiry < option_expiry {
            hi += 1;
        }
        let s_lo = &self.slices[hi - 1];
        let s_hi = &self.slices[hi];
        let t_lo = year_frac_365(self.valuation, s_lo.option_expiry)?;
        let t_hi = year_frac_365(self.valuation, s_hi.option_expiry)?;
        let t = year_frac_365(self.valuation, option_expiry)?;
        let v_lo = s_lo.implied_vol_at_log_moneyness(k.clone())?;
        let v_hi = s_hi.implied_vol_at_log_moneyness(k)?;
        let w_lo = v_lo.clone() * v_lo * T::from_f64(t_lo);
        let w_hi = v_hi.clone() * v_hi * T::from_f64(t_hi);
        let alpha = (t - t_lo) / (t_hi - t_lo);
        let w = w_lo * T::from_f64(1.0 - alpha) + w_hi * T::from_f64(alpha);
        Ok((w / T::from_f64(t.max(1e-8))).sqrt()?)
    }
}

/// Store of [`ContractMonthVolSurface`]s keyed by option [`ConventionId`] (`CM04`).
#[derive(Debug, Clone)]
pub struct CommodityVolSurfaceStore<T: Real> {
    surfaces: BTreeMap<ConventionId, Arc<ContractMonthVolSurface<T>>>,
}

impl<T: Real> Default for CommodityVolSurfaceStore<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Real> CommodityVolSurfaceStore<T> {
    /// Creates an empty commodity vol store.
    pub fn new() -> Self {
        Self {
            surfaces: BTreeMap::new(),
        }
    }

    /// Inserts or replaces a [`ContractMonthVolSurface`].
    pub fn insert(&mut self, surface: ContractMonthVolSurface<T>) {
        self.surfaces
            .insert(surface.convention_id().clone(), Arc::new(surface));
    }

    /// Looks up a [`ContractMonthVolSurface`] by `id`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::MissingData`] if `id` is absent.
    pub fn get(&self, id: &ConventionId) -> Result<Arc<ContractMonthVolSurface<T>>> {
        self.surfaces
            .get(id)
            .cloned()
            .ok_or_else(|| Error::MissingData(format!("commodity vol surface {id}")))
    }
}

/// [`MarketObjectKind`] for [`CommodityVolSurfaceStore`].
#[derive(Debug)]
pub struct CommodityVolSurfaceStoreKind;

impl MarketObjectKind for CommodityVolSurfaceStoreKind {
    type Object<T: Real> = CommodityVolSurfaceStore<T>;
}

/// Listed European or American option on a commodity futures contract (`CM04`).
#[derive(Debug, Clone)]
pub struct CommodityFutureOption {
    /// Option contract convention (e.g. `"NYMEX.LO.OPT"`).
    pub option_contract_id: ConventionId,
    /// Underlying delivery contract month.
    pub contract_month: ContractMonth,
    /// Call or Put.
    pub option_type: OptionType,
    /// Option strike in underlying index quotation units (`> 0`).
    pub strike: f64,
    /// Positive number of option contracts.
    pub contracts: f64,
    /// `true` for long option, `false` for short option.
    pub long: bool,
}

impl CommodityFutureOption {
    /// Prices a European or American futures option on a zero-drift Black-76 futures process using
    /// closed-form Black-76 (`European`) or Crank–Nicolson/Rannacher 1D PDE (`American`).
    ///
    /// # Errors
    ///
    /// Propagates validation, surface, or PDE errors.
    pub fn price_direct<T: Real>(
        option_type: OptionType,
        exercise_style: CommodityExerciseStyle,
        futures_price: T,
        strike: T,
        maturity: f64,
        risk_free_rate: T,
        volatility: T,
    ) -> Result<T> {
        if maturity <= 0.0 {
            return Ok(intrinsic_value(futures_price, strike, option_type));
        }
        match exercise_style {
            CommodityExerciseStyle::European => {
                let df = (-risk_free_rate * T::from_f64(maturity)).exp();
                Ok(black_price(
                    futures_price,
                    strike,
                    df,
                    volatility,
                    T::from_f64(maturity),
                    option_type,
                )?)
            }
            CommodityExerciseStyle::American => {
                let inp = DiscreteDividendOptionInput {
                    spot: futures_price,
                    strike,
                    maturity,
                    risk_free_rate: risk_free_rate.clone(),
                    dividend_plus_borrow_rate: risk_free_rate,
                    volatility,
                    option_type,
                    is_american: true,
                    dividends: Vec::new(),
                };
                price_discrete_dividend_pde1d(&inp, 240, 240)
            }
        }
    }

    /// Recombining tree cross-check for American futures options (`CM04` / `PR03`).
    ///
    /// # Errors
    ///
    /// Propagates validation or tree errors.
    pub fn price_american_tree<T: Real>(
        option_type: OptionType,
        futures_price: T,
        strike: T,
        maturity: f64,
        risk_free_rate: T,
        volatility: T,
        steps: usize,
    ) -> Result<T> {
        let inp = DiscreteDividendOptionInput {
            spot: futures_price,
            strike,
            maturity,
            risk_free_rate: risk_free_rate.clone(),
            dividend_plus_borrow_rate: risk_free_rate,
            volatility,
            option_type,
            is_american: true,
            dividends: Vec::new(),
        };
        price_discrete_dividend_tree(&inp, steps)
    }

    /// Prices this [`CommodityFutureOption`] from `market` and `context`.
    ///
    /// # Errors
    ///
    /// Propagates convention, curve, vol-surface, or engine errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        if !self.strike.is_finite()
            || self.strike <= 0.0
            || !self.contracts.is_finite()
            || self.contracts <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "CommodityFutureOption strike and contracts must be positive".into(),
            ));
        }
        let opt = commodity_option_contract(&context.reference_data, &self.option_contract_id)?;
        let fut = commodity_future_contract(&context.reference_data, &opt.underlying_future)?;
        let idx = commodity_index(&context.reference_data, &fut.underlying_index)?;
        let lot = fut.lot_size_in_index_unit(&idx)?;
        let fut_exp = fut.expiry_date(self.contract_month, &context.reference_data)?;
        let opt_exp = opt.expiry_date(self.contract_month, &context.reference_data)?;
        if opt_exp < context.valuation {
            return Err(Error::InvalidSpecification(
                "CommodityFutureOption expired before valuation".into(),
            ));
        }
        let f = commodity_forward_curve(market, &fut.underlying_index)?
            .price_for_month(self.contract_month, fut_exp)?;
        let k_t = T::from_f64(self.strike);
        let t_opt = year_frac_365(context.valuation, opt_exp)?;
        let vol_store = market.get::<CommodityVolSurfaceStoreKind>(&MarketObjectId::new(
            COMMODITY_VOL_SURFACES_ID,
        )?)?;
        let vol = vol_store.get(&self.option_contract_id)?.implied_vol(
            self.contract_month,
            opt_exp,
            f.clone(),
            k_t.clone(),
        )?;
        let df = market
            .discount(fut.currency, fut.currency)?
            .value(opt_exp)?;
        let r = if t_opt > 0.0 {
            -df.ln()? / T::from_f64(t_opt)
        } else {
            T::from_f64(0.0)
        };
        let unit_pv =
            Self::price_direct(self.option_type, opt.exercise_style, f, k_t, t_opt, r, vol)?;
        let sign = if self.long { 1.0 } else { -1.0 };
        Ok(PricingResult::new(
            unit_pv * T::from_f64(sign * self.contracts * lot),
        ))
    }
}

impl Priceable for CommodityFutureOption {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        Self::price(self, market, context)
    }
}

/// Unseasoned or seasoned discrete arithmetic Average Price Option (`APO`, `CM04`).
///
/// Prices cash-settled Asian options on commodity futures using exact two-moment lognormal matching
/// (`Turnbull–Wakeman` 1991), matching QuantLib 1.44 `TurnbullWakemanAsianEngine` across both
/// unseasoned and in-month seasoned fixings, plus a geometric-average control-variate Monte Carlo
/// benchmark.
#[derive(Debug, Clone)]
pub struct AveragePriceOption {
    /// Call or Put.
    pub option_type: OptionType,
    /// Fixed strike $K > 0$ on the full-period arithmetic average.
    pub strike: f64,
    /// Number of already-settled historical fixings $k \ge 0$.
    pub past_fixing_count: usize,
    /// Unweighted sum $\sum_{j=1}^k S_j$ of already-settled fixings (`0.0` when unseasoned).
    pub past_running_sum: f64,
    /// Remaining future fixing year fractions $0 < \tau_1 < \dots < \tau_m$ from valuation.
    pub future_fixing_times: Vec<f64>,
    /// Physical quantity (`1.0` for unit per-barrel price).
    pub quantity: f64,
    /// `true` for long option, `false` for short.
    pub long: bool,
}

impl AveragePriceOption {
    /// Prices the unseasoned or seasoned APO via Turnbull–Wakeman two-moment lognormal matching.
    ///
    /// Accepts per-fixing forward prices `forwards` ($F_1, \dots, F_m$), per-fixing Black-76
    /// volatilities `vols` ($\sigma_1, \dots, \sigma_m$), and `discount_factor` to payment date.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if slice lengths mismatch or inputs are invalid.
    pub fn price_turnbull_wakeman<T: Real>(
        &self,
        forwards: &[T],
        vols: &[T],
        discount_factor: T,
    ) -> Result<T> {
        let m = self.future_fixing_times.len();
        if m == 0 || forwards.len() != m || vols.len() != m {
            return Err(Error::InvalidSpecification(
                "AveragePriceOption requires non-empty matching future_fixing_times, forwards, and vols"
                    .into(),
            ));
        }
        if !self.strike.is_finite()
            || self.strike <= 0.0
            || !self.past_running_sum.is_finite()
            || self.past_running_sum < 0.0
            || !self.quantity.is_finite()
            || self.quantity <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "AveragePriceOption strike, past_running_sum, or quantity invalid".into(),
            ));
        }
        for (i, &t) in self.future_fixing_times.iter().enumerate() {
            if !t.is_finite()
                || t <= 0.0
                || forwards[i].value() <= 0.0
                || vols[i].value() <= 0.0
                || (i > 0 && t <= self.future_fixing_times[i - 1])
            {
                return Err(Error::InvalidSpecification(
                    "AveragePriceOption requires strictly increasing positive fixing times, forwards, and vols"
                        .into(),
                ));
            }
        }
        let n_total = (self.past_fixing_count + m) as f64;
        let m_f = m as f64;
        let scale = (m_f / n_total) * self.quantity * if self.long { 1.0 } else { -1.0 };
        let k_eff = (n_total * self.strike - self.past_running_sum) / m_f;

        let inv_m = T::from_f64(1.0 / m_f);
        let mut m1 = T::from_f64(0.0);
        for f in forwards {
            m1 = m1 + f.clone() * inv_m.clone();
        }

        // If seasoned past fixings already exceed `n_total * K`, `k_eff <= 0`:
        // since future average `A_rem > 0` a.s., Call pays `M1 - k_eff` with certainty and Put pays `0`.
        if k_eff <= 0.0 {
            let unit = match self.option_type {
                OptionType::Call => discount_factor * (m1 - T::from_f64(k_eff)),
                OptionType::Put => T::from_f64(0.0),
            };
            return Ok(unit * T::from_f64(scale));
        }

        let inv_m2 = T::from_f64(1.0 / (m_f * m_f));
        let mut m2 = T::from_f64(0.0);
        for i in 0..m {
            for j in 0..m {
                let t_min = self.future_fixing_times[i].min(self.future_fixing_times[j]);
                let cov = vols[i].clone() * vols[j].clone() * T::from_f64(t_min);
                m2 = m2 + forwards[i].clone() * forwards[j].clone() * cov.exp() * inv_m2.clone();
            }
        }

        let t_last = self.future_fixing_times[m - 1];
        let ratio = (m2 / (m1.clone() * m1.clone())).max(T::from_f64(1.0 + 1e-12));
        let total_var = ratio.ln()?;
        let eff_vol = (total_var / T::from_f64(t_last)).sqrt()?;
        let unit = black_price(
            m1,
            T::from_f64(k_eff),
            discount_factor,
            eff_vol,
            T::from_f64(t_last),
            self.option_type,
        )?;
        Ok(unit * T::from_f64(scale))
    }

    /// Independent deterministic Monte Carlo valuation with exact Kemna–Vorst geometric-average
    /// control variate (`CM04` cross-engine verification).
    ///
    /// # Errors
    ///
    /// Propagates input validation errors.
    pub fn price_mc_control_variate(
        &self,
        forwards: &[f64],
        vols: &[f64],
        discount_factor: f64,
        paths: usize,
        seed: u64,
    ) -> Result<f64> {
        let m = self.future_fixing_times.len();
        if m == 0 || forwards.len() != m || vols.len() != m || paths < 16 {
            return Err(Error::InvalidSpecification(
                "AveragePriceOption::price_mc_control_variate invalid dimensions or path count"
                    .into(),
            ));
        }
        let n_total = (self.past_fixing_count + m) as f64;
        let m_f = m as f64;
        let k_eff = (n_total * self.strike - self.past_running_sum) / m_f;
        let scale = (m_f / n_total) * self.quantity * if self.long { 1.0 } else { -1.0 };
        if k_eff <= 0.0 {
            let m1: f64 = forwards.iter().sum::<f64>() / m_f;
            let unit = match self.option_type {
                OptionType::Call => discount_factor * (m1 - k_eff),
                OptionType::Put => 0.0,
            };
            return Ok(unit * scale);
        }

        // Exact distribution of `ln G = (1/m) sum_i ln F_i(tau_i)` under single-factor Brownian motion:
        let mut mu_g = 0.0;
        for i in 0..m {
            let v = vols[i];
            let t = self.future_fixing_times[i];
            mu_g += (forwards[i].ln() - 0.5 * v * v * t) / m_f;
        }
        let mut var_g = 0.0;
        for i in 0..m {
            for j in 0..m {
                let t_min = self.future_fixing_times[i].min(self.future_fixing_times[j]);
                var_g += vols[i] * vols[j] * t_min / (m_f * m_f);
            }
        }
        let f_geo = (mu_g + 0.5 * var_g).exp();
        let t_last = self.future_fixing_times[m - 1];
        let vol_geo = (var_g / t_last).sqrt();
        let exact_geo = black_price(
            f_geo,
            k_eff,
            discount_factor,
            vol_geo,
            t_last,
            self.option_type,
        )?;

        let mut arith_sum = 0.0;
        let mut geo_sum = 0.0;
        for p in 0..paths {
            let mut rng = Pcg64::for_path(seed, p as u64, m);
            let mut w_cur = 0.0;
            let mut t_prev = 0.0;
            let mut sum_f = 0.0;
            let mut prod_log = 0.0;
            for i in 0..m {
                let dt = self.future_fixing_times[i] - t_prev;
                let z = inverse_normal_cdf(rng.next_open_u01())?;
                w_cur += dt.sqrt() * z;
                t_prev = self.future_fixing_times[i];
                let fi = forwards[i] * (-0.5 * vols[i] * vols[i] * t_prev + vols[i] * w_cur).exp();
                sum_f += fi;
                prod_log += fi.ln();
            }
            let a_bar = sum_f / m_f;
            let g_bar = (prod_log / m_f).exp();
            let pay_a = match self.option_type {
                OptionType::Call => (a_bar - k_eff).max(0.0),
                OptionType::Put => (k_eff - a_bar).max(0.0),
            };
            let pay_g = match self.option_type {
                OptionType::Call => (g_bar - k_eff).max(0.0),
                OptionType::Put => (k_eff - g_bar).max(0.0),
            };
            arith_sum += pay_a;
            geo_sum += pay_g;
        }
        let mc_arith = discount_factor * (arith_sum / (paths as f64));
        let mc_geo = discount_factor * (geo_sum / (paths as f64));
        let cv_est = mc_arith + (exact_geo - mc_geo);
        Ok(cv_est * scale)
    }
}

/// Two-asset commodity spread option (`max(±(F_1(T) - F_2(T) - K), 0)`, `CM04`), covering
/// inter-commodity spreads (`Brent - WTI`), location spreads, calendar-spread options (`CSO`), and
/// two-leg spark/crack spread options.
#[derive(Debug, Clone)]
pub struct CommoditySpreadOption {
    /// Call (`max(F_1 - F_2 - K, 0)`) or Put (`max(K - (F_1 - F_2), 0)`).
    pub option_type: OptionType,
    /// Spread strike $K$ (may be positive, zero, or negative; Kirk requires $F_2 + K > 0$).
    pub strike: f64,
    /// Option expiry time $T > 0$ in years.
    pub maturity: f64,
    /// Correlation $\rho \in [-1, 1]$ between $\ln F_1$ and $\ln F_2$.
    pub correlation: f64,
    /// Physical quantity (`Quantity` or scalar multiplier).
    pub quantity: Quantity,
    /// `true` for long spread option, `false` for short.
    pub long: bool,
}

impl CommoditySpreadOption {
    /// Kirk (1995) analytical spread-option approximation (`CM04`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `f2 + strike <= 0`, volatilities/forwards are
    /// non-positive, or `correlation` lies outside `[-1, 1]`.
    pub fn price_kirk<T: Real>(
        &self,
        f1: T,
        f2: T,
        vol1: T,
        vol2: T,
        discount_factor: T,
    ) -> Result<T> {
        if f1.value() <= 0.0
            || f2.value() <= 0.0
            || vol1.value() <= 0.0
            || vol2.value() <= 0.0
            || !self.maturity.is_finite()
            || self.maturity <= 0.0
            || !(-1.0..=1.0).contains(&self.correlation)
            || self.quantity.amount <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "CommoditySpreadOption::price_kirk invalid inputs".into(),
            ));
        }
        let denom = f2.clone() + T::from_f64(self.strike);
        if denom.value() <= 0.0 {
            return Err(Error::InvalidSpecification(
                "Kirk spread approximation requires F2 + K > 0; use price_exact_quadrature for negative F2 + K"
                    .into(),
            ));
        }
        let w = f2 / denom.clone();
        let w_v2 = w * vol2;
        let var_k = vol1.clone() * vol1.clone() + w_v2.clone() * w_v2.clone()
            - T::from_f64(2.0 * self.correlation) * vol1 * w_v2;
        let sigma_k = var_k.max(T::from_f64(1e-12)).sqrt()?;
        let unit = black_price(
            f1,
            denom,
            discount_factor,
            sigma_k,
            T::from_f64(self.maturity),
            self.option_type,
        )?;
        let sign = if self.long { 1.0 } else { -1.0 };
        Ok(unit * T::from_f64(sign * self.quantity.amount))
    }

    /// Exact 1D-conditioned probabilist Gauss–Hermite spread-option pricer (`CM04`).
    ///
    /// Conditions on $Z_2 \sim \mathcal{N}(0, 1)$ driving $F_2(T)$ and evaluates the inner
    /// lognormal expectation over $F_1(T) \mid Z_2$ in closed-form Black-76, handling positive,
    /// zero, and negative strikes $K$ while preserving full AD (`T: Real`).
    ///
    /// # Errors
    ///
    /// Propagates input or quadrature errors.
    pub fn price_exact_quadrature<T: Real>(
        &self,
        f1: T,
        f2: T,
        vol1: T,
        vol2: T,
        discount_factor: T,
    ) -> Result<T> {
        if f1.value() <= 0.0
            || f2.value() <= 0.0
            || vol1.value() <= 0.0
            || vol2.value() <= 0.0
            || !self.maturity.is_finite()
            || self.maturity <= 0.0
            || !(-1.0..=1.0).contains(&self.correlation)
            || self.quantity.amount <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "CommoditySpreadOption::price_exact_quadrature invalid inputs".into(),
            ));
        }
        let sqrt_t = self.maturity.sqrt();
        let rho = self.correlation;
        let orth_scale = (1.0 - rho * rho).max(0.0).sqrt();
        let sigma_cond = vol1.clone() * T::from_f64(orth_scale);
        let unit = integrate_standard_normal(32, |z2| {
            let f2_t = f2.clone()
                * (T::from_f64(-0.5 * self.maturity) * vol2.clone() * vol2.clone()
                    + vol2.clone() * T::from_f64(sqrt_t * z2))
                .exp();
            let f1_cond = f1.clone()
                * (T::from_f64(-0.5 * rho * rho * self.maturity) * vol1.clone() * vol1.clone()
                    + vol1.clone() * T::from_f64(rho * sqrt_t * z2))
                .exp();
            let k_eff = f2_t + T::from_f64(self.strike);
            if k_eff.value() <= 0.0 {
                return Ok(match self.option_type {
                    OptionType::Call => discount_factor.clone() * (f1_cond - k_eff),
                    OptionType::Put => T::from_f64(0.0),
                });
            }
            if orth_scale <= 1e-12 {
                return Ok(
                    discount_factor.clone() * intrinsic_value(f1_cond, k_eff, self.option_type)
                );
            }
            black_price(
                f1_cond,
                k_eff,
                discount_factor.clone(),
                sigma_cond.clone(),
                T::from_f64(self.maturity),
                self.option_type,
            )
        })?;
        let sign = if self.long { 1.0 } else { -1.0 };
        Ok(unit * T::from_f64(sign * self.quantity.amount))
    }
}
