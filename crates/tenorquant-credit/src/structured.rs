//! Structured credit products (`CR06`): Credit-Linked Notes (`CreditLinkedNote` with optional
//! issuer default risk and explicit wrong-way-risk diagnostics), $k$-th-to-default baskets
//! (`NthToDefaultBasket` via semi-analytic Gaussian copula order statistics and `PR03`/`CR05`
//! Monte Carlo default-time simulation), and synthetic CDS index tranches (`CdsIndexTranche`
//! under compound or base correlation).

use tenorquant_core::{
    Currency, Date, DayCount, DayCountContext, Diagnostic, Diagnostics, Real, Severity,
    diagnostic_code,
};
use tenorquant_market::{Curve, Error, Market, MarketContext, MarketObjectId, Result};
use tenorquant_pricing::{
    Priceable, PricingResult, SaCcrAssetClass, SaCcrCreditQuality, SaCcrDecomposable,
    SaCcrTradeAttributes,
};

use crate::{
    BaseCorrelationCurve, CdsIndex, CdsValuation, CopulaConstituent, CreditCurveKey,
    GaussianCopulaDefaultModel, HazardShiftedCurve, McDefaultValuation, OneFactorGaussianCopula,
    ProtectionSide, SURVIVAL_ROUTING_ID, SurvivalRoutingKind, survival_curve,
};

/// Diagnostic code emitted when pricing an uncollateralised [`CreditLinkedNote`] with independent
/// reference and issuer survival curves (`CR06`).
pub const CLN_INDEPENDENT_ISSUER_DIAGNOSTIC: &str =
    "credit.cln.independent-issuer-reference-hazard";

/// Valuation and model-risk diagnostics for a [`CreditLinkedNote`] (`CR06`).
#[derive(Debug, Clone, PartialEq)]
pub struct ClnValuation<T: Real> {
    /// Note present value in denomination currency.
    pub npv: T,
    /// Structured model-assumption diagnostics.
    pub diagnostics: Diagnostics,
}

/// Coupon formula for a [`CreditLinkedNote`] (`CR06`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ClnCouponKind {
    /// Fixed annual coupon rate $c$ (decimal).
    Fixed(f64),
    /// Risk-free forward rate plus credit spread $s$ (`(D(t_{q-1})/D(t_q) - 1)/tau_q + s`).
    FloatingSpread(f64),
}

/// Funded Credit-Linked Note (`CLN`) combining scheduled note coupons + principal redemption with
/// embedded credit protection on a reference entity and optional issuer default exposure (`CR06`).
#[derive(Debug, Clone)]
pub struct CreditLinkedNote {
    /// Reference credit entity whose default triggers early recovery redemption.
    pub reference_credit: CreditCurveKey,
    /// Reference obligation recovery rate $R_{\mathrm{ref}} \in [0, 1)$.
    pub reference_recovery: f64,
    /// Optional note-issuer credit entity and recovery rate `(issuer_key, issuer_recovery)` for
    /// uncollateralised bank-issued CLNs (`None` = collateralised SPV note).
    pub issuer_credit: Option<(CreditCurveKey, f64)>,
    /// Funded principal notional (`> 0`).
    pub notional: f64,
    /// Coupon specification (`Fixed` or `FloatingSpread`).
    pub coupon: ClnCouponKind,
    /// Strictly ascending accrual/payment boundary dates `[effective_date, ..., maturity_date]`.
    pub schedule_dates: Vec<Date>,
    /// Coupon accrual day-count convention.
    pub day_count: DayCount,
    /// Whether half-period accrued coupon is paid upon midpoint default.
    pub settles_accrual_on_default: bool,
    /// SA-CCR supervisory credit quality of the reference entity.
    pub saccr_credit_quality: SaCcrCreditQuality,
}

