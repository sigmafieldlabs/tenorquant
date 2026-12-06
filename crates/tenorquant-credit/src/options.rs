//! Single-name and index CDS options (`CR04`).
//!
//! Implements market-standard Pedersen (2003) / O'Kane (2008) / Brigo & Mercurio (2006) Black-76
//! credit spread options for both single-name CDS swaptions (knock-out on pre-expiry default by
//! default, with optional Front-End Protection `FEP`) and CDS index options (`CDX` / `iTraxx`,
//! including Front-End Protection `FEP` and both spread-strike and upfront-price-strike quoting
//! conventions).

use std::collections::BTreeMap;

use tenorquant_core::{Date, DayCount, DayCountContext, Real};
use tenorquant_market::{
    Curve, Error, Market, MarketContext, MarketObjectId, MarketObjectKind, OptionType, Result,
    VOLATILITY_CUBE_ID, VolSurface, VolatilityCubeKind, VolatilityId, VolatilityModel,
    black_implied_volatility, black_price, forward_option_vega,
};
use tenorquant_pricing::{
    Priceable, PricingResult, SaCcrAssetClass, SaCcrCreditQuality, SaCcrDecomposable,
    SaCcrTradeAttributes,
};

use crate::{CdsIndex, CreditDefaultSwap, ProtectionSide, survival_curve};

/// Market-object identifier for [`CreditVolStore`].
pub const CREDIT_VOL_STORE_ID: &str = "CREDIT.VOL.STORE";

/// Credit spread-volatility surface interpolated bilinearly in `(expiry_years, strike_spread)`
/// with flat clamping at domain boundaries (`CR04`).
#[derive(Debug, Clone)]
pub struct CreditVolSurface<T: Real> {
    valuation: Date,
    expiries: Vec<f64>,
    strikes: Vec<f64>,
    vols: Vec<Vec<T>>,
}

impl<T: Real> CreditVolSurface<T> {
    /// Creates a validated credit spread-volatility surface.
    ///
    /// Allows `1 x 1` flat surfaces as well as multi-expiry / multi-strike grids.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] if grids are empty, non-increasing, or contain
    /// non-positive expiries/strikes or negative volatilities.
    pub fn new(
        valuation: Date,
        expiries: Vec<f64>,
        strikes: Vec<f64>,
        vols: Vec<Vec<T>>,
    ) -> Result<Self> {
        if expiries.is_empty()
            || strikes.is_empty()
            || expiries.iter().any(|x| !x.is_finite() || *x <= 0.0)
            || strikes.iter().any(|x| !x.is_finite() || *x <= 0.0)
            || expiries.windows(2).any(|w| w[0] >= w[1])
            || strikes.windows(2).any(|w| w[0] >= w[1])
            || vols.len() != expiries.len()
            || vols.iter().any(|r| r.len() != strikes.len())
            || vols
                .iter()
                .flatten()
                .any(|v| !v.value().is_finite() || v.value() < 0.0)
        {
            return Err(Error::InvalidSpecification(
                "CreditVolSurface requires positive strictly ascending expiries/strikes and non-negative vols"
                    .into(),
            ));
        }
        Ok(Self {
            valuation,
            expiries,
            strikes,
            vols,
        })
    }

    /// Creates a flat credit spread-volatility surface with constant lognormal spread vol `sigma`.
    ///
    /// # Errors
    ///
    /// Propagates negative or non-finite volatility errors.
    pub fn flat(valuation: Date, sigma: T) -> Result<Self> {
        Self::new(valuation, vec![1.0], vec![0.01], vec![vec![sigma]])
    }

    /// Valuation date of the surface.
    pub fn valuation_date(&self) -> Date {
        self.valuation
    }

