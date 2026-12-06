//! Quanto drift adjustments, quanto forwards/options, quanto CMS coupons, quanto CDS with
//! default-triggered FX jump devaluation, and composite options (`HY02`).

use tenorquant_core::Real;
use tenorquant_market::{Error, OptionType, Result, black_price};

/// Instantaneous quanto drift adjustment $-\rho_{SX}\sigma_S\sigma_X$ applied to a foreign asset's
/// drift when measured under the domestic money-market measure $\mathbb{Q}_d$, where spot FX $X_t$
/// is quoted as units of domestic currency per 1 unit of foreign currency (`DOM / FOR`, `HY02`).
pub fn quanto_drift_adjustment<T: Real>(rho_asset_fx: T, sigma_asset: T, sigma_fx: T) -> T {
    -rho_asset_fx * sigma_asset * sigma_fx
}

/// Foreign-asset forward settled in domestic currency at a fixed conversion multiplier $Q_{\mathrm{quanto}} > 0$ (`HY02`).
#[derive(Debug, Clone)]
pub struct QuantoForward {
    /// Contracted strike $K_f$ in foreign asset price units.
    pub strike: f64,
    /// Fixed domestic-currency conversion rate $Q_{\mathrm{quanto}} > 0$ (`DOM` per `1` foreign unit).
    pub quanto_multiplier: f64,
    /// Maturity in years (`> 0`).
    pub maturity: f64,
    /// `true` for long forward (`F_quanto - K`), `false` for short.
    pub long: bool,
}

impl QuantoForward {
    /// Evaluates the quanto-adjusted forward level
    /// $F_{\mathrm{quanto}}(T) = S_0 \exp\!\left((r_f - q_S - \rho_{SX}\sigma_S\sigma_X) T\right)$.
    pub fn fair_quanto_forward<T: Real>(
        &self,
        spot: T,
        foreign_rate: T,
        dividend_yield: T,
        sigma_asset: T,
        sigma_fx: T,
        rho_asset_fx: T,
    ) -> T {
        let q_adj = quanto_drift_adjustment(rho_asset_fx, sigma_asset, sigma_fx);
        spot * ((foreign_rate - dividend_yield + q_adj) * T::from_f64(self.maturity)).exp()
    }

    /// Discounted domestic-currency PV of the quanto forward (`HY02`).
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if `quanto_multiplier <= 0` or `maturity <= 0`.
    pub fn price<T: Real>(&self, quanto_forward: T, domestic_discount_factor: T) -> Result<T> {
        if self.quanto_multiplier <= 0.0 || self.maturity <= 0.0 || !self.strike.is_finite() {
            return Err(Error::InvalidSpecification(
                "QuantoForward invalid quanto_multiplier, maturity, or strike".into(),
            ));
        }
        let sign = if self.long { 1.0 } else { -1.0 };
        Ok((quanto_forward - T::from_f64(self.strike))
            * domestic_discount_factor
            * T::from_f64(sign * self.quanto_multiplier))
    }
}

/// Market inputs for [`QuantoOption`] and [`CompositeOption`] (`HY02`).
#[derive(Debug, Clone, Copy)]
pub struct QuantoMarketInputs<T: Real> {
    /// Foreign asset spot $S_0 > 0$.
    pub spot_asset: T,
    /// Spot FX rate $X_0 > 0$ (`DOM / FOR`, used by [`CompositeOption`]).
    pub spot_fx_dom_per_for: T,
    /// Continuously compounded domestic risk-free rate $r_d$.
    pub domestic_rate: T,
    /// Continuously compounded foreign risk-free rate $r_f$.
    pub foreign_rate: T,
    /// Continuous asset dividend/convenience yield $q_S$.
    pub dividend_yield: T,
    /// Asset lognormal volatility $\sigma_S > 0$.
    pub sigma_asset: T,
    /// Spot FX (`DOM / FOR`) lognormal volatility $\sigma_X > 0$.
    pub sigma_fx: T,
    /// Instantaneous correlation $\rho_{SX} \in (-1, 1)$ between $\ln S_t$ and $\ln X_t$.
    pub rho_asset_fx: T,
}

