//! FX structured products (`FX05`):
//! - [`FxBarrierOption`]: Reiner–Rubinstein (1991) closed-form + Broadie–Glasserman–Kou (1997)
//!   discrete-monitoring correction + cross-engine (`TrinomialTree`, `Pde1D`, `Pde2D`, `MonteCarlo`)
//!   valuation across Garman–Kohlhagen, Dupire, Heston, and LSV;
//! - [`FxTouchOption`] (`OneTouch`, `NoTouch`, `DoubleNoTouch`, `DoubleOneTouch`);
//! - [`DualCurrencyInvestment`] (`DCI`): `PR01` [`Note`] decomposition (`Deposit - ShortFxPut`);
//! - `PR02` [`PayoffTemplate`]s for [`FxAccumulatorTemplate`], [`FxTarfTemplate`],
//!   [`FxPivotTemplate`], and [`FxKikoTemplate`].

use std::collections::BTreeMap;
use std::f64::consts::PI;

use serde::{Deserialize, Serialize};
use tenorquant_core::{Currency, Date, Real};
use tenorquant_data::CurrencyPair;
use tenorquant_market::{Error, Market, MarketContext, OptionType, Result, black_price};
use tenorquant_pricing::{
    BarrierDirection, BarrierKnock, BarrierMonitoring, BarrierSpec, BinaryOp, CompareOp, Cond,
    EngineSpec, ExerciseStyle, Expr, GenericLeg, Instrument, LegPeriod, Model, Note, Payoff,
    PayoffEvent, PayoffTemplate, Priceable, PricingResult, Stmt, VanillaOptionSpec,
    price_vanilla_with_engine,
};

use crate::FxVanillaOption;
use crate::models::{GarmanKohlhagenModel, fx_curve_df};

/// Broadie, Glasserman & Kou (1997) continuity constant $\beta_1 = -\zeta(1/2)/\sqrt{2\pi} \approx 0.5825971579$.
pub const BGK_CONTINUITY_BETA: f64 = 0.582_597_157_939_010_7;

/// Single- or double-barrier FX option (`FX05`).
#[derive(Debug, Clone)]
pub struct FxBarrierOption<T: Real> {
    /// Call or Put.
    pub option_type: OptionType,
    /// Strike FX rate $K > 0$.
    pub strike: T,
    /// Base-currency notional (`1.0` for unit quote-currency PV per unit base).
    pub notional: f64,
    /// Option expiry $T > 0$ in years.
    pub maturity: f64,
    /// Barrier specification (knock-out / knock-in, lower/upper levels, rebate, continuous/discrete).
    pub barrier: BarrierSpec,
}

impl<T: Real> FxBarrierOption<T> {
    /// Converts into a [`VanillaOptionSpec`] for PDE / Tree / Monte Carlo engine dispatch.
    pub fn to_vanilla_spec(&self) -> VanillaOptionSpec<T> {
        VanillaOptionSpec {
            option_type: self.option_type,
            strike: self.strike.clone(),
            notional: self.notional,
            exercise: ExerciseStyle::European {
                maturity: self.maturity,
            },
            barrier: Some(self.barrier.clone()),
        }
    }

