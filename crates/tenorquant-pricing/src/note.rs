//! Structured note wrapper combining principal redemption, funding/coupon leg, embedded
//! derivative [`Instrument`], issuer credit survival weighting, and mid-life [`ProductState`] (`PR01`).

use tenorquant_core::{Adjoint, Currency, Date, DenseDual, Dual, Dual2, Real};
use tenorquant_data::CurrencyPair;
use tenorquant_market::{CurveId, Market, Result, convert_to_quote};

use crate::{
    CashflowKind, CashflowRow, CashflowTable, GenericLeg, Instrument, InstrumentScalar, Priceable,
    PricingContext, PricingResult, ProductState,
};

/// Funded structured note (`PR01`) combining:
/// 1. Principal redemption (`principal * redemption_ratio`) on `maturity_date` when `state.alive`;
/// 2. Optional funding / deterministic / floating [`GenericLeg`];
/// 3. Optional embedded derivative [`Instrument`] (e.g. short FX put for a DCI, range accrual,
///    snowball, TARN, or callability option);
/// 4. Optional issuer survival-probability [`CurveId`] (`S(t) = curve.value(date)`) and
///    `issuer_recovery_rate` for risky structured-note valuation (`D(0, T)*S(0, T) + R * (1 - S(0, T))*D(0, T)`);
/// 5. Explicit mid-life [`ProductState`].
#[derive(Clone)]
pub struct Note {
    /// Note notional principal in `currency`.
    pub principal: f64,
    /// Note denomination currency.
    pub currency: Currency,
    /// Reporting / collateral currency.
    pub collateral: Currency,
    /// Issue / settlement date.
    pub issue_date: Date,
    /// Scheduled final maturity date.
    pub maturity_date: Date,
    /// Capital-protection / final principal redemption ratio (`1.0` = 100% par redemption).
    pub redemption_ratio: f64,
    /// Optional periodic coupon or funding leg.
    pub funding_leg: Option<GenericLeg>,
    /// Optional embedded derivative payoff (`+1` long by the note holder; wrap negated if short).
    pub embedded_derivative: Option<Instrument>,
    /// Optional issuer survival-probability curve ID (`S(t)`).
    pub issuer_survival_curve: Option<CurveId>,
    /// Recovery rate `R in [0, 1]` on principal if issuer defaults before maturity (`0.0` default).
    pub issuer_recovery_rate: f64,
    /// Mid-life lifecycle state (`alive`, `paid_to_date`, etc.).
    pub state: ProductState,
}

impl std::fmt::Debug for Note {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Note")
            .field("principal", &self.principal)
            .field("currency", &self.currency)
            .field("collateral", &self.collateral)
            .field("issue_date", &self.issue_date)
            .field("maturity_date", &self.maturity_date)
            .field("redemption_ratio", &self.redemption_ratio)
            .field("has_funding_leg", &self.funding_leg.is_some())
            .field(
                "has_embedded_derivative",
                &self.embedded_derivative.is_some(),
            )
            .field("issuer_survival_curve", &self.issuer_survival_curve)
            .field("issuer_recovery_rate", &self.issuer_recovery_rate)
            .field("state", &self.state)
            .finish()
    }
}

impl Note {
    /// Creates a par-redeeming (`redemption_ratio = 1.0`) active [`Note`].
    pub fn new(
        principal: f64,
        currency: Currency,
        collateral: Currency,
        issue_date: Date,
        maturity_date: Date,
    ) -> Self {
        Self {
            principal,
            currency,
            collateral,
            issue_date,
            maturity_date,
            redemption_ratio: 1.0,
            funding_leg: None,
            embedded_derivative: None,
            issuer_survival_curve: None,
            issuer_recovery_rate: 0.0,
            state: ProductState::new(),
        }
    }

    /// Sets the final principal redemption ratio (e.g. `1.0` for 100% principal protection, `0.0` for
    /// coupon-only or when principal is handled inside the embedded payoff).
    pub fn with_redemption_ratio(mut self, ratio: f64) -> Self {
        self.redemption_ratio = ratio;
        self
    }

    /// Attaches a periodic coupon or funding [`GenericLeg`].
    pub fn with_funding_leg(mut self, leg: GenericLeg) -> Self {
        self.funding_leg = Some(leg);
        self
    }

