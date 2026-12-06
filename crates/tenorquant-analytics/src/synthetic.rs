//! Deterministic synthetic market truths, portable seeded RNG, volatility/equity chain synthesis,
//! and multi-day correlated factor histories.

use std::collections::BTreeMap;
use std::f64::consts::SQRT_2;
use std::sync::Arc;

use tenorquant_core::{Date, DayCount, DayCountContext, Real, Tenor};
use tenorquant_data::{
    AsOf, CloseId, ConventionId, IndexId, ListedOptionChain, ListedOptionObservation,
    ListedOptionRight, MarketHistory, MarketSnapshot, Measure, Provenance, Quote, QuoteKey,
    QuoteStatus, SecurityId, Side, SnapshotBuilder, SourceId, Strike, StrikeKind, Timestamp,
    swaption_vol_key,
};
use tenorquant_market::{
    CalibrationInstrument, CorrelationMatrix, Error, Market, MarketContext, MarketObjectBuilder,
    OptionType, Result, SabrParameters, SsviParameters, VolatilityModel, black_price,
    sabr_normal_volatility, shifted_sabr_volatility, ssvi_total_variance,
};

/// Portable, platform-independent `Xoshiro256**` pseudo-random generator seeded via `SplitMix64`.
///
/// Produces bit-identical `u64`, uniform `(0, 1)`, and standard normal `f64` variates across
/// native (`x86_64` / `aarch64`) and `wasm32-unknown-unknown`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeterministicRng {
    state: [u64; 4],
}

impl DeterministicRng {
    /// Initialises `Xoshiro256**` from a 64-bit seed using four `SplitMix64` steps.
    pub fn new(seed: u64) -> Self {
        let mut sm = seed;
        let mut next_sm = || {
            sm = sm.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = sm;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        };
        Self {
            state: [next_sm(), next_sm(), next_sm(), next_sm()],
        }
    }

    /// Generates the next 64-bit unsigned integer (`Xoshiro256**`).
    pub fn next_u64(&mut self) -> u64 {
        let result = self.state[1].wrapping_mul(5).rotate_left(7).wrapping_mul(9);
        let t = self.state[1] << 17;
        self.state[2] ^= self.state[0];
        self.state[3] ^= self.state[1];
        self.state[1] ^= self.state[2];
        self.state[0] ^= self.state[3];
        self.state[2] ^= t;
        self.state[3] = self.state[3].rotate_left(45);
        result
    }

    /// Generates a uniform variate strictly inside `(0, 1)`.
    pub fn next_open01(&mut self) -> f64 {
        let bits = (self.next_u64() >> 11) as f64;
        (bits + 0.5) * (1.0 / 9_007_199_254_740_992.0)
    }

    /// Generates a standard normal `N(0, 1)` variate via Acklam's rational inverse-CDF polished
    /// with one `libm::erfc` Halley/Newton step for full IEEE-754 precision.
    pub fn next_standard_normal(&mut self) -> f64 {
        let p = self.next_open01();
        inverse_standard_normal_cdf(p)
    }
}