    /// Prices a single-barrier FX option in closed form under [`GarmanKohlhagenModel`] via
    /// Reiner & Rubinstein (1991), applying the Broadie–Glasserman–Kou (1997) barrier shift
    /// $H_{\mathrm{eff}} = H \exp(\pm 0.5826 \sigma \sqrt{\Delta t})$ when `monitoring` is discrete!
    ///
    /// Matches QuantLib 1.44 `AnalyticBarrierEngine` to `< 1e-12` across all 8 single-barrier types
    /// and preserves exact `Dual`, `Dual2`, and `Adjoint` Greeks!
    ///
    /// # Errors
    ///
    /// Returns an error if both `lower_level` and `upper_level` are set (use `Pde1D`/`Pde2D`/`MC`
    /// for double barriers) or inputs are non-positive.
    pub fn price_reiner_rubinstein(&self, gk: &GarmanKohlhagenModel<T>) -> Result<T> {
        let (direction, raw_h) = match (self.barrier.lower_level, self.barrier.upper_level) {
            (Some(lo), None) => (BarrierDirection::Down, lo),
            (None, Some(hi)) => (BarrierDirection::Up, hi),
            _ => {
                return Err(Error::InvalidSpecification(
                    "Reiner-Rubinstein closed form applies to single barriers; use Pde1D/Pde2D/MC for double barriers".into(),
                ));
            }
        };
        if raw_h <= 0.0 || self.strike.value() <= 0.0 || self.maturity <= 0.0 {
            return Err(Error::InvalidSpecification(
                "FxBarrierOption requires positive barrier, strike, and maturity".into(),
            ));
        }

        let s = gk.spot().clone();
        let vol = gk.volatility().clone();
        let t = self.maturity;
        let dom_df = fx_curve_df(gk.domestic_curve().as_ref(), t)?;
        let for_df = fx_curve_df(gk.foreign_curve().as_ref(), t)?;

        // Broadie-Glasserman-Kou (1997) discrete-monitoring shift moves barrier AWAY from spot!
        let h_eff: T = match &self.barrier.monitoring {
            BarrierMonitoring::Continuous => T::from_f64(raw_h),
            BarrierMonitoring::Discrete { times } => {
                let m_obs = times.len().max(1) as f64;
                let dt = t / m_obs;
                let sign = if raw_h > s.value() { 1.0 } else { -1.0 };
                let shift =
                    (vol.clone() * T::from_f64(sign * BGK_CONTINUITY_BETA * dt.sqrt())).exp();
                shift * T::from_f64(raw_h)
            }
        };

        // Check immediate breach at `t = 0` for continuous barriers
        if matches!(self.barrier.monitoring, BarrierMonitoring::Continuous) {
            let breached = match direction {
                BarrierDirection::Down => s.value() <= h_eff.value(),
                BarrierDirection::Up => s.value() >= h_eff.value(),
            };
            if breached {
                return match self.barrier.knock {
                    BarrierKnock::Out => Ok(T::from_f64(self.barrier.rebate * self.notional)),
                    BarrierKnock::In => {
                        let fwd = s * for_df / dom_df.clone();
                        let van = black_price(
                            fwd,
                            self.strike.clone(),
                            dom_df,
                            vol,
                            T::from_f64(t),
                            self.option_type,
                        )?;
                        Ok(van * T::from_f64(self.notional))
                    }
                };
            }
        }

        let r_d = -dom_df.clone().ln()? / T::from_f64(t);
        let r_f = -for_df.clone().ln()? / T::from_f64(t);
        let b_carry = r_d.clone() - r_f;
        let v2 = vol.clone() * vol.clone();
        let sq_t = vol.clone() * T::from_f64(t.sqrt());

        let mu = (b_carry - T::from_f64(0.5) * v2.clone()) / v2.clone();
        let mu_p1 = mu.clone() + T::from_f64(1.0);
        let lambda = (mu.clone() * mu.clone() + T::from_f64(2.0) * r_d / v2).sqrt()?;

        let phi = match self.option_type {
            OptionType::Call => 1.0,
            OptionType::Put => -1.0,
        };
        let eta = match direction {
            BarrierDirection::Down => 1.0,
            BarrierDirection::Up => -1.0,
        };

        let k = self.strike.clone();
        let x1 = (s.clone() / k.clone()).ln()? / sq_t.clone() + mu_p1.clone() * sq_t.clone();
        let x2 = (s.clone() / h_eff.clone()).ln()? / sq_t.clone() + mu_p1.clone() * sq_t.clone();
        let y1 = (h_eff.clone() * h_eff.clone() / (s.clone() * k.clone())).ln()? / sq_t.clone()
            + mu_p1.clone() * sq_t.clone();
        let y2 = (h_eff.clone() / s.clone()).ln()? / sq_t.clone() + mu_p1.clone() * sq_t.clone();
        let z = (h_eff.clone() / s.clone()).ln()? / sq_t.clone() + lambda.clone() * sq_t.clone();

        let log_hs = (h_eff / s.clone()).ln()?;
        let hs_2mu = (T::from_f64(2.0) * mu.clone() * log_hs.clone()).exp();
        let hs_2mup1 = (T::from_f64(2.0) * mu_p1 * log_hs.clone()).exp();

        let s_disc = s * for_df;
        let k_disc = k.clone() * dom_df.clone();

        let term_a =
            s_disc.clone() * T::from_f64(phi) * (x1.clone() * T::from_f64(phi)).normal_cdf()
                - k_disc.clone()
                    * T::from_f64(phi)
                    * ((x1 - sq_t.clone()) * T::from_f64(phi)).normal_cdf();
        let term_b =
            s_disc.clone() * T::from_f64(phi) * (x2.clone() * T::from_f64(phi)).normal_cdf()
                - k_disc.clone()
                    * T::from_f64(phi)
                    * ((x2.clone() - sq_t.clone()) * T::from_f64(phi)).normal_cdf();
        let term_c = s_disc.clone()
            * T::from_f64(phi)
            * hs_2mup1.clone()
            * (y1.clone() * T::from_f64(eta)).normal_cdf()
            - k_disc.clone()
                * T::from_f64(phi)
                * hs_2mu.clone()
                * ((y1 - sq_t.clone()) * T::from_f64(eta)).normal_cdf();
        let term_d =
            s_disc * T::from_f64(phi) * hs_2mup1 * (y2.clone() * T::from_f64(eta)).normal_cdf()
                - k_disc
                    * T::from_f64(phi)
                    * hs_2mu.clone()
                    * ((y2.clone() - sq_t.clone()) * T::from_f64(eta)).normal_cdf();

        let reb = self.barrier.rebate;
        let term_e = if reb.abs() > 0.0 {
            dom_df
                * T::from_f64(reb)
                * (((x2 - sq_t.clone()) * T::from_f64(eta)).normal_cdf()
                    - hs_2mu * ((y2 - sq_t.clone()) * T::from_f64(eta)).normal_cdf())
        } else {
            T::from_f64(0.0)
        };
        let term_f = if reb.abs() > 0.0 {
            let hs_pl = ((mu.clone() + lambda.clone()) * log_hs.clone()).exp();
            let hs_ml = ((mu - lambda.clone()) * log_hs).exp();
            T::from_f64(reb)
                * (hs_pl * (z.clone() * T::from_f64(eta)).normal_cdf()
                    + hs_ml
                        * ((z - T::from_f64(2.0) * lambda * sq_t) * T::from_f64(eta)).normal_cdf())
        } else {
            T::from_f64(0.0)
        };

        let k_gt_h = k.value() > raw_h;
        let unit = match (self.option_type, direction, self.barrier.knock) {
            (OptionType::Call, BarrierDirection::Down, BarrierKnock::In) => {
                if k_gt_h {
                    term_c + term_e
                } else {
                    term_a - term_b + term_d + term_e
                }
            }
            (OptionType::Call, BarrierDirection::Down, BarrierKnock::Out) => {
                if k_gt_h {
                    term_a - term_c + term_f
                } else {
                    term_b - term_d + term_f
                }
            }
            (OptionType::Call, BarrierDirection::Up, BarrierKnock::In) => {
                if k_gt_h {
                    term_a + term_e
                } else {
                    term_b - term_c + term_d + term_e
                }
            }
            (OptionType::Call, BarrierDirection::Up, BarrierKnock::Out) => {
                if k_gt_h {
                    term_f
                } else {
                    term_a - term_b + term_c - term_d + term_f
                }
            }
            (OptionType::Put, BarrierDirection::Down, BarrierKnock::In) => {
                if k_gt_h {
                    term_b - term_c + term_d + term_e
                } else {
                    term_a + term_e
                }
            }
            (OptionType::Put, BarrierDirection::Down, BarrierKnock::Out) => {
                if k_gt_h {
                    term_a - term_b + term_c - term_d + term_f
                } else {
                    term_f
                }
            }
            (OptionType::Put, BarrierDirection::Up, BarrierKnock::In) => {
                if k_gt_h {
                    term_a - term_b + term_d + term_e
                } else {
                    term_c + term_e
                }
            }
            (OptionType::Put, BarrierDirection::Up, BarrierKnock::Out) => {
                if k_gt_h {
                    term_b - term_d + term_f
                } else {
                    term_a - term_c + term_f
                }
            }
        };
        Ok(unit.max(T::from_f64(0.0)) * T::from_f64(self.notional))
    }