    /// Evaluates lognormal spread volatility at `(expiry_years, strike_spread)` with flat boundary clamping.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidSpecification`] on non-finite query coordinates.
    pub fn spread_vol(&self, expiry_years: f64, strike_spread: f64) -> Result<T> {
        if !expiry_years.is_finite() || !strike_spread.is_finite() {
            return Err(Error::InvalidSpecification(
                "CreditVolSurface query coordinates must be finite".into(),
            ));
        }
        let (e0, e1, we) = clamp_bracket(&self.expiries, expiry_years);
        let (k0, k1, wk) = clamp_bracket(&self.strikes, strike_spread);
        let v00 = &self.vols[e0][k0];
        let v01 = &self.vols[e0][k1];
        let v10 = &self.vols[e1][k0];
        let v11 = &self.vols[e1][k1];
        let low = v00.clone() * T::from_f64(1.0 - wk) + v01.clone() * T::from_f64(wk);
        let high = v10.clone() * T::from_f64(1.0 - wk) + v11.clone() * T::from_f64(wk);
        Ok(low * T::from_f64(1.0 - we) + high * T::from_f64(we))
    }
}

impl<T: Real> VolSurface<T> for CreditVolSurface<T> {
    fn model(&self) -> VolatilityModel {
        VolatilityModel::Black76
    }

    fn volatility_at(&self, expiry_years: f64, _forward: T, strike: T) -> Result<T> {
        self.spread_vol(expiry_years, strike.value())
    }
}

fn clamp_bracket(nodes: &[f64], x: f64) -> (usize, usize, f64) {
    if nodes.len() == 1 || x <= nodes[0] {
        return (0, 0, 0.0);
    }
    let last = nodes.len() - 1;
    if x >= nodes[last] {
        return (last, last, 0.0);
    }
    let right = nodes.partition_point(|n| *n < x).clamp(1, last);
    let left = right - 1;
    let w = (x - nodes[left]) / (nodes[right] - nodes[left]);
    (left, right, w)
}

/// Typed `Market` container of [`CreditVolSurface`] objects keyed by [`VolatilityId`].
#[derive(Debug, Clone, Default)]
pub struct CreditVolStore<T: Real> {
    surfaces: BTreeMap<VolatilityId, CreditVolSurface<T>>,
}

impl<T: Real> CreditVolStore<T> {
    /// Creates an empty [`CreditVolStore`].
    pub fn new() -> Self {
        Self {
            surfaces: BTreeMap::new(),
        }
    }

    /// Inserts or replaces a surface for `id`.
    pub fn insert(&mut self, id: VolatilityId, surface: CreditVolSurface<T>) {
        self.surfaces.insert(id, surface);
    }

    /// Looks up a surface for `id`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::MissingData`] if absent.
    pub fn get(&self, id: &VolatilityId) -> Result<&CreditVolSurface<T>> {
        self.surfaces
            .get(id)
            .ok_or_else(|| Error::MissingData(format!("credit vol surface {id}")))
    }
}

/// Extension kind for [`CreditVolStore`].
#[derive(Debug)]
pub struct CreditVolStoreKind;

impl MarketObjectKind for CreditVolStoreKind {
    type Object<T: Real> = CreditVolStore<T>;
}

fn lookup_credit_spread_vol<T: Real>(
    market: &Market<T>,
    vol_id: &VolatilityId,
    expiry_years: f64,
    strike_spread: f64,
) -> Result<T> {
    if let Ok(store_id) = MarketObjectId::<CreditVolStoreKind>::new(CREDIT_VOL_STORE_ID)
        && let Ok(store) = market.get(&store_id)
        && let Ok(surf) = store.get(vol_id)
    {
        return surf.spread_vol(expiry_years, strike_spread);
    }
    let cube_id = MarketObjectId::<VolatilityCubeKind>::new(VOLATILITY_CUBE_ID)?;
    let cube = market.get(&cube_id)?;
    cube.value(vol_id, expiry_years, strike_spread)
}

