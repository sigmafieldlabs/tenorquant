//! American single-stock options with discrete dividends, Carr–Madan / DDKZ SSVI model-free
//! variance swaps, and convexity-adjusted volatility swaps (`EQ04`).

use tenorquant_core::{Date, DayCount, DayCountContext, Real};
use tenorquant_data::{ConventionId, IndexId};
use tenorquant_market::{
    Error, Market, MarketContext, MarketObjectId, OptionType, Result, black_price,
};
use tenorquant_pricing::{
    DiscreteDividendJump, DiscreteDividendOptionInput, Priceable, PricingResult, SaCcrAssetClass,
    SaCcrDecomposable, SaCcrTradeAttributes, price_discrete_dividend_pde1d,
    price_discrete_dividend_tree,
};

use crate::{
    BorrowStoreKind, DividendStoreKind, EQUITY_BORROW_ID, EQUITY_DIVIDENDS_ID, EquitySsviSlice,
    equity_forward_price, equity_spot, equity_underlying_currency_and_calendar, equity_vol_surface,
};

/// American single-stock (or index) option supporting discrete cash & proportional dividends across
/// cross-checked 1D PDE and Vellekoop–Nieuwenhuis recombining tree engines (`EQ04`).
#[derive(Debug, Clone)]
pub struct AmericanStockOption {
    /// Registered single-stock or equity-index identifier.
    pub underlying: IndexId,
    /// Call or Put.
    pub option_type: OptionType,
    /// Strike price per share (`> 0`).
    pub strike: f64,
    /// Option expiry date (`> valuation`).
    pub expiry: Date,
    /// Contract share multiplier (`100.0` standard US/HKEX stock option).
    pub multiplier: f64,
    /// Number of contracts (`> 0`).
    pub contracts: f64,
    /// `true` for long option, `false` for short option.
    pub long: bool,
    /// Optional listed-option surface contract ID (`None` requires `flat_volatility`).
    pub surface_contract_id: Option<ConventionId>,
    /// Optional flat annualised volatility override (`> 0`).
    pub flat_volatility: Option<f64>,
}

impl AmericanStockOption {
    fn build_engine_input<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<DiscreteDividendOptionInput<T>> {
        if !self.strike.is_finite()
            || self.strike <= 0.0
            || !self.multiplier.is_finite()
            || self.multiplier <= 0.0
            || !self.contracts.is_finite()
            || self.contracts <= 0.0
            || self.expiry <= context.valuation
        {
            return Err(Error::InvalidSpecification(
                "AmericanStockOption strike, multiplier, contracts, or expiry invalid".into(),
            ));
        }
        let (ccy, _, _) =
            equity_underlying_currency_and_calendar(&context.reference_data, &self.underlying)?;
        let spot = equity_spot(market, &self.underlying)?;
        let t_mat = DayCount::Act365F.year_fraction(
            context.valuation,
            self.expiry,
            DayCountContext::default(),
        )?;
        let disc = market.discount(ccy, ccy)?;
        let df_r = disc.value(self.expiry)?;
        let r_cont = -df_r.ln()? / T::from_f64(t_mat);

        let mut q_plus_b = T::from_f64(0.0);
        let mut jumps = Vec::new();

        if let Ok(div_store) =
            market.get::<DividendStoreKind>(&MarketObjectId::new(EQUITY_DIVIDENDS_ID)?)
            && let Some(sched) = div_store.get(&self.underlying)
        {
            if let Some(q_curve) = &sched.continuous_curve {
                let df_q = q_curve.value(self.expiry)?;
                q_plus_b = q_plus_b - df_q.ln()? / T::from_f64(t_mat);
            }
            for d in &sched.discrete_dividends {
                if d.ex_date > context.valuation && d.ex_date < self.expiry {
                    let t_ex = DayCount::Act365F.year_fraction(
                        context.valuation,
                        d.ex_date,
                        DayCountContext::default(),
                    )?;
                    jumps.push(DiscreteDividendJump {
                        time: t_ex,
                        cash_amount: T::from_f64(d.cash_amount),
                        proportional_yield: d.proportional_yield,
                    });
                }
            }
        }

        if let Ok(borrow_store) =
            market.get::<BorrowStoreKind>(&MarketObjectId::new(EQUITY_BORROW_ID)?)
            && let Some(b_curve) = borrow_store.get(&self.underlying)
        {
            let df_b = b_curve.value(self.expiry)?;
            q_plus_b = q_plus_b - df_b.ln()? / T::from_f64(t_mat);
        }

        let vol = if let Some(v) = self.flat_volatility {
            T::from_f64(v)
        } else if let Some(cid) = &self.surface_contract_id {
            let surf = equity_vol_surface(market, cid)?;
            let fwd = equity_forward_price(market, context, &self.underlying, self.expiry)?;
            surf.volatility(self.expiry, fwd, T::from_f64(self.strike))?
        } else {
            return Err(Error::MissingData(
                "AmericanStockOption requires either flat_volatility or surface_contract_id".into(),
            ));
        };

        Ok(DiscreteDividendOptionInput {
            spot,
            strike: T::from_f64(self.strike),
            maturity: t_mat,
            risk_free_rate: r_cont,
            dividend_plus_borrow_rate: q_plus_b,
            volatility: vol,
            option_type: self.option_type,
            is_american: true,
            dividends: jumps,
        })
    }

