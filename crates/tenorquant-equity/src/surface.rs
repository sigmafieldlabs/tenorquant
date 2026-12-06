//! Listed option-chain put–call parity extraction, liquidity-weighted SSVI surface calibration,
//! arbitrage diagnostics, and calibratable `ListedIndexOption` instruments (`EQ04`).

use std::collections::BTreeMap;
use std::sync::Arc;

use tenorquant_core::{
    Date, DayCount, DayCountContext, Diagnostic, Diagnostics, Dual, LeastSquaresMethod, Real,
    Severity, VariableId, least_squares,
};
use tenorquant_data::{
    ConventionId, ListedOptionChain, ListedOptionObservation, ListedOptionRight, Measure, QuoteKey,
    StrikeKind, Term,
};
use tenorquant_market::{
    CalibrationInstrument, Error, Market, MarketBuilder, MarketContext, MarketObjectBuilder,
    MarketObjectId, MarketObjectKind, OptionType, Result, VolatilityId, VolatilityModel,
    black_implied_volatility, black_price, forward_option_vega,
};
use tenorquant_pricing::{Priceable, PricingResult};

use crate::{
    ListedOptionContract, equity_forward_price, equity_spot, listed_option_contract,
    price_european_index_option,
};

/// Market extension-object identifier for [`EquityVolSurfaceStore`].
pub const EQUITY_VOL_SURFACES_ID: &str = "EQUITY.VOL.SURFACES";

/// Provenance classification distinguishing synthetic test fixtures from sourced closing data (`EQ04`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChainDataOrigin {
    /// All observations carry `QuoteStatus::Synthetic`.
    SyntheticFixture,
    /// Observations carry `Live`, `Delayed`, or `Derived` market statuses (never mixed with `Synthetic`).
    SourcedMarket,
}

/// Price quotation unit of [`ListedOptionObservation`] prices.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum QuotePriceUnit {
    /// Quoted in index points per unit multiplier (standard Cboe SPX / HKEX HSI chain convention).
    #[default]
    IndexPoints,
    /// Quoted in total contract currency units (`index_points * contract.multiplier`).
    ContractCurrency,
}

/// Configuration for [`calibrate_listed_option_chain`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChainFitConfig {
    /// Volatility time day count (`Act365F` standard).
    pub volatility_day_count: DayCount,
    /// Unit of quoted option prices.
    pub price_unit: QuotePriceUnit,
    /// When `true`, calibrates against the put–call-parity implied forward of each slice rather
    /// than requiring an `EquitySpotStore` / `DividendStore` forward curve in `market`.
    pub use_put_call_parity_forward: bool,
    /// Minimum positive option mid price (in index points) retained for implied-vol inversion.
    pub min_option_price_points: f64,
    /// When `true`, rejects chains with [`ChainDataOrigin::SyntheticFixture`].
    pub require_sourced_market: bool,
}

impl Default for ChainFitConfig {
    fn default() -> Self {
        Self {
            volatility_day_count: DayCount::Act365F,
            price_unit: QuotePriceUnit::IndexPoints,
            use_put_call_parity_forward: true,
            min_option_price_points: 0.05,
            require_sourced_market: false,
        }
    }
}

/// Put–call parity implied forward and dividend-carry diagnostics for one expiry slice (`EQ04`).
#[derive(Debug, Clone, PartialEq)]
pub struct PutCallParitySlice {
    /// Contractual expiry date.
    pub expiry: Date,
    /// Volatility time in years.
    pub time: f64,
    /// Settlement discount factor `D_r(expiry)` used in parity.
    pub discount_factor: f64,
    /// Spread-weighted put–call parity implied forward `F(0, expiry)`.
    pub implied_forward: f64,
    /// Number of paired Call/Put strikes used.
    pub paired_strikes: usize,
    /// Root-mean-square parity residual in index points across paired strikes.
    pub parity_rmse_points: f64,
    /// Implied continuous net dividend+borrow yield `r - ln(F / S_0) / T` when spot is available.
    pub implied_dividend_yield: Option<f64>,
}