/// Strike convention for single-name and index CDS options (`CR04`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CdsOptionStrike {
    /// Par credit spread strike $K$ in decimal annual units (e.g. `0.0100` for `100bp`, IG standard).
    Spread(f64),
    /// Clean upfront price strike $P_K$ in points of `100` (e.g. `98.5`, HY index option standard),
    /// mapped to equivalent spread strike $K_{\mathrm{eq}} = c_{\mathrm{run}} + (1 - P_K / 100) / \tilde{A}(T_e, T_m)$.
    UpfrontPrice(f64),
}

/// Detailed valuation diagnostics for a single-name or index CDS option (`CR04`).
#[derive(Debug, Clone, PartialEq)]
pub struct CdsOptionValuation<T: Real> {
    /// Unadjusted forward par spread $S_{\mathrm{fwd}}$ of the underlying post-expiry CDS/index.
    pub forward_spread: T,
    /// Discounted Front-End Protection (`FEP`) present value over `[t_0, T_e]` (`0` if knock-out).
    pub front_end_protection_pv: T,
    /// FEP-adjusted forward spread $F_{\mathrm{adj}} = S_{\mathrm{fwd}} + \mathrm{FEP} / (N \cdot A_{\mathrm{fwd}})$.
    pub adjusted_forward_spread: T,
    /// Forward risky PV01 $A_{\mathrm{fwd}}(0; T_e, T_m)$ per unit notional discounted to $t_0$.
    pub forward_rpv01: T,
    /// Equivalent par-spread strike $K_{\mathrm{eq}}$ in decimal spread units.
    pub effective_strike_spread: T,
    /// Interpolated lognormal spread volatility $\sigma_S$.
    pub spread_volatility: T,
    /// Option present value in underlying currency.
    pub npv: T,
    /// Analytical Black-76 spread-volatility vega $\partial V / \partial \sigma_S$ (`per 1.0` absolute vol change).
    pub spread_vega: T,
}

fn front_end_protection_single_name<T: Real>(
    survival: &dyn Curve<T>,
    discount: &dyn Curve<T>,
    val: Date,
    expiry: Date,
    notional: f64,
    recovery_rate: f64,
    sub_steps: usize,
) -> Result<T> {
    if expiry <= val {
        return Ok(T::from_f64(0.0));
    }
    let total_days = val.days_until(expiry);
    let n = sub_steps.max(1);
    let mut fep = T::from_f64(0.0);
    let lgd = notional * (1.0 - recovery_rate);
    for k in 0..n {
        let d0_off = ((total_days as i64 * k as i64 + (n as i64 / 2)) / n as i64) as i32;
        let d1_off = ((total_days as i64 * (k + 1) as i64 + (n as i64 / 2)) / n as i64) as i32;
        if d1_off <= d0_off {
            continue;
        }
        let d0 = val.add_days(d0_off)?;
        let d1 = val.add_days(d1_off)?;
        let dm = val.add_days((d0_off + d1_off) / 2)?;
        let q0 = survival.value(d0)?;
        let q1 = survival.value(d1)?;
        let df_m = discount.value(dm)?;
        fep = fep + (q0 - q1) * df_m * T::from_f64(lgd);
    }
    Ok(fep)
}

/// European option on a forward-starting single-name [`CreditDefaultSwap`] (`CR04`).
///
/// By default (`front_end_protection = false`), pre-expiry default knocks out the option with zero
/// payoff (`QuantLib::BlackCdsOptionEngine` standard). Setting `front_end_protection = true` includes
/// discounted default loss over `[valuation, expiry_date]` via Pedersen's FEP-adjusted forward spread.
#[derive(Debug, Clone)]
pub struct SingleNameCdsOption {
    /// European exercise date (`expiry_date <= underlying.schedule.effective_date`).
    pub expiry_date: Date,
    /// Underlying forward-starting [`CreditDefaultSwap`] (`side` determines Payer = `Buyer` vs Receiver = `Seller`).
    pub underlying: CreditDefaultSwap,
    /// Option strike (`Spread` or `UpfrontPrice`).
    pub strike: CdsOptionStrike,
    /// Spread-volatility surface identifier in `CreditVolStore` or `VolatilityCube`.
    pub vol_id: VolatilityId,
    /// Expiry time-to-maturity day-count convention (typically `Act365F`).
    pub expiry_day_count: DayCount,
    /// Whether protection buyer receives Front-End Protection (`FEP`) if default occurs prior to `expiry_date`.
    pub front_end_protection: bool,
    /// Number of midpoint integration sub-intervals over `[valuation, expiry_date]` when `front_end_protection` is `true`.
    pub fep_sub_steps: usize,
    /// SA-CCR supervisory credit quality (`IG` default).
    pub saccr_credit_quality: SaCcrCreditQuality,
}