impl CreditLinkedNote {
    /// Prices the CLN in generic `T: Real` and emits explicit diagnostics when bilateral
    /// independent issuer-reference survival is used (`CR06`).
    ///
    /// # Errors
    ///
    /// Propagates curve lookup or invalid parameter errors.
    pub fn price_detailed<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<ClnValuation<T>> {
        if !self.notional.is_finite()
            || self.notional <= 0.0
            || !(0.0..1.0).contains(&self.reference_recovery)
            || self.schedule_dates.len() < 2
            || self.schedule_dates[0] < context.valuation
            || self.schedule_dates.windows(2).any(|w| w[0] >= w[1])
        {
            return Err(Error::InvalidSpecification(
                "CreditLinkedNote requires positive notional, valid recovery, and ascending schedule_dates >= valuation"
                    .into(),
            ));
        }
        let ccy = self.reference_credit.currency;
        let disc = market.discount(ccy, ccy)?;
        let ref_surv = survival_curve(market, &self.reference_credit)?;
        let iss_opt = match &self.issuer_credit {
            Some((iss_key, r_iss)) => {
                if !(0.0..1.0).contains(r_iss) {
                    return Err(Error::InvalidSpecification(
                        "CreditLinkedNote issuer recovery must lie in [0, 1)".into(),
                    ));
                }
                Some((survival_curve(market, iss_key)?, *r_iss))
            }
            None => None,
        };

        let n_dates = self.schedule_dates.len();
        let mut pv = T::from_f64(0.0);

        for q in 1..n_dates {
            let d0 = self.schedule_dates[q - 1];
            let d1 = self.schedule_dates[q];
            let dm = d0.add_days(d0.days_until(d1) / 2)?;
            let tau = self
                .day_count
                .year_fraction(d0, d1, DayCountContext::default())?;
            let df0 = disc.value(d0)?;
            let df1 = disc.value(d1)?;
            let dfm = disc.value(dm)?;

            let cpn_rate = match self.coupon {
                ClnCouponKind::Fixed(c) => T::from_f64(c),
                ClnCouponKind::FloatingSpread(s) => {
                    (df0 / df1.clone() - T::from_f64(1.0)) / T::from_f64(tau) + T::from_f64(s)
                }
            };
            let full_cpn = cpn_rate * T::from_f64(self.notional * tau);

            let q_ref_0 = ref_surv.value(d0)?;
            let q_ref_1 = ref_surv.value(d1)?;

            match &iss_opt {
                None => {
                    let dpd_ref = (q_ref_0 - q_ref_1.clone()).max(T::from_f64(0.0));
                    // Surviving coupon
                    pv = pv + full_cpn.clone() * df1 * q_ref_1;
                    // Default recovery + optional midpoint accrued coupon
                    let mut def_payoff = T::from_f64(self.notional * self.reference_recovery);
                    if self.settles_accrual_on_default {
                        def_payoff = def_payoff + full_cpn * T::from_f64(0.5);
                    }
                    pv = pv + def_payoff * dfm * dpd_ref;
                }
                Some((iss_surv, r_iss)) => {
                    let q_iss_0 = iss_surv.value(d0)?;
                    let q_iss_1 = iss_surv.value(d1)?;
                    let q_j0 = q_ref_0.clone() * q_iss_0.clone();
                    let q_j1 = q_ref_1.clone() * q_iss_1.clone();
                    let dpd_joint = (q_j0 - q_j1.clone()).max(T::from_f64(0.0));

                    // Attribute marginal default between reference entity and issuer
                    let d_ref = (q_ref_0 - q_ref_1).max(T::from_f64(0.0));
                    let d_iss = (q_iss_0 - q_iss_1).max(T::from_f64(0.0));
                    let sum_d = d_ref.clone() + d_iss.clone();
                    let w_ref = if sum_d.value() > 1e-15 {
                        d_ref / sum_d
                    } else {
                        T::from_f64(0.5)
                    };
                    let eff_rec = w_ref.clone() * T::from_f64(self.reference_recovery)
                        + (T::from_f64(1.0) - w_ref) * T::from_f64(*r_iss);

                    pv = pv + full_cpn.clone() * df1 * q_j1;
                    let mut def_payoff = eff_rec * T::from_f64(self.notional);
                    if self.settles_accrual_on_default {
                        def_payoff = def_payoff + full_cpn * T::from_f64(0.5);
                    }
                    pv = pv + def_payoff * dfm * dpd_joint;
                }
            }
        }

        // Principal redemption at final maturity conditional on survival
        let d_mat = self.schedule_dates[n_dates - 1];
        let df_mat = disc.value(d_mat)?;
        let q_mat = match &iss_opt {
            None => ref_surv.value(d_mat)?,
            Some((iss_surv, _)) => ref_surv.value(d_mat)? * iss_surv.value(d_mat)?,
        };
        pv = pv + df_mat * q_mat * T::from_f64(self.notional);

        let mut diagnostics = Diagnostics::new();
        if self.issuer_credit.is_some() {
            diagnostics.add(Diagnostic::new(
                Severity::Info,
                diagnostic_code(CLN_INDEPENDENT_ISSUER_DIAGNOSTIC)?,
                "CreditLinkedNote valued under independent issuer and reference hazard processes (zero wrong-way correlation)",
                None,
            ));
        }
        Ok(ClnValuation {
            npv: pv,
            diagnostics,
        })
    }
}