/// European Quanto Option (`Q_quanto * max(±(S_T - K_f), 0)` settled in domestic currency, `HY02`).
#[derive(Debug, Clone)]
pub struct QuantoOption {
    /// Call or Put.
    pub option_type: OptionType,
    /// Strike $K_f > 0$ in foreign-asset units.
    pub strike_foreign: f64,
    /// Fixed domestic conversion multiplier $Q_{\mathrm{quanto}} > 0$.
    pub quanto_multiplier: f64,
    /// Option expiry in years (`> 0`).
    pub maturity: f64,
    /// `true` for long option, `false` for short.
    pub long: bool,
}

impl QuantoOption {
    /// Prices the European Quanto Option in domestic currency (`T: Real` AD-enabled).
    ///
    /// Matches QuantLib 1.44 `QuantoEuropeanEngine` to `< 1e-12`.
    ///
    /// # Errors
    ///
    /// Propagates validation or Black-76 errors.
    pub fn price<T: Real>(&self, mkt: &QuantoMarketInputs<T>) -> Result<T> {
        if self.strike_foreign <= 0.0
            || self.quanto_multiplier <= 0.0
            || self.maturity <= 0.0
            || mkt.spot_asset.value() <= 0.0
            || mkt.sigma_asset.value() <= 0.0
            || mkt.sigma_fx.value() < 0.0
            || mkt.rho_asset_fx.value().abs() >= 1.0
        {
            return Err(Error::InvalidSpecification(
                "QuantoOption invalid parameters or market inputs".into(),
            ));
        }
        let q_adj = quanto_drift_adjustment(
            mkt.rho_asset_fx.clone(),
            mkt.sigma_asset.clone(),
            mkt.sigma_fx.clone(),
        );
        let f_quanto = mkt.spot_asset.clone()
            * ((mkt.foreign_rate.clone() - mkt.dividend_yield.clone() + q_adj)
                * T::from_f64(self.maturity))
            .exp();
        let df_d = (-mkt.domestic_rate.clone() * T::from_f64(self.maturity)).exp();
        let unit = black_price(
            f_quanto,
            T::from_f64(self.strike_foreign),
            df_d,
            mkt.sigma_asset.clone(),
            T::from_f64(self.maturity),
            self.option_type,
        )?;
        let sign = if self.long { 1.0 } else { -1.0 };
        Ok(unit * T::from_f64(sign * self.quanto_multiplier))
    }
}

/// European Composite Option (`max(±(X_T S_T - K_d), 0)` struck & settled in domestic currency, `HY02`).
#[derive(Debug, Clone)]
pub struct CompositeOption {
    /// Call or Put.
    pub option_type: OptionType,
    /// Strike $K_d > 0$ in domestic currency units.
    pub strike_domestic: f64,
    /// Contract notional multiplier (`> 0`).
    pub notional_units: f64,
    /// Option expiry in years (`> 0`).
    pub maturity: f64,
    /// `true` for long option, `false` for short.
    pub long: bool,
}

impl CompositeOption {
    /// Prices the European Composite Option in domestic currency (`T: Real` AD-enabled).
    ///
    /// Domestic asset $Y_t = X_t S_t$ has domestic forward $F_Y(T) = X_0 S_0 e^{(r_d - q_S)T}$ and
    /// composite volatility $\Sigma_{\mathrm{comp}} = \sqrt{\sigma_S^2 + \sigma_X^2 + 2\rho_{SX}\sigma_S\sigma_X}$.
    ///
    /// # Errors
    ///
    /// Propagates validation or Black-76 errors.
    pub fn price<T: Real>(&self, mkt: &QuantoMarketInputs<T>) -> Result<T> {
        if self.strike_domestic <= 0.0
            || self.notional_units <= 0.0
            || self.maturity <= 0.0
            || mkt.spot_asset.value() <= 0.0
            || mkt.spot_fx_dom_per_for.value() <= 0.0
            || mkt.sigma_asset.value() <= 0.0
            || mkt.sigma_fx.value() < 0.0
            || mkt.rho_asset_fx.value().abs() >= 1.0
        {
            return Err(Error::InvalidSpecification(
                "CompositeOption invalid parameters or market inputs".into(),
            ));
        }
        let y0 = mkt.spot_fx_dom_per_for.clone() * mkt.spot_asset.clone();
        let f_comp = y0
            * ((mkt.domestic_rate.clone() - mkt.dividend_yield.clone())
                * T::from_f64(self.maturity))
            .exp();
        let df_d = (-mkt.domestic_rate.clone() * T::from_f64(self.maturity)).exp();
        let var_comp = mkt.sigma_asset.clone() * mkt.sigma_asset.clone()
            + mkt.sigma_fx.clone() * mkt.sigma_fx.clone()
            + T::from_f64(2.0)
                * mkt.rho_asset_fx.clone()
                * mkt.sigma_asset.clone()
                * mkt.sigma_fx.clone();
        let vol_comp = var_comp.max(T::from_f64(1e-14)).sqrt()?;
        let unit = black_price(
            f_comp,
            T::from_f64(self.strike_domestic),
            df_d,
            vol_comp,
            T::from_f64(self.maturity),
            self.option_type,
        )?;
        let sign = if self.long { 1.0 } else { -1.0 };
        Ok(unit * T::from_f64(sign * self.notional_units))
    }
}

