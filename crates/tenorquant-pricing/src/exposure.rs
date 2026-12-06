//! Shared composite exposure simulation engine (`PR03` / `AN04`).
//!
//! Simulates correlated multi-currency / multi-factor market paths over [`Model`] / [`CompositeModel`],
//! reconstructs pathwise [`Market`] discount curves and FX spot rates directly from Markovian state
//! vectors (`StateCurve`), evaluates heterogeneous [`Instrument`] netting sets, evolves variation-margin
//! (`VM`) collateral balances with `MPOR` lookback lags (`CsaSpec`), and aggregates expected exposure
//! profiles (`EE`, `ENE`, `EPE`, `EEPE`, `PFE`) deterministically across native threads and WASM.

use std::collections::BTreeMap;
use std::sync::Arc;

use tenorquant_core::{
    BrownianBridge, Currency, Date, DayCount, DayCountContext, Pcg64, Real, SobolGenerator,
    parallel,
};
use tenorquant_data::{CurrencyPair, Fixing, FixingStore, IndexId, Timestamp};
use tenorquant_market::{
    CsaSpec, Curve, CurveId, Error, FX_RATES_ID, FxRates, FxRatesKind, Market, MarketBuilder,
    MarketContext, MarketObjectId, Result, convert_to_quote,
};

use crate::{Instrument, InstrumentScalar, Model};

/// Dynamic `Curve<T>` adapter backed directly by a [`Model`]'s analytical zero-coupon bond formula
/// $P(t_k, T, X_{t_k})$ at simulated horizon `sim_date` (`sim_time` years from $t_0$).
pub struct StateCurve<T: Real> {
    sim_date: Date,
    sim_time: f64,
    day_count: DayCount,
    state: Vec<T>,
    model: Arc<dyn Model<T>>,
}

impl<T: Real> StateCurve<T> {
    /// Creates a [`StateCurve`] rooted at `(sim_date, sim_time)` and Markovian `state`.
    pub fn new(
        sim_date: Date,
        sim_time: f64,
        day_count: DayCount,
        state: Vec<T>,
        model: Arc<dyn Model<T>>,
    ) -> Self {
        Self {
            sim_date,
            sim_time,
            day_count,
            state,
            model,
        }
    }
}

impl<T: Real> Curve<T> for StateCurve<T> {
    fn valuation_date(&self) -> Date {
        self.sim_date
    }

    fn value(&self, date: Date) -> Result<T> {
        if date <= self.sim_date {
            return Ok(T::from_f64(1.0));
        }
        let dt = self
            .day_count
            .year_fraction(self.sim_date, date, DayCountContext::default())?;
        self.model
            .zero_bond(self.sim_time, self.sim_time + dt, &self.state)
    }
}

/// Binding rule mapping one component model's state slice to a `Market` curve or FX spot (`PR03`).
#[derive(Clone)]
pub enum ExposureMarketBinding<T: Real> {
    /// Reconstructs `curve_id` and routes `(cashflow_currency, collateral_currency)` using `component.zero_bond(...)`.
    DiscountCurve {
        /// State slice `[state_offset..state_offset + component.state_dim()]` inside the simulated state vector.
        state_offset: usize,
        /// Component rate model implementing `zero_bond`.
        component: Arc<dyn Model<T>>,
        /// Curve identifier inserted into pathwise `Market`.
        curve_id: CurveId,
        /// Cashflow currency routed to `curve_id`.
        cashflow_currency: Currency,
        /// Collateral currency routed to `curve_id`.
        collateral_currency: Currency,
    },
    /// Updates `pair` spot rate in `FxRates` using `component.spot_at_state(...)`.
    FxSpot {
        /// State slice offset inside the simulated state vector.
        state_offset: usize,
        /// Component FX model implementing `spot_at_state`.
        component: Arc<dyn Model<T>>,
        /// FX currency pair (`base/quote`).
        pair: CurrencyPair,
    },
}