impl Priceable for CreditLinkedNote {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        Ok(PricingResult::new(
            self.price_detailed(market, context)?.npv,
        ))
    }
}

impl SaCcrDecomposable for CreditLinkedNote {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let dc = DayCount::Act365F;
        let val = context.valuation;
        let first = *self
            .schedule_dates
            .first()
            .ok_or_else(|| Error::InvalidSpecification("empty CLN schedule".into()))?;
        let last = *self
            .schedule_dates
            .last()
            .ok_or_else(|| Error::InvalidSpecification("empty CLN schedule".into()))?;
        let s_years = dc
            .year_fraction(val, first.max(val), DayCountContext::default())?
            .max(0.0);
        let e_years = dc
            .year_fraction(val, last, DayCountContext::default())?
            .max(s_years + 1.0 / 365.0);
        let mtm = *self.price(market, context)?.pv();
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_owned(),
            asset_class: SaCcrAssetClass::CreditSingleName,
            hedging_set: "CREDIT".into(),
            entity_or_subtype: self.reference_credit.entity.as_str().to_owned(),
            credit_quality: Some(self.saccr_credit_quality),
            notional: self.notional,
            supervisory_delta: -1.0,
            start_years: s_years,
            end_years: e_years,
            maturity_years: e_years,
            current_mtm: mtm,
        })
    }
}

/// $k$-th-to-default credit basket swap (`1st-to-default` for `k = 1`, `2nd-to-default` for `k = 2`, etc.) (`CR06`).
#[derive(Debug, Clone)]
pub struct NthToDefaultBasket {
    /// Basket label (used for SA-CCR hedging-set attribution).
    pub basket_id: String,
    /// Ordered basket constituents (`len >= k`).
    pub constituents: Vec<CopulaConstituent>,
    /// Default order $k \ge 1$ triggering protection settlement and contract termination.
    pub k: usize,
    /// Pairwise 1-factor Gaussian copula correlation $\rho \in [0, 0.9995]$.
    pub correlation: f64,
    /// Protected basket notional (`> 0`).
    pub notional: f64,
    /// Running annual coupon spread in decimal units.
    pub coupon: f64,
    /// Settlement and discounting currency.
    pub currency: Currency,
    /// Strictly ascending accrual/payment boundary dates `[effective_date, ..., maturity_date]`.
    pub schedule_dates: Vec<Date>,
    /// Premium accrual day-count convention.
    pub day_count: DayCount,
    /// Protection Buyer (`+1`) or Seller (`-1`).
    pub side: ProtectionSide,
    /// Semi-analytic Gaussian copula configuration.
    pub copula: OneFactorGaussianCopula,
}

