//! Commodity structured notes, accumulators, corporate producer/consumer collars (`ZeroCostCollar`,
//! `ThreeWayProducerHedge`), and explicit volumetric swing-option scope boundaries (`CM06`).

use serde::{Deserialize, Serialize};
use tenorquant_core::{Pcg64, Quantity, Real, brent, inverse_normal_cdf};
use tenorquant_market::{Error, OptionType, Result, black_price};
use tenorquant_pricing::{SmoothingConfig, smooth_heaviside};

/// Principal-protected or leveraged commodity-linked note (`CLN-Commodity`, `CM06`).
#[derive(Debug, Clone)]
pub struct CommodityLinkedNote {
    /// Face notional in note currency (`> 0`).
    pub notional: f64,
    /// Principal redemption floor at maturity (`1.0` for `100%` principal protection).
    pub redemption_floor_pct: f64,
    /// Upside participation multiplier (`>= 0`).
    pub participation: f64,
    /// Initial reference futures level $F_{\mathrm{ref}} > 0$.
    pub reference_price: f64,
    /// Call strike percentage of `reference_price` (`1.0` for ATM participation).
    pub call_strike_pct: f64,
    /// Optional cap strike percentage (`Some(1.30)` for a capped bull-spread note).
    pub cap_strike_pct: Option<f64>,
    /// Maturity in years (`> 0`).
    pub maturity: f64,
}

impl CommodityLinkedNote {
    /// Prices the commodity-linked note as zero-coupon redemption floor plus geared call / bull-spread.
    ///
    /// # Errors
    ///
    /// Propagates parameter or Black-76 errors.
    pub fn price<T: Real>(&self, futures_price: T, volatility: T, discount_factor: T) -> Result<T> {
        if self.notional <= 0.0
            || self.redemption_floor_pct < 0.0
            || self.participation < 0.0
            || self.reference_price <= 0.0
            || self.call_strike_pct <= 0.0
            || self.maturity <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "CommodityLinkedNote invalid parameters".into(),
            ));
        }
        let bond_leg =
            discount_factor.clone() * T::from_f64(self.notional * self.redemption_floor_pct);
        let k1 = T::from_f64(self.reference_price * self.call_strike_pct);
        let call1 = black_price(
            futures_price.clone(),
            k1,
            discount_factor.clone(),
            volatility.clone(),
            T::from_f64(self.maturity),
            OptionType::Call,
        )?;
        let opt_unit = if let Some(cap_pct) = self.cap_strike_pct {
            if cap_pct <= self.call_strike_pct {
                return Err(Error::InvalidSpecification(
                    "CommodityLinkedNote cap_strike_pct must exceed call_strike_pct".into(),
                ));
            }
            let k2 = T::from_f64(self.reference_price * cap_pct);
            let call2 = black_price(
                futures_price,
                k2,
                discount_factor,
                volatility,
                T::from_f64(self.maturity),
                OptionType::Call,
            )?;
            call1 - call2
        } else {
            call1
        };
        let scale = self.notional * self.participation / self.reference_price;
        Ok(bond_leg + opt_unit * T::from_f64(scale))
    }
}

/// Consumer (`Buy` below strike, `2x` geared below strike, knock-out above `knock_out_barrier`) or
/// producer (`Sell` above strike, `2x` geared above strike, knock-out below `knock_out_barrier`)
/// commodity accumulator (`CM06`).
#[derive(Debug, Clone)]
pub struct CommodityAccumulator {
    /// `true` for consumer accumulator (accumulates long `(F_t - K)` with `gearing_ratio` when `F_t < K`,
    /// knocks out if `F_t >= knock_out_barrier`); `false` for producer decumulator.
    pub is_consumer_buy: bool,
    /// Accumulation strike $K > 0$.
    pub strike: f64,
    /// Knock-out barrier $B > 0$ (`B > K` for consumer, `B < K` for producer).
    pub knock_out_barrier: f64,
    /// Base quantity per fixing date (`> 0`).
    pub base_quantity_per_period: f64,
    /// Gearing multiplier (`>= 1.0`, typically `2.0`) when spot/futures moves against the client.
    pub gearing_ratio: f64,
    /// Strictly increasing fixing year fractions $0 < t_1 < \dots < t_n$.
    pub fixing_times: Vec<f64>,
    /// Optional barrier/gearing smoothing configuration for smooth AD sensitivities.
    pub smoothing: Option<SmoothingConfig>,
}