    /// Prices the American option via 1D Crank–Nicolson + Rannacher PDE (`space_steps`, `time_steps`).
    ///
    /// # Errors
    ///
    /// Propagates market lookup or PDE solver errors.
    pub fn price_pde<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
        space_steps: usize,
        time_steps: usize,
    ) -> Result<T> {
        let inp = self.build_engine_input(market, context)?;
        let unit = price_discrete_dividend_pde1d(&inp, space_steps, time_steps)?;
        let sign = if self.long { 1.0 } else { -1.0 };
        Ok(unit * T::from_f64(sign * self.multiplier * self.contracts))
    }

    /// Prices the American option via Vellekoop–Nieuwenhuis recombining trinomial tree (`steps`).
    ///
    /// # Errors
    ///
    /// Propagates market lookup or lattice errors.
    pub fn price_tree<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
        steps: usize,
    ) -> Result<T> {
        let inp = self.build_engine_input(market, context)?;
        let unit = price_discrete_dividend_tree(&inp, steps)?;
        let sign = if self.long { 1.0 } else { -1.0 };
        Ok(unit * T::from_f64(sign * self.multiplier * self.contracts))
    }
}

impl Priceable for AmericanStockOption {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        Ok(PricingResult::new(
            self.price_pde(market, context, 200, 160)?,
        ))
    }
}

impl SaCcrDecomposable for AmericanStockOption {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let (_, _, is_stock) =
            equity_underlying_currency_and_calendar(&context.reference_data, &self.underlying)?;
        let inp = self.build_engine_input(market, context)?;
        let mtm = self.price_pde(market, context, 160, 120)?;
        let t_mat = inp.maturity.max(10.0 / 250.0);
        let std = (inp.volatility * t_mat.sqrt()).max(1e-8);
        let fwd = inp.spot * ((inp.risk_free_rate - inp.dividend_plus_borrow_rate) * t_mat).exp();
        let d1 = ((fwd / self.strike).ln() + 0.5 * std * std) / std;
        let bs_delta = match self.option_type {
            OptionType::Call => d1.normal_cdf(),
            OptionType::Put => d1.normal_cdf() - 1.0,
        };
        let sign = if self.long { 1.0 } else { -1.0 };
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_owned(),
            asset_class: if is_stock {
                SaCcrAssetClass::EquitySingleName
            } else {
                SaCcrAssetClass::EquityIndex
            },
            hedging_set: "EQUITY".into(),
            entity_or_subtype: self.underlying.to_string(),
            credit_quality: None,
            notional: self.contracts * self.multiplier * inp.spot,
            supervisory_delta: sign * bs_delta,
            start_years: 0.0,
            end_years: t_mat,
            maturity_years: t_mat,
            current_mtm: mtm,
        })
    }
}

