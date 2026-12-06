//! Asset-neutral coupon periods and generic cashflow legs (`PR01`).

use std::sync::Arc;

use tenorquant_core::{Adjoint, Currency, Date, DenseDual, Dual, Dual2, Real};
use tenorquant_data::CurrencyPair;
use tenorquant_market::{CurveId, Market, Result, convert_to_quote};

use crate::{
    CashflowKind, CashflowRow, CashflowTable, InstrumentScalar, Priceable, PricingContext,
    PricingResult,
};

/// Asset-neutral projected rate or index payoff over a coupon period (`PR01`).
///
/// Object-safe over TenorQuant's five supported [`InstrumentScalar`] types so [`GenericLeg`] can
/// hold heterogeneous floating/CMS/inflation coupons without depending on asset-class crates.
pub trait ProjectedCoupon: Send + Sync {
    /// Optional fixing / observation date associated with this coupon.
    fn fixing_date(&self) -> Option<Date> {
        None
    }

    /// Projects the annualized coupon rate in `f64`.
    ///
    /// # Errors
    ///
    /// Propagates market or fixing lookup errors.
    fn project_f64(&self, market: &Market<f64>, context: &PricingContext) -> Result<f64>;

    /// Projects the annualized coupon rate in [`Dual`].
    ///
    /// # Errors
    ///
    /// Propagates market or fixing lookup errors.
    fn project_dual(&self, market: &Market<Dual>, context: &PricingContext) -> Result<Dual>;

    /// Projects the annualized coupon rate in [`Dual2`].
    ///
    /// # Errors
    ///
    /// Propagates market or fixing lookup errors.
    fn project_dual2(&self, market: &Market<Dual2>, context: &PricingContext) -> Result<Dual2>;

    /// Projects the annualized coupon rate in [`DenseDual`].
    ///
    /// # Errors
    ///
    /// Propagates market or fixing lookup errors.
    fn project_dense_dual(
        &self,
        market: &Market<DenseDual>,
        context: &PricingContext,
    ) -> Result<DenseDual>;

    /// Projects the annualized coupon rate in [`Adjoint`].
    ///
    /// # Errors
    ///
    /// Propagates market or fixing lookup errors.
    fn project_adjoint(
        &self,
        market: &Market<Adjoint>,
        context: &PricingContext,
    ) -> Result<Adjoint>;
}

/// Simple forward-rate coupon projecting `(P(t_0)/P(t_1) - 1) / tau` from a projection [`CurveId`].
#[derive(Debug, Clone)]
pub struct CurveForwardCoupon {
    /// Forward projection curve identifier.
    pub projection_curve: CurveId,
    /// Fixing date.
    pub fixing_date: Date,
    /// Accrual / forward start date.
    pub start_date: Date,
    /// Accrual / forward end date.
    pub end_date: Date,
    /// Day-count year fraction `tau > 0`.
    pub year_fraction: f64,
}

impl CurveForwardCoupon {
    fn eval<T: Real>(&self, market: &Market<T>) -> Result<T> {
        let curve = market.curve(&self.projection_curve)?;
        if self.fixing_date <= curve.valuation_date()
            && let Ok(idx) = tenorquant_data::IndexId::new(self.projection_curve.as_str())
            && let Some(fix) = market.fixings().get(&idx, self.fixing_date)
        {
            return Ok(T::from_f64(fix.value));
        }
        let df_start = curve.value(self.start_date)?;
        let df_end = curve.value(self.end_date)?;
        Ok((df_start / df_end - T::from_f64(1.0)) / T::from_f64(self.year_fraction))
    }
}

impl ProjectedCoupon for CurveForwardCoupon {
    fn fixing_date(&self) -> Option<Date> {
        Some(self.fixing_date)
    }

    fn project_f64(&self, market: &Market<f64>, _context: &PricingContext) -> Result<f64> {
        self.eval(market)
    }