impl SingleNameCdsOption {
    /// Evaluates the full Black-76 spread-swaption valuation and analytical vega (`CR04`).
    ///
    /// # Errors
    ///
    /// Propagates curve, underlying CDS, volatility lookup, or invalid strike errors.
    pub fn valuation<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<CdsOptionValuation<T>> {
        if self.expiry_date <= context.valuation
            || self.expiry_date > self.underlying.schedule.effective_date
        {
            return Err(Error::InvalidSpecification(
                "SingleNameCdsOption requires valuation < expiry_date <= underlying.effective_date"
                    .into(),
            ));
        }
        let tau_exp = self.expiry_day_count.year_fraction(
            context.valuation,
            self.expiry_date,
            DayCountContext::default(),
        )?;
        let und_val = self.underlying.valuation(market, context)?;
        let notional = self.underlying.notional;
        let fwd_rpv01 = und_val.risky_annuity.clone() / T::from_f64(notional);
        if fwd_rpv01.value() <= 0.0 {
            return Err(Error::InvalidSpecification(
                "SingleNameCdsOption underlying forward RPV01 must be positive".into(),
            ));
        }
        let fwd_spread = und_val.protection_leg.clone() / und_val.risky_annuity.clone();

        let survival = survival_curve(market, &self.underlying.credit)?;
        let discount = market.discount(
            self.underlying.credit.currency,
            self.underlying.credit.currency,
        )?;
        let fep_pv = if self.front_end_protection {
            front_end_protection_single_name(
                survival.as_ref(),
                discount.as_ref(),
                context.valuation,
                self.expiry_date,
                notional,
                self.underlying.recovery_rate,
                self.fep_sub_steps,
            )?
        } else {
            T::from_f64(0.0)
        };
        let adj_fwd_spread = fwd_spread.clone() + fep_pv.clone() / und_val.risky_annuity.clone();

        let k_eff = match self.strike {
            CdsOptionStrike::Spread(k) => {
                if !k.is_finite() || k <= 0.0 {
                    return Err(Error::InvalidSpecification(
                        "CDS option spread strike must be positive".into(),
                    ));
                }
                T::from_f64(k)
            }
            CdsOptionStrike::UpfrontPrice(p_clean) => {
                let df_exp = discount.value(self.expiry_date)?;
                let q_exp = survival.value(self.expiry_date)?;
                let cond_rpv01 = fwd_rpv01.clone() / (df_exp * q_exp);
                let k_val = T::from_f64(self.underlying.coupon)
                    + T::from_f64(1.0 - p_clean / 100.0) / cond_rpv01;
                if k_val.value() <= 0.0 {
                    return Err(Error::InvalidSpecification(
                        "CDS option upfront-price strike implies non-positive spread strike".into(),
                    ));
                }
                k_val
            }
        };

        let sigma = lookup_credit_spread_vol(market, &self.vol_id, tau_exp, k_eff.value())?;
        let opt_type = match self.underlying.side {
            ProtectionSide::Buyer => OptionType::Call,
            ProtectionSide::Seller => OptionType::Put,
        };
        let unit_opt = black_price(
            adj_fwd_spread.clone(),
            k_eff.clone(),
            T::from_f64(1.0),
            sigma.clone(),
            T::from_f64(tau_exp),
            opt_type,
        )?;
        let npv = und_val.risky_annuity.clone() * unit_opt;
        let unit_vega = forward_option_vega(
            VolatilityModel::Black76,
            adj_fwd_spread.clone(),
            k_eff.clone(),
            T::from_f64(1.0),
            sigma.clone(),
            T::from_f64(tau_exp),
        )?;
        let spread_vega = und_val.risky_annuity * unit_vega;

        Ok(CdsOptionValuation {
            forward_spread: fwd_spread,
            front_end_protection_pv: fep_pv,
            adjusted_forward_spread: adj_fwd_spread,
            forward_rpv01: fwd_rpv01,
            effective_strike_spread: k_eff,
            spread_volatility: sigma,
            npv,
            spread_vega,
        })
    }