// ---------------------------------------------------------------------------
// Carr–Madan / DDKZ Model-Free Variance Swap & Volatility Swap (`EQ04`)
// ---------------------------------------------------------------------------

/// Integrates the Carr–Madan / Demeterfi–Derman–Kamal–Zou (1999) static-replication fair variance
/// strike $K_{\mathrm{var}}^2 = \frac{2}{T}\int_0^\infty \frac{Q_{\mathrm{OTM}}(K)}{D(T) K^2}\,\mathrm{d}K$
/// across an [`EquitySsviSlice`] in log-moneyness $k = \ln(K / F_0) \in [-2.75, +2.75]$ (`EQ04`).
///
/// Generic in `T: Real` so sensitivities to `forward`, `theta`, `rho`, and `phi` propagate cleanly!
///
/// # Errors
///
/// Returns an error if `maturity <= 0`, `grid_steps < 32`, or SSVI evaluation fails.
pub fn fair_variance_strike_from_ssvi<T: Real>(
    forward: T,
    discount_factor: T,
    maturity: f64,
    slice: &EquitySsviSlice<T>,
    grid_steps: usize,
) -> Result<T> {
    if !maturity.is_finite()
        || maturity <= 0.0
        || grid_steps < 32
        || forward.value() <= 0.0
        || discount_factor.value() <= 0.0
    {
        return Err(Error::InvalidSpecification(
            "fair_variance_strike_from_ssvi requires maturity > 0, grid_steps >= 32, and positive forward/df"
                .into(),
        ));
    }
    // Split at k = 0 (`Put` on [-4, 0], `Call` on [0, 4]) where Q_OTM(k) is C^infinity smooth on
    // each half, applying composite Simpson's rule for fourth-order O(dk^4) accuracy without ATM kink error!
    let panels_per_side = ((grid_steps / 2).max(32) / 2) * 2;
    let t_real = T::from_f64(maturity);

    let eval_point = |k_log: f64, opt_type: OptionType| -> Result<T> {
        let strike = forward.clone() * T::from_f64(k_log.exp());
        let w = slice.total_variance(T::from_f64(k_log))?;
        let iv = (w / t_real.clone()).sqrt()?;
        let otm_pv = black_price(
            forward.clone(),
            strike.clone(),
            discount_factor.clone(),
            iv,
            t_real.clone(),
            opt_type,
        )?;
        Ok((otm_pv / discount_factor.clone()) / strike)
    };

    let mut integral = T::from_f64(0.0);
    for (a, b, opt_type) in [
        (-4.0_f64, 0.0_f64, OptionType::Put),
        (0.0_f64, 4.0_f64, OptionType::Call),
    ] {
        let h = (b - a) / (panels_per_side as f64);
        let mut acc = eval_point(a, opt_type)? + eval_point(b, opt_type)?;
        for j in 1..panels_per_side {
            let wt = if j % 2 == 1 { 4.0 } else { 2.0 };
            acc = acc + T::from_f64(wt) * eval_point(a + (j as f64) * h, opt_type)?;
        }
        integral = integral + acc * T::from_f64(h / 3.0);
    }
    Ok(integral * T::from_f64(2.0 / maturity))
}