/// Single trade position inside an exposure netting set (`PR03` / `AN04`).
#[derive(Clone)]
pub struct ExposurePosition {
    /// Trade identifier.
    pub trade_id: String,
    /// Type-erased `Instrument` priced along each simulated market path.
    pub instrument: Instrument,
    /// Native valuation currency of `instrument`.
    pub currency: Currency,
    /// Signed quantity multiplier (`1.0` default).
    pub quantity: f64,
}

/// Configuration for [`simulate_exposure_cube`] (`PR03` / `AN04`).
#[derive(Debug, Clone)]
pub struct ExposureSimulationConfig {
    /// Strictly ascending exposure observation dates (`dates[0] > valuation_date`).
    pub dates: Vec<Date>,
    /// Reporting currency for netting-set aggregation and collateral accounting.
    pub reporting_currency: Currency,
    /// Number of Monte Carlo paths (`>= 16`).
    pub paths: usize,
    /// Deterministic 64-bit seed.
    pub seed: u64,
    /// Whether to use `SobolGenerator` (`true`) or `Pcg64` (`false`).
    pub quasi_random: bool,
    /// Whether to pair paths with antithetic shocks `-Z`.
    pub antithetic: bool,
    /// Whether to apply `BrownianBridge` across the time grid.
    pub brownian_bridge: bool,
    /// Optional CSA governing variation-margin collateral (`None` = uncollateralised netting set).
    pub csa: Option<CsaSpec>,
    /// Optional floating-coupon reset schedules `(curve_id, fixing_date, end_date, year_fraction)`
    /// whose simulated fixings are recorded along each path for seasoned coupon valuation.
    pub reset_schedules: Vec<(CurveId, Date, Date, f64)>,
}

/// Simulated pathwise exposure cube and aggregated exposure profiles (`PR03` / `AN04`).
#[derive(Debug, Clone)]
pub struct ExposureCube {
    /// Valuation date $t_0$.
    pub valuation_date: Date,
    /// Reporting currency.
    pub reporting_currency: Currency,
    /// Exposure grid dates (`len == K`).
    pub dates: Vec<Date>,
    /// Exposure grid times in `Act/365F` years from `valuation_date` (`len == K`).
    pub times: Vec<f64>,
    /// Initial netting-set mark-to-market $V(0)$ in `reporting_currency`.
    pub initial_mtm: f64,
    /// Initial collateral balance $C(0)$ held at `valuation_date` (`collateral_balance + independent_amount`).
    pub initial_collateral: f64,
    /// Uncollateralised netting-set MTM cube `[path][step]` (`paths x K`).
    pub mtm_cube: Vec<Vec<f64>>,
    /// Simulated collateral balance cube `[path][step]` (`paths x K`).
    pub collateral_cube: Vec<Vec<f64>>,
    /// Pathwise numeraire cube $N_m(t_k)$ `[path][step]` (`paths x K`).
    pub numeraire_cube: Vec<Vec<f64>>,
    /// Discounted Expected Positive Exposure $\mathrm{DiscEPE}(t_k) = \mathbb{E}^{\mathbb{Q}}[D(0, t_k)(V(t_k) - C(t_k))^+]$.
    pub discounted_epe: Vec<f64>,
    /// Discounted Expected Negative Exposure $\mathrm{DiscENE}(t_k) = \mathbb{E}^{\mathbb{Q}}[D(0, t_k)(C(t_k) - V(t_k))^+]$ (non-negative magnitude).
    pub discounted_ene: Vec<f64>,
    /// Undiscounted Expected Exposure $\mathrm{EE}(t_k) = \mathrm{DiscEPE}(t_k) / P(0, t_k)$.
    pub ee: Vec<f64>,
    /// Undiscounted Expected Negative Exposure $\mathrm{ENE}(t_k) = \mathrm{DiscENE}(t_k) / P(0, t_k)$ (non-negative magnitude).
    pub ene: Vec<f64>,
    /// Running non-decreasing Effective Expected Exposure $\mathrm{EEE}(t_k) = \max_{j \le k} \mathrm{EE}(t_j)$ over first year.
    pub eee: Vec<f64>,
    /// Time-averaged Effective Expected Positive Exposure (`EEPE`) over `min(1Y, horizon)`.
    pub eepe: f64,
    /// 95% Potential Future Exposure $\mathrm{PFE}_{95\%}(t_k)$ of collateralised exposure $(V - C)^+$.
    pub pfe_95: Vec<f64>,
    /// 99% Potential Future Exposure $\mathrm{PFE}_{99\%}(t_k)$ of collateralised exposure $(V - C)^+$.
    pub pfe_99: Vec<f64>,
}