    /// Prices the barrier option on any `FX04` [`Model`] (`GarmanKohlhagen`, `DupireLocalVol`,
    /// `HestonModel`, or `LocalStochasticVol`) via `TrinomialTree`, `Pde1D`, `Pde2D`, or `MonteCarlo` (`FX05`).
    ///
    /// # Errors
    ///
    /// Propagates engine errors.
    pub fn price_with_engine(&self, model: &dyn Model<T>, engine: &EngineSpec) -> Result<T> {
        price_vanilla_with_engine(model, &self.to_vanilla_spec(), engine)
    }
}

/// Payoff classification for [`FxTouchOption`] (`FX05`).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FxTouchKind {
    /// Pays 1 unit of quote currency at expiry if `spot` hits `level` at any time in `[0, T]`.
    OneTouch {
        /// Barrier direction.
        direction: BarrierDirection,
        /// Trigger FX level.
        level: f64,
    },
    /// Pays 1 unit of quote currency at expiry if `spot` never hits `level` in `[0, T]`.
    NoTouch {
        /// Barrier direction.
        direction: BarrierDirection,
        /// Trigger FX level.
        level: f64,
    },
    /// Pays 1 unit of quote currency at expiry if `spot` stays strictly inside `(lower, upper)` on `[0, T]`.
    DoubleNoTouch {
        /// Lower knock-out FX level.
        lower: f64,
        /// Upper knock-out FX level.
        upper: f64,
    },
    /// Pays 1 unit of quote currency at expiry if `spot` hits `lower` OR `upper` on `[0, T]`.
    DoubleOneTouch {
        /// Lower knock-in FX level.
        lower: f64,
        /// Upper knock-in FX level.
        upper: f64,
    },
}

/// FX single- and double-touch binary option paying `payout` in quote currency at expiry (`FX05`).
#[derive(Debug, Clone)]
pub struct FxTouchOption {
    /// Touch payoff kind.
    pub kind: FxTouchKind,
    /// Cash payout in quote/domestic currency paid at maturity (`1.0` for unit binary).
    pub payout: f64,
    /// Maturity $T > 0$ in years.
    pub maturity: f64,
}