/// Converts vega notional $N_{\mathrm{vega}}$ (P&L per `1.0` = `100 vol-point` or `0.01` = `1 vol-point`;
/// here $N_{\mathrm{var}} = \frac{N_{\mathrm{vega}}}{2 K_{\mathrm{vol}}}$ in matching decimal units) (`EQ04`).
///
/// Specifically, if `vega_notional_per_vol_point` is the currency P&L for a `+1%` (`+0.01`) move
/// in volatility at `strike_vol` (e.g. `0.20` = 20%), then `variance_notional = vega_notional_per_vol_point / (0.02 * strike_vol)`
/// so that `variance_notional * ((K_vol + 0.01)^2 - K_vol^2) ≈ vega_notional_per_vol_point`!
///
/// # Errors
///
/// Returns an error if `strike_vol <= 0`.
pub fn vega_to_variance_notional(vega_notional_per_vol_point: f64, strike_vol: f64) -> Result<f64> {
    if !vega_notional_per_vol_point.is_finite()
        || vega_notional_per_vol_point <= 0.0
        || !strike_vol.is_finite()
        || strike_vol <= 0.0
    {
        return Err(Error::InvalidSpecification(
            "vega_to_variance_notional requires positive vega_notional and strike_vol".into(),
        ));
    }
    Ok(vega_notional_per_vol_point / (0.02 * strike_vol))
}

/// OTC Equity Index or Single-Stock Variance Swap (`EQ04`).
///
/// Payoff at `payment_date`: `sign * variance_notional * (sigma_realised_full^2 - strike_vol^2)`,
/// where seasoned swaps weight accrued realised variance (`elapsed_observations / total_observations`)
/// with Carr–Madan / DDKZ SSVI forward-implied variance over remaining observations.
#[derive(Debug, Clone)]
pub struct VarianceSwap {
    ///Underlying index or stock.
    pub underlying: IndexId,
    /// Listed option contract ID keying `EQUITY.VOL.SURFACES` (e.g. `"CBOE.SPXW.PM.OPT"`).
    pub surface_contract_id: ConventionId,
    /// Variance notional $N_{\mathrm{var}}$ in currency per unit variance (`1.0` variance = `100%^2`).
    pub variance_notional: f64,
    /// Contracted volatility strike $K_{\mathrm{vol}} > 0$ in decimal (`0.22` = 22%).
    pub strike_vol: f64,
    /// Final variance observation date.
    pub expiry: Date,
    /// Cash settlement date (`>= expiry`).
    pub payment_date: Date,
    /// Number of business-day return observations already elapsed (`0` for fresh swap).
    pub elapsed_observations: u32,
    /// Total contractual business-day return observations (`>= 1`, e.g. `252`).
    pub total_observations: u32,
    /// Annualised realised variance $\hat{\sigma}_{\mathrm{past}}^2$ over `elapsed_observations`.
    pub realised_variance_to_date: f64,
    /// `true` = long variance (`pay fixed, receive realised`); `false` = short variance.
    pub long_variance: bool,
}

impl VarianceSwap {
    /// Computes fair forward variance $K_{\mathrm{var, fwd}}^2$ over `(valuation, expiry]` from `surface_id`.
    ///
    /// # Errors
    ///
    /// Propagates surface lookup or quadrature errors.
    pub fn fair_remaining_variance<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        let (ccy, _, _) =
            equity_underlying_currency_and_calendar(&context.reference_data, &self.underlying)?;
        let surf = equity_vol_surface(market, &self.surface_contract_id)?;
        let fwd = equity_forward_price(market, context, &self.underlying, self.expiry)?;
        let df = market.discount(ccy, ccy)?.value(self.expiry)?;
        let t_mat = DayCount::Act365F.year_fraction(
            context.valuation,
            self.expiry,
            DayCountContext::default(),
        )?;