impl NthToDefaultBasket {
    /// Semi-analytic Hull & White (2004) valuation parameterised by a generic correlation `rho: T`
    /// so both survival-curve sensitivities (`CS01`) and correlation sensitivities ($\partial \mathrm{PV} / \partial \rho$)
    /// differentiate cleanly in `Dual` and `Adjoint` (`CR06`).
    ///
    /// # Errors
    ///
    /// Propagates constituent survival-curve, discount-curve, or copula errors.
    pub fn valuation_with_correlation<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
        rho: T,
    ) -> Result<CdsValuation<T>> {
        let m = self.constituents.len();
        if m == 0
            || self.k == 0
            || self.k > m
            || !self.notional.is_finite()
            || self.notional <= 0.0
            || !self.coupon.is_finite()
            || self.coupon < 0.0
            || self.schedule_dates.len() < 2
            || self.schedule_dates[0] < context.valuation
            || self.schedule_dates.windows(2).any(|w| w[0] >= w[1])
        {
            return Err(Error::InvalidSpecification(
                "NthToDefaultBasket requires 1 <= k <= constituents.len(), positive notional, and ascending schedule_dates >= valuation"
                    .into(),
            ));
        }

        let disc = market.discount(self.currency, self.currency)?;
        let surv_curves: Vec<_> = self
            .constituents
            .iter()
            .map(|c| survival_curve(market, &c.credit))
            .collect::<Result<Vec<_>>>()?;

        let n_dates = self.schedule_dates.len();
        let mut basket_surv = Vec::with_capacity(n_dates);
        let mut marginal_surv: Vec<Vec<T>> = Vec::with_capacity(n_dates);

        for &d in &self.schedule_dates {
            let mut q_vec = Vec::with_capacity(m);
            let mut p_vec = Vec::with_capacity(m);
            for sc in &surv_curves {
                let q = sc.value(d)?;
                p_vec.push((T::from_f64(1.0) - q.clone()).max(T::from_f64(0.0)));
                q_vec.push(q);
            }
            let b_surv = if d <= context.valuation {
                T::from_f64(1.0)
            } else {
                self.copula
                    .fewer_than_k_defaults_prob(&p_vec, rho.clone(), self.k)?
            };
            basket_surv.push(b_surv);
            marginal_surv.push(q_vec);
        }

        let mut protection = T::from_f64(0.0);
        let mut annuity = T::from_f64(0.0);

        for q in 1..n_dates {
            let d0 = self.schedule_dates[q - 1];
            let d1 = self.schedule_dates[q];
            let dm = d0.add_days(d0.days_until(d1) / 2)?;
            let dt = self
                .day_count
                .year_fraction(d0, d1, DayCountContext::default())?;
            let df_end = disc.value(d1)?;
            let df_mid = disc.value(dm)?;

            let dpd_k = (basket_surv[q - 1].clone() - basket_surv[q].clone()).max(T::from_f64(0.0));

            // Marginal hazard-weighted LGD across constituents (reduces identically to 1 - R for homogeneous recovery)
            let mut weighted_lgd_num = T::from_f64(0.0);
            let mut sum_dp = T::from_f64(0.0);
            for (i, c) in self.constituents.iter().enumerate() {
                let dpi = (marginal_surv[q - 1][i].clone() - marginal_surv[q][i].clone())
                    .max(T::from_f64(0.0));
                weighted_lgd_num =
                    weighted_lgd_num + dpi.clone() * T::from_f64(1.0 - c.recovery_rate);
                sum_dp = sum_dp + dpi;
            }
            let eff_lgd = if sum_dp.value() > 1e-15 {
                weighted_lgd_num / sum_dp
            } else {
                T::from_f64(1.0 - self.constituents[0].recovery_rate)
            };

            protection =
                protection + dpd_k.clone() * eff_lgd * df_mid.clone() * T::from_f64(self.notional);
            annuity = annuity
                + (basket_surv[q].clone() * df_end + dpd_k * df_mid * T::from_f64(0.5))
                    * T::from_f64(self.notional * dt);
        }

        let premium = annuity.clone() * T::from_f64(self.coupon);
        let sign = match self.side {
            ProtectionSide::Buyer => 1.0,
            ProtectionSide::Seller => -1.0,
        };
        let npv = (protection.clone() - premium.clone()) * T::from_f64(sign);

        Ok(CdsValuation {
            premium_leg: premium,
            protection_leg: protection,
            risky_annuity: annuity,
            npv,
        })
    }

    /// Evaluates the semi-analytic valuation at `self.correlation`.
    ///
    /// # Errors
    ///
    /// Propagates errors from [`Self::valuation_with_correlation`].
    pub fn valuation<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<CdsValuation<T>> {
        self.valuation_with_correlation(market, context, T::from_f64(self.correlation))
    }

    /// Fair running spread `protection_leg / risky_annuity` in decimal annual units.
    ///
    /// # Errors
    ///
    /// Propagates valuation errors.
    pub fn fair_spread<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        let v = self.valuation(market, context)?;
        Ok(v.protection_leg / v.risky_annuity)
    }

    /// Prices the $k$-th-to-default basket by correlated default-time Monte Carlo (`CR05` / `CR06`),
    /// returning both point estimates and explicit Monte Carlo `standard_error`.
    ///
    /// # Errors
    ///
    /// Propagates simulation or discount-curve errors.
    pub fn price_mc(
        &self,
        mc_model: &GaussianCopulaDefaultModel,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<McDefaultValuation> {
        let paths_tau =
            mc_model.simulate_default_times(&self.constituents, market, context.valuation)?;
        let disc = market.discount(self.currency, self.currency)?;
        let dc = DayCount::Act365F;
        let grid_t: Vec<f64> = self
            .schedule_dates
            .iter()
            .map(|&d| dc.year_fraction(context.valuation, d, DayCountContext::default()))
            .collect::<tenorquant_core::Result<Vec<_>>>()?;
        let grid_df: Vec<f64> = self
            .schedule_dates
            .iter()
            .map(|&d| disc.value(d))
            .collect::<Result<Vec<_>>>()?;
        let t_mat = *grid_t.last().unwrap_or(&0.0);
        let sign = match self.side {
            ProtectionSide::Buyer => 1.0,
            ProtectionSide::Seller => -1.0,
        };

        let n_paths = paths_tau.len();
        let mut sum_prot = 0.0_f64;
        let mut sum_ann = 0.0_f64;
        let mut sum_npv = 0.0_f64;
        let mut sum_npv_sq = 0.0_f64;

        for row in &paths_tau {
            let mut indexed: Vec<(f64, usize)> =
                row.iter().enumerate().map(|(i, &t)| (t, i)).collect();
            indexed.sort_by(|a, b| a.0.total_cmp(&b.0));
            let (tau_k, name_k) = indexed[self.k - 1];

            let mut path_prot = 0.0_f64;
            let mut path_ann = 0.0_f64;

            for q in 1..self.schedule_dates.len() {
                let t0 = grid_t[q - 1];
                let t1 = grid_t[q];
                let dt = t1 - t0;
                if tau_k > t1 {
                    path_ann += self.notional * dt * grid_df[q];
                } else if tau_k > t0 && tau_k <= t_mat {
                    let d_def = context.valuation.add_days((tau_k * 365.0).round() as i32)?;
                    let df_def = disc.value(d_def)?;
                    let lgd = 1.0 - self.constituents[name_k].recovery_rate;
                    path_prot += self.notional * lgd * df_def;
                    path_ann += self.notional * (tau_k - t0) * df_def;
                    break;
                }
            }

            let path_npv = sign * (path_prot - self.coupon * path_ann);
            sum_prot += path_prot;
            sum_ann += path_ann;
            sum_npv += path_npv;
            sum_npv_sq += path_npv * path_npv;
        }

        let inv_n = 1.0 / (n_paths as f64);
        let prot_pv = sum_prot * inv_n;
        let ann_pv = sum_ann * inv_n;
        let npv = sum_npv * inv_n;
        let var =
            ((sum_npv_sq - (sum_npv * sum_npv) * inv_n) / ((n_paths - 1).max(1) as f64)).max(0.0);
        let se = (var * inv_n).sqrt();

        Ok(McDefaultValuation {
            protection_pv: prot_pv,
            risky_annuity_pv: ann_pv,
            fair_spread: prot_pv / ann_pv.max(1e-16),
            npv,
            standard_error: se,
        })
    }
}