fn inverse_standard_normal_cdf(p: f64) -> f64 {
    const A: [f64; 6] = [
        -3.969_683_028_665_376e1,
        2.209_460_984_245_205e2,
        -2.759_285_104_469_687e2,
        1.383_577_518_672_69e2,
        -3.066_479_806_614_716e1,
        2.506_628_277_459_239,
    ];
    const B: [f64; 5] = [
        -5.447_609_879_822_406e1,
        1.615_858_368_580_409e2,
        -1.556_989_798_598_866e2,
        6.680_131_188_771_972e1,
        -1.328_068_155_288_572e1,
    ];
    const C: [f64; 6] = [
        -7.784_894_002_430_293e-3,
        -3.223_964_580_411_365e-1,
        -2.400_758_277_161_838,
        -2.549_732_539_343_734,
        4.374_664_141_464_968,
        2.938_163_982_698_783,
    ];
    const D: [f64; 4] = [
        7.784_695_709_041_462e-3,
        3.224_671_290_700_398e-1,
        2.445_134_137_142_996,
        3.754_408_661_907_416,
    ];
    const P_LOW: f64 = 0.02425;
    const P_HIGH: f64 = 1.0 - P_LOW;

    let z0 = if p < P_LOW {
        let q = (-2.0 * p.ln()).sqrt();
        (((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    } else if p <= P_HIGH {
        let q = p - 0.5;
        let r = q * q;
        (((((A[0] * r + A[1]) * r + A[2]) * r + A[3]) * r + A[4]) * r + A[5]) * q
            / (((((B[0] * r + B[1]) * r + B[2]) * r + B[3]) * r + B[4]) * r + 1.0)
    } else {
        let q = (-2.0 * (1.0 - p).ln()).sqrt();
        -(((((C[0] * q + C[1]) * q + C[2]) * q + C[3]) * q + C[4]) * q + C[5])
            / ((((D[0] * q + D[1]) * q + D[2]) * q + D[3]) * q + 1.0)
    };

    let cdf = 0.5 * libm::erfc(-z0 / SQRT_2);
    let pdf = (-0.5 * z0 * z0).exp() / (2.0 * std::f64::consts::PI).sqrt();
    if pdf > 1e-300 {
        z0 - (cdf - p) / pdf
    } else {
        z0
    }
}

/// A truth market built from explicit parameters rather than calibrated quotes.
#[derive(Debug, Clone)]
pub struct TruthMarket {
    /// As-of date and named close for generated snapshots.
    pub as_of: AsOf,
    /// Publication timestamp assigned to generated quotes.
    pub observed: Timestamp,
    /// Source identifier attached to every quote.
    pub source: SourceId,
    /// Reference-data version recorded in generated snapshots.
    pub reference_data_version: String,
}

/// Deterministic additive quote noise and bid/ask spread specification.
#[derive(Debug, Clone)]
pub struct QuoteNoiseSpec {
    /// Seed for [`DeterministicRng`].
    pub seed: u64,
    /// Default Gaussian standard deviation added to mid quotes (`>= 0`).
    pub default_std_dev: f64,
    /// Per-quote Gaussian standard-deviation overrides.
    pub quote_std_devs: BTreeMap<QuoteKey, f64>,
    /// Default bid-ask half-spread (`>= 0`); when `emit_bid_ask` is `true`, emits `Bid` and `Ask`.
    pub default_half_spread: f64,
    /// Per-quote bid-ask half-spread overrides.
    pub half_spreads: BTreeMap<QuoteKey, f64>,
    /// Optional lower clamp applied to noisy mid/bid/ask values (e.g. `Some(1e-6)` for vols).
    pub floor: Option<f64>,
    /// Whether to emit `Bid` and `Ask` quotes alongside `Mid`.
    pub emit_bid_ask: bool,
}

impl QuoteNoiseSpec {
    /// Creates a simple homogeneous Gaussian noise and half-spread configuration.
    pub fn uniform(seed: u64, std_dev: f64, half_spread: f64, emit_bid_ask: bool) -> Self {
        Self {
            seed,
            default_std_dev: std_dev,
            quote_std_devs: BTreeMap::new(),
            default_half_spread: half_spread,
            half_spreads: BTreeMap::new(),
            floor: None,
            emit_bid_ask,
        }
    }
}

/// Generates an ordinary synthetic snapshot by evaluating calibration instruments on `truth`.
///
/// # Errors
///
/// Propagates market-building, pricing, and snapshot errors.
pub fn synthesise<T: Real>(
    truth: &TruthMarket,
    market: &Market<T>,
    instruments: &[Arc<dyn CalibrationInstrument<T>>],
    context: &MarketContext,
) -> Result<MarketSnapshot> {
    let mut builder = SnapshotBuilder::new(truth.as_of.clone());
    for instrument in instruments {
        let key = instrument.key().clone();
        let value = instrument.value(market, context)?;
        builder = builder.with_canonical_quote(
            key,
            Quote {
                value: value.value(),
                observed: truth.observed.clone(),
                source: truth.source.clone(),
                status: QuoteStatus::Synthetic,
            },
        )?;
    }
    Ok(builder.build(&truth.reference_data_version)?)
}

/// Generates a seeded noisy synthetic snapshot (and optional uncrossed `Bid`/`Ask` quotes),
/// stamping every quote with [`QuoteStatus::Synthetic`].
///
/// # Errors
///
/// Returns an error for negative standard deviations/half-spreads or pricing/snapshot failures.
pub fn synthesise_noisy<T: Real>(
    truth: &TruthMarket,
    market: &Market<T>,
    instruments: &[Arc<dyn CalibrationInstrument<T>>],
    noise: &QuoteNoiseSpec,
    context: &MarketContext,
) -> Result<MarketSnapshot> {
    if !noise.default_std_dev.is_finite()
        || noise.default_std_dev < 0.0
        || !noise.default_half_spread.is_finite()
        || noise.default_half_spread < 0.0
    {
        return Err(Error::InvalidSpecification(
            "synthetic quote noise std_dev and half_spread must be finite and non-negative".into(),
        ));
    }
    let mut rng = DeterministicRng::new(noise.seed);
    let mut builder = SnapshotBuilder::new(truth.as_of.clone());
    for instrument in instruments {
        let key = instrument.key().clone();
        let exact = instrument.value(market, context)?.value();
        let sd = noise
            .quote_std_devs
            .get(&key)
            .copied()
            .unwrap_or(noise.default_std_dev);
        let half = noise
            .half_spreads
            .get(&key)
            .copied()
            .unwrap_or(noise.default_half_spread);
        if !sd.is_finite() || sd < 0.0 || !half.is_finite() || half < 0.0 {
            return Err(Error::InvalidSpecification(format!(
                "invalid noise std_dev or half_spread for {key}"
            )));
        }
        let apply_floor = |val: f64| match noise.floor {
            Some(f) => val.max(f),
            None => val,
        };
        let draw = rng.next_standard_normal();
        let mid = apply_floor(exact + sd * draw);
        builder = builder.with_canonical_quote(
            key.clone(),
            Quote {
                value: mid,
                observed: truth.observed.clone(),
                source: truth.source.clone(),
                status: QuoteStatus::Synthetic,
            },
        )?;
        if noise.emit_bid_ask && key.side == Side::Mid {
            let bid = apply_floor(mid - half);
            let ask = apply_floor(mid + half).max(bid);
            let mut bid_key = key.clone();
            bid_key.side = Side::Bid;
            let mut ask_key = key;
            ask_key.side = Side::Ask;
            builder = builder.with_canonical_quote(
                bid_key,
                Quote {
                    value: bid,
                    observed: truth.observed.clone(),
                    source: truth.source.clone(),
                    status: QuoteStatus::Synthetic,
                },
            )?;
            builder = builder.with_canonical_quote(
                ask_key,
                Quote {
                    value: ask,
                    observed: truth.observed.clone(),
                    source: truth.source.clone(),
                    status: QuoteStatus::Synthetic,
                },
            )?;
        }
    }
    Ok(builder.build(&truth.reference_data_version)?)
}

/// Builds a truth market through an ordinary scalar-specific builder.
///
/// # Errors
///
/// Propagates builder validation and market construction errors.
pub fn build_truth_market<T: Real>(
    builders: &[Arc<dyn MarketObjectBuilder<T>>],
    parameters: &[T],
    context: &MarketContext,
) -> Result<Market<T>> {
    let mut builder = Market::builder();
    let mut offset = 0_usize;
    for object in builders {
        let end = offset
            .checked_add(object.variables().len())
            .ok_or_else(|| {
                Error::InvalidSpecification("truth-market parameter dimension overflow".into())
            })?;
        let slice = parameters.get(offset..end).ok_or_else(|| {
            Error::InvalidSpecification("truth-market builder parameter slice is missing".into())
        })?;
        object.build(slice, &mut builder, context)?;
        offset = end;
    }
    if offset != parameters.len() {
        return Err(Error::InvalidSpecification(
            "truth-market builders did not consume every parameter".into(),
        ));
    }
    builder.build()
}

/// Truth specification for one swaption SABR smile slice.
#[derive(Debug, Clone)]
pub struct SabrSwaptionTruthSlice {
    /// Swaption convention ID.
    pub convention: ConventionId,
    /// Option expiry tenor.
    pub expiry: Tenor,
    /// Underlying swap tenor.
    pub underlying: Tenor,
    /// Forward swap rate.
    pub forward: f64,
    /// Time to expiry in years.
    pub time_to_expiry: f64,
    /// SABR parameters (`alpha, beta, rho, nu`).
    pub params: SabrParameters<f64>,
    /// Quotation model (`Normal`, `Black76`, or `ShiftedBlack76`).
    pub model: VolatilityModel,
    /// Strike offsets relative to `forward` (`0.0` produces an ATM quote; non-zero uses `RelativeToAtm`).
    pub strike_offsets: Vec<f64>,
}

/// Synthesises a swaption volatility smile snapshot from known SABR truth slices, optionally
/// perturbing quotes with seeded Gaussian volatility noise.
///
/// # Errors
///
/// Propagates SABR domain or snapshot construction errors.
pub fn synthesise_sabr_swaption_snapshot(
    truth: &TruthMarket,
    slices: &[SabrSwaptionTruthSlice],
    noise_seed_and_sd: Option<(u64, f64)>,
) -> Result<MarketSnapshot> {
    let mut rng = noise_seed_and_sd.map(|(seed, _)| DeterministicRng::new(seed));
    let noise_sd = noise_seed_and_sd.map_or(0.0, |(_, sd)| sd);
    if !noise_sd.is_finite() || noise_sd < 0.0 {
        return Err(Error::InvalidSpecification(
            "SABR synthetic noise_sd must be finite and non-negative".into(),
        ));
    }
    let mut builder = SnapshotBuilder::new(truth.as_of.clone());
    for slice in slices {
        let measure = match slice.model {
            VolatilityModel::Normal => Measure::NormalVol,
            VolatilityModel::Black76 | VolatilityModel::ShiftedBlack76 { .. } => {
                Measure::LognormalVol
            }
        };
        for &offset in &slice.strike_offsets {
            let strike_rate = slice.forward + offset;
            let exact_vol = match slice.model {
                VolatilityModel::Normal => sabr_normal_volatility(
                    slice.params.clone(),
                    slice.forward,
                    strike_rate,
                    0.0,
                    slice.time_to_expiry,
                )?,
                VolatilityModel::Black76 => shifted_sabr_volatility(
                    slice.params.clone(),
                    slice.forward,
                    strike_rate,
                    0.0,
                    slice.time_to_expiry,
                )?,
                VolatilityModel::ShiftedBlack76 { shift } => shifted_sabr_volatility(
                    slice.params.clone(),
                    slice.forward,
                    strike_rate,
                    shift,
                    slice.time_to_expiry,
                )?,
            };
            let perturbed = match &mut rng {
                Some(generator) => {
                    (exact_vol + noise_sd * generator.next_standard_normal()).max(1e-6)
                }
                None => exact_vol,
            };
            let strike_key = if offset.abs() <= 1e-15 {
                None
            } else {
                Some(
                    Strike::new(StrikeKind::RelativeToAtm, offset)
                        .map_err(|err| Error::InvalidSpecification(err.to_string()))?,
                )
            };
            let key = swaption_vol_key(
                slice.convention.clone(),
                slice.expiry,
                slice.underlying,
                strike_key,
                measure,
                Side::Mid,
            )
            .map_err(|err| Error::InvalidSpecification(err.to_string()))?;
            builder = builder.with_canonical_quote(
                key,
                Quote {
                    value: perturbed,
                    observed: truth.observed.clone(),
                    source: truth.source.clone(),
                    status: QuoteStatus::Synthetic,
                },
            )?;
        }
    }
    Ok(builder.build(&truth.reference_data_version)?)
}

/// Truth specification for one expiry slice of a synthetic listed equity/index option chain.
#[derive(Debug, Clone)]
pub struct EquityChainTruthSlice {
    /// Contractual expiry date (`> valuation`).
    pub expiry: Date,
    /// True forward index level at `expiry`.
    pub forward: f64,
    /// True settlement discount factor to `expiry`.
    pub discount_factor: f64,
    /// True SSVI total-variance parameters on this expiry.
    pub ssvi: SsviParameters<f64>,
    /// Listed option strikes on this expiry (`> 0`).
    pub strikes: Vec<f64>,
}

/// Truth specification for a complete synthetic [`ListedOptionChain`].
#[derive(Debug, Clone)]
pub struct EquityChainTruthSpec {
    /// Underlying index identifier.
    pub underlying: IndexId,
    /// Spot index close on `truth.as_of.date`.
    pub spot: f64,
    /// Day-count basis used to convert `(as_of.date, expiry)` into variance time `T`.
    pub vol_day_count: DayCount,
    /// Expiry slices.
    pub slices: Vec<EquityChainTruthSlice>,
    /// Proportional bid-ask half-spread fraction of option price (`>= 0`, e.g. `0.01` = 1%).
    pub half_spread_fraction: f64,
    /// Minimum tick half-spread in index points (`>= 0`).
    pub min_half_spread: f64,
    /// Additive Gaussian implied-volatility noise standard deviation (`>= 0`).
    pub vol_noise_std_dev: f64,
    /// Deterministic RNG seed.
    pub seed: u64,
}

/// Synthesises a content-hashed [`ListedOptionChain`] with both calls and puts at every strike,
/// stamping every contract with [`QuoteStatus::Synthetic`].
///
/// # Errors
///
/// Propagates SSVI/Black-76 domain or chain validation errors.
pub fn synthesise_equity_option_chain(
    truth: &TruthMarket,
    spec: &EquityChainTruthSpec,
    provenance: Provenance,
) -> Result<ListedOptionChain> {
    if !spec.spot.is_finite()
        || spec.spot <= 0.0
        || !spec.half_spread_fraction.is_finite()
        || spec.half_spread_fraction < 0.0
        || !spec.min_half_spread.is_finite()
        || spec.min_half_spread < 0.0
        || !spec.vol_noise_std_dev.is_finite()
        || spec.vol_noise_std_dev < 0.0
        || spec.slices.is_empty()
    {
        return Err(Error::InvalidSpecification(
            "invalid synthetic equity option chain specification".into(),
        ));
    }
    let mut rng = DeterministicRng::new(spec.seed);
    let mut observations = Vec::new();
    for slice in &spec.slices {
        let t = spec.vol_day_count.year_fraction(
            truth.as_of.date,
            slice.expiry,
            DayCountContext::default(),
        )?;
        if t <= 0.0 || slice.forward <= 0.0 || slice.discount_factor <= 0.0 {
            return Err(Error::InvalidSpecification(
                "equity option slice requires positive expiry time, forward, and discount factor"
                    .into(),
            ));
        }
        for &strike in &slice.strikes {
            if !strike.is_finite() || strike <= 0.0 {
                return Err(Error::InvalidSpecification(
                    "equity option strike must be finite and positive".into(),
                ));
            }
            let log_moneyness = (strike / slice.forward).ln();
            let total_var = ssvi_total_variance(slice.ssvi.clone(), log_moneyness)?;
            let exact_vol = (total_var / t).sqrt();
            for (right, opt_type, code) in [
                (ListedOptionRight::Call, OptionType::Call, "C"),
                (ListedOptionRight::Put, OptionType::Put, "P"),
            ] {
                let noisy_vol = if spec.vol_noise_std_dev > 0.0 {
                    (exact_vol + spec.vol_noise_std_dev * rng.next_standard_normal()).max(1e-4)
                } else {
                    exact_vol
                };
                let mid = black_price(
                    slice.forward,
                    strike,
                    slice.discount_factor,
                    noisy_vol,
                    t,
                    opt_type,
                )?;
                let half = (mid * spec.half_spread_fraction).max(spec.min_half_spread);
                let bid = (mid - half).max(0.0);
                let ask = mid + half;
                let security = SecurityId::new(format!(
                    "{}-{}-{code}-{:.2}",
                    spec.underlying, slice.expiry, strike
                ))?;
                observations.push(ListedOptionObservation {
                    security,
                    underlying: spec.underlying.clone(),
                    expiry: slice.expiry,
                    strike,
                    right,
                    bid_price: Some(bid),
                    ask_price: Some(ask),
                    mid_price: Some(mid),
                    settlement_price: Some(mid),
                    implied_volatility: Some(noisy_vol),
                    volume: Some(500),
                    open_interest: Some(5_000),
                    observed: truth.observed.clone(),
                    source: truth.source.clone(),
                    status: QuoteStatus::Synthetic,
                });
            }
        }
    }
    ListedOptionChain::new(
        truth.as_of.clone(),
        spec.underlying.clone(),
        Some(spec.spot),
        &truth.reference_data_version,
        provenance,
        observations,
    )
    .map_err(Into::into)
}

/// Multi-day correlated factor dynamics specification for [`synthesise_factor_history`].
#[derive(Debug, Clone)]
pub struct FactorHistorySpec {
    /// History dataset identifier.
    pub history_id: String,
    /// Named close attached to every daily snapshot.
    pub close: CloseId,
    /// Source identifier attached to generated quotes.
    pub source: SourceId,
    /// Reference-data version recorded in every snapshot.
    pub reference_data_version: String,
    /// Provenance attached to the generated [`MarketHistory`].
    pub provenance: Provenance,
    /// Strictly increasing observation dates (`len >= 2`).
    pub dates: Vec<Date>,
    /// Initial truth builder parameter vector on `dates[0]`.
    pub initial_parameters: Vec<f64>,
    /// Row-major `(num_parameters × num_factors)` factor loading matrix `B`.
    pub loadings: Vec<f64>,
    /// Per-step standard deviation of each latent factor (`len == num_factors`).
    pub factor_std_devs: Vec<f64>,
    /// Optional `(min, max)` clamp applied to evolving parameters.
    pub parameter_bounds: Option<(f64, f64)>,
    /// Optional additive idiosyncratic observation noise SD on synthesised quotes (`>= 0`).
    pub observation_noise_std_dev: f64,
    /// Deterministic RNG seed.
    pub seed: u64,
}

/// Output of [`synthesise_factor_history`], pairing the observable [`MarketHistory`] with the
/// true latent factor realisations and evolving truth parameters.
#[derive(Debug, Clone)]
pub struct SyntheticFactorHistory {
    /// Content-hashed sequence of daily synthetic snapshots.
    pub history: MarketHistory,
    /// Realised `(dates.len() - 1) × num_factors` correlated standard-normal factor draws `z_t`.
    pub factor_draws: Vec<Vec<f64>>,
    /// True builder parameter vector at each date (`len == dates.len()`).
    pub parameter_paths: Vec<Vec<f64>>,
}

/// Synthesises a multi-day [`MarketHistory`] driven by correlated latent Gaussian factors
/// `Δθ_t = B diag(σ_f) L ε_t`, evaluating date-specific builders and calibration instruments on
/// every observation date.
///
/// # Errors
///
/// Returns an error for invalid dimensions, non-increasing dates, non-SPD factor correlations, or
/// builder/instrument evaluation failures.
pub fn synthesise_factor_history<FB, FI>(
    spec: &FactorHistorySpec,
    factor_correlation: Option<&CorrelationMatrix<f64>>,
    base_context: &MarketContext,
    builders_for_date: FB,
    instruments_for_date: FI,
) -> Result<SyntheticFactorHistory>
where
    FB: Fn(Date) -> Result<Vec<Arc<dyn MarketObjectBuilder<f64>>>>,
    FI: Fn(Date) -> Result<Vec<Arc<dyn CalibrationInstrument<f64>>>>,
{
    let n_dates = spec.dates.len();
    let n_params = spec.initial_parameters.len();
    let n_factors = spec.factor_std_devs.len();
    if n_dates < 2 || n_params == 0 || n_factors == 0 {
        return Err(Error::InvalidSpecification(
            "factor history requires >= 2 dates, >= 1 parameter, and >= 1 factor".into(),
        ));
    }
    if spec.loadings.len() != n_params.saturating_mul(n_factors) {
        return Err(Error::InvalidSpecification(format!(
            "loadings length {} does not match {n_params} × {n_factors}",
            spec.loadings.len()
        )));
    }
    if spec
        .dates
        .windows(2)
        .any(|pair| pair.first() >= pair.last())
    {
        return Err(Error::InvalidSpecification(
            "factor history dates must be strictly increasing".into(),
        ));
    }
    if spec
        .factor_std_devs
        .iter()
        .any(|sd| !sd.is_finite() || *sd < 0.0)
        || !spec.observation_noise_std_dev.is_finite()
        || spec.observation_noise_std_dev < 0.0
    {
        return Err(Error::InvalidSpecification(
            "factor_std_devs and observation_noise_std_dev must be finite and non-negative".into(),
        ));
    }
    let cholesky = match factor_correlation {
        Some(corr) => {
            if corr.dimension() != n_factors {
                return Err(Error::InvalidSpecification(format!(
                    "factor correlation dimension {} does not match {n_factors} factors",
                    corr.dimension()
                )));
            }
            Some(corr.cholesky_lower()?)
        }
        None => None,
    };

    let mut rng = DeterministicRng::new(spec.seed);
    let mut current_params = spec.initial_parameters.clone();
    let mut parameter_paths = Vec::with_capacity(n_dates);
    let mut factor_draws = Vec::with_capacity(n_dates - 1);
    let mut snapshots = Vec::with_capacity(n_dates);

    for (step, &date) in spec.dates.iter().enumerate() {
        if step > 0 {
            let mut indep = Vec::with_capacity(n_factors);
            for _ in 0..n_factors {
                indep.push(rng.next_standard_normal());
            }
            let correlated = match &cholesky {
                Some(lower) => {
                    let mut out = vec![0.0_f64; n_factors];
                    for i in 0..n_factors {
                        let mut acc = 0.0_f64;
                        for j in 0..=i {
                            acc += lower.get(i * n_factors + j).copied().unwrap_or(0.0)
                                * indep.get(j).copied().unwrap_or(0.0);
                        }
                        if let Some(slot) = out.get_mut(i) {
                            *slot = acc;
                        }
                    }
                    out
                }
                None => indep,
            };
            for p in 0..n_params {
                let mut delta = 0.0_f64;
                for f in 0..n_factors {
                    let loading = spec.loadings.get(p * n_factors + f).copied().unwrap_or(0.0);
                    let f_sd = spec.factor_std_devs.get(f).copied().unwrap_or(0.0);
                    let z = correlated.get(f).copied().unwrap_or(0.0);
                    delta += loading * f_sd * z;
                }
                if let Some(slot) = current_params.get_mut(p) {
                    let mut updated = *slot + delta;
                    if let Some((lo, hi)) = spec.parameter_bounds {
                        updated = updated.clamp(lo, hi);
                    }
                    *slot = updated;
                }
            }
            factor_draws.push(correlated);
        }
        parameter_paths.push(current_params.clone());

        let day_context = MarketContext {
            valuation: date,
            reference_data: Arc::clone(&base_context.reference_data),
            logger: base_context.logger.clone(),
            missing_fixing_policy: base_context.missing_fixing_policy,
        };
        let builders = builders_for_date(date)?;
        let instruments = instruments_for_date(date)?;
        let market = build_truth_market(&builders, &current_params, &day_context)?;
        let observed = Timestamp::new(format!("{date}T21:00:00Z"))?;
        let truth = TruthMarket {
            as_of: AsOf {
                date,
                close: spec.close.clone(),
            },
            observed,
            source: spec.source.clone(),
            reference_data_version: spec.reference_data_version.clone(),
        };
        let snapshot = if spec.observation_noise_std_dev > 0.0 {
            let noise = QuoteNoiseSpec::uniform(
                spec.seed.wrapping_add(step as u64 + 1),
                spec.observation_noise_std_dev,
                0.0,
                false,
            );
            synthesise_noisy(&truth, &market, &instruments, &noise, &day_context)?
        } else {
            synthesise(&truth, &market, &instruments, &day_context)?
        };
        snapshots.push(snapshot);
    }

    let history = MarketHistory::new(spec.history_id.clone(), spec.provenance.clone(), snapshots)?;
    Ok(SyntheticFactorHistory {
        history,
        factor_draws,
        parameter_paths,
    })
}

/// Ground-truth specification for synthesising a deterministic single-stock spot/dividend/borrow
/// parity snapshot (`AN05` / `EQ02`).
#[derive(Debug, Clone)]
pub struct SingleStockParityTruthSpec {
    /// Underlying stock or index convention prefix (e.g. `"AAPL"`).
    pub underlying: String,
    /// True spot price $S_0 > 0$.
    pub spot: f64,
    /// True continuously compounded risk-free rate $r$.
    pub risk_free_rate: f64,
    /// True continuously compounded dividend yield $q$.
    pub dividend_yield: f64,
    /// True continuously compounded stock-borrow cost $b$.
    pub borrow_rate: f64,
    /// Forward pillar `(tenor_label, year_fraction)` pairs (e.g. `("6M", 0.5)`, `("1Y", 1.0)`).
    pub forward_tenors: Vec<(String, f64)>,
}

/// Synthesises an exact ground-truth single-stock spot, dividend-yield, borrow-rate, and forward
/// [`MarketSnapshot`] (`AN05`).
///
/// # Errors
///
/// Returns [`Error::InvalidSpecification`] on non-positive spot/tenors or invalid identifiers.
pub fn synthesise_single_stock_parity_snapshot(
    truth: &TruthMarket,
    spec: &SingleStockParityTruthSpec,
) -> Result<MarketSnapshot> {
    if spec.spot <= 0.0 || spec.forward_tenors.is_empty() {
        return Err(Error::InvalidSpecification(
            "SingleStockParityTruthSpec requires spot > 0 and non-empty forward_tenors".into(),
        ));
    }
    let mut sb = SnapshotBuilder::new(truth.as_of.clone());
    let insert_q = |sb: SnapshotBuilder,
                    conv: &str,
                    term: &str,
                    m: Measure,
                    val: f64|
     -> Result<SnapshotBuilder> {
        let key = tenorquant_data::template_key(conv, term, m, Side::Mid)
            .map_err(|e| Error::InvalidSpecification(e.to_string()))?;
        sb.with_canonical_quote(
            key,
            Quote {
                value: val,
                status: QuoteStatus::Synthetic,
                observed: truth.observed.clone(),
                source: truth.source.clone(),
            },
        )
        .map_err(|e| Error::InvalidSpecification(e.to_string()))
    };

    sb = insert_q(
        sb,
        &format!("EQ.SPOT|{}", spec.underlying),
        "1D",
        Measure::Price,
        spec.spot,
    )?;
    for (label, t_yr) in &spec.forward_tenors {
        if *t_yr <= 0.0 {
            return Err(Error::InvalidSpecification(
                "SingleStockParityTruthSpec tenor year_fraction must be positive".into(),
            ));
        }
        sb = insert_q(
            sb,
            &format!("EQ.DIV|{}", spec.underlying),
            label,
            Measure::Yield,
            spec.dividend_yield,
        )?;
        sb = insert_q(
            sb,
            &format!("EQ.BORROW|{}", spec.underlying),
            label,
            Measure::Spread,
            spec.borrow_rate,
        )?;
        let fwd = spec.spot
            * ((spec.risk_free_rate - spec.dividend_yield - spec.borrow_rate) * t_yr).exp();
        sb = insert_q(
            sb,
            &format!("EQ.FWD|{}", spec.underlying),
            label,
            Measure::Price,
            fwd,
        )?;
    }
    sb.build(&truth.reference_data_version)
        .map_err(|e| Error::InvalidSpecification(e.to_string()))
}

/// Ground-truth specification for synthesising a deterministic commodity futures + basis curve
/// snapshot (`AN05` / `CM02` / `CM05`).
#[derive(Debug, Clone)]
pub struct CommodityForwardTruthSpec {
    /// Hub futures convention (e.g. `"NYMEX.CL.FUT"`).
    pub future_convention: String,
    /// Optional location basis convention (e.g. `Some("COMMOD.BASIS|MIDLAND_WTI")`).
    pub basis_convention: Option<String>,
    /// Contract-month `(month_code, maturity_years, hub_forward_price, basis_differential)` pillars.
    pub pillars: Vec<(String, f64, f64, f64)>,
}

/// Synthesises a deterministic commodity contract-month futures and basis [`MarketSnapshot`] (`AN05`).
///
/// # Errors
///
/// Returns [`Error::InvalidSpecification`] on invalid month codes or non-positive hub prices.
pub fn synthesise_commodity_forward_snapshot(
    truth: &TruthMarket,
    spec: &CommodityForwardTruthSpec,
) -> Result<MarketSnapshot> {
    if spec.pillars.is_empty() {
        return Err(Error::InvalidSpecification(
            "CommodityForwardTruthSpec requires at least one pillar".into(),
        ));
    }
    let mut sb = SnapshotBuilder::new(truth.as_of.clone());
    for (cm_code, t_yr, hub_px, basis_diff) in &spec.pillars {
        if *t_yr <= 0.0 || *hub_px <= 0.0 || !basis_diff.is_finite() {
            return Err(Error::InvalidSpecification(
                "CommodityForwardTruthSpec pillar values invalid".into(),
            ));
        }
        let fut_key = tenorquant_data::template_key(
            &spec.future_convention,
            cm_code,
            Measure::Price,
            Side::Mid,
        )
        .map_err(|e| Error::InvalidSpecification(e.to_string()))?;
        sb = sb
            .with_canonical_quote(
                fut_key,
                Quote {
                    value: *hub_px,
                    status: QuoteStatus::Synthetic,
                    observed: truth.observed.clone(),
                    source: truth.source.clone(),
                },
            )
            .map_err(|e| Error::InvalidSpecification(e.to_string()))?;

        if let Some(basis_conv) = &spec.basis_convention {
            let b_key =
                tenorquant_data::template_key(basis_conv, cm_code, Measure::Spread, Side::Mid)
                    .map_err(|e| Error::InvalidSpecification(e.to_string()))?;
            sb = sb
                .with_canonical_quote(
                    b_key,
                    Quote {
                        value: *basis_diff,
                        status: QuoteStatus::Synthetic,
                        observed: truth.observed.clone(),
                        source: truth.source.clone(),
                    },
                )
                .map_err(|e| Error::InvalidSpecification(e.to_string()))?;
        }
    }
    sb.build(&truth.reference_data_version)
        .map_err(|e| Error::InvalidSpecification(e.to_string()))
}