impl CommodityAccumulator {
    /// Deterministic Monte Carlo valuation with optional fuzzy barrier/gearing smoothing (`T: Real`).
    ///
    /// # Errors
    ///
    /// Propagates validation or RNG errors.
    pub fn price_mc<T: Real>(
        &self,
        initial_forward: T,
        volatility: T,
        risk_free_rate: T,
        paths: usize,
        seed: u64,
    ) -> Result<T> {
        let n = self.fixing_times.len();
        if n == 0
            || self.strike <= 0.0
            || self.base_quantity_per_period <= 0.0
            || self.gearing_ratio < 1.0
            || paths < 8
            || initial_forward.value() <= 0.0
            || volatility.value() <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "CommodityAccumulator invalid specification".into(),
            ));
        }
        if (self.is_consumer_buy && self.knock_out_barrier <= self.strike)
            || (!self.is_consumer_buy && self.knock_out_barrier >= self.strike)
        {
            return Err(Error::InvalidSpecification(
                "CommodityAccumulator knock_out_barrier sits on wrong side of strike".into(),
            ));
        }
        let mut total = T::from_f64(0.0);
        for p in 0..paths {
            let mut rng = Pcg64::for_path(seed, p as u64, n);
            let mut f_cur = initial_forward.clone();
            let mut alive = T::from_f64(1.0);
            let mut path_pv = T::from_f64(0.0);
            let mut t_prev = 0.0;
            for &t in &self.fixing_times {
                if t <= t_prev {
                    return Err(Error::InvalidSpecification(
                        "CommodityAccumulator fixing_times must be strictly increasing".into(),
                    ));
                }
                let dt = t - t_prev;
                t_prev = t;
                let z = inverse_normal_cdf(rng.next_open_u01())?;
                f_cur = f_cur
                    * (T::from_f64(-0.5 * dt) * volatility.clone() * volatility.clone()
                        + volatility.clone() * T::from_f64(dt.sqrt() * z))
                    .exp();

                let ko_survive = if self.is_consumer_buy {
                    smooth_heaviside(
                        T::from_f64(self.knock_out_barrier) - f_cur.clone(),
                        false,
                        self.smoothing,
                    )
                } else {
                    smooth_heaviside(
                        f_cur.clone() - T::from_f64(self.knock_out_barrier),
                        false,
                        self.smoothing,
                    )
                };
                alive = alive * ko_survive;

                let geared_ind = if self.is_consumer_buy {
                    smooth_heaviside(
                        T::from_f64(self.strike) - f_cur.clone(),
                        false,
                        self.smoothing,
                    )
                } else {
                    smooth_heaviside(
                        f_cur.clone() - T::from_f64(self.strike),
                        false,
                        self.smoothing,
                    )
                };
                let qty_mult =
                    T::from_f64(1.0) + geared_ind * T::from_f64(self.gearing_ratio - 1.0);
                let unit_pay = if self.is_consumer_buy {
                    f_cur.clone() - T::from_f64(self.strike)
                } else {
                    T::from_f64(self.strike) - f_cur.clone()
                };
                let df = (-risk_free_rate.clone() * T::from_f64(t)).exp();
                path_pv = path_pv
                    + alive.clone()
                        * qty_mult
                        * unit_pay
                        * df
                        * T::from_f64(self.base_quantity_per_period);
            }
            total = total + path_pv;
        }
        Ok(total / T::from_f64(paths as f64))
    }
}