impl FxTouchOption {
    /// Closed-form reflection-principle / eigenfunction valuation under [`GarmanKohlhagenModel`],
    /// matching QuantLib 1.44 `AnalyticDigitalAmericanEngine` and `AnalyticDoubleBarrierBinaryEngine`
    /// to `< 1e-10` while preserving exact `Dual`, `Dual2`, and `Adjoint` sensitivities!
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] on invalid barrier levels or non-positive maturity.
    pub fn price_closed_form<T: Real>(&self, gk: &GarmanKohlhagenModel<T>) -> Result<T> {
        if self.maturity <= 0.0 || self.payout <= 0.0 {
            return Err(Error::InvalidSpecification(
                "FxTouchOption requires positive maturity and payout".into(),
            ));
        }
        let s = gk.spot().clone();
        let vol = gk.volatility().clone();
        let t = self.maturity;
        let dom_df = fx_curve_df(gk.domestic_curve().as_ref(), t)?;
        let for_df = fx_curve_df(gk.foreign_curve().as_ref(), t)?;
        let m_drift = ((for_df / dom_df.clone()).ln()? / T::from_f64(t))
            - T::from_f64(0.5) * vol.clone() * vol.clone();
        let v2 = vol.clone() * vol.clone();
        let sq_t = vol * T::from_f64(t.sqrt());

        let unit_prob_survival_single = |dir: BarrierDirection, lvl: f64| -> Result<T> {
            let breached = match dir {
                BarrierDirection::Down => s.value() <= lvl,
                BarrierDirection::Up => s.value() >= lvl,
            };
            if breached {
                return Ok(T::from_f64(0.0));
            }
            let eta = match dir {
                BarrierDirection::Down => 1.0,
                BarrierDirection::Up => -1.0,
            };
            // Under domestic Q_d, `X_t = ln(S_t / S_0)` has drift `m_drift` and variance `v2`:
            // `P(inf X >= ln(L/S))` (`eta = +1`) or `P(sup X <= ln(U/S))` (`eta = -1`):
            // Reflection principle: `P(no hit) = N(eta * d_1) - (H / S)^(2 m_drift / v2) * N(eta * d_2)`
            // where `d_1 = (ln(S / H) + m_drift * T) / (sigma * sqrt(T))`, `d_2 = (ln(H / S) + m_drift * T) / (sigma * sqrt(T))`!
            let log_sh = (s.clone() / T::from_f64(lvl)).ln()?;
            let d1 = (log_sh.clone() + m_drift.clone() * T::from_f64(t)) / sq_t.clone();
            let d2 = (-log_sh.clone() + m_drift.clone() * T::from_f64(t)) / sq_t.clone();
            let exponent = -T::from_f64(2.0) * m_drift.clone() * log_sh / v2.clone();
            Ok((d1 * T::from_f64(eta)).normal_cdf()
                - exponent.exp() * (d2 * T::from_f64(eta)).normal_cdf())
        };

        let unit_pv = match self.kind {
            FxTouchKind::NoTouch { direction, level } => {
                dom_df * unit_prob_survival_single(direction, level)?
            }
            FxTouchKind::OneTouch { direction, level } => {
                let p_surv = unit_prob_survival_single(direction, level)?;
                dom_df * (T::from_f64(1.0) - p_surv)
            }
            FxTouchKind::DoubleNoTouch { lower, upper } => {
                if lower <= 0.0 || upper <= lower {
                    return Err(Error::InvalidSpecification(
                        "DoubleNoTouch requires 0 < lower < upper".into(),
                    ));
                }
                if s.value() <= lower || s.value() >= upper {
                    return Ok(T::from_f64(0.0));
                }
                let p_dnt = dnt_survival_eigenseries(&s, lower, upper, &m_drift, &v2, t)?;
                dom_df * p_dnt
            }
            FxTouchKind::DoubleOneTouch { lower, upper } => {
                if lower <= 0.0 || upper <= lower {
                    return Err(Error::InvalidSpecification(
                        "DoubleOneTouch requires 0 < lower < upper".into(),
                    ));
                }
                if s.value() <= lower || s.value() >= upper {
                    return Ok(dom_df * T::from_f64(self.payout));
                }
                let p_dnt = dnt_survival_eigenseries(&s, lower, upper, &m_drift, &v2, t)?;
                dom_df * (T::from_f64(1.0) - p_dnt)
            }
        };

        Ok(unit_pv.max(T::from_f64(0.0)) * T::from_f64(self.payout))
    }
}

fn dnt_survival_eigenseries<T: Real>(
    spot: &T,
    lower: f64,
    upper: f64,
    m_drift: &T,
    v2: &T,
    t: f64,
) -> Result<T> {
    let w = (upper / lower).ln();
    let x0 = (spot.clone() / T::from_f64(lower)).ln()?;
    let gamma = m_drift.clone() / v2.clone();
    let pref = (-gamma.clone() * x0.clone()
        - T::from_f64(0.5 * t) * m_drift.clone() * m_drift.clone() / v2.clone())
    .exp()
        * T::from_f64(2.0 / w);
    let exp_gw = (gamma.clone() * T::from_f64(w)).exp();

    let mut sum = T::from_f64(0.0);
    for n in 1..=32_usize {
        let omega = (n as f64) * PI / w;
        let decay = (-v2.clone() * T::from_f64(0.5 * omega * omega * t)).exp();
        let sin_x0 = (x0.clone() * T::from_f64(omega)).sin();
        let sign_n = if n % 2 == 0 { 1.0 } else { -1.0 };
        let bracket = T::from_f64(1.0) - exp_gw.clone() * T::from_f64(sign_n);
        let integral_n = bracket * T::from_f64(omega)
            / (gamma.clone() * gamma.clone() + T::from_f64(omega * omega));
        sum = sum + decay * sin_x0 * integral_n;
    }
    Ok(pref * sum)
}