    fn project_dual(&self, market: &Market<Dual>, _context: &PricingContext) -> Result<Dual> {
        self.eval(market)
    }

    fn project_dual2(&self, market: &Market<Dual2>, _context: &PricingContext) -> Result<Dual2> {
        self.eval(market)
    }

    fn project_dense_dual(
        &self,
        market: &Market<DenseDual>,
        _context: &PricingContext,
    ) -> Result<DenseDual> {
        self.eval(market)
    }

    fn project_adjoint(
        &self,
        market: &Market<Adjoint>,
        _context: &PricingContext,
    ) -> Result<Adjoint> {
        self.eval(market)
    }
}

fn dispatch_coupon<T: InstrumentScalar>(
    coupon: &dyn ProjectedCoupon,
    market: &Market<T>,
    context: &PricingContext,
) -> Result<T> {
    T::eval_projected_coupon(coupon, market, context)
}

/// One scheduled period or notional flow on a [`GenericLeg`] (`PR01`).
#[derive(Clone)]
pub enum LegPeriod {
    /// Deterministic fixed-rate coupon `notional * fixed_rate * year_fraction`.
    FixedCoupon {
        /// Accrual start date.
        accrual_start: Date,
        /// Accrual end date.
        accrual_end: Date,
        /// Cash payment date.
        payment_date: Date,
        /// Period notional.
        notional: f64,
        /// Annualized fixed rate.
        fixed_rate: f64,
        /// Day-count year fraction.
        year_fraction: f64,
    },
    /// Projected coupon `notional * (gearing * r + spread) * year_fraction`.
    Projected {
        /// Accrual start date.
        accrual_start: Date,
        /// Accrual end date.
        accrual_end: Date,
        /// Cash payment date.
        payment_date: Date,
        /// Period notional.
        notional: f64,
        /// Day-count year fraction.
        year_fraction: f64,
        /// Multiplicative gearing on the projected rate (usually `1.0`).
        gearing: f64,
        /// Additive spread over the geared rate.
        spread: f64,
        /// Projected rate implementation.
        coupon: Arc<dyn ProjectedCoupon>,
    },
    /// Deterministic notional or fee flow paid on `payment_date`.
    NotionalExchange {
        /// Cash payment date.
        payment_date: Date,
        /// Signed cashflow amount.
        amount: f64,
    },
}

impl std::fmt::Debug for LegPeriod {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::FixedCoupon {
                payment_date,
                notional,
                fixed_rate,
                ..
            } => f
                .debug_struct("FixedCoupon")
                .field("payment_date", payment_date)
                .field("notional", notional)
                .field("fixed_rate", fixed_rate)
                .finish(),
            Self::Projected {
                payment_date,
                notional,
                gearing,
                spread,
                ..
            } => f
                .debug_struct("Projected")
                .field("payment_date", payment_date)
                .field("notional", notional)
                .field("gearing", gearing)
                .field("spread", spread)
                .finish(),
            Self::NotionalExchange {
                payment_date,
                amount,
            } => f
                .debug_struct("NotionalExchange")
                .field("payment_date", payment_date)
                .field("amount", amount)
                .finish(),
        }
    }
}

/// Asset-neutral cashflow leg supporting fixed coupons, projected coupons, notional exchanges,
/// optional survival-curve weighting, and [`CashflowTable`] generation (`PR01`).
#[derive(Debug, Clone)]
pub struct GenericLeg {
    /// Leg payment currency.
    pub currency: Currency,
    /// Collateral / reporting currency.
    pub collateral: Currency,
    /// Optional explicit discount curve overriding `(currency, collateral)` route lookup.
    pub discount_curve_override: Option<CurveId>,
    /// Optional survival-probability curve weighting future cashflows (`S(t)`).
    pub survival_curve: Option<CurveId>,
    /// Scheduled coupon and notional periods.
    pub periods: Vec<LegPeriod>,
}