/// Corporate producer (`long put K_put + short call K_call`) or consumer (`long call K_call + short put K_put`)
/// commodity collar (`CM06`).
#[derive(Debug, Clone)]
pub struct ZeroCostCollar {
    /// `true` for producer collar (`long put floor, short call cap`), `false` for consumer collar.
    pub is_producer_hedge: bool,
    /// Put floor strike $K_{\mathrm{put}} > 0$.
    pub put_strike: f64,
    /// Call cap strike $K_{\mathrm{call}} > K_{\mathrm{put}}$.
    pub call_strike: f64,
    /// Expiry in years (`> 0`).
    pub maturity: f64,
    /// Hedged physical quantity (`Quantity`).
    pub quantity: Quantity,
}

impl ZeroCostCollar {
    /// Prices the producer or consumer collar.
    ///
    /// # Errors
    ///
    /// Propagates input or Black-76 errors.
    pub fn price<T: Real>(
        &self,
        futures_price: T,
        vol_put: T,
        vol_call: T,
        discount_factor: T,
    ) -> Result<T> {
        if self.put_strike <= 0.0
            || self.call_strike <= self.put_strike
            || self.maturity <= 0.0
            || self.quantity.amount <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "ZeroCostCollar invalid strikes, maturity, or quantity".into(),
            ));
        }
        let put = black_price(
            futures_price.clone(),
            T::from_f64(self.put_strike),
            discount_factor.clone(),
            vol_put,
            T::from_f64(self.maturity),
            OptionType::Put,
        )?;
        let call = black_price(
            futures_price,
            T::from_f64(self.call_strike),
            discount_factor,
            vol_call,
            T::from_f64(self.maturity),
            OptionType::Call,
        )?;
        let unit = if self.is_producer_hedge {
            put - call
        } else {
            call - put
        };
        Ok(unit * T::from_f64(self.quantity.amount))
    }

    /// Solves for the exact zero-cost `call_strike > put_strike` (given `put_strike < futures_price`)
    /// so net collar premium equals `0.0`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `put_strike >= futures_price` or root-finding fails.
    pub fn solve_zero_cost_call_strike(
        put_strike: f64,
        futures_price: f64,
        vol_put: f64,
        vol_call: f64,
        maturity: f64,
        discount_factor: f64,
    ) -> Result<f64> {
        if put_strike <= 0.0 || put_strike >= futures_price || maturity <= 0.0 {
            return Err(Error::InvalidSpecification(
                "solve_zero_cost_call_strike requires 0 < put_strike < futures_price and maturity > 0"
                    .into(),
            ));
        }
        let target_put = black_price(
            futures_price,
            put_strike,
            discount_factor,
            vol_put,
            maturity,
            OptionType::Put,
        )?;
        let hi = futures_price * (8.0 * vol_call * maturity.sqrt()).exp().max(4.0);
        let root = brent(futures_price, hi, 1e-12, 100, |k_call| {
            let c = black_price(
                futures_price,
                k_call,
                discount_factor,
                vol_call,
                maturity,
                OptionType::Call,
            )?;
            Ok(c - target_put)
        })?;
        Ok(root.root)
    }
}

/// Corporate three-way producer hedge (`long put K_put - short put K_sub_put - short call K_call`,
/// `K_sub_put < K_put < K_call`, `CM06`), common in E&P crude and natural-gas producer hedging.
#[derive(Debug, Clone)]
pub struct ThreeWayProducerHedge {
    /// Sub-floor short put strike $K_{\mathrm{sub}} > 0$.
    pub sub_put_strike: f64,
    /// Primary floor long put strike $K_{\mathrm{put}} > K_{\mathrm{sub}}$.
    pub put_strike: f64,
    /// Ceiling short call strike $K_{\mathrm{call}} > K_{\mathrm{put}}$.
    pub call_strike: f64,
    /// Expiry in years (`> 0`).
    pub maturity: f64,
    /// Hedged physical volume (`Quantity`).
    pub quantity: Quantity,
}