impl Priceable for NthToDefaultBasket {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        Ok(PricingResult::new(self.valuation(market, context)?.npv))
    }
}

impl SaCcrDecomposable for NthToDefaultBasket {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let dc = DayCount::Act365F;
        let val = context.valuation;
        let first = *self
            .schedule_dates
            .first()
            .ok_or_else(|| Error::InvalidSpecification("empty basket schedule".into()))?;
        let last = *self
            .schedule_dates
            .last()
            .ok_or_else(|| Error::InvalidSpecification("empty basket schedule".into()))?;
        let s_years = dc
            .year_fraction(val, first.max(val), DayCountContext::default())?
            .max(0.0);
        let e_years = dc
            .year_fraction(val, last, DayCountContext::default())?
            .max(s_years + 1.0 / 365.0);
        let sign = match self.side {
            ProtectionSide::Buyer => 1.0,
            ProtectionSide::Seller => -1.0,
        };
        let mtm = *self.price(market, context)?.pv();
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_owned(),
            asset_class: SaCcrAssetClass::CreditIndex,
            hedging_set: "CREDIT".into(),
            entity_or_subtype: self.basket_id.clone(),
            credit_quality: Some(SaCcrCreditQuality::IndexSpeculativeGrade),
            notional: self.notional,
            supervisory_delta: sign,
            start_years: s_years,
            end_years: e_years,
            maturity_years: e_years,
            current_mtm: mtm,
        })
    }
}

/// Correlation specification for [`CdsIndexTranche`] (`CR06`).
#[derive(Debug, Clone)]
pub enum TrancheCorrelationSpec {
    /// Single tranche compound correlation $\rho \in [0, 0.9995]$.
    Compound(f64),
    /// Calibrated or user-supplied base-correlation curve $\rho_{\mathrm{base}}(K)$.
    BaseCurve(BaseCorrelationCurve<f64>),
}