/// Extracts the spread-weighted put–call parity implied forward `F(T)` and implied dividend yield
/// from paired Call and Put observations on `expiry`.
///
/// # Errors
///
/// Returns an error if no valid paired Call/Put strike exists on `expiry` or `discount_factor <= 0`.
pub fn extract_put_call_parity_slice(
    observations: &[&ListedOptionObservation],
    valuation_date: Date,
    expiry: Date,
    discount_factor: f64,
    spot: Option<f64>,
    price_scale: f64,
    day_count: DayCount,
) -> Result<PutCallParitySlice> {
    if expiry <= valuation_date
        || !discount_factor.is_finite()
        || discount_factor <= 0.0
        || !price_scale.is_finite()
        || price_scale <= 0.0
    {
        return Err(Error::InvalidSpecification(
            "extract_put_call_parity_slice requires expiry > valuation and positive discount_factor"
                .into(),
        ));
    }
    let time = day_count.year_fraction(valuation_date, expiry, DayCountContext::default())?;
    let mut calls: BTreeMap<u64, &ListedOptionObservation> = BTreeMap::new();
    let mut puts: BTreeMap<u64, &ListedOptionObservation> = BTreeMap::new();
    for &obs in observations {
        if obs.expiry == expiry {
            match obs.right {
                ListedOptionRight::Call => {
                    calls.insert(obs.strike.to_bits(), obs);
                }
                ListedOptionRight::Put => {
                    puts.insert(obs.strike.to_bits(), obs);
                }
            }
        }
    }

    let mut pairs = Vec::new();
    let mut w_sum = 0.0_f64;
    let mut wf_sum = 0.0_f64;
    for (bits, call_obs) in &calls {
        if let Some(put_obs) = puts.get(bits)
            && let (Some(c_raw), Some(p_raw)) =
                (call_obs.effective_price(), put_obs.effective_price())
        {
            let c_pts = c_raw / price_scale;
            let p_pts = p_raw / price_scale;
            let k = call_obs.strike;
            let f_i = k + (c_pts - p_pts) / discount_factor;
            if f_i.is_finite() && f_i > 0.0 {
                let sp_c = call_obs.bid_ask_spread().unwrap_or(0.5) / price_scale;
                let sp_p = put_obs.bid_ask_spread().unwrap_or(0.5) / price_scale;
                let denom = (sp_c + sp_p).max(0.05);
                let w = 1.0 / (denom * denom);
                w_sum += w;
                wf_sum += w * f_i;
                pairs.push((k, c_pts, p_pts));
            }
        }
    }
    if pairs.is_empty() || w_sum <= 0.0 {
        return Err(Error::MissingData(format!(
            "no paired Call/Put observations found on {expiry} for put-call parity"
        )));
    }
    let implied_forward = wf_sum / w_sum;
    let mut sq_err = 0.0_f64;
    for &(k, c_pts, p_pts) in &pairs {
        let model_diff = discount_factor * (implied_forward - k);
        let mkt_diff = c_pts - p_pts;
        let diff = mkt_diff - model_diff;
        sq_err += diff * diff;
    }
    let parity_rmse_points = (sq_err / (pairs.len() as f64)).sqrt();

    let implied_dividend_yield = match spot {
        Some(s) if s.is_finite() && s > 0.0 && time > 0.0 => {
            let r_cont = -discount_factor.ln() / time;
            Some(r_cont - (implied_forward / s).ln() / time)
        }
        _ => None,
    };

    Ok(PutCallParitySlice {
        expiry,
        time,
        discount_factor,
        implied_forward,
        paired_strikes: pairs.len(),
        parity_rmse_points,
        implied_dividend_yield,
    })
}

/// Scalar-generic SSVI expiry slice (`theta, rho, phi` all in `T: Real` for full AD support).
#[derive(Debug, Clone)]
pub struct EquitySsviSlice<T: Real> {
    /// Contractual expiry date.
    pub expiry: Date,
    /// Positive volatility time in years.
    pub time: f64,
    /// Underlying forward index level `F(0, expiry)`.
    pub forward: T,
    /// Positive ATM total variance `theta = sigma_ATM^2 * time`.
    pub theta: T,
    /// Correlation parameter in `(-1, 1)`.
    pub rho: T,
    /// Positive Gatheral–Jacquier wing slope parameter `phi`.
    pub phi: T,
}

impl<T: Real> EquitySsviSlice<T> {
    /// Evaluates natural SSVI total variance `w(k)` at log-moneyness `k = ln(K / F)`.
    ///
    /// # Errors
    ///
    /// Returns an error if `theta <= 0`, `|rho| >= 1`, or `phi <= 0`.
    pub fn total_variance(&self, log_moneyness: T) -> Result<T> {
        if !self.theta.value().is_finite()
            || self.theta.value() <= 0.0
            || !self.rho.value().is_finite()
            || self.rho.value().abs() >= 1.0
            || !self.phi.value().is_finite()
            || self.phi.value() <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "SSVI slice requires theta > 0, |rho| < 1, and phi > 0".into(),
            ));
        }
        let pk = self.phi.clone() * log_moneyness;
        let shifted = pk.clone() + self.rho.clone();
        let one_minus_rho_sq = T::from_f64(1.0) - self.rho.clone() * self.rho.clone();
        let disc = (shifted.clone() * shifted + one_minus_rho_sq).sqrt()?;
        Ok(self.theta.clone()
            * T::from_f64(0.5)
            * (T::from_f64(1.0) + self.rho.clone() * pk + disc))
    }
}

/// Arbitrage-checked SSVI forward-volatility surface associated with a listed equity option
/// contract (`EQ04`).
#[derive(Debug, Clone)]
pub struct EquitySsviSurface<T: Real> {
    id: VolatilityId,
    contract_id: ConventionId,
    valuation_date: Date,
    day_count: DayCount,
    slices: Vec<EquitySsviSlice<T>>,
}