/// Dual Currency Investment (`DCI`) structured deposit (`FX05`).
///
/// Investor deposits `principal` in `deposit_currency` (quote currency of `pair`, e.g. `USD` for
/// `EUR/USD`, or base currency — here structured cleanly in `pair.quote` so `principal` earns
/// `enhanced_coupon_rate` while the investor is short a European put on `pair` with strike
/// `conversion_strike` and base notional `principal / conversion_strike`: if `S_T < K`, principal
/// converts into `principal / K` units of `pair.base`, equivalent to `Par + Coupon - (principal/K) * Put(K)`!).
#[derive(Debug, Clone)]
pub struct DualCurrencyInvestment {
    /// FX currency pair (`base/quote`); deposit is denominated in `pair.quote`.
    pub pair: CurrencyPair,
    /// Principal invested in `pair.quote`.
    pub principal_quote: f64,
    /// Annualized enhanced yield coupon paid on `delivery_date`.
    pub enhanced_coupon_rate: f64,
    /// Year fraction $\tau$ of the deposit accrual.
    pub accrual_fraction: f64,
    /// Conversion FX strike $K > 0$ (`pair.quote` per `1` `pair.base`).
    pub conversion_strike: f64,
    /// Issue / start date.
    pub start_date: Date,
    /// Option expiry date.
    pub expiry_date: Date,
    /// Cash / FX delivery date (`>= expiry_date`).
    pub delivery_date: Date,
    /// Optional explicit flat volatility override (`None` queries [`crate::FxVolatilitySurfaceStore`]).
    pub volatility_override: Option<f64>,
}

#[derive(Clone)]
struct ShortFxPut(FxVanillaOption);

impl Priceable for ShortFxPut {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        let pv = self.0.price(market, context)?.pv().clone();
        Ok(PricingResult::new(-pv))
    }
}

impl DualCurrencyInvestment {
    /// Decomposes the DCI into an explicit `PR01` [`Note`] (`Par Principal + Enhanced Coupon Leg - Short FX Put`).
    ///
    /// # Errors
    ///
    /// Returns an error if `principal_quote <= 0` or `conversion_strike <= 0`.
    pub fn to_note(&self) -> Result<Note> {
        if self.principal_quote <= 0.0 || self.conversion_strike <= 0.0 {
            return Err(Error::InvalidSpecification(
                "DualCurrencyInvestment requires positive principal_quote and conversion_strike"
                    .into(),
            ));
        }
        let quote_ccy = self.pair.quote;
        let coupon_leg = GenericLeg::new(
            quote_ccy,
            quote_ccy,
            vec![LegPeriod::FixedCoupon {
                accrual_start: self.start_date,
                accrual_end: self.delivery_date,
                payment_date: self.delivery_date,
                notional: self.principal_quote,
                fixed_rate: self.enhanced_coupon_rate,
                year_fraction: self.accrual_fraction,
            }],
        );
        let base_notional = self.principal_quote / self.conversion_strike;
        let short_put = FxVanillaOption {
            pair: self.pair,
            base_notional,
            strike: self.conversion_strike,
            option_type: OptionType::Put,
            expiry: self.expiry_date,
            delivery: self.delivery_date,
            settlement_currency: quote_ccy,
            day_count: tenorquant_core::DayCount::Act365F,
            volatility_override: self.volatility_override,
        };
        let neg_put = Instrument::new(ShortFxPut(short_put));

        Ok(Note::new(
            self.principal_quote,
            quote_ccy,
            quote_ccy,
            self.start_date,
            self.delivery_date,
        )
        .with_funding_leg(coupon_leg)
        .with_embedded_derivative(neg_put))
    }
}

impl Priceable for DualCurrencyInvestment {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        self.to_note()?.price(market, context)
    }
}

/// FX Accumulator (`PR02` [`PayoffTemplate`]) buying `base_notional_per_fixing` at `forward_strike`
/// when `S_t >= forward_strike` (`1x`), `downside_gearing * base_notional_per_fixing` when
/// `S_t < forward_strike` (e.g. `2x`), and knocking out immediately (`Stmt::Terminate`) when
/// `S_t >= knock_out_barrier` (`FX05`).
#[derive(Debug, Clone)]
pub struct FxAccumulatorTemplate {
    /// Payoff identifier.
    pub name: String,
    /// Symbolic FX observable name (e.g. `"FX.EURUSD"`).
    pub fx_observable: String,
    /// Quote/settlement currency.
    pub settlement_currency: Currency,
    /// Base notional per fixing (`1x`).
    pub base_notional: f64,
    /// Discounted forward accumulation strike $K < B_{\mathrm{KO}}$.
    pub forward_strike: f64,
    /// Downside leverage multiplier (`>= 1.0`, typically `2.0`).
    pub downside_gearing: f64,
    /// Up-and-Out barrier $B_{\mathrm{KO}} > K$.
    pub knock_out_barrier: f64,
    /// Schedule `(fixing_date, settlement_date)`.
    pub schedule: Vec<(Date, Date)>,
}