/// Valuation breakdown for a synthetic [`CdsIndexTranche`] (`CR06`).
#[derive(Debug, Clone, PartialEq)]
pub struct TrancheValuation<T: Real> {
    /// Discounted tranche protection leg PV (before Buyer/Seller sign).
    pub protection_leg: T,
    /// Discounted tranche risky annuity PV for unit (`1.0`) annual coupon (scaled by `notional`).
    pub risky_annuity: T,
    /// Discounted running-coupon leg PV (`running_coupon * risky_annuity`).
    pub running_premium_leg: T,
    /// Upfront fee amount (`upfront_fee_fraction * notional`, paid by protection buyer at settlement).
    pub upfront_fee_amount: T,
    /// Net present value in contract protection direction (`Buyer`: `Prot - Running - Upfront`).
    pub npv: T,
    /// Fair running spread (`protection_leg / risky_annuity`) at zero upfront.
    pub fair_spread: T,
    /// Fair upfront fraction (`(protection_leg - running_premium_leg) / notional`) at fixed `running_coupon`.
    pub fair_upfront_fraction: T,
}

/// Synthetic CDS index tranche (`CDX` / `iTraxx` equity, mezzanine, senior, or super-senior) (`CR06`).
#[derive(Debug, Clone)]
pub struct CdsIndexTranche {
    /// Index family/series label.
    pub index_name: String,
    /// Underlying index constituents (`weights` summing to `1.0`).
    pub constituents: Vec<CopulaConstituent>,
    /// Attachment point $K_1 \in [0, 1)$.
    pub attach: f64,
    /// Detachment point $K_2 \in (K_1, 1]$.
    pub detach: f64,
    /// Tranche protected notional (`> 0`).
    pub notional: f64,
    /// Contractual running coupon in decimal annual units (e.g. `0.0500` for equity, `0.0100` for mezz/senior).
    pub running_coupon: f64,
    /// Contractual upfront fee as a fraction of `notional` (`0.0` when quoted pure running or before settlement).
    pub upfront_fee_fraction: f64,
    /// Currency of the tranche.
    pub currency: Currency,
    /// Strictly ascending accrual/payment boundary dates `[effective_date, ..., maturity_date]`.
    pub schedule_dates: Vec<Date>,
    /// Premium accrual day-count convention.
    pub day_count: DayCount,
    /// Protection Buyer (`+1`) or Seller (`-1`).
    pub side: ProtectionSide,
    /// Gaussian copula engine.
    pub copula: OneFactorGaussianCopula,
    /// Correlation specification (`Compound` or `BaseCurve`).
    pub correlation: TrancheCorrelationSpec,
}