    /// Attaches an embedded derivative [`Instrument`].
    pub fn with_embedded_derivative(mut self, derivative: Instrument) -> Self {
        self.embedded_derivative = Some(derivative);
        self
    }

    /// Attaches an issuer survival curve (`S(t) = curve.value(date)`) and recovery rate.
    pub fn with_issuer_credit(mut self, survival_curve: CurveId, recovery_rate: f64) -> Self {
        self.issuer_survival_curve = Some(survival_curve);
        self.issuer_recovery_rate = recovery_rate;
        self
    }

    /// Sets the mid-life [`ProductState`].
    pub fn with_state(mut self, state: ProductState) -> Self {
        self.state = state;
        self
    }

    /// Evaluates the structured note PV for any [`InstrumentScalar`].
    ///
    /// # Errors
    ///
    /// Propagates curve, leg, embedded-instrument, or FX conversion errors.
    pub fn evaluate_pv<T: InstrumentScalar>(
        &self,
        market: &Market<T>,
        context: &PricingContext,
    ) -> Result<T> {
        if !self.state.alive || context.valuation >= self.maturity_date {
            return Ok(T::from_f64(0.0));
        }

        let disc = market.discount(self.currency, self.collateral)?;
        let df_mat = disc.value(self.maturity_date)?;
        let redemption_amt = self.principal * self.redemption_ratio;

        let mut pv_principal_ccy = if redemption_amt.abs() > 0.0 {
            match &self.issuer_survival_curve {
                Some(surv_id) => {
                    let surv = market.curve(surv_id)?;
                    let s_mat = surv.value(self.maturity_date)?;
                    let default_prob = T::from_f64(1.0) - s_mat.clone();
                    let recovery_leg =
                        T::from_f64(self.principal * self.issuer_recovery_rate) * default_prob;
                    (T::from_f64(redemption_amt) * s_mat + recovery_leg) * df_mat
                }
                None => T::from_f64(redemption_amt) * df_mat,
            }
        } else {
            T::from_f64(0.0)
        };

        if self.currency != self.collateral {
            let pair = CurrencyPair::new(self.currency, self.collateral)?;
            pv_principal_ccy =
                convert_to_quote(market, &pair, pv_principal_ccy, context.valuation)?;
        }

        let mut total = pv_principal_ccy;

        if let Some(leg) = &self.funding_leg {
            let eff_leg = match (&leg.survival_curve, &self.issuer_survival_curve) {
                (None, Some(surv_id)) => leg.clone().with_survival_curve(surv_id.clone()),
                _ => leg.clone(),
            };
            total = total + eff_leg.evaluate_pv(market, context)?;
        }

        if let Some(deriv) = &self.embedded_derivative {
            let deriv_res = deriv.price(market, context)?;
            let mut deriv_pv = deriv_res.pv().clone();
            if let Some(surv_id) = &self.issuer_survival_curve {
                let surv = market.curve(surv_id)?;
                deriv_pv = deriv_pv * surv.value(self.maturity_date)?;
            }
            total = total + deriv_pv;
        }

        Ok(total)
    }