impl GenericLeg {
    /// Creates a new [`GenericLeg`] in `currency` discounted under `collateral`.
    pub fn new(currency: Currency, collateral: Currency, periods: Vec<LegPeriod>) -> Self {
        Self {
            currency,
            collateral,
            discount_curve_override: None,
            survival_curve: None,
            periods,
        }
    }

    /// Overrides the discount curve ID.
    pub fn with_discount_curve(mut self, curve_id: CurveId) -> Self {
        self.discount_curve_override = Some(curve_id);
        self
    }

    /// Attaches a survival-probability curve (`S(t) = curve.value(date)`) weighting
    /// future cashflows.
    pub fn with_survival_curve(mut self, survival_curve: CurveId) -> Self {
        self.survival_curve = Some(survival_curve);
        self
    }

    /// Evaluates the discounted present value in `self.collateral` for any [`InstrumentScalar`].
    ///
    /// # Errors
    ///
    /// Propagates curve, coupon, or FX conversion errors.
    pub fn evaluate_pv<T: InstrumentScalar>(
        &self,
        market: &Market<T>,
        context: &PricingContext,
    ) -> Result<T> {
        let disc = match &self.discount_curve_override {
            Some(id) => market.curve(id)?,
            None => market.discount(self.currency, self.collateral)?,
        };
        let surv = match &self.survival_curve {
            Some(id) => Some(market.curve(id)?),
            None => None,
        };
        let mut pv_ccy = T::from_f64(0.0);
        for period in &self.periods {
            let (pay_date, amount) = match period {
                LegPeriod::FixedCoupon {
                    payment_date,
                    notional,
                    fixed_rate,
                    year_fraction,
                    ..
                } => {
                    if *payment_date <= context.valuation {
                        continue;
                    }
                    (
                        *payment_date,
                        T::from_f64(notional * fixed_rate * year_fraction),
                    )
                }
                LegPeriod::Projected {
                    payment_date,
                    notional,
                    year_fraction,
                    gearing,
                    spread,
                    coupon,
                    ..
                } => {
                    if *payment_date <= context.valuation {
                        continue;
                    }
                    let rate = dispatch_coupon(coupon.as_ref(), market, context)?;
                    let eff_rate = rate * T::from_f64(*gearing) + T::from_f64(*spread);
                    (
                        *payment_date,
                        eff_rate * T::from_f64(notional * year_fraction),
                    )
                }
                LegPeriod::NotionalExchange {
                    payment_date,
                    amount,
                } => {
                    if *payment_date <= context.valuation {
                        continue;
                    }
                    (*payment_date, T::from_f64(*amount))
                }
            };
            let mut df = disc.value(pay_date)?;
            if let Some(sc) = &surv {
                df = df * sc.value(pay_date)?;
            }
            pv_ccy = pv_ccy + amount * df;
        }
        if self.currency == self.collateral {
            Ok(pv_ccy)
        } else {
            let pair = CurrencyPair::new(self.currency, self.collateral)?;
            convert_to_quote(market, &pair, pv_ccy, context.valuation)
        }
    }