impl CdsIndexTranche {
    /// Evaluates the tranche under a scalar-generic compound correlation `rho: T` (enabling `Dual`
    /// and `Adjoint` differentiation wrt both survival nodes and correlation `rho`).
    ///
    /// # Errors
    ///
    /// Propagates curve or copula validation errors.
    pub fn valuation_compound<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
        rho: T,
    ) -> Result<TrancheValuation<T>> {
        self.validate_common(context)?;
        let disc = market.discount(self.currency, self.currency)?;
        let surv_curves: Vec<_> = self
            .constituents
            .iter()
            .map(|c| survival_curve(market, &c.credit))
            .collect::<Result<Vec<_>>>()?;
        let lgds: Vec<f64> = self
            .constituents
            .iter()
            .map(|c| 1.0 - c.recovery_rate)
            .collect();
        let weights: Vec<f64> = self.constituents.iter().map(|c| c.weight).collect();

        let n_dates = self.schedule_dates.len();
        let mut el_grid = Vec::with_capacity(n_dates);
        el_grid.push(T::from_f64(0.0));
        for &d in &self.schedule_dates[1..] {
            let mut probs = Vec::with_capacity(surv_curves.len());
            for sc in &surv_curves {
                probs.push((T::from_f64(1.0) - sc.value(d)?).max(T::from_f64(0.0)));
            }
            el_grid.push(self.copula.expected_tranche_loss(
                &probs,
                &lgds,
                &weights,
                rho.clone(),
                self.attach,
                self.detach,
            )?);
        }
        self.assemble_tranche_legs(&el_grid, disc.as_ref())
    }

    /// Evaluates the tranche using its configured [`TrancheCorrelationSpec`] (`Compound` or `BaseCurve`).
    ///
    /// # Errors
    ///
    /// Propagates curve or copula errors.
    pub fn valuation_generic<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<TrancheValuation<T>> {
        match &self.correlation {
            TrancheCorrelationSpec::Compound(rho) => {
                self.valuation_compound(market, context, T::from_f64(*rho))
            }
            TrancheCorrelationSpec::BaseCurve(base_f64) => {
                self.validate_common(context)?;
                let lifted = BaseCorrelationCurve::new(
                    base_f64.detachments().to_vec(),
                    base_f64
                        .correlations()
                        .iter()
                        .map(|&r| T::from_f64(r))
                        .collect(),
                )?;
                let disc = market.discount(self.currency, self.currency)?;
                let surv_curves: Vec<_> = self
                    .constituents
                    .iter()
                    .map(|c| survival_curve(market, &c.credit))
                    .collect::<Result<Vec<_>>>()?;
                let lgds: Vec<f64> = self
                    .constituents
                    .iter()
                    .map(|c| 1.0 - c.recovery_rate)
                    .collect();
                let weights: Vec<f64> = self.constituents.iter().map(|c| c.weight).collect();

                let n_dates = self.schedule_dates.len();
                let mut el_grid = Vec::with_capacity(n_dates);
                el_grid.push(T::from_f64(0.0));
                for &d in &self.schedule_dates[1..] {
                    let mut probs = Vec::with_capacity(surv_curves.len());
                    for sc in &surv_curves {
                        probs.push((T::from_f64(1.0) - sc.value(d)?).max(T::from_f64(0.0)));
                    }
                    el_grid.push(lifted.expected_tranche_loss(
                        &self.copula,
                        &probs,
                        &lgds,
                        &weights,
                        self.attach,
                        self.detach,
                    )?);
                }
                self.assemble_tranche_legs(&el_grid, disc.as_ref())
            }
        }
    }

    /// Computes market-standard tranche `index_delta` = $\Delta V_{\mathrm{tranche}} / \Delta V_{\mathrm{index}}$
    /// for a unit-notional index hedge under a parallel `1bp` hazard-rate shift across all constituents (`CR06`).
    ///
    /// # Errors
    ///
    /// Propagates valuation or routing errors.
    pub fn index_delta(
        &self,
        market: &Market<f64>,
        context: &MarketContext,
        reference_index: &CdsIndex,
    ) -> Result<f64> {
        let base_tr = self.valuation_generic(market, context)?.npv;
        let base_ix = reference_index.valuation(market, context)?.npv;

        let routing_id = MarketObjectId::<SurvivalRoutingKind>::new(SURVIVAL_ROUTING_ID)?;
        let routing = market.get(&routing_id)?;
        let mut builder = market.to_builder();
        let bump = 1e-4_f64;

        for c in &self.constituents {
            let cid = routing.curve_id(&c.credit)?.clone();
            let base_c = market.curve(&cid)?;
            let shifted = std::sync::Arc::new(HazardShiftedCurve::new(base_c, bump)?);
            builder = builder.replace_curve(cid, shifted);
        }
        let bumped_mkt = builder.build()?;
        let up_tr = self.valuation_generic(&bumped_mkt, context)?.npv;
        let up_ix = reference_index.valuation(&bumped_mkt, context)?.npv;
        let d_ix = up_ix - base_ix;
        if d_ix.abs() <= 1e-12 {
            return Err(Error::InvalidSpecification(
                "reference index has zero hazard sensitivity in index_delta".into(),
            ));
        }
        Ok(((up_tr - base_tr) / self.notional) / (d_ix / reference_index.notional))
    }

    fn validate_common(&self, context: &MarketContext) -> Result<()> {
        if self.constituents.is_empty()
            || !self.notional.is_finite()
            || self.notional <= 0.0
            || !self.attach.is_finite()
            || !self.detach.is_finite()
            || self.attach < 0.0
            || self.detach <= self.attach
            || self.detach > 1.0
            || self.schedule_dates.len() < 2
            || self.schedule_dates[0] < context.valuation
            || self.schedule_dates.windows(2).any(|w| w[0] >= w[1])
        {
            return Err(Error::InvalidSpecification(
                "CdsIndexTranche requires valid [attach, detach] in [0, 1], positive notional, and ascending schedule_dates >= valuation"
                    .into(),
            ));
        }
        Ok(())
    }

    fn assemble_tranche_legs<T: Real>(
        &self,
        el_grid: &[T],
        disc: &dyn Curve<T>,
    ) -> Result<TrancheValuation<T>> {
        let width = self.detach - self.attach;
        let mut prot = T::from_f64(0.0);
        let mut ann = T::from_f64(0.0);

        for q in 1..self.schedule_dates.len() {
            let d0 = self.schedule_dates[q - 1];
            let d1 = self.schedule_dates[q];
            let dm = d0.add_days(d0.days_until(d1) / 2)?;
            let dt = self
                .day_count
                .year_fraction(d0, d1, DayCountContext::default())?;
            let df_end = disc.value(d1)?;
            let df_mid = disc.value(dm)?;

            let frac_prev = el_grid[q - 1].clone() / T::from_f64(width);
            let frac_curr = el_grid[q].clone() / T::from_f64(width);
            let d_frac = (frac_curr.clone() - frac_prev.clone()).max(T::from_f64(0.0));
            let surv_prev = (T::from_f64(1.0) - frac_prev).max(T::from_f64(0.0));
            let surv_curr = (T::from_f64(1.0) - frac_curr).max(T::from_f64(0.0));

            prot = prot + d_frac * df_mid.clone() * T::from_f64(self.notional);
            ann = ann
                + (surv_curr.clone() * df_end
                    + (surv_prev - surv_curr).max(T::from_f64(0.0)) * df_mid * T::from_f64(0.5))
                    * T::from_f64(self.notional * dt);
        }

        let running_prem = ann.clone() * T::from_f64(self.running_coupon);
        let upfront_amt = T::from_f64(self.upfront_fee_fraction * self.notional);
        let sign = match self.side {
            ProtectionSide::Buyer => 1.0,
            ProtectionSide::Seller => -1.0,
        };
        let npv = (prot.clone() - running_prem.clone() - upfront_amt.clone()) * T::from_f64(sign);
        let fair_spread = prot.clone() / ann.clone();
        let fair_upfront_fraction =
            (prot.clone() - running_prem.clone()) / T::from_f64(self.notional);

        Ok(TrancheValuation {
            protection_leg: prot,
            risky_annuity: ann,
            running_premium_leg: running_prem,
            upfront_fee_amount: upfront_amt,
            npv,
            fair_spread,
            fair_upfront_fraction,
        })
    }
}