    /// Generates a deterministic [`CashflowTable`] combining funding-leg rows, embedded-derivative
    /// valuation row (when present), and final principal redemption (`PR01`).
    ///
    /// # Errors
    ///
    /// Propagates curve, leg, embedded-instrument, or FX conversion errors.
    pub fn cashflow_table(
        &self,
        market: &Market<f64>,
        context: &PricingContext,
    ) -> Result<CashflowTable> {
        let mut rows = Vec::new();
        if let Some(leg) = &self.funding_leg {
            let eff_leg = match (&leg.survival_curve, &self.issuer_survival_curve) {
                (None, Some(surv_id)) => leg.clone().with_survival_curve(surv_id.clone()),
                _ => leg.clone(),
            };
            let table = eff_leg.cashflow_table(market, context)?;
            rows.extend(table.rows);
        }

        let realized = !self.state.alive || self.maturity_date <= context.valuation;
        let fx_mult = if self.currency == self.collateral {
            1.0
        } else {
            let pair = CurrencyPair::new(self.currency, self.collateral)?;
            convert_to_quote(market, &pair, 1.0, context.valuation)?
        };

        if let Some(deriv) = &self.embedded_derivative
            && !realized
        {
            let mut deriv_pv = *deriv.price(market, context)?.pv();
            let surv_wt = match &self.issuer_survival_curve {
                Some(surv_id) => market.curve(surv_id)?.value(self.maturity_date)?,
                None => 1.0,
            };
            deriv_pv *= surv_wt;
            let df_mat = market
                .discount(self.currency, self.collateral)?
                .value(self.maturity_date)?;
            rows.push(CashflowRow {
                payment_date: self.maturity_date,
                accrual_start: Some(self.issue_date),
                accrual_end: Some(self.maturity_date),
                fixing_date: None,
                currency: self.collateral,
                notional: self.principal,
                rate_or_factor: None,
                amount: if df_mat > 0.0 {
                    deriv_pv / df_mat
                } else {
                    deriv_pv
                },
                discount_factor: df_mat,
                present_value: deriv_pv,
                kind: CashflowKind::StructuredCoupon,
                is_realized: false,
            });
        }

        let redemption_amt = self.principal * self.redemption_ratio;
        if redemption_amt.abs() > 0.0 {
            let (eff_df, pv_red) = if realized {
                (0.0, 0.0)
            } else {
                let df_mat = market
                    .discount(self.currency, self.collateral)?
                    .value(self.maturity_date)?;
                match &self.issuer_survival_curve {
                    Some(surv_id) => {
                        let s_mat = market.curve(surv_id)?.value(self.maturity_date)?;
                        let pv_ccy = (redemption_amt * s_mat
                            + self.principal * self.issuer_recovery_rate * (1.0 - s_mat))
                            * df_mat;
                        (df_mat * s_mat, pv_ccy * fx_mult)
                    }
                    None => (df_mat, redemption_amt * df_mat * fx_mult),
                }
            };
            rows.push(CashflowRow {
                payment_date: self.maturity_date,
                accrual_start: None,
                accrual_end: None,
                fixing_date: None,
                currency: self.currency,
                notional: self.principal,
                rate_or_factor: Some(self.redemption_ratio),
                amount: redemption_amt,
                discount_factor: eff_df,
                present_value: pv_red,
                kind: CashflowKind::Redemption,
                is_realized: realized,
            });
        }
        rows.sort_by_key(|r| r.payment_date);
        Ok(CashflowTable::new(context.valuation, self.collateral, rows))
    }
}

impl Priceable for Note {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &PricingContext,
    ) -> Result<PricingResult<T>> {
        use std::any::Any;
        if let Some(m) = (market as &dyn Any).downcast_ref::<Market<f64>>() {
            let pv = self.evaluate_pv(m, context)?;
            return Ok(PricingResult::new(T::from_f64(pv)));
        }
        if let Some(m) = (market as &dyn Any).downcast_ref::<Market<Dual>>() {
            let pv = self.evaluate_pv(m, context)?;
            if let Some(out) = (&pv as &dyn Any).downcast_ref::<T>() {
                return Ok(PricingResult::new(out.clone()));
            }
        }
        if let Some(m) = (market as &dyn Any).downcast_ref::<Market<Dual2>>() {
            let pv = self.evaluate_pv(m, context)?;
            if let Some(out) = (&pv as &dyn Any).downcast_ref::<T>() {
                return Ok(PricingResult::new(out.clone()));
            }
        }
        if let Some(m) = (market as &dyn Any).downcast_ref::<Market<DenseDual>>() {
            let pv = self.evaluate_pv(m, context)?;
            if let Some(out) = (&pv as &dyn Any).downcast_ref::<T>() {
                return Ok(PricingResult::new(out.clone()));
            }
        }
        if let Some(m) = (market as &dyn Any).downcast_ref::<Market<Adjoint>>() {
            let pv = self.evaluate_pv(m, context)?;
            if let Some(out) = (&pv as &dyn Any).downcast_ref::<T>() {
                return Ok(PricingResult::new(out.clone()));
            }
        }
        Err(tenorquant_market::Error::TypeMismatch(
            "unsupported Real scalar on Note".into(),
        ))
    }
}