fn build_state_market<T: Real>(
    fixings: FixingStore,
    sim_date: Date,
    sim_time: f64,
    state: &[T],
    bindings: &[ExposureMarketBinding<T>],
) -> Result<Market<T>> {
    let mut builder = MarketBuilder::<T>::new().with_fixings(fixings);
    let mut fx_spots = BTreeMap::new();

    for binding in bindings {
        match binding {
            ExposureMarketBinding::DiscountCurve {
                state_offset,
                component,
                curve_id,
                cashflow_currency,
                collateral_currency,
            } => {
                let s_dim = component.state_dim();
                let sub = state[*state_offset..*state_offset + s_dim].to_vec();
                let curve = Arc::new(StateCurve::new(
                    sim_date,
                    sim_time,
                    DayCount::Act365F,
                    sub,
                    Arc::clone(component),
                ));
                builder = builder
                    .with_curve(curve_id.clone(), curve)?
                    .with_discount_route(
                        *cashflow_currency,
                        *collateral_currency,
                        curve_id.clone(),
                    );
            }
            ExposureMarketBinding::FxSpot {
                state_offset,
                component,
                pair,
            } => {
                let s_dim = component.state_dim();
                let sub = &state[*state_offset..*state_offset + s_dim];
                let spot = component.spot_at_state(sim_time, sub)?;
                fx_spots.insert(*pair, spot);
            }
        }
    }

    if !fx_spots.is_empty() {
        builder = builder.with_object(
            MarketObjectId::<FxRatesKind>::new(FX_RATES_ID)?,
            FxRates::new(fx_spots, BTreeMap::new()),
        );
    }
    builder.build()
}

fn value_netting_set<T: InstrumentScalar>(
    positions: &[ExposurePosition],
    market: &Market<T>,
    context: &MarketContext,
    reporting_currency: Currency,
) -> Result<T> {
    let mut total = T::from_f64(0.0);
    for pos in positions {
        let raw = pos.instrument.price(market, context)?.pv().clone() * T::from_f64(pos.quantity);
        let conv = if pos.currency == reporting_currency {
            raw
        } else {
            let pair = CurrencyPair::new(pos.currency, reporting_currency)?;
            convert_to_quote(market, &pair, raw, context.valuation)?
        };
        total = total + conv;
    }
    Ok(total)
}