impl<T: Real> EquitySsviSurface<T> {
    /// Creates an [`EquitySsviSurface`] from strictly chronologically ordered expiry slices.
    ///
    /// # Errors
    ///
    /// Returns an error for empty/out-of-order slices or invalid SSVI parameters.
    pub fn new(
        id: VolatilityId,
        contract_id: ConventionId,
        valuation_date: Date,
        day_count: DayCount,
        slices: Vec<EquitySsviSlice<T>>,
    ) -> Result<Self> {
        if slices.is_empty() {
            return Err(Error::InvalidSpecification(
                "EquitySsviSurface requires at least one expiry slice".into(),
            ));
        }
        for (idx, slice) in slices.iter().enumerate() {
            if slice.expiry <= valuation_date
                || !slice.time.is_finite()
                || slice.time <= 0.0
                || !slice.forward.value().is_finite()
                || slice.forward.value() <= 0.0
            {
                return Err(Error::InvalidSpecification(format!(
                    "invalid SSVI slice at index {idx} ({})",
                    slice.expiry
                )));
            }
            let _ = slice.total_variance(T::from_f64(0.0))?;
            if let Some(prev) = idx.checked_sub(1).and_then(|p| slices.get(p))
                && (slice.expiry <= prev.expiry || slice.time <= prev.time)
            {
                return Err(Error::InvalidSpecification(
                    "EquitySsviSurface slices must have strictly increasing expiry dates and times"
                        .into(),
                ));
            }
        }
        Ok(Self {
            id,
            contract_id,
            valuation_date,
            day_count,
            slices,
        })
    }

    /// Surface identifier.
    pub fn id(&self) -> &VolatilityId {
        &self.id
    }

    /// Associated listed option contract convention ID.
    pub fn contract_id(&self) -> &ConventionId {
        &self.contract_id
    }

    /// Surface valuation date.
    pub fn valuation_date(&self) -> Date {
        self.valuation_date
    }

    /// Volatility time day count.
    pub fn day_count(&self) -> DayCount {
        self.day_count
    }

    /// Calibrated SSVI slices.
    pub fn slices(&self) -> &[EquitySsviSlice<T>] {
        &self.slices
    }

    /// Evaluates Black-76 implied volatility at `(expiry, forward, strike)` by linear
    /// total-variance interpolation in expiry time at constant log-moneyness `ln(strike / forward)`.
    ///
    /// # Errors
    ///
    /// Returns an error if `expiry <= valuation_date` or `forward`/`strike` are non-positive.
    pub fn volatility(&self, expiry: Date, forward: T, strike: T) -> Result<T> {
        if expiry <= self.valuation_date {
            return Err(Error::InvalidSpecification(
                "equity option expiry must strictly follow valuation date".into(),
            ));
        }
        if !forward.value().is_finite()
            || forward.value() <= 0.0
            || !strike.value().is_finite()
            || strike.value() <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "equity volatility query requires positive forward and strike".into(),
            ));
        }
        let query_time = self.day_count.year_fraction(
            self.valuation_date,
            expiry,
            DayCountContext::default(),
        )?;
        let k = (strike / forward).ln()?;

        let first = self
            .slices
            .first()
            .ok_or_else(|| Error::InvalidSpecification("empty SSVI surface".into()))?;
        if query_time <= first.time {
            let w_slice = first.total_variance(k)?;
            return Ok((w_slice / T::from_f64(first.time)).sqrt()?);
        }
        let last = self
            .slices
            .last()
            .ok_or_else(|| Error::InvalidSpecification("empty SSVI surface".into()))?;
        if query_time >= last.time {
            let w_slice = last.total_variance(k)?;
            return Ok((w_slice / T::from_f64(last.time)).sqrt()?);
        }
        let upper = self.slices.partition_point(|s| s.time <= query_time);
        let lower = upper.saturating_sub(1);
        let s0 = self
            .slices
            .get(lower)
            .ok_or_else(|| Error::InvalidSpecification("missing lower SSVI slice".into()))?;
        let s1 = self
            .slices
            .get(upper)
            .ok_or_else(|| Error::InvalidSpecification("missing upper SSVI slice".into()))?;
        let w0 = s0.total_variance(k.clone())?;
        let w1 = s1.total_variance(k)?;
        let alpha = (query_time - s0.time) / (s1.time - s0.time);
        let w = w0.clone() + (w1 - w0) * T::from_f64(alpha);
        Ok((w / T::from_f64(query_time)).sqrt()?)
    }

    /// Checks Gatheral–Jacquier Theorem 4.2 butterfly bounds, calendar total-variance monotonicity,
    /// and discrete Breeden–Litzenberger call convexity on `log_moneyness_grid`.
    ///
    /// # Errors
    ///
    /// Propagates SSVI or Black evaluation errors.
    pub fn validate_arbitrage(&self, log_moneyness_grid: &[f64]) -> Result<Diagnostics> {
        let mut diagnostics = Diagnostics::new();
        let gj_code = tenorquant_core::diagnostic_code("equity.ssvi.gatheral-jacquier-bound")?;
        let cal_code = tenorquant_core::diagnostic_code("equity.ssvi.calendar-arbitrage")?;
        let bfly_code = tenorquant_core::diagnostic_code("equity.ssvi.butterfly-arbitrage")?;

        for slice in &self.slices {
            let th = slice.theta.value();
            let rh = slice.rho.value().abs();
            let ph = slice.phi.value();
            let cond1 = th * ph * (1.0 + rh);
            let cond2 = th * ph * ph * (1.0 + rh);
            if cond1 >= 4.0 || cond2 > 4.0 + 1e-10 {
                diagnostics.add(Diagnostic::new(
                    Severity::Warning,
                    gj_code.clone(),
                    format!(
                        "SSVI slice {} violates Gatheral-Jacquier sufficiency (cond1={cond1:.4}, cond2={cond2:.4})",
                        slice.expiry
                    ),
                    None,
                ));
            }
        }

        for &k in log_moneyness_grid {
            let mut prev_w: Option<(Date, f64)> = None;
            for slice in &self.slices {
                let w = slice.total_variance(T::from_f64(k))?.value();
                if let Some((prev_exp, pw)) = prev_w
                    && w + 1e-10 < pw
                {
                    diagnostics.add(Diagnostic::new(
                        Severity::Warning,
                        cal_code.clone(),
                        format!(
                            "SSVI surface {} calendar total variance decreased from {pw:.6e} ({prev_exp}) to {w:.6e} ({}) at k={k:.3}",
                            self.id, slice.expiry
                        ),
                        None,
                    ));
                }
                prev_w = Some((slice.expiry, w));
            }
        }

        if log_moneyness_grid.len() >= 3 {
            for slice in &self.slices {
                let f = slice.forward.value();
                let mut strikes = Vec::with_capacity(log_moneyness_grid.len());
                let mut calls = Vec::with_capacity(log_moneyness_grid.len());
                for &k in log_moneyness_grid {
                    let strike = f * k.exp();
                    let w = slice.total_variance(T::from_f64(k))?.value();
                    let vol = (w / slice.time).sqrt();
                    calls.push(black_price(
                        f,
                        strike,
                        1.0,
                        vol,
                        slice.time,
                        OptionType::Call,
                    )?);
                    strikes.push(strike);
                }
                for i in 1..(strikes.len() - 1) {
                    let h1 = strikes[i] - strikes[i - 1];
                    let h2 = strikes[i + 1] - strikes[i];
                    if h1 > 0.0 && h2 > 0.0 {
                        let s1 = (calls[i] - calls[i - 1]) / h1;
                        let s2 = (calls[i + 1] - calls[i]) / h2;
                        if s2 - s1 < -1e-9 {
                            diagnostics.add(Diagnostic::new(
                                Severity::Warning,
                                bfly_code.clone(),
                                format!(
                                    "SSVI slice {} failed call convexity at K={:.2}",
                                    slice.expiry, strikes[i]
                                ),
                                None,
                            ));
                        }
                    }
                }
            }
        }
        Ok(diagnostics)
    }
}