impl ThreeWayProducerHedge {
    /// Prices the three-way producer hedge (`Put(K_put) - Put(K_sub) - Call(K_call)`).
    ///
    /// # Errors
    ///
    /// Propagates strike ordering or Black-76 errors.
    pub fn price<T: Real>(
        &self,
        futures_price: T,
        vol_sub_put: T,
        vol_put: T,
        vol_call: T,
        discount_factor: T,
    ) -> Result<T> {
        if self.sub_put_strike <= 0.0
            || self.put_strike <= self.sub_put_strike
            || self.call_strike <= self.put_strike
            || self.maturity <= 0.0
            || self.quantity.amount <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "ThreeWayProducerHedge requires 0 < sub_put_strike < put_strike < call_strike"
                    .into(),
            ));
        }
        let p_sub = black_price(
            futures_price.clone(),
            T::from_f64(self.sub_put_strike),
            discount_factor.clone(),
            vol_sub_put,
            T::from_f64(self.maturity),
            OptionType::Put,
        )?;
        let p_main = black_price(
            futures_price.clone(),
            T::from_f64(self.put_strike),
            discount_factor.clone(),
            vol_put,
            T::from_f64(self.maturity),
            OptionType::Put,
        )?;
        let c_cap = black_price(
            futures_price,
            T::from_f64(self.call_strike),
            discount_factor,
            vol_call,
            T::from_f64(self.maturity),
            OptionType::Call,
        )?;
        Ok((p_main - p_sub - c_cap) * T::from_f64(self.quantity.amount))
    }
}

/// Explicit documented scope boundary for multi-exercise volumetric swing / take-or-pay gas and
/// power storage contracts (`CM06`).
///
/// Strip-of-dailies linear forwards, APS swaps, and independent daily/monthly option strips are
/// supported directly; path-dependent cumulative volume bounds `[min_cumulative_volume, max_cumulative_volume]`
/// coupled with ratchets/carry-over penalties require a dedicated 2D `(price_state, cumulative_offtake)`
/// stochastic dynamic programming engine and are intentionally rejected with an explicit error
/// rather than silently approximated as a vanilla option strip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SwingContractScopeSpec {
    /// Minimum daily offtake (`DCQ_min`).
    pub min_daily_quantity: f64,
    /// Maximum daily offtake (`DCQ_max`).
    pub max_daily_quantity: f64,
    /// Minimum annual/period cumulative take-or-pay volume (`ACQ_min`).
    pub min_cumulative_quantity: f64,
    /// Maximum annual/period cumulative volume (`ACQ_max`).
    pub max_cumulative_quantity: f64,
    /// Number of daily exercise dates.
    pub exercise_dates_count: usize,
}

impl SwingContractScopeSpec {
    /// Returns `true` when cumulative bounds are non-binding (`ACQ_min <= N * DCQ_min` and
    /// `ACQ_max >= N * DCQ_max`), in which case the contract decouples exactly into `N` independent
    /// daily options; returns an explicit [`Error::InvalidSpecification`] scope error when inter-temporal
    /// cumulative volume coupling is active.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] when cumulative volumetric coupling is active or bounds
    /// are infeasible.
    pub fn check_decoupled_strip_feasibility(&self) -> Result<()> {
        let n = self.exercise_dates_count as f64;
        if self.exercise_dates_count == 0
            || self.max_daily_quantity < self.min_daily_quantity
            || self.max_cumulative_quantity < self.min_cumulative_quantity
            || self.min_cumulative_quantity > n * self.max_daily_quantity
            || self.max_cumulative_quantity < n * self.min_daily_quantity
        {
            return Err(Error::InvalidSpecification(
                "SwingContractScopeSpec daily/cumulative volume bounds are infeasible".into(),
            ));
        }
        let non_binding_min = self.min_cumulative_quantity <= n * self.min_daily_quantity + 1e-12;
        let non_binding_max = self.max_cumulative_quantity + 1e-12 >= n * self.max_daily_quantity;
        if !non_binding_min || !non_binding_max {
            return Err(Error::InvalidSpecification(
                "coupled cumulative-volume swing / take-or-pay contracts are outside v0.1 scope (CM06); use independent daily option strips only when ACQ bounds are non-binding"
                    .into(),
            ));
        }
        Ok(())
    }
}