    /// Inverts a market option PV (in currency units) for the implied lognormal spread volatility (`CR04`).
    ///
    /// # Errors
    ///
    /// Propagates valuation or Black-76 root-finding errors (e.g. arbitrage violation).
    pub fn implied_spread_volatility(
        &self,
        market_option_pv: f64,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<f64> {
        let tau_exp = self.expiry_day_count.year_fraction(
            context.valuation,
            self.expiry_date,
            DayCountContext::default(),
        )?;
        let und_val = self.underlying.valuation(market, context)?;
        let notional = self.underlying.notional;
        let survival = survival_curve(market, &self.underlying.credit)?;
        let discount = market.discount(
            self.underlying.credit.currency,
            self.underlying.credit.currency,
        )?;
        let fep_pv = if self.front_end_protection {
            front_end_protection_single_name(
                survival.as_ref(),
                discount.as_ref(),
                context.valuation,
                self.expiry_date,
                notional,
                self.underlying.recovery_rate,
                self.fep_sub_steps,
            )?
        } else {
            0.0
        };
        let adj_fwd = (und_val.protection_leg + fep_pv) / und_val.risky_annuity;
        let k_eff = match self.strike {
            CdsOptionStrike::Spread(k) => k,
            CdsOptionStrike::UpfrontPrice(p_clean) => {
                let cond_rpv01 = (und_val.risky_annuity / notional)
                    / (discount.value(self.expiry_date)? * survival.value(self.expiry_date)?);
                self.underlying.coupon + (1.0 - p_clean / 100.0) / cond_rpv01
            }
        };
        let opt_type = match self.underlying.side {
            ProtectionSide::Buyer => OptionType::Call,
            ProtectionSide::Seller => OptionType::Put,
        };
        let undisc_opt = market_option_pv / und_val.risky_annuity;
        Ok(black_implied_volatility(
            undisc_opt, adj_fwd, k_eff, 1.0, tau_exp, opt_type,
        )?)
    }
}

impl Priceable for SingleNameCdsOption {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        Ok(PricingResult::new(self.valuation(market, context)?.npv))
    }
}

impl SaCcrDecomposable for SingleNameCdsOption {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let dc = DayCount::Act365F;
        let val = context.valuation;
        let s_years = dc
            .year_fraction(
                val,
                self.underlying.schedule.effective_date,
                DayCountContext::default(),
            )?
            .max(0.0);
        let e_years = dc
            .year_fraction(
                val,
                self.underlying.schedule.termination_date,
                DayCountContext::default(),
            )?
            .max(s_years + 1.0 / 365.0);
        let m_years = dc
            .year_fraction(val, self.expiry_date, DayCountContext::default())?
            .max(1.0 / 365.0);
        let sign = match self.underlying.side {
            ProtectionSide::Buyer => 1.0,
            ProtectionSide::Seller => -1.0,
        };
        let mtm = *self.price(market, context)?.pv();
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_owned(),
            asset_class: SaCcrAssetClass::CreditSingleName,
            hedging_set: "CREDIT".into(),
            entity_or_subtype: self.underlying.credit.entity.as_str().to_owned(),
            credit_quality: Some(self.saccr_credit_quality),
            notional: self.underlying.notional,
            supervisory_delta: 0.5 * sign,
            start_years: s_years,
            end_years: e_years,
            maturity_years: m_years,
            current_mtm: mtm,
        })
    }
}