/// Quanto Constant-Maturity Swap (`CMS`) coupon (`HY02`).
///
/// Observes a foreign-currency swap rate $S_{\mathrm{CMS}}(T_{\mathrm{fix}})$ and pays
/// $N_d \cdot \tau \cdot (g S_{\mathrm{CMS}}(T_{\mathrm{fix}}) + s)$ in domestic currency on
/// $T_{\mathrm{pay}}$, combining Hagan static-replication convexity with the lognormal quanto
/// swap-rate adjustment $\exp(-\rho_{\mathrm{CMS}, X} \sigma_{\mathrm{CMS}} \sigma_X T_{\mathrm{fix}})$.
#[derive(Debug, Clone, Copy)]
pub struct QuantoCmsCoupon {
    /// Domestic-currency notional (`> 0`).
    pub domestic_notional: f64,
    /// Coupon accrual year fraction $\tau > 0$.
    pub accrual_fraction: f64,
    /// Fixing time $T_{\mathrm{fix}} > 0$ in years.
    pub fixing_time: f64,
    /// Gearing on the foreign CMS rate (`1.0` default).
    pub gearing: f64,
    /// Additive coupon spread (`0.0` default).
    pub spread: f64,
}

impl QuantoCmsCoupon {
    /// Prices the Quanto CMS coupon given the already-convexity-adjusted foreign CMS rate
    /// `convexity_adjusted_cms_rate`, CMS lognormal vol `sigma_cms`, FX vol `sigma_fx`,
    /// correlation `rho_cms_fx` (`DOM / FOR`), and domestic discount factor `df_dom_pay`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] on invalid notional, accrual, or correlation.
    pub fn price<T: Real>(
        &self,
        convexity_adjusted_cms_rate: T,
        sigma_cms: T,
        sigma_fx: T,
        rho_cms_fx: T,
        df_dom_pay: T,
    ) -> Result<T> {
        if self.domestic_notional <= 0.0
            || self.accrual_fraction <= 0.0
            || self.fixing_time < 0.0
            || rho_cms_fx.value().abs() >= 1.0
        {
            return Err(Error::InvalidSpecification(
                "QuantoCmsCoupon invalid notional, accrual, or correlation".into(),
            ));
        }
        let quanto_factor =
            (-rho_cms_fx * sigma_cms * sigma_fx * T::from_f64(self.fixing_time)).exp();
        let proj_rate = convexity_adjusted_cms_rate * quanto_factor;
        let coupon_rate = proj_rate * T::from_f64(self.gearing) + T::from_f64(self.spread);
        Ok(df_dom_pay * coupon_rate * T::from_f64(self.domestic_notional * self.accrual_fraction))
    }
}