/// Typed store of [`EquitySsviSurface`] objects keyed by contract [`ConventionId`] and [`VolatilityId`].
#[derive(Debug, Clone)]
pub struct EquityVolSurfaceStore<T: Real> {
    by_id: BTreeMap<VolatilityId, Arc<EquitySsviSurface<T>>>,
    by_contract: BTreeMap<ConventionId, VolatilityId>,
}

impl<T: Real> Default for EquityVolSurfaceStore<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Real> EquityVolSurfaceStore<T> {
    /// Creates an empty store.
    pub fn new() -> Self {
        Self {
            by_id: BTreeMap::new(),
            by_contract: BTreeMap::new(),
        }
    }

    /// Inserts a surface and routes its `contract_id()`.
    pub fn insert(&mut self, surface: Arc<EquitySsviSurface<T>>) {
        self.by_contract
            .insert(surface.contract_id().clone(), surface.id().clone());
        self.by_id.insert(surface.id().clone(), surface);
    }

    /// Resolves the routed surface for `contract_id`.
    ///
    /// # Errors
    ///
    /// Returns an error if `contract_id` has no routed surface.
    pub fn surface_for_contract(
        &self,
        contract_id: &ConventionId,
    ) -> Result<Arc<EquitySsviSurface<T>>> {
        let id = self.by_contract.get(contract_id).ok_or_else(|| {
            Error::MissingData(format!("equity volatility surface for {contract_id}"))
        })?;
        self.by_id
            .get(id)
            .cloned()
            .ok_or_else(|| Error::MissingData(format!("equity volatility surface {id}")))
    }
}

/// [`MarketObjectKind`] for [`EquityVolSurfaceStore`].
#[derive(Debug)]
pub struct EquityVolSurfaceStoreKind;

impl MarketObjectKind for EquityVolSurfaceStoreKind {
    type Object<T: Real> = EquityVolSurfaceStore<T>;
}

/// Resolves the routed [`EquitySsviSurface`] for `contract_id` in `market`.
///
/// # Errors
///
/// Returns an error if [`EQUITY_VOL_SURFACES_ID`] or `contract_id` is absent.
pub fn equity_vol_surface<T: Real>(
    market: &Market<T>,
    contract_id: &ConventionId,
) -> Result<Arc<EquitySsviSurface<T>>> {
    let store =
        market.get::<EquityVolSurfaceStoreKind>(&MarketObjectId::new(EQUITY_VOL_SURFACES_ID)?)?;
    store.surface_for_contract(contract_id)
}