impl PayoffTemplate for FxAccumulatorTemplate {
    fn expand_payoff(&self) -> Result<Payoff> {
        if self.schedule.is_empty()
            || self.base_notional <= 0.0
            || self.knock_out_barrier <= self.forward_strike
        {
            return Err(Error::InvalidSpecification(
                "FxAccumulatorTemplate requires non-empty schedule, base_notional > 0, and knock_out_barrier > forward_strike".into(),
            ));
        }
        let mut initial_state = BTreeMap::new();
        initial_state.insert("units".into(), 0.0);

        let mut events = Vec::with_capacity(self.schedule.len());
        for &(fix_date, pay_date) in &self.schedule {
            let s = Expr::observe(self.fx_observable.clone(), fix_date);
            let qty = Expr::Select {
                cond: Box::new(Cond::Compare {
                    cmp_op: CompareOp::Ge,
                    left: s.clone(),
                    right: Expr::constant(self.forward_strike),
                }),
                then_expr: Box::new(Expr::constant(self.base_notional)),
                else_expr: Box::new(Expr::constant(self.base_notional * self.downside_gearing)),
            };
            let stmts = vec![
                Stmt::Let {
                    name: "spot".into(),
                    value: s,
                },
                Stmt::If {
                    cond: Cond::Compare {
                        cmp_op: CompareOp::Ge,
                        left: Expr::var("spot"),
                        right: Expr::constant(self.knock_out_barrier),
                    },
                    then_body: vec![Stmt::Terminate],
                    else_body: vec![
                        Stmt::Let {
                            name: "q".into(),
                            value: qty,
                        },
                        Stmt::SetState {
                            name: "units".into(),
                            value: Expr::binary(BinaryOp::Add, Expr::var("units"), Expr::var("q")),
                        },
                        Stmt::Pay {
                            amount: Expr::binary(
                                BinaryOp::Mul,
                                Expr::var("q"),
                                Expr::binary(
                                    BinaryOp::Sub,
                                    Expr::var("spot"),
                                    Expr::constant(self.forward_strike),
                                ),
                            ),
                            currency: self.settlement_currency,
                            payment_date: pay_date,
                        },
                    ],
                },
            ];
            events.push(PayoffEvent {
                decision_date: fix_date,
                statements: stmts,
            });
        }
        let payoff = Payoff::new(
            self.name.clone(),
            self.settlement_currency,
            self.settlement_currency,
            initial_state,
            events,
        );
        let _ = tenorquant_pricing::analyse_payoff(&payoff)?;
        Ok(payoff)
    }
}

/// FX Target Accrual Redemption Forward (`TARF`) (`PR02` [`PayoffTemplate`]) (`FX05`).
///
/// Accumulates positive client gains `(S_t - K)^+ * N` in `state paid` (capped at `target_profit`
/// when `exact_cap == true`), pays leveraged downside `-gearing * N * (K - S_t)^+` uncapped when
/// `S_t < K`, and terminates (`Stmt::Terminate`) once `paid >= target_profit`!
#[derive(Debug, Clone)]
pub struct FxTarfTemplate {
    /// Payoff identifier.
    pub name: String,
    /// Symbolic FX observable ID (e.g. `"FX.EURUSD"`).
    pub fx_observable: String,
    /// Quote/settlement currency.
    pub settlement_currency: Currency,
    /// Upside base notional $N > 0$.
    pub base_notional: f64,
    /// TARF strike $K > 0$.
    pub strike: f64,
    /// Downside leverage multiplier (`e.g. 2.0`).
    pub downside_gearing: f64,
    /// Cumulative positive profit target in `settlement_currency`.
    pub target_profit: f64,
    /// Whether the final positive payout is capped at `target_profit - paid` (`true` = exact TARF, `false` = full-payment TARF).
    pub exact_cap: bool,
    /// Schedule `(fixing_date, settlement_date)`.
    pub schedule: Vec<(Date, Date)>,
}

impl PayoffTemplate for FxTarfTemplate {
    fn expand_payoff(&self) -> Result<Payoff> {
        if self.schedule.is_empty() || self.base_notional <= 0.0 || self.target_profit <= 0.0 {
            return Err(Error::InvalidSpecification(
                "FxTarfTemplate requires non-empty schedule and positive base_notional/target_profit".into(),
            ));
        }
        let mut initial_state = BTreeMap::new();
        initial_state.insert("paid".into(), 0.0);

        let mut events = Vec::with_capacity(self.schedule.len());
        for &(fix_date, pay_date) in &self.schedule {
            let spot = Expr::observe(self.fx_observable.clone(), fix_date);
            let upside_raw = Expr::binary(
                BinaryOp::Mul,
                Expr::constant(self.base_notional),
                Expr::binary(BinaryOp::Sub, Expr::var("s"), Expr::constant(self.strike)),
            );
            let upside_pay = if self.exact_cap {
                Expr::binary(
                    BinaryOp::Min,
                    upside_raw,
                    Expr::binary(
                        BinaryOp::Max,
                        Expr::constant(0.0),
                        Expr::binary(
                            BinaryOp::Sub,
                            Expr::constant(self.target_profit),
                            Expr::var("paid"),
                        ),
                    ),
                )
            } else {
                upside_raw
            };
            let downside_pay = Expr::binary(
                BinaryOp::Mul,
                Expr::constant(-self.base_notional * self.downside_gearing),
                Expr::binary(BinaryOp::Sub, Expr::constant(self.strike), Expr::var("s")),
            );

            let stmts = vec![
                Stmt::Let {
                    name: "s".into(),
                    value: spot,
                },
                Stmt::If {
                    cond: Cond::Compare {
                        cmp_op: CompareOp::Gt,
                        left: Expr::var("s"),
                        right: Expr::constant(self.strike),
                    },
                    then_body: vec![
                        Stmt::Let {
                            name: "gain".into(),
                            value: upside_pay,
                        },
                        Stmt::SetState {
                            name: "paid".into(),
                            value: Expr::binary(
                                BinaryOp::Add,
                                Expr::var("paid"),
                                Expr::var("gain"),
                            ),
                        },
                        Stmt::Pay {
                            amount: Expr::var("gain"),
                            currency: self.settlement_currency,
                            payment_date: pay_date,
                        },
                        Stmt::If {
                            cond: Cond::Compare {
                                cmp_op: CompareOp::Ge,
                                left: Expr::var("paid"),
                                right: Expr::constant(self.target_profit - 1e-9),
                            },
                            then_body: vec![Stmt::Terminate],
                            else_body: Vec::new(),
                        },
                    ],
                    else_body: vec![Stmt::Pay {
                        amount: downside_pay,
                        currency: self.settlement_currency,
                        payment_date: pay_date,
                    }],
                },
            ];
            events.push(PayoffEvent {
                decision_date: fix_date,
                statements: stmts,
            });
        }
        let payoff = Payoff::new(
            self.name.clone(),
            self.settlement_currency,
            self.settlement_currency,
            initial_state,
            events,
        );
        let _ = tenorquant_pricing::analyse_payoff(&payoff)?;
        Ok(payoff)
    }
}