/// Simulates a pathwise [`ExposureCube`] for `positions` driven by `model` and `bindings` (`PR03` / `AN04`).
///
/// When `config.csa` has `mpor_days > 0`, the simulation automatically inserts auxiliary lookback
/// dates $d_k - \Delta_{\mathrm{MPOR}}$ into the internal evolution timeline so collateral held at
/// default time $d_k$ reflects the unmargined move over the Margin Period of Risk!
///
/// Produces bit-identical results under sequential WASM and multi-threaded native Rayon execution.
///
/// # Errors
///
/// Propagates validation, Sobol dimension, model evolution, or instrument pricing errors.
pub fn simulate_exposure_cube(
    model: &dyn Model<f64>,
    base_market: &Market<f64>,
    base_context: &MarketContext,
    bindings: &[ExposureMarketBinding<f64>],
    positions: &[ExposurePosition],
    config: &ExposureSimulationConfig,
) -> Result<ExposureCube> {
    let val = base_context.valuation;
    if config.dates.is_empty()
        || config.paths < 16
        || config.dates[0] <= val
        || config.dates.windows(2).any(|w| w[1] <= w[0])
    {
        return Err(Error::InvalidSpecification(
            "ExposureSimulationConfig requires >= 16 paths and strictly ascending future dates"
                .into(),
        ));
    }
    if let Some(csa) = &config.csa {
        csa.validate()?;
    }

    let initial_mtm = value_netting_set(
        positions,
        base_market,
        base_context,
        config.reporting_currency,
    )?;

    let dc = DayCount::Act365F;
    // Build unified timeline combining observation dates and MPOR lookback dates!
    let mpor_cal_days = config
        .csa
        .as_ref()
        .map_or(0_i32, |c| ((c.mpor_days as i32) * 7 + 4) / 5);

    // Pre-populate any `t = 0` (`fixing_date == val`) resets from `base_market`
    let mut base_fixings = base_market.fixings().clone();
    let pub_ts_0 = Timestamp::new(format!("{val}T17:00:00Z"))
        .map_err(|e| Error::InvalidSpecification(e.to_string()))?;
    for (curve_id, fix_d, end_d, tau) in &config.reset_schedules {
        if *fix_d == val
            && let Ok(idx) = IndexId::new(curve_id.as_str())
            && base_fixings.get(&idx, val).is_none()
        {
            let curve = base_market.curve(curve_id)?;
            let rate = (curve.value(val)? / curve.value(*end_d)? - 1.0) / *tau;
            base_fixings = base_fixings
                .with_fixing(
                    idx,
                    val,
                    Fixing {
                        value: rate,
                        published: pub_ts_0.clone(),
                        revised: false,
                        sequence: None,
                    },
                )
                .map_err(|e| Error::InvalidSpecification(e.to_string()))?;
        }
    }

    let last_obs = *config.dates.last().unwrap_or(&val);
    let mut all_dates: Vec<Date> =
        Vec::with_capacity(config.dates.len() * 2 + config.reset_schedules.len());
    let mut lookback_dates: Vec<Date> = Vec::with_capacity(config.dates.len());
    for &d in &config.dates {
        all_dates.push(d);
        if mpor_cal_days > 0 {
            let lb = d.add_days(-mpor_cal_days)?.max(val);
            lookback_dates.push(lb);
            if lb > val {
                all_dates.push(lb);
            }
        } else {
            lookback_dates.push(d);
        }
    }
    for (_, fix_d, _, _) in &config.reset_schedules {
        if *fix_d > val && *fix_d < last_obs {
            all_dates.push(*fix_d);
        }
    }
    all_dates.sort();
    all_dates.dedup();

    let mut all_times = Vec::with_capacity(all_dates.len());
    for &d in &all_dates {
        all_times.push(dc.year_fraction(val, d, DayCountContext::default())?);
    }
    let obs_times: Vec<f64> = config
        .dates
        .iter()
        .map(|&d| dc.year_fraction(val, d, DayCountContext::default()))
        .collect::<tenorquant_core::Result<Vec<_>>>()?;

    let n_steps = all_dates.len();
    let f_dim = model.factor_dim();
    let total_draws = n_steps * f_dim;
    let use_sobol = config.quasi_random && total_draws <= 64;
    let sobol_opt = if use_sobol {
        Some(SobolGenerator::with_scramble(
            total_draws,
            Some(config.seed),
        )?)
    } else {
        None
    };
    let bridge_opt = if config.brownian_bridge && f_dim == 1 {
        Some(BrownianBridge::new(all_times.clone())?)
    } else {
        None
    };

    let n_obs = config.dates.len();
    let obs_indices: Vec<usize> = config
        .dates
        .iter()
        .map(|d| all_dates.binary_search(d).unwrap_or(0))
        .collect();
    let lb_indices: Vec<Option<usize>> = lookback_dates
        .iter()
        .map(|&lb| {
            if lb <= val {
                None
            } else {
                all_dates.binary_search(&lb).ok()
            }
        })
        .collect();

    let path_indices: Vec<usize> = (0..config.paths).collect();
    let per_path: Vec<(Vec<f64>, Vec<f64>, Vec<f64>)> = parallel::try_map(
        &path_indices,
        |&p_idx| -> Result<(Vec<f64>, Vec<f64>, Vec<f64>)> {
            let base_idx = if config.antithetic { p_idx / 2 } else { p_idx };
            let sign = if config.antithetic && p_idx % 2 == 1 {
                -1.0
            } else {
                1.0
            };
            let mut raw_z = vec![0.0_f64; total_draws];
            if let Some(sob) = &sobol_opt {
                sob.normal_point_at(base_idx as u64, &mut raw_z)?;
            } else {
                let mut rng = Pcg64::for_path(config.seed, base_idx as u64, total_draws);
                for slot in &mut raw_z {
                    *slot = rng.next_standard_normal();
                }
            }
            if sign < 0.0 {
                for slot in &mut raw_z {
                    *slot = -*slot;
                }
            }
            let mut step_shocks = vec![0.0_f64; total_draws];
            if let Some(br) = &bridge_opt {
                let mut dw = vec![0.0_f64; n_steps];
                br.build_increments(&raw_z, &mut dw)?;
                let mut prev_t = 0.0_f64;
                for k in 0..n_steps {
                    let dt = all_times[k] - prev_t;
                    step_shocks[k] = dw[k] / dt.sqrt();
                    prev_t = all_times[k];
                }
            } else {
                step_shocks.copy_from_slice(&raw_z);
            }

            let mut st = model.initial_state();
            let mut next = st.clone();
            let mut t_prev = 0.0_f64;
            let mut all_mtms = vec![0.0_f64; n_steps];
            let mut all_nums = vec![1.0_f64; n_steps];
            let mut path_fixings = base_fixings.clone();

            for k in 0..n_steps {
                let t_k = all_times[k];
                let d_k = all_dates[k];
                model
                    .evolve_step(
                        t_prev,
                        t_k - t_prev,
                        &st,
                        &step_shocks[k * f_dim..(k + 1) * f_dim],
                        &mut next,
                    )
                    .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
                st.clone_from_slice(&next);
                t_prev = t_k;

                let mkt_pre = build_state_market(path_fixings.clone(), d_k, t_k, &st, bindings)
                    .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
                let mut updated = false;
                for (curve_id, fix_d, end_d, tau) in &config.reset_schedules {
                    if *fix_d == d_k
                        && let Ok(idx) = IndexId::new(curve_id.as_str())
                        && path_fixings.get(&idx, d_k).is_none()
                    {
                        let c = mkt_pre
                            .curve(curve_id)
                            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
                        let df_end = c
                            .value(*end_d)
                            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
                        let rate = (1.0 / df_end - 1.0) / *tau;
                        let pub_ts = Timestamp::new(format!("{d_k}T17:00:00Z"))
                            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
                        path_fixings = path_fixings
                            .with_fixing(
                                idx,
                                d_k,
                                Fixing {
                                    value: rate,
                                    published: pub_ts,
                                    revised: false,
                                    sequence: None,
                                },
                            )
                            .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
                        updated = true;
                    }
                }
                let mkt_k = if updated {
                    build_state_market(path_fixings.clone(), d_k, t_k, &st, bindings)
                        .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?
                } else {
                    mkt_pre
                };
                let ctx_k = MarketContext::new(d_k, Arc::clone(&base_context.reference_data));
                all_mtms[k] =
                    value_netting_set(positions, &mkt_k, &ctx_k, config.reporting_currency)
                        .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
                all_nums[k] = model
                    .numeraire(t_k, &st)
                    .map_err(|e| tenorquant_core::Error::InvalidInput(e.to_string()))?;
            }

            let mut obs_mtm = Vec::with_capacity(n_obs);
            let mut obs_coll = Vec::with_capacity(n_obs);
            let mut obs_num = Vec::with_capacity(n_obs);
            let mut prev_vm = 0.0_f64;
            if let Some(csa) = &config.csa {
                // Initial VM held at t = 0
                prev_vm = csa.collateral_balance(initial_mtm, 0.0) - csa.independent_amount;
            }

            for j in 0..n_obs {
                let idx = obs_indices[j];
                let v_tk = all_mtms[idx];
                let num_tk = all_nums[idx];
                let coll_tk = match &config.csa {
                    None => 0.0,
                    Some(csa) => {
                        let lagged_v = match lb_indices[j] {
                            None => initial_mtm,
                            Some(lb_i) => all_mtms[lb_i],
                        };
                        let total_c = csa.collateral_balance(lagged_v, prev_vm);
                        prev_vm = total_c - csa.independent_amount;
                        total_c
                    }
                };
                obs_mtm.push(v_tk);
                obs_coll.push(coll_tk);
                obs_num.push(num_tk);
            }

            Ok((obs_mtm, obs_coll, obs_num))
        },
    )?;

    let mut mtm_cube = Vec::with_capacity(config.paths);
    let mut collateral_cube = Vec::with_capacity(config.paths);
    let mut numeraire_cube = Vec::with_capacity(config.paths);
    for (m, c, n) in per_path {
        mtm_cube.push(m);
        collateral_cube.push(c);
        numeraire_cube.push(n);
    }

    let inv_m = 1.0 / (config.paths as f64);
    let mut discounted_epe = vec![0.0_f64; n_obs];
    let mut discounted_ene = vec![0.0_f64; n_obs];
    let mut ee = vec![0.0_f64; n_obs];
    let mut ene = vec![0.0_f64; n_obs];
    let mut pfe_95 = vec![0.0_f64; n_obs];
    let mut pfe_99 = vec![0.0_f64; n_obs];

    for j in 0..n_obs {
        let df_0_tk = model.discount_factor_0(obs_times[j])?;
        let mut sum_depe = 0.0_f64;
        let mut sum_dene = 0.0_f64;
        let mut pos_exposures = Vec::with_capacity(config.paths);

        for p in 0..config.paths {
            let net_exp = mtm_cube[p][j] - collateral_cube[p][j];
            let pos = net_exp.max(0.0);
            let neg = (-net_exp).max(0.0);
            let num = numeraire_cube[p][j].max(1e-16);
            sum_depe += pos / num;
            sum_dene += neg / num;
            pos_exposures.push(pos);
        }
        pos_exposures.sort_by(f64::total_cmp);
        let idx_95 = (((config.paths as f64) * 0.95).ceil() as usize)
            .saturating_sub(1)
            .min(config.paths - 1);
        let idx_99 = (((config.paths as f64) * 0.99).ceil() as usize)
            .saturating_sub(1)
            .min(config.paths - 1);

        discounted_epe[j] = sum_depe * inv_m;
        discounted_ene[j] = sum_dene * inv_m;
        ee[j] = if df_0_tk > 0.0 {
            discounted_epe[j] / df_0_tk
        } else {
            0.0
        };
        ene[j] = if df_0_tk > 0.0 {
            discounted_ene[j] / df_0_tk
        } else {
            0.0
        };
        pfe_95[j] = pos_exposures[idx_95];
        pfe_99[j] = pos_exposures[idx_99];
    }

    let initial_collateral = config
        .csa
        .as_ref()
        .map_or(0.0, |c| c.collateral_balance(initial_mtm, 0.0));
    let init_pos_exp = (initial_mtm - initial_collateral).max(0.0);

    // Running EEE & 1Y time-averaged EEPE (BCBS 279 / Basel III definition)
    let mut eee = Vec::with_capacity(n_obs);
    let mut running_max = init_pos_exp;
    for &e_val in &ee {
        running_max = running_max.max(e_val);
        eee.push(running_max);
    }

    let horizon_1y = obs_times.last().copied().unwrap_or(1.0).min(1.0);
    let mut eepe_num = 0.0_f64;
    let mut t_prev = 0.0_f64;
    let mut eee_prev = init_pos_exp;
    for j in 0..n_obs {
        if t_prev >= horizon_1y {
            break;
        }
        let t_cur = obs_times[j].min(horizon_1y);
        eepe_num += 0.5 * (eee_prev + eee[j]) * (t_cur - t_prev);
        t_prev = t_cur;
        eee_prev = eee[j];
    }
    let eepe = if horizon_1y > 0.0 {
        eepe_num / horizon_1y
    } else {
        init_pos_exp
    };

    Ok(ExposureCube {
        valuation_date: val,
        reporting_currency: config.reporting_currency,
        dates: config.dates.clone(),
        times: obs_times,
        initial_mtm,
        initial_collateral,
        mtm_cube,
        collateral_cube,
        numeraire_cube,
        discounted_epe,
        discounted_ene,
        ee,
        ene,
        eee,
        eepe,
        pfe_95,
        pfe_99,
    })
}