/// Calibration summary produced by [`calibrate_listed_option_chain`] (`EQ04`).
#[derive(Debug, Clone)]
pub struct ChainFitReport {
    /// Whether the calibrated chain came from synthetic fixtures or sourced market quotes.
    pub data_origin: ChainDataOrigin,
    /// Calibrated SSVI volatility surface.
    pub surface: EquitySsviSurface<f64>,
    /// Put–call parity implied forward diagnostics per expiry slice.
    pub parity_slices: Vec<PutCallParitySlice>,
    /// Root-mean-square implied-volatility error across all fitted liquid OTM options.
    pub rms_iv_error: f64,
    /// Maximum absolute implied-volatility error across all fitted liquid OTM options.
    pub max_abs_iv_error: f64,
    /// Calendar and butterfly arbitrage check diagnostics.
    pub diagnostics: Diagnostics,
}

/// Calibrates a liquidity/spread-weighted [`EquitySsviSurface`] directly to a [`ListedOptionChain`]
/// (`EQ04`), strictly recording [`ChainDataOrigin`] and enforcing monotone ATM total variance and
/// Gatheral–Jacquier butterfly constraints.
///
/// # Errors
///
/// Returns an error for mismatched underlying, `require_sourced_market` failure on synthetic data,
/// missing discount curve, insufficient liquid OTM observations, or optimizer failure.
pub fn calibrate_listed_option_chain(
    chain: &ListedOptionChain,
    contract: &ListedOptionContract,
    config: &ChainFitConfig,
    market: &Market<f64>,
    context: &MarketContext,
) -> Result<ChainFitReport> {
    contract.validate_pricing()?;
    if chain.underlying() != &contract.underlying {
        return Err(Error::InvalidSpecification(format!(
            "chain underlying {} does not match contract {} underlying {}",
            chain.underlying(),
            contract.id,
            contract.underlying
        )));
    }
    let data_origin = if chain.is_synthetic() {
        ChainDataOrigin::SyntheticFixture
    } else {
        ChainDataOrigin::SourcedMarket
    };
    if config.require_sourced_market && data_origin == ChainDataOrigin::SyntheticFixture {
        return Err(Error::InvalidSpecification(
            "calibrate_listed_option_chain rejected SyntheticFixture chain under require_sourced_market=true"
                .into(),
        ));
    }

    let valuation = chain.as_of().date;
    let price_scale = match config.price_unit {
        QuotePriceUnit::IndexPoints => 1.0,
        QuotePriceUnit::ContractCurrency => contract.multiplier,
    };
    let spot = chain
        .spot()
        .or_else(|| equity_spot(market, &contract.underlying).ok());
    let disc = market.discount(contract.currency, contract.currency)?;

    let mut parity_slices = Vec::new();
    let mut slices_out = Vec::new();
    let mut prev_theta = 0.0_f64;
    let mut sq_iv_sum = 0.0_f64;
    let mut max_iv_err = 0.0_f64;
    let mut total_obs_used = 0_usize;

    for expiry in chain.expiries() {
        if expiry <= valuation {
            continue;
        }
        let slice_obs = chain.slice(expiry);
        let df = disc.value(expiry)?;
        let time = config.volatility_day_count.year_fraction(
            valuation,
            expiry,
            DayCountContext::default(),
        )?;
        let forward = if config.use_put_call_parity_forward {
            let pcp = extract_put_call_parity_slice(
                &slice_obs,
                valuation,
                expiry,
                df,
                spot,
                price_scale,
                config.volatility_day_count,
            )?;
            let f = pcp.implied_forward;
            parity_slices.push(pcp);
            f
        } else {
            equity_forward_price(market, context, &contract.underlying, expiry)?
        };

        // Collect OTM option implied vols and liquidity weights `w_i = vega_i / max(spread_pts, 0.05)`
        let mut points: Vec<(f64, f64, f64)> = Vec::new();
        for obs in &slice_obs {
            let is_otm = match obs.right {
                ListedOptionRight::Put => obs.strike <= forward,
                ListedOptionRight::Call => obs.strike >= forward,
            };
            if !is_otm {
                continue;
            }
            let opt_type = match obs.right {
                ListedOptionRight::Call => OptionType::Call,
                ListedOptionRight::Put => OptionType::Put,
            };
            let iv_opt = if let Some(raw_px) = obs.effective_price() {
                let px_pts = raw_px / price_scale;
                if px_pts >= config.min_option_price_points {
                    black_implied_volatility(px_pts, forward, obs.strike, df, time, opt_type).ok()
                } else {
                    None
                }
            } else {
                obs.implied_volatility
            };
            if let Some(iv) = iv_opt
                && iv.is_finite()
                && iv > 1e-4
                && iv < 5.0
            {
                let vega = forward_option_vega(
                    VolatilityModel::Black76,
                    forward,
                    obs.strike,
                    df,
                    iv,
                    time,
                )
                .unwrap_or(1.0)
                .max(1e-3);
                let sp_pts = obs
                    .bid_ask_spread()
                    .map_or(0.25, |s| (s / price_scale).max(0.05));
                // In IV space, `sigma_err ≈ price_err / vega`, so inverse-IV-spread weight is `vega / spread`!
                let weight = (vega / sp_pts).clamp(0.1, 1e4);
                let k = (obs.strike / forward).ln();
                points.push((k, iv, weight));
            }
        }
        if points.len() < 3 {
            return Err(Error::InvalidSpecification(format!(
                "expiry {expiry} has fewer than 3 valid OTM option quotes for SSVI calibration"
            )));
        }

        // Initial ATM total variance guess from strike closest to k = 0
        let atm_iv = points
            .iter()
            .min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()))
            .map_or(0.20, |p| p.1);
        let min_theta = (prev_theta + 1e-7).max(1e-6);
        let init_delta_theta = ((atm_iv * atm_iv * time) - min_theta).max(1e-5);
        let vars = vec![
            VariableId::new("EQ.SSVI.LOG_DTHETA")?,
            VariableId::new("EQ.SSVI.RHO_RAW")?,
            VariableId::new("EQ.SSVI.PHI_RAW")?,
        ];
        let init = [init_delta_theta.ln(), -0.4, 0.0];

        let decode = |x: &[Dual]| -> (Dual, Dual, Dual) {
            let theta = Dual::from_f64(min_theta) + x[0].clone().exp();
            let e2 = (x[1].clone() * Dual::from_f64(2.0)).exp();
            let rho = Dual::from_f64(0.995) * (e2.clone() - Dual::from_f64(1.0))
                / (e2 + Dual::from_f64(1.0));
            // Bound `phi` strictly inside Gatheral-Jacquier sufficiency:
            // `phi_max = min(3.95 / (theta * (1 + |rho|)), sqrt(3.95 / (theta * (1 + |rho|))))`
            let rho_abs = (rho.clone() * rho.clone() + Dual::from_f64(1e-12))
                .sqrt()
                .unwrap_or_else(|_| Dual::from_f64(0.5));
            let denom = theta.clone() * (Dual::from_f64(1.0) + rho_abs);
            let cap_linear = Dual::from_f64(3.95) / denom.clone();
            let cap_quad = (Dual::from_f64(3.95) / denom)
                .sqrt()
                .unwrap_or_else(|_| Dual::from_f64(1.0));
            let phi_cap = if cap_linear.value() < cap_quad.value() {
                cap_linear
            } else {
                cap_quad
            };
            let sig = Dual::from_f64(1.0) / (Dual::from_f64(1.0) + (-x[2].clone()).exp());
            let phi = Dual::from_f64(1e-4) + (phi_cap - Dual::from_f64(1e-4)) * sig;
            (theta, rho, phi)
        };

        let solved = least_squares(
            LeastSquaresMethod::LevenbergMarquardt,
            &init,
            &vars,
            Default::default(),
            |x| {
                let dx = [
                    Dual::variable(vars[0].clone(), x[0]),
                    Dual::variable(vars[1].clone(), x[1]),
                    Dual::variable(vars[2].clone(), x[2]),
                ];
                let (theta, rho, phi) = decode(&dx);
                let slice_dual = EquitySsviSlice {
                    expiry,
                    time,
                    forward: Dual::from_f64(forward),
                    theta,
                    rho,
                    phi,
                };
                let mut res = Vec::with_capacity(points.len());
                for &(k, mkt_iv, weight) in &points {
                    let w_mod = slice_dual
                        .total_variance(Dual::from_f64(k))
                        .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
                    let iv_mod = (w_mod / Dual::from_f64(time)).sqrt()?;
                    res.push((iv_mod - Dual::from_f64(mkt_iv)) * Dual::from_f64(weight));
                }
                Ok(res)
            },
        )?;

        let p_dual = [
            Dual::from_f64(solved.parameters[0]),
            Dual::from_f64(solved.parameters[1]),
            Dual::from_f64(solved.parameters[2]),
        ];
        let (th_d, rh_d, ph_d) = decode(&p_dual);
        let fitted_slice = EquitySsviSlice {
            expiry,
            time,
            forward,
            theta: th_d.value(),
            rho: rh_d.value(),
            phi: ph_d.value(),
        };
        prev_theta = fitted_slice.theta;

        for &(k, mkt_iv, _) in &points {
            let mod_iv = (fitted_slice.total_variance(k)? / time).sqrt();
            let err = (mod_iv - mkt_iv).abs();
            sq_iv_sum += err * err;
            max_iv_err = max_iv_err.max(err);
            total_obs_used += 1;
        }
        slices_out.push(fitted_slice);
    }

    let vol_id = VolatilityId::new(format!("EQ.VOL.{}", contract.id))?;
    let surface = EquitySsviSurface::new(
        vol_id,
        contract.id.clone(),
        valuation,
        config.volatility_day_count,
        slices_out,
    )?;
    let grid: Vec<f64> = (-8..=8).map(|i| f64::from(i) * 0.05).collect();
    let diagnostics = surface.validate_arbitrage(&grid)?;
    let rms_iv_error = if total_obs_used > 0 {
        (sq_iv_sum / (total_obs_used as f64)).sqrt()
    } else {
        0.0
    };

    Ok(ChainFitReport {
        data_origin,
        surface,
        parity_slices,
        rms_iv_error,
        max_abs_iv_error: max_iv_err,
        diagnostics,
    })
}