        // Interpolate or select matching SSVI slice at `self.expiry`
        let slices = surf.slices();
        let target_slice = if let Some(exact) = slices.iter().find(|s| s.expiry == self.expiry) {
            exact.clone()
        } else {
            // Construct interpolated effective SSVI slice at `t_mat`
            let first = slices
                .first()
                .ok_or_else(|| Error::InvalidSpecification("empty SSVI surface".into()))?;
            let last = slices
                .last()
                .ok_or_else(|| Error::InvalidSpecification("empty SSVI surface".into()))?;
            if t_mat <= first.time {
                EquitySsviSlice {
                    expiry: self.expiry,
                    time: t_mat,
                    forward: fwd.clone(),
                    theta: first.theta.clone() * T::from_f64(t_mat / first.time),
                    rho: first.rho.clone(),
                    phi: first.phi.clone(),
                }
            } else if t_mat >= last.time {
                EquitySsviSlice {
                    expiry: self.expiry,
                    time: t_mat,
                    forward: fwd.clone(),
                    theta: last.theta.clone() * T::from_f64(t_mat / last.time),
                    rho: last.rho.clone(),
                    phi: last.phi.clone(),
                }
            } else {
                let hi = slices.partition_point(|s| s.time <= t_mat);
                let s0 = &slices[hi - 1];
                let s1 = &slices[hi];
                let w = (t_mat - s0.time) / (s1.time - s0.time);
                EquitySsviSlice {
                    expiry: self.expiry,
                    time: t_mat,
                    forward: fwd.clone(),
                    theta: s0.theta.clone() * T::from_f64(1.0 - w)
                        + s1.theta.clone() * T::from_f64(w),
                    rho: s0.rho.clone() * T::from_f64(1.0 - w) + s1.rho.clone() * T::from_f64(w),
                    phi: s0.phi.clone() * T::from_f64(1.0 - w) + s1.phi.clone() * T::from_f64(w),
                }
            }
        };
        fair_variance_strike_from_ssvi(fwd, df, t_mat, &target_slice, 256)
    }

    /// Evaluates seasoned or fresh Variance Swap PV.
    ///
    /// # Errors
    ///
    /// Propagates validation or `fair_remaining_variance` errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        if !self.variance_notional.is_finite()
            || self.variance_notional <= 0.0
            || !self.strike_vol.is_finite()
            || self.strike_vol <= 0.0
            || self.total_observations == 0
            || self.elapsed_observations > self.total_observations
            || self.payment_date < self.expiry
            || !self.realised_variance_to_date.is_finite()
            || self.realised_variance_to_date < 0.0
        {
            return Err(Error::InvalidSpecification(
                "invalid VarianceSwap parameters or observation counts".into(),
            ));
        }
        let (ccy, _, _) =
            equity_underlying_currency_and_calendar(&context.reference_data, &self.underlying)?;
        let df_pay = market.discount(ccy, ccy)?.value(self.payment_date)?;
        let w_past = f64::from(self.elapsed_observations) / f64::from(self.total_observations);
        let expected_total_var = if self.elapsed_observations == self.total_observations
            || self.expiry <= context.valuation
        {
            T::from_f64(self.realised_variance_to_date)
        } else {
            let rem_var = self.fair_remaining_variance(market, context)?;
            T::from_f64(w_past * self.realised_variance_to_date)
                + T::from_f64(1.0 - w_past) * rem_var
        };
        let sign = if self.long_variance { 1.0 } else { -1.0 };
        let k_var = self.strike_vol * self.strike_vol;
        Ok(PricingResult::new(
            T::from_f64(sign * self.variance_notional)
                * (expected_total_var - T::from_f64(k_var))
                * df_pay,
        ))
    }
}

impl Priceable for VarianceSwap {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        VarianceSwap::price(self, market, context)
    }
}