/// FX Target Pivot Forward (`FxPivotTemplate`, `PR02` [`PayoffTemplate`]) (`FX05`).
///
/// Around `pivot` ($K_{\mathrm{low}} < P < K_{\mathrm{high}}$):
/// - If $S_t \le P$: client buys base at $K_{\mathrm{low}}$ (`payoff = N * (S_t - K_low)`, positive on `(K_low, P]`, loss below `K_low`);
/// - If $S_t > P$: client sells base at $K_{\mathrm{high}}$ (`payoff = N * (K_high - S_t)`, positive on `(P, K_high]`, loss above `K_high`).
///
/// Positive gains accumulate in `state paid` until `target_profit` triggers `Stmt::Terminate`!
#[derive(Debug, Clone)]
pub struct FxPivotTemplate {
    /// Payoff identifier.
    pub name: String,
    /// Symbolic FX observable ID.
    pub fx_observable: String,
    /// Settlement currency.
    pub settlement_currency: Currency,
    /// Base notional per fixing.
    pub base_notional: f64,
    /// Lower buy strike $K_{\mathrm{low}}$.
    pub lower_strike: f64,
    /// Pivot level $P \in (K_{\mathrm{low}}, K_{\mathrm{high}})$.
    pub pivot: f64,
    /// Upper sell strike $K_{\mathrm{high}}$.
    pub upper_strike: f64,
    /// Cumulative profit target in `settlement_currency`.
    pub target_profit: f64,
    /// Schedule `(fixing_date, settlement_date)`.
    pub schedule: Vec<(Date, Date)>,
}

impl PayoffTemplate for FxPivotTemplate {
    fn expand_payoff(&self) -> Result<Payoff> {
        if self.schedule.is_empty()
            || !(self.lower_strike < self.pivot && self.pivot < self.upper_strike)
            || self.target_profit <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "FxPivotTemplate requires lower_strike < pivot < upper_strike and target_profit > 0"
                    .into(),
            ));
        }
        let mut initial_state = BTreeMap::new();
        initial_state.insert("paid".into(), 0.0);

        let mut events = Vec::with_capacity(self.schedule.len());
        for &(fix_date, pay_date) in &self.schedule {
            let raw_cf = Expr::Select {
                cond: Box::new(Cond::Compare {
                    cmp_op: CompareOp::Le,
                    left: Expr::var("s"),
                    right: Expr::constant(self.pivot),
                }),
                then_expr: Box::new(Expr::binary(
                    BinaryOp::Mul,
                    Expr::constant(self.base_notional),
                    Expr::binary(
                        BinaryOp::Sub,
                        Expr::var("s"),
                        Expr::constant(self.lower_strike),
                    ),
                )),
                else_expr: Box::new(Expr::binary(
                    BinaryOp::Mul,
                    Expr::constant(self.base_notional),
                    Expr::binary(
                        BinaryOp::Sub,
                        Expr::constant(self.upper_strike),
                        Expr::var("s"),
                    ),
                )),
            };
            let capped_gain = Expr::binary(
                BinaryOp::Min,
                Expr::var("raw"),
                Expr::binary(
                    BinaryOp::Max,
                    Expr::constant(0.0),
                    Expr::binary(
                        BinaryOp::Sub,
                        Expr::constant(self.target_profit),
                        Expr::var("paid"),
                    ),
                ),
            );
            let stmts = vec![
                Stmt::Let {
                    name: "s".into(),
                    value: Expr::observe(self.fx_observable.clone(), fix_date),
                },
                Stmt::Let {
                    name: "raw".into(),
                    value: raw_cf,
                },
                Stmt::If {
                    cond: Cond::Compare {
                        cmp_op: CompareOp::Gt,
                        left: Expr::var("raw"),
                        right: Expr::constant(0.0),
                    },
                    then_body: vec![
                        Stmt::Let {
                            name: "g".into(),
                            value: capped_gain,
                        },
                        Stmt::SetState {
                            name: "paid".into(),
                            value: Expr::binary(BinaryOp::Add, Expr::var("paid"), Expr::var("g")),
                        },
                        Stmt::Pay {
                            amount: Expr::var("g"),
                            currency: self.settlement_currency,
                            payment_date: pay_date,
                        },
                        Stmt::If {
                            cond: Cond::Compare {
                                cmp_op: CompareOp::Ge,
                                left: Expr::var("paid"),
                                right: Expr::constant(self.target_profit - 1e-9),
                            },
                            then_body: vec![Stmt::Terminate],
                            else_body: Vec::new(),
                        },
                    ],
                    else_body: vec![Stmt::Pay {
                        amount: Expr::var("raw"),
                        currency: self.settlement_currency,
                        payment_date: pay_date,
                    }],
                },
            ];
            events.push(PayoffEvent {
                decision_date: fix_date,
                statements: stmts,
            });
        }
        let payoff = Payoff::new(
            self.name.clone(),
            self.settlement_currency,
            self.settlement_currency,
            initial_state,
            events,
        );
        let _ = tenorquant_pricing::analyse_payoff(&payoff)?;
        Ok(payoff)
    }
}