/// Calibratable [`MarketObjectBuilder`] constructing a 3-parameter-per-slice (`log_theta, rho_raw,
/// log_phi`) [`EquitySsviSurface`] in [`EquityVolSurfaceStore`] over an existing equity-forward
/// parent market (`EQ04/AP05`).
#[derive(Debug, Clone)]
pub struct EquitySsviSurfaceBuilder {
    id: VolatilityId,
    contract_id: ConventionId,
    underlying: tenorquant_data::IndexId,
    valuation_date: Date,
    day_count: DayCount,
    expiries: Vec<(Date, f64)>,
    variables: Vec<VariableId>,
    initial_values: Vec<f64>,
}

impl EquitySsviSurfaceBuilder {
    /// Creates a builder from ordered `(expiry, initial_theta, initial_rho, initial_phi)` tuples.
    ///
    /// # Errors
    ///
    /// Returns an error for empty/out-of-order expiries or invalid initial SSVI parameters.
    pub fn new(
        id: VolatilityId,
        contract_id: ConventionId,
        underlying: tenorquant_data::IndexId,
        valuation_date: Date,
        day_count: DayCount,
        initial_slices: &[(Date, f64, f64, f64)],
    ) -> Result<Self> {
        if initial_slices.is_empty() {
            return Err(Error::InvalidSpecification(
                "EquitySsviSurfaceBuilder requires at least one expiry slice".into(),
            ));
        }
        let mut expiries = Vec::with_capacity(initial_slices.len());
        let mut variables = Vec::with_capacity(initial_slices.len() * 3);
        let mut initial_values = Vec::with_capacity(initial_slices.len() * 3);
        for &(expiry, theta, rho, phi) in initial_slices {
            let t = day_count.year_fraction(valuation_date, expiry, DayCountContext::default())?;
            if expiry <= valuation_date || t <= 0.0 || theta <= 0.0 || phi <= 0.0 {
                return Err(Error::InvalidSpecification(format!(
                    "invalid initial SSVI slice on {expiry}"
                )));
            }
            expiries.push((expiry, t));
            variables.push(VariableId::new(format!("{id}|{expiry}|log_theta"))?);
            variables.push(VariableId::new(format!("{id}|{expiry}|rho_raw"))?);
            variables.push(VariableId::new(format!("{id}|{expiry}|log_phi"))?);
            let r_clamped = (rho / 0.999).clamp(-0.99, 0.99);
            initial_values.push(theta.ln());
            initial_values.push(0.5 * ((1.0 + r_clamped) / (1.0 - r_clamped)).ln());
            initial_values.push(phi.ln());
        }
        Ok(Self {
            id,
            contract_id,
            underlying,
            valuation_date,
            day_count,
            expiries,
            variables,
            initial_values,
        })
    }
}