/// European option on a forward-starting [`CdsIndex`] (`CDX` / `iTraxx`) with Front-End Protection (`CR04`).
///
/// Market standard for index swaptions (`front_end_protection = true` by default): constituent
/// defaults prior to `expiry_date` are settled at exercise via Pedersen's FEP-adjusted index spread
/// $F_{\mathrm{adj}} = S_{\mathrm{fwd,idx}} + \sum_i w_i \mathrm{FEP}_i / (N \cdot A_{\mathrm{fwd,idx}})$,
/// guaranteeing exact payer-minus-receiver forward-index parity.
#[derive(Debug, Clone)]
pub struct CdsIndexOption {
    /// Option index family/series label (used for SA-CCR hedging-set attribution).
    pub index_name: String,
    /// European exercise date (`expiry_date <= underlying.schedule.effective_date`).
    pub expiry_date: Date,
    /// Underlying forward-starting [`CdsIndex`] (`side` selects Payer = `Buyer` vs Receiver = `Seller`).
    pub underlying: CdsIndex,
    /// Option strike (`Spread` or `UpfrontPrice`).
    pub strike: CdsOptionStrike,
    /// Spread-volatility surface identifier in `CreditVolStore` or `VolatilityCube`.
    pub vol_id: VolatilityId,
    /// Expiry time-to-maturity day-count convention (`Act365F`).
    pub expiry_day_count: DayCount,
    /// Whether Front-End Protection (`FEP`) is included (`true` is market standard for index options).
    pub front_end_protection: bool,
    /// Number of midpoint integration sub-steps over `[valuation, expiry_date]` for `FEP`.
    pub fep_sub_steps: usize,
    /// Whether the index is investment-grade (`true` -> `CreditIndexIg`) or high-yield (`false` -> `CreditIndexSg`).
    pub investment_grade: bool,
}