impl Priceable for CdsIndexTranche {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        Ok(PricingResult::new(
            self.valuation_generic(market, context)?.npv,
        ))
    }
}

impl SaCcrDecomposable for CdsIndexTranche {
    fn saccr_attributes(
        &self,
        trade_id: &str,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<SaCcrTradeAttributes> {
        let dc = DayCount::Act365F;
        let val = context.valuation;
        let first = *self
            .schedule_dates
            .first()
            .ok_or_else(|| Error::InvalidSpecification("empty tranche schedule".into()))?;
        let last = *self
            .schedule_dates
            .last()
            .ok_or_else(|| Error::InvalidSpecification("empty tranche schedule".into()))?;
        let s_years = dc
            .year_fraction(val, first.max(val), DayCountContext::default())?
            .max(0.0);
        let e_years = dc
            .year_fraction(val, last, DayCountContext::default())?
            .max(s_years + 1.0 / 365.0);
        let sign = match self.side {
            ProtectionSide::Buyer => 1.0,
            ProtectionSide::Seller => -1.0,
        };
        // BCBS 279 MAR / CRE52.57 supervisory delta for CDO tranches:
        // delta = +/- 15 / ((1 + 14 * A) * (1 + 14 * D))
        let mag = 15.0 / ((1.0 + 14.0 * self.attach) * (1.0 + 14.0 * self.detach));
        let mtm = *self.price(market, context)?.pv();
        Ok(SaCcrTradeAttributes {
            trade_id: trade_id.to_owned(),
            asset_class: SaCcrAssetClass::CreditIndex,
            hedging_set: "CREDIT".into(),
            entity_or_subtype: self.index_name.clone(),
            credit_quality: Some(SaCcrCreditQuality::IndexInvestmentGrade),
            notional: self.notional,
            supervisory_delta: sign * mag,
            start_years: s_years,
            end_years: e_years,
            maturity_years: e_years,
            current_mtm: mtm,
        })
    }
}