    /// Generates a versioned [`CashflowTable`] on `market` as of `context.valuation`.
    ///
    /// # Errors
    ///
    /// Propagates curve, coupon, or FX conversion errors.
    pub fn cashflow_table(
        &self,
        market: &Market<f64>,
        context: &PricingContext,
    ) -> Result<CashflowTable> {
        let disc = match &self.discount_curve_override {
            Some(id) => market.curve(id)?,
            None => market.discount(self.currency, self.collateral)?,
        };
        let surv = match &self.survival_curve {
            Some(id) => Some(market.curve(id)?),
            None => None,
        };
        let fx_mult = if self.currency == self.collateral {
            1.0
        } else {
            let pair = CurrencyPair::new(self.currency, self.collateral)?;
            convert_to_quote(market, &pair, 1.0, context.valuation)?
        };

        let mut rows = Vec::with_capacity(self.periods.len());
        for period in &self.periods {
            match period {
                LegPeriod::FixedCoupon {
                    accrual_start,
                    accrual_end,
                    payment_date,
                    notional,
                    fixed_rate,
                    year_fraction,
                } => {
                    let realized = *payment_date <= context.valuation;
                    let amount = notional * fixed_rate * year_fraction;
                    let df = if realized {
                        0.0
                    } else {
                        let base_df = disc.value(*payment_date)?;
                        match &surv {
                            Some(sc) => base_df * sc.value(*payment_date)?,
                            None => base_df,
                        }
                    };
                    rows.push(CashflowRow {
                        payment_date: *payment_date,
                        accrual_start: Some(*accrual_start),
                        accrual_end: Some(*accrual_end),
                        fixing_date: None,
                        currency: self.currency,
                        notional: *notional,
                        rate_or_factor: Some(*fixed_rate),
                        amount,
                        discount_factor: df,
                        present_value: amount * df * fx_mult,
                        kind: CashflowKind::FixedCoupon,
                        is_realized: realized,
                    });
                }
                LegPeriod::Projected {
                    accrual_start,
                    accrual_end,
                    payment_date,
                    notional,
                    year_fraction,
                    gearing,
                    spread,
                    coupon,
                } => {
                    let realized = *payment_date <= context.valuation;
                    let raw_rate = coupon.project_f64(market, context)?;
                    let eff_rate = gearing * raw_rate + spread;
                    let amount = notional * eff_rate * year_fraction;
                    let df = if realized {
                        0.0
                    } else {
                        let base_df = disc.value(*payment_date)?;
                        match &surv {
                            Some(sc) => base_df * sc.value(*payment_date)?,
                            None => base_df,
                        }
                    };
                    rows.push(CashflowRow {
                        payment_date: *payment_date,
                        accrual_start: Some(*accrual_start),
                        accrual_end: Some(*accrual_end),
                        fixing_date: coupon.fixing_date(),
                        currency: self.currency,
                        notional: *notional,
                        rate_or_factor: Some(eff_rate),
                        amount,
                        discount_factor: df,
                        present_value: amount * df * fx_mult,
                        kind: CashflowKind::FloatingCoupon,
                        is_realized: realized,
                    });
                }
                LegPeriod::NotionalExchange {
                    payment_date,
                    amount,
                } => {
                    let realized = *payment_date <= context.valuation;
                    let df = if realized {
                        0.0
                    } else {
                        let base_df = disc.value(*payment_date)?;
                        match &surv {
                            Some(sc) => base_df * sc.value(*payment_date)?,
                            None => base_df,
                        }
                    };
                    rows.push(CashflowRow {
                        payment_date: *payment_date,
                        accrual_start: None,
                        accrual_end: None,
                        fixing_date: None,
                        currency: self.currency,
                        notional: 0.0,
                        rate_or_factor: None,
                        amount: *amount,
                        discount_factor: df,
                        present_value: amount * df * fx_mult,
                        kind: CashflowKind::NotionalExchange,
                        is_realized: realized,
                    });
                }
            }
        }
        rows.sort_by_key(|r| r.payment_date);
        Ok(CashflowTable::new(context.valuation, self.collateral, rows))
    }
}

impl Priceable for GenericLeg {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &PricingContext,
    ) -> Result<PricingResult<T>> {
        // Every sealed `Real` implements `InstrumentScalar`; route through `Instrument` or direct helper.
        // Wait: `T: Real` does not carry `T: InstrumentScalar` bound in `Priceable::price`!
        // Let's handle `FixedCoupon` & `NotionalExchange` directly in `T: Real`, and for `Projected`
        // use `Any` downcast on `(market, T)` OR keep `GenericLeg` generic!
        self.price_real(market, context)
    }
}

impl GenericLeg {
    fn price_real<T: Real>(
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
            "unsupported Real scalar on GenericLeg".into(),
        ))
    }
}