impl<T: Real> MarketObjectBuilder<T> for EquitySsviSurfaceBuilder {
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
        context: &MarketContext,
    ) -> Result<()> {
        if parameters.len() != self.variables.len() {
            return Err(Error::InvalidSpecification(
                "EquitySsviSurfaceBuilder parameter dimension mismatch".into(),
            ));
        }
        let snap_market = std::mem::take(market).build()?;
        let mut slices = Vec::with_capacity(self.expiries.len());
        for (idx, &(expiry, time)) in self.expiries.iter().enumerate() {
            let base = idx * 3;
            let theta = parameters[base].clone().exp();
            let e2 = (parameters[base + 1].clone() * T::from_f64(2.0)).exp();
            let rho =
                T::from_f64(0.999) * (e2.clone() - T::from_f64(1.0)) / (e2 + T::from_f64(1.0));
            let phi = parameters[base + 2].clone().exp();
            let forward = equity_forward_price(&snap_market, context, &self.underlying, expiry)?;
            slices.push(EquitySsviSlice {
                expiry,
                time,
                forward,
                theta,
                rho,
                phi,
            });
        }
        let surface = Arc::new(EquitySsviSurface::new(
            self.id.clone(),
            self.contract_id.clone(),
            self.valuation_date,
            self.day_count,
            slices,
        )?);
        let mut updated = snap_market.to_builder();
        let store_id = MarketObjectId::<EquityVolSurfaceStoreKind>::new(EQUITY_VOL_SURFACES_ID)?;
        updated.update_object(store_id, EquityVolSurfaceStore::new, |store| {
            store.insert(surface);
        });
        *market = updated;
        Ok(())
    }
}

/// Listed European cash-settled equity-index option (`Priceable` and [`CalibrationInstrument`],
/// `EQ04/AP05`).
#[derive(Debug, Clone)]
pub struct ListedIndexOption {
    /// Listed option contract convention ID (e.g. `CBOE.SPX.OPT`, `HKEX.HSI.OPT`).
    pub contract_id: ConventionId,
    /// Contractual expiry date.
    pub expiry: Date,
    /// Option strike in index points.
    pub strike: f64,
    /// Call or Put right.
    pub option_type: OptionType,
    /// Number of contracts (`> 0.0`).
    pub contracts: f64,
    /// `true` for long option, `false` for short option.
    pub long: bool,
    /// Volatility time day count (`Act365F`).
    pub day_count: DayCount,
    /// Optional flat volatility override (`None` queries [`EquityVolSurfaceStore`]).
    pub volatility_override: Option<f64>,
    /// Canonical calibration quote key (`Measure::LognormalVol` or `Measure::Price`).
    pub quote_key: QuoteKey,
}