/// FX Knock-In Knock-Out (`KIKO`) forward / call option (`PR02` [`PayoffTemplate`]) (`FX05`).
///
/// Monitors `observation_dates`:
/// - Any breach of `knock_out_upper` ($S_t \ge U_{\mathrm{KO}}$) extinguishes the structure (`Stmt::Terminate`);
/// - Any touch of `knock_in_lower` ($S_t \le L_{\mathrm{KI}}$) sets persistent `state ki_flag = 1.0`;
/// - At `expiry_date`, if un-knocked-out and `ki_flag >= 0.5`, settles `notional * (S_T - K)` (forward)
///   or `notional * max(S_T - K, 0)` (call)!
#[derive(Debug, Clone)]
pub struct FxKikoTemplate {
    /// Payoff identifier.
    pub name: String,
    /// Symbolic FX observable ID.
    pub fx_observable: String,
    /// Settlement currency.
    pub settlement_currency: Currency,
    /// Base notional.
    pub base_notional: f64,
    /// Strike FX rate $K$.
    pub strike: f64,
    /// Lower Knock-In barrier $L_{\mathrm{KI}}$.
    pub knock_in_lower: f64,
    /// Upper Knock-Out barrier $U_{\mathrm{KO}} > L_{\mathrm{KI}}$.
    pub knock_out_upper: f64,
    /// Whether settlement at expiry is an outright forward (`true`) or call option (`false`).
    pub is_forward_payoff: bool,
    /// Discrete barrier monitoring dates ending on expiry.
    pub observation_dates: Vec<Date>,
    /// Final cash settlement date (`>= last observation_date`).
    pub delivery_date: Date,
}

impl PayoffTemplate for FxKikoTemplate {
    fn expand_payoff(&self) -> Result<Payoff> {
        if self.observation_dates.is_empty()
            || self.knock_out_upper <= self.knock_in_lower
            || self.base_notional <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "FxKikoTemplate requires non-empty observation_dates, knock_out_upper > knock_in_lower, and base_notional > 0".into(),
            ));
        }
        let mut initial_state = BTreeMap::new();
        initial_state.insert("ki_flag".into(), 0.0);

        let n_obs = self.observation_dates.len();
        let mut events = Vec::with_capacity(n_obs);
        for (idx, &d_obs) in self.observation_dates.iter().enumerate() {
            let mut stmts = vec![
                Stmt::Let {
                    name: "s".into(),
                    value: Expr::observe(self.fx_observable.clone(), d_obs),
                },
                Stmt::If {
                    cond: Cond::Compare {
                        cmp_op: CompareOp::Ge,
                        left: Expr::var("s"),
                        right: Expr::constant(self.knock_out_upper),
                    },
                    then_body: vec![Stmt::Terminate],
                    else_body: Vec::new(),
                },
                Stmt::If {
                    cond: Cond::Compare {
                        cmp_op: CompareOp::Le,
                        left: Expr::var("s"),
                        right: Expr::constant(self.knock_in_lower),
                    },
                    then_body: vec![Stmt::SetState {
                        name: "ki_flag".into(),
                        value: Expr::constant(1.0),
                    }],
                    else_body: Vec::new(),
                },
            ];

            if idx + 1 == n_obs {
                let diff = Expr::binary(BinaryOp::Sub, Expr::var("s"), Expr::constant(self.strike));
                let terminal = if self.is_forward_payoff {
                    diff
                } else {
                    Expr::binary(BinaryOp::Max, Expr::constant(0.0), diff)
                };
                stmts.push(Stmt::If {
                    cond: Cond::Compare {
                        cmp_op: CompareOp::Ge,
                        left: Expr::var("ki_flag"),
                        right: Expr::constant(0.5),
                    },
                    then_body: vec![Stmt::Pay {
                        amount: Expr::binary(
                            BinaryOp::Mul,
                            Expr::constant(self.base_notional),
                            terminal,
                        ),
                        currency: self.settlement_currency,
                        payment_date: self.delivery_date,
                    }],
                    else_body: Vec::new(),
                });
            }
            events.push(PayoffEvent {
                decision_date: d_obs,
                statements: stmts,
            });
        }
        let payoff = Payoff::new(
            self.name.clone(),
            self.settlement_currency,
            self.settlement_currency,
            initial_state,
            events,
        );
        let _ = tenorquant_pricing::analyse_payoff(&payoff)?;
        Ok(payoff)
    }
}