impl SaCcrDecomposable for VarianceSwap {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let (_, _, is_stock) =
            equity_underlying_currency_and_calendar(&context.reference_data, &self.underlying)?;
        let mtm = *self.price(market, context)?.pv();
        let t_mat = DayCount::Act365F
            .year_fraction(context.valuation, self.expiry, DayCountContext::default())?
            .max(10.0 / 250.0);
        let vega_equiv_notional = 2.0 * self.strike_vol * self.variance_notional;
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_owned(),
            asset_class: if is_stock {
                SaCcrAssetClass::EquitySingleName
            } else {
                SaCcrAssetClass::EquityIndex
            },
            hedging_set: "EQUITY".into(),
            entity_or_subtype: self.underlying.to_string(),
            credit_quality: None,
            notional: vega_equiv_notional,
            supervisory_delta: if self.long_variance { 1.0 } else { -1.0 },
            start_years: 0.0,
            end_years: t_mat,
            maturity_years: t_mat,
            current_mtm: mtm,
        })
    }
}

/// Convexity-adjusted Equity Volatility Swap (`EQ04`, Broadie & Jain 2008):
///
/// $$K_{\mathrm{vol}} \approx \sqrt{K_{\mathrm{var}}^2} - \frac{\mathrm{Var}(\sigma_{\mathrm{real}}^2)}{8 \left(K_{\mathrm{var}}^2\right)^{3/2}}$$
#[derive(Debug, Clone)]
pub struct VolatilitySwap {
    /// Underlying variance swap specification (interpreting `variance_notional` as vega notional per `1.0` decimal vol).
    pub underlying_var_swap: VarianceSwap,
    /// Vol-of-variance parameter $\nu_{\mathrm{var}} \ge 0$ (`Var(V) = nu_var^2 * K_var^4 * T`).
    pub vol_of_vol: f64,
}

impl VolatilitySwap {
    /// Computes the convexity-adjusted fair volatility strike $K_{\mathrm{vol}}^* \le \sqrt{K_{\mathrm{var}}^2}$.
    ///
    /// # Errors
    ///
    /// Propagates variance-swap errors.
    pub fn fair_volatility_strike<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        if !self.vol_of_vol.is_finite() || self.vol_of_vol < 0.0 {
            return Err(Error::InvalidSpecification(
                "VolatilitySwap vol_of_vol must be non-negative".into(),
            ));
        }
        let k_var = self
            .underlying_var_swap
            .fair_remaining_variance(market, context)?;
        let root_var = k_var.clone().sqrt()?;
        let t_mat = DayCount::Act365F
            .year_fraction(
                context.valuation,
                self.underlying_var_swap.expiry,
                DayCountContext::default(),
            )?
            .max(0.0);
        // Var(V_T) ≈ (2 * vol_of_vol)^2 * K_var^2 * root_var^2 ... specifically under lognormal vol
        // d sigma = xi * sigma dW => Var(int sigma^2 dt / T) ≈ (4/3) xi^2 T * K_var^2 =>
        // convexity adjustment ΔK_vol ≈ -(1/6) * xi^2 * T * sqrt(K_var)
        let conv_adj =
            root_var.clone() * T::from_f64((1.0 / 6.0) * self.vol_of_vol * self.vol_of_vol * t_mat);
        Ok((root_var - conv_adj).max(T::from_f64(1e-6)))
    }

    /// Evaluates present value of the [`VolatilitySwap`].
    ///
    /// # Errors
    ///
    /// Propagates `fair_volatility_strike` or discount errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        let (ccy, _, _) = equity_underlying_currency_and_calendar(
            &context.reference_data,
            &self.underlying_var_swap.underlying,
        )?;
        let df_pay = market
            .discount(ccy, ccy)?
            .value(self.underlying_var_swap.payment_date)?;
        let k_vol_fair = self.fair_volatility_strike(market, context)?;
        let sign = if self.underlying_var_swap.long_variance {
            1.0
        } else {
            -1.0
        };
        Ok(PricingResult::new(
            T::from_f64(sign * self.underlying_var_swap.variance_notional)
                * (k_vol_fair - T::from_f64(self.underlying_var_swap.strike_vol))
                * df_pay,
        ))
    }
}

impl Priceable for VolatilitySwap {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        VolatilitySwap::price(self, market, context)
    }
}