impl ListedIndexOption {
    /// Constructs a calibration `ListedIndexOption` from a template [`QuoteKey`].
    ///
    /// # Errors
    ///
    /// Returns an error if `quote_key` lacks an absolute strike or references an unknown contract.
    pub fn from_quote_key(quote_key: QuoteKey, context: &MarketContext) -> Result<Self> {
        let template = match &quote_key.instrument {
            tenorquant_data::InstrumentKey::Template(t) => t,
            tenorquant_data::InstrumentKey::Security(_) => {
                return Err(Error::InvalidSpecification(
                    "ListedIndexOption::from_quote_key requires a template quote key".into(),
                ));
            }
        };
        let contract = listed_option_contract(&context.reference_data, &template.convention)?;
        let strike = match template.strike {
            Some(s) if s.kind == StrikeKind::Absolute && s.value > 0.0 => s.value,
            _ => {
                return Err(Error::InvalidSpecification(format!(
                    "listed option calibration quote {quote_key} requires a positive absolute strike"
                )));
            }
        };
        let expiry = match &template.term {
            Term::Date(d) => *d,
            Term::Tenor(tenor) => {
                let cal = context.reference_data.calendar(&contract.calendar)?;
                cal.adjust(
                    tenor.add_to(context.valuation)?,
                    tenorquant_core::BusinessDayConvention::ModifiedFollowing,
                )?
            }
            Term::ContractMonth(code) => {
                let (year, month) = crate::parse_contract_month_code(code)?;
                contract.expiry_date_with_reference_data(year, month, &context.reference_data)?
            }
            other => {
                return Err(Error::InvalidSpecification(format!(
                    "unsupported listed option term {other}"
                )));
            }
        };
        Ok(Self {
            contract_id: contract.id.clone(),
            expiry,
            strike,
            option_type: OptionType::Call,
            contracts: 1.0,
            long: true,
            day_count: DayCount::Act365F,
            volatility_override: None,
            quote_key,
        })
    }

    /// Evaluates model implied volatility at `(self.expiry, self.strike)`.
    ///
    /// # Errors
    ///
    /// Propagates contract, forward, or volatility-surface errors.
    pub fn model_volatility<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        if let Some(v) = self.volatility_override {
            return Ok(T::from_f64(v));
        }
        let contract = listed_option_contract(&context.reference_data, &self.contract_id)?;
        let forward = equity_forward_price(market, context, &contract.underlying, self.expiry)?;
        let surface = equity_vol_surface(market, &self.contract_id)?;
        surface.volatility(self.expiry, forward, T::from_f64(self.strike))
    }

    /// Prices the listed index option in contract currency units (`contracts * multiplier * Black76`).
    ///
    /// # Errors
    ///
    /// Propagates validation, forward, discount, or volatility-surface errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        if !self.contracts.is_finite()
            || self.contracts <= 0.0
            || !self.strike.is_finite()
            || self.strike <= 0.0
            || self.expiry < context.valuation
        {
            return Err(Error::InvalidSpecification(
                "ListedIndexOption contracts, strike, or expiry is invalid".into(),
            ));
        }
        let contract = listed_option_contract(&context.reference_data, &self.contract_id)?;
        contract.validate_pricing()?;
        let forward = equity_forward_price(market, context, &contract.underlying, self.expiry)?;
        let df = market
            .discount(contract.currency, contract.currency)?
            .value(self.expiry)?;
        let sign = if self.long { 1.0 } else { -1.0 };
        if self.expiry == context.valuation {
            let intrinsic = tenorquant_market::intrinsic_value(
                forward,
                T::from_f64(self.strike),
                self.option_type,
            );
            return Ok(PricingResult::new(
                T::from_f64(sign * self.contracts * contract.multiplier) * df * intrinsic,
            ));
        }
        let time = self.day_count.year_fraction(
            context.valuation,
            self.expiry,
            DayCountContext::default(),
        )?;
        let vol = self.model_volatility(market, context)?;
        let single_contract = price_european_index_option(
            &contract,
            forward,
            T::from_f64(self.strike),
            df,
            vol,
            T::from_f64(time),
            self.option_type,
        )?;
        Ok(PricingResult::new(
            T::from_f64(sign * self.contracts) * single_contract,
        ))
    }
}

impl Priceable for ListedIndexOption {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        ListedIndexOption::price(self, market, context)
    }
}

impl<T: Real> CalibrationInstrument<T> for ListedIndexOption {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        match self.quote_key.measure {
            Measure::LognormalVol => self.model_volatility(market, context),
            Measure::Price => Ok(self.price(market, context)?.pv().clone()),
            other => Err(Error::InvalidSpecification(format!(
                "ListedIndexOption calibration requires LognormalVol or Price, found {other}"
            ))),
        }
    }
}