impl CdsIndexOption {
    /// Evaluates the full Pedersen / O'Kane index option valuation and analytical vega (`CR04`).
    ///
    /// # Errors
    ///
    /// Propagates constituent curve, index valuation, or volatility lookup errors.
    pub fn valuation<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<CdsOptionValuation<T>> {
        if self.expiry_date <= context.valuation
            || self.expiry_date > self.underlying.schedule.effective_date
        {
            return Err(Error::InvalidSpecification(
                "CdsIndexOption requires valuation < expiry_date <= underlying.effective_date"
                    .into(),
            ));
        }
        let tau_exp = self.expiry_day_count.year_fraction(
            context.valuation,
            self.expiry_date,
            DayCountContext::default(),
        )?;
        let idx_val = self.underlying.valuation(market, context)?;
        let notional = self.underlying.notional;
        let fwd_rpv01 = idx_val.risky_annuity.clone() / T::from_f64(notional);
        if fwd_rpv01.value() <= 0.0 {
            return Err(Error::InvalidSpecification(
                "CdsIndexOption underlying forward RPV01 must be positive".into(),
            ));
        }
        let fwd_spread = idx_val.protection_leg.clone() / idx_val.risky_annuity.clone();
        let discount = market.discount(self.underlying.currency, self.underlying.currency)?;

        let mut fep_pv = T::from_f64(0.0);
        let mut avg_q_exp = T::from_f64(0.0);
        for c in &self.underlying.constituents {
            let surv = survival_curve(market, &c.credit)?;
            avg_q_exp = avg_q_exp + surv.value(self.expiry_date)? * T::from_f64(c.weight);
            if self.front_end_protection {
                let c_fep = front_end_protection_single_name(
                    surv.as_ref(),
                    discount.as_ref(),
                    context.valuation,
                    self.expiry_date,
                    notional * c.weight,
                    c.recovery_rate,
                    self.fep_sub_steps,
                )?;
                fep_pv = fep_pv + c_fep;
            }
        }
        let adj_fwd_spread = fwd_spread.clone() + fep_pv.clone() / idx_val.risky_annuity.clone();

        let k_eff = match self.strike {
            CdsOptionStrike::Spread(k) => {
                if !k.is_finite() || k <= 0.0 {
                    return Err(Error::InvalidSpecification(
                        "CdsIndexOption spread strike must be positive".into(),
                    ));
                }
                T::from_f64(k)
            }
            CdsOptionStrike::UpfrontPrice(p_clean) => {
                let df_exp = discount.value(self.expiry_date)?;
                let cond_rpv01 = fwd_rpv01.clone() / (df_exp * avg_q_exp);
                let k_val = T::from_f64(self.underlying.coupon)
                    + T::from_f64(1.0 - p_clean / 100.0) / cond_rpv01;
                if k_val.value() <= 0.0 {
                    return Err(Error::InvalidSpecification(
                        "CdsIndexOption upfront-price strike implies non-positive spread strike"
                            .into(),
                    ));
                }
                k_val
            }
        };

        let sigma = lookup_credit_spread_vol(market, &self.vol_id, tau_exp, k_eff.value())?;
        let opt_type = match self.underlying.side {
            ProtectionSide::Buyer => OptionType::Call,
            ProtectionSide::Seller => OptionType::Put,
        };
        let unit_opt = black_price(
            adj_fwd_spread.clone(),
            k_eff.clone(),
            T::from_f64(1.0),
            sigma.clone(),
            T::from_f64(tau_exp),
            opt_type,
        )?;
        let npv = idx_val.risky_annuity.clone() * unit_opt;
        let unit_vega = forward_option_vega(
            VolatilityModel::Black76,
            adj_fwd_spread.clone(),
            k_eff.clone(),
            T::from_f64(1.0),
            sigma.clone(),
            T::from_f64(tau_exp),
        )?;
        let spread_vega = idx_val.risky_annuity * unit_vega;

        Ok(CdsOptionValuation {
            forward_spread: fwd_spread,
            front_end_protection_pv: fep_pv,
            adjusted_forward_spread: adj_fwd_spread,
            forward_rpv01: fwd_rpv01,
            effective_strike_spread: k_eff,
            spread_volatility: sigma,
            npv,
            spread_vega,
        })
    }
}

impl Priceable for CdsIndexOption {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        Ok(PricingResult::new(self.valuation(market, context)?.npv))
    }
}

impl SaCcrDecomposable for CdsIndexOption {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let dc = DayCount::Act365F;
        let val = context.valuation;
        let s_years = dc
            .year_fraction(
                val,
                self.underlying.schedule.effective_date,
                DayCountContext::default(),
            )?
            .max(0.0);
        let e_years = dc
            .year_fraction(
                val,
                self.underlying.schedule.termination_date,
                DayCountContext::default(),
            )?
            .max(s_years + 1.0 / 365.0);
        let m_years = dc
            .year_fraction(val, self.expiry_date, DayCountContext::default())?
            .max(1.0 / 365.0);
        let sign = match self.underlying.side {
            ProtectionSide::Buyer => 1.0,
            ProtectionSide::Seller => -1.0,
        };
        let cq = if self.investment_grade {
            SaCcrCreditQuality::IndexInvestmentGrade
        } else {
            SaCcrCreditQuality::IndexSpeculativeGrade
        };
        let mtm = *self.price(market, context)?.pv();
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_owned(),
            asset_class: SaCcrAssetClass::CreditIndex,
            hedging_set: "CREDIT".into(),
            entity_or_subtype: self.index_name.clone(),
            credit_quality: Some(cq),
            notional: self.underlying.notional,
            supervisory_delta: 0.5 * sign,
            start_years: s_years,
            end_years: e_years,
            maturity_years: m_years,
            current_mtm: mtm,
        })
    }
}