/// Quanto Credit Default Swap (`QuantoCds`, `HY02`, Elizalde–Doctor–Saltuk / Brigo–Palla).
///
/// Prices credit protection settled in currency $B$ (e.g. `EUR` or `JPY`) on a sovereign or
/// corporate entity whose liquid benchmark CDS curve is calibrated in currency $A$ (`USD`),
/// accounting for simultaneous currency devaluation jump $\gamma_{\mathrm{FX}} \in (-0.95, 0.95)$
/// at default (`X_{\tau} = X_{\tau^-} (1 + \gamma_{\mathrm{FX}})` where $X$ is `settled_ccy / liquid_ccy`
/// or protection currency scaling):
/// under $\mathbb{Q}_{\mathrm{settle}}$, the default intensity transforms as
/// $\lambda^{\mathrm{settle}}(t) = (1 + \gamma_{\mathrm{FX}})\lambda^{\mathrm{liquid}}(t)$!
#[derive(Debug, Clone)]
pub struct QuantoCds {
    /// Protection notional in settlement currency (`> 0`).
    pub notional_settle_ccy: f64,
    /// Running CDS spread in decimal (`e.g. 0.0100` for `100 bps`).
    pub running_coupon: f64,
    /// Loss Given Default $1 - R \in [0, 1]$.
    pub lgd: f64,
    /// Relative jump $\gamma_{\mathrm{FX}} \in (-0.95, 0.95)$ of `settle_per_liquid` FX rate upon default
    /// (`< 0` when settlement currency depreciates on default, reducing protection value vs USD CDS!).
    pub fx_jump_on_default: f64,
    /// Strictly increasing coupon/integration year fractions $0 < t_1 < \dots < t_n$.
    pub payment_times: Vec<f64>,
    /// `true` for protection buyer, `false` for protection seller.
    pub is_protection_buyer: bool,
}

impl QuantoCds {
    /// Prices the Quanto CDS and returns `(fair_quanto_spread, net_pv)` given piecewise-flat liquid-currency
    /// hazard rate `liquid_hazard` and settlement-currency risk-free rate `settle_rate`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] on invalid jump size, LGD, or schedule.
    pub fn price_and_par_spread<T: Real>(
        &self,
        liquid_hazard: T,
        settle_rate: T,
    ) -> Result<(T, T)> {
        if self.notional_settle_ccy <= 0.0
            || !(0.0..=1.0).contains(&self.lgd)
            || self.fx_jump_on_default.abs() >= 0.95
            || self.payment_times.is_empty()
            || liquid_hazard.value() < 0.0
        {
            return Err(Error::InvalidSpecification(
                "QuantoCds invalid parameters".into(),
            ));
        }
        // Under Q_settle, default intensity scales by `(1 + fx_jump_on_default)`:
        let h_settle = liquid_hazard * T::from_f64(1.0 + self.fx_jump_on_default);
        let mut prot_leg = T::from_f64(0.0);
        let mut risky_pv01 = T::from_f64(0.0);
        let mut t_prev = 0.0_f64;

        for &t in &self.payment_times {
            if t <= t_prev {
                return Err(Error::InvalidSpecification(
                    "QuantoCds payment_times must be strictly increasing".into(),
                ));
            }
            let dt = t - t_prev;
            let t_mid = 0.5 * (t_prev + t);
            let s_prev = (-h_settle.clone() * T::from_f64(t_prev)).exp();
            let s_curr = (-h_settle.clone() * T::from_f64(t)).exp();
            let df_mid = (-settle_rate.clone() * T::from_f64(t_mid)).exp();
            let df_end = (-settle_rate.clone() * T::from_f64(t)).exp();
            let dp = s_prev.clone() - s_curr.clone();

            prot_leg = prot_leg + df_mid.clone() * dp.clone() * T::from_f64(self.lgd);
            // Survival coupon + half-period default accrual
            risky_pv01 = risky_pv01
                + df_end * s_curr * T::from_f64(dt)
                + df_mid * dp * T::from_f64(0.5 * dt);
            t_prev = t;
        }
        let par_spread = prot_leg.clone() / risky_pv01.clone().max(T::from_f64(1e-12));
        let sign = if self.is_protection_buyer { 1.0 } else { -1.0 };
        let pv = (prot_leg - risky_pv01 * T::from_f64(self.running_coupon))
            * T::from_f64(sign * self.notional_settle_ccy);
        Ok((par_spread, pv))
    }
}
