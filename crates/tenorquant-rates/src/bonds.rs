//! Fixed-rate bonds, bills, FRNs, seasoned/market-value/geared asset swaps, repos, and
//! bond-future basis/CTD analytics (`RT04`).

use tenorquant_core::{
    CalendarId, Currency, Date, DayCount, DayCountContext, Real, ScheduleSpec, Tenor, brent,
};
use tenorquant_data::{IndexId, Measure, QuoteKey};
use tenorquant_market::{CalibrationInstrument, Error, Market, MarketContext, Result};
use tenorquant_pricing::{Priceable, PricingResult};

use crate::{IborCoupon, Ois, RfrCoupon, RfrFixingMethod, ibor_rate, projected_rate};

/// One deterministic bond cashflow in currency units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BondCashflow {
    /// Accrual start, or effective date for principal-only flows.
    pub accrual_start: Date,
    /// Accrual end.
    pub accrual_end: Date,
    /// Payment date.
    pub payment: Date,
    /// Coupon plus any principal paid on this date.
    pub amount: f64,
}

/// A fixed-coupon bullet bond with a fractional redemption payment.
#[derive(Debug, Clone, PartialEq)]
pub struct FixedRateBond {
    /// Coupon schedule.
    pub schedule: ScheduleSpec,
    /// Positive face amount in currency units.
    pub notional: f64,
    /// Annual fixed coupon rate as a decimal.
    pub coupon_rate: f64,
    /// Coupon accrual day count.
    pub day_count: DayCount,
    /// Bond currency.
    pub currency: Currency,
    /// Settlement date used for clean and dirty price quotation.
    pub settlement: Date,
    /// Principal repaid at maturity as a fraction of face, normally `1.0`.
    pub redemption: f64,
    /// Clean-price calibration quote key.
    pub quote_key: QuoteKey,
}

impl FixedRateBond {
    fn validate(&self) -> Result<()> {
        if !self.notional.is_finite()
            || self.notional <= 0.0
            || !self.coupon_rate.is_finite()
            || self.coupon_rate < 0.0
            || !self.redemption.is_finite()
            || self.redemption < 0.0
        {
            return Err(Error::InvalidSpecification(
                "bond face, coupon, and redemption inputs are invalid".into(),
            ));
        }
        Ok(())
    }

    /// Returns deterministic coupon and principal cashflows in schedule order.
    ///
    /// # Errors
    ///
    /// Propagates schedule and day-count errors.
    pub fn cashflows(&self, context: &MarketContext) -> Result<Vec<BondCashflow>> {
        self.validate()?;
        let schedule = context.reference_data.make_schedule(&self.schedule)?;
        let mut result = Vec::with_capacity(schedule.periods().len());
        for period in schedule.periods() {
            let years = self.day_count.year_fraction_with_termination(
                period.accrual_start,
                period.accrual_end,
                Some(self.schedule.termination_date),
                DayCountContext {
                    schedule: Some(&schedule),
                    calendar: None,
                },
            )?;
            result.push(BondCashflow {
                accrual_start: period.accrual_start,
                accrual_end: period.accrual_end,
                payment: period.payment,
                amount: self.notional * self.coupon_rate * years,
            });
        }
        if let Some(last) = result.last_mut() {
            last.amount += self.notional * self.redemption;
        }
        Ok(result)
    }

    /// Returns accrued interest per 100 face at `date`.
    ///
    /// Accrued interest is zero before the first accrual date and at or after maturity. Exchange
    /// ex-coupon rules are not inferred and must be represented by the chosen settlement date.
    ///
    /// # Errors
    ///
    /// Propagates schedule and day-count errors.
    pub fn accrued_interest(&self, date: Date, context: &MarketContext) -> Result<f64> {
        self.validate()?;
        let schedule = context.reference_data.make_schedule(&self.schedule)?;
        for period in schedule.periods() {
            if date >= period.accrual_start && date < period.accrual_end {
                let years = self.day_count.year_fraction(
                    period.accrual_start,
                    date,
                    DayCountContext {
                        schedule: Some(&schedule),
                        calendar: None,
                    },
                )?;
                return Ok(100.0 * self.coupon_rate * years);
            }
        }
        Ok(0.0)
    }

    /// Returns the dirty price per 100 face at the bond's settlement date.
    ///
    /// # Errors
    ///
    /// Propagates cashflow and discounting errors.
    pub fn dirty_price<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        let discount = market.discount(self.currency, self.currency)?;
        let eff_settlement = self.settlement.max(context.valuation);
        let settlement_discount = discount.value(eff_settlement)?;
        let mut value = T::from_f64(0.0);
        for flow in self.cashflows(context)? {
            if flow.payment >= eff_settlement {
                value = value
                    + T::from_f64(100.0 * flow.amount / self.notional)
                        * discount.value(flow.payment)?
                        / settlement_discount.clone();
            }
        }
        Ok(value)
    }

    /// Returns the clean price per 100 face at settlement.
    ///
    /// # Errors
    ///
    /// Propagates pricing and accrued-interest errors.
    pub fn clean_price<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        Ok(self.dirty_price(market, context)?
            - T::from_f64(self.accrued_interest(self.settlement, context)?))
    }

    /// Prices all remaining bond cashflows in currency present-value units.
    ///
    /// # Errors
    ///
    /// Propagates cashflow and discounting errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        let discount = market.discount(self.currency, self.currency)?;
        let mut value = T::from_f64(0.0);
        for flow in self.cashflows(context)? {
            if flow.payment >= context.valuation {
                value = value + T::from_f64(flow.amount) * discount.value(flow.payment)?;
            }
        }
        Ok(PricingResult::new(value))
    }

    /// Solves the periodic street yield from a clean price per 100 face.
    ///
    /// Cashflows are discounted by `(1 + y/f)^(-f×t)`, with `f` from the schedule and `t` measured
    /// Act/365F from settlement to payment. The returned decimal yield is a value-only analytic;
    /// curve-based prices and their AD derivatives are unaffected.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid price or if a real yield cannot be bracketed.
    pub fn yield_to_maturity(&self, clean_price: f64, context: &MarketContext) -> Result<f64> {
        if !clean_price.is_finite() || clean_price <= 0.0 {
            return Err(Error::InvalidSpecification(
                "bond clean price must be positive and finite".into(),
            ));
        }
        let schedule = context.reference_data.make_schedule(&self.schedule)?;
        let frequency = schedule.frequency().periods_per_year();
        let dirty = clean_price + self.accrued_interest(self.settlement, context)?;
        let flows = self.cashflows(context)?;
        let residual = |yield_decimal: f64| -> tenorquant_core::Result<f64> {
            let mut price = 0.0;
            for flow in &flows {
                if flow.payment >= self.settlement {
                    let time = f64::from(self.settlement.days_until(flow.payment)) / 365.0;
                    price += 100.0 * flow.amount / self.notional
                        * (1.0 + yield_decimal / frequency).powf(-frequency * time);
                }
            }
            Ok(price - dirty)
        };
        let mut upper = frequency.max(1.0);
        let mut root = None;
        for _ in 0..12 {
            if let Ok(result) = brent(-0.99 * frequency, upper, 1e-12, 200, residual) {
                root = Some(result);
                break;
            }
            upper *= 2.0;
        }
        root.map(|result| result.root)
            .ok_or_else(|| Error::NotConverged("bond yield could not be bracketed".into()))
    }
}

impl Priceable for FixedRateBond {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        FixedRateBond::price(self, market, context)
    }
}

impl<T: Real> CalibrationInstrument<T> for FixedRateBond {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        self.clean_price(market, context)
    }
}

/// A bond future evaluated against one explicitly supplied deliverable bond.
///
/// Conversion factors are exchange-contract inputs rather than inferred universal constants.
#[derive(Debug, Clone)]
pub struct BondFuture {
    /// Deliverable bond used for basis and implied-repo analytics.
    pub bond: FixedRateBond,
    /// Exchange conversion factor for the bond and contract month.
    pub conversion_factor: f64,
    /// Quoted futures price in price points.
    pub futures_price: f64,
    /// Contract delivery date, which must precede bond maturity for repo analytics.
    pub delivery_date: Date,
    /// Positive contract face amount in currency units.
    pub notional: f64,
}

impl BondFuture {
    fn validate(&self) -> Result<()> {
        if !self.conversion_factor.is_finite()
            || self.conversion_factor <= 0.0
            || !self.futures_price.is_finite()
            || self.futures_price <= 0.0
            || !self.notional.is_finite()
            || self.notional <= 0.0
            || self.delivery_date < self.bond.settlement
        {
            return Err(Error::InvalidSpecification(
                "bond-future factor, prices, notional, or dates are invalid".into(),
            ));
        }
        Ok(())
    }

    /// Returns clean bond price minus converted futures price, per 100 face.
    ///
    /// # Errors
    ///
    /// Propagates bond-pricing errors.
    pub fn basis<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        self.validate()?;
        Ok(self.bond.clean_price(market, context)?
            - T::from_f64(self.futures_price * self.conversion_factor))
    }

    /// Returns the money-market implied repo rate as a decimal, including interim coupons.
    ///
    /// Interim coupons are reinvested at the same repo rate to delivery. No delivery option or
    /// wildcard option is valued.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid dates, a zero financing denominator, or bond data failures.
    pub fn implied_repo<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<f64> {
        self.validate()?;
        let days = self.bond.settlement.days_until(self.delivery_date);
        if days <= 0 {
            return Err(Error::InvalidSpecification(
                "implied repo requires delivery after settlement".into(),
            ));
        }
        let dirty = self.bond.clean_price(market, context)?.value()
            + self.bond.accrued_interest(self.bond.settlement, context)?;
        let invoice = self.futures_price * self.conversion_factor
            + self.bond.accrued_interest(self.delivery_date, context)?;
        let time = f64::from(days) / 365.0;
        let mut coupon_income = 0.0;
        let mut coupon_financing = 0.0;
        for flow in self.bond.cashflows(context)? {
            if flow.payment > self.bond.settlement && flow.payment <= self.delivery_date {
                if flow.accrual_end >= self.bond.schedule.termination_date {
                    return Err(Error::InvalidSpecification(
                        "implied repo does not support delivery at or after redemption".into(),
                    ));
                }
                let coupon = 100.0 * flow.amount / self.bond.notional;
                let remaining = f64::from(flow.payment.days_until(self.delivery_date)) / 365.0;
                coupon_income += coupon;
                coupon_financing += coupon * remaining;
            }
        }
        let denominator = dirty * time - coupon_financing;
        if denominator.abs() <= 1e-14 {
            return Err(Error::InvalidSpecification(
                "implied-repo financing denominator is zero".into(),
            ));
        }
        Ok((invoice + coupon_income - dirty) / denominator)
    }

    /// Returns the curve-implied fair futures price (in 100-face price points) for the deliverable bond.
    ///
    /// # Errors
    ///
    /// Propagates bond cashflow, accrued-interest, and discounting errors.
    pub fn fair_futures_price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        self.validate()?;
        let discount = market.discount(self.bond.currency, self.bond.currency)?;
        let delivery_discount = discount.value(self.delivery_date)?;
        let mut forward_dirty = T::from_f64(0.0);
        for flow in self.bond.cashflows(context)? {
            if flow.payment > self.delivery_date {
                forward_dirty = forward_dirty
                    + T::from_f64(100.0 * flow.amount / self.bond.notional)
                        * discount.value(flow.payment)?
                        / delivery_discount.clone();
            }
        }
        let accrued_at_delivery = self.bond.accrued_interest(self.delivery_date, context)?;
        Ok(
            (forward_dirty - T::from_f64(accrued_at_delivery))
                / T::from_f64(self.conversion_factor),
        )
    }

    /// Prices the deliverable forward basis against the converted futures invoice.
    ///
    /// # Errors
    ///
    /// Propagates bond and discounting errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        let fair_futures = self.fair_futures_price(market, context)?;
        let delivery_discount = market
            .discount(self.bond.currency, self.bond.currency)?
            .value(self.delivery_date)?;
        Ok(PricingResult::new(
            T::from_f64(self.notional / 100.0 * self.conversion_factor)
                * (fair_futures - T::from_f64(self.futures_price))
                * delivery_discount,
        ))
    }
}

impl Priceable for BondFuture {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        BondFuture::price(self, market, context)
    }
}

/// Yield-to-maturity quotation convention for [`FixedRateBond::yield_with_convention`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BondYieldConvention {
    /// Street periodic compounding over `Act/365F` cashflow horizons.
    Street,
    /// Schedule-exact ICMA periodic compounding using coupon accrual fractions.
    CompoundedIcma,
    /// Money-market simple discounting inside the final coupon period and periodic compounding prior
    /// (US Treasury / UK DMO final-period convention).
    SimpleLastPeriod,
}

impl FixedRateBond {
    /// Returns accrued interest per 100 face at `date` with an explicit business-day ex-dividend
    /// window (such as 7 business days on `GB.LONDON` for UK Gilts), producing negative accrued
    /// interest when `date` falls inside `[coupon_payment - ex_dividend_days, coupon_payment)`.
    ///
    /// # Errors
    ///
    /// Propagates schedule, calendar, and day-count errors.
    pub fn accrued_interest_ex_dividend(
        &self,
        date: Date,
        ex_dividend_days: u32,
        ex_calendar: &CalendarId,
        context: &MarketContext,
    ) -> Result<f64> {
        if ex_dividend_days == 0 {
            return self.accrued_interest(date, context);
        }
        self.validate()?;
        let schedule = context.reference_data.make_schedule(&self.schedule)?;
        let cal = context.reference_data.calendar(ex_calendar)?;
        for period in schedule.periods() {
            if date >= period.accrual_start && date < period.accrual_end {
                let ex_date =
                    cal.add_business_days(period.accrual_end, -(ex_dividend_days as i32))?;
                if date >= ex_date {
                    let rem = self.day_count.year_fraction(
                        date,
                        period.accrual_end,
                        DayCountContext {
                            schedule: Some(&schedule),
                            calendar: None,
                        },
                    )?;
                    return Ok(-100.0 * self.coupon_rate * rem);
                }
                let elapsed = self.day_count.year_fraction(
                    period.accrual_start,
                    date,
                    DayCountContext {
                        schedule: Some(&schedule),
                        calendar: None,
                    },
                )?;
                return Ok(100.0 * self.coupon_rate * elapsed);
            }
        }
        Ok(0.0)
    }

    /// Solves yield to maturity under `convention` from `clean_price` per 100 face.
    ///
    /// # Errors
    ///
    /// Returns an error for non-positive `clean_price` or if no real yield brackets the dirty price.
    pub fn yield_with_convention(
        &self,
        clean_price: f64,
        convention: BondYieldConvention,
        context: &MarketContext,
    ) -> Result<f64> {
        if convention == BondYieldConvention::Street {
            return self.yield_to_maturity(clean_price, context);
        }
        if !clean_price.is_finite() || clean_price <= 0.0 {
            return Err(Error::InvalidSpecification(
                "bond clean price must be positive and finite".into(),
            ));
        }
        let schedule = context.reference_data.make_schedule(&self.schedule)?;
        let freq = schedule.frequency().periods_per_year();
        let dirty = clean_price + self.accrued_interest(self.settlement, context)?;
        let flows = self.cashflows(context)?;
        let live_periods: Vec<_> = schedule
            .periods()
            .iter()
            .zip(&flows)
            .filter(|(_, flow)| flow.payment > self.settlement)
            .collect();
        if live_periods.is_empty() {
            return Err(Error::InvalidSpecification(
                "bond has no remaining cashflows after settlement".into(),
            ));
        }
        let (first_period, _) = live_periods[0];
        let full_first = self.day_count.year_fraction(
            first_period.accrual_start,
            first_period.accrual_end,
            DayCountContext {
                schedule: Some(&schedule),
                calendar: None,
            },
        )?;
        let rem_first = self.day_count.year_fraction(
            self.settlement.max(first_period.accrual_start),
            first_period.accrual_end,
            DayCountContext {
                schedule: Some(&schedule),
                calendar: None,
            },
        )?;
        let stub_v = if full_first > 0.0 {
            rem_first / full_first
        } else {
            0.0
        };

        let residual = |y: f64| -> tenorquant_core::Result<f64> {
            if convention == BondYieldConvention::SimpleLastPeriod && live_periods.len() == 1 {
                let (_, flow) = live_periods[0];
                let denom = 1.0 + y * rem_first;
                if denom <= 0.0 {
                    return Err(tenorquant_core::Error::InvalidInput(
                        "non-positive simple yield factor".into(),
                    ));
                }
                return Ok((100.0 * flow.amount / self.notional) / denom - dirty);
            }
            let base = 1.0 + y / freq;
            if base <= 0.0 {
                return Err(tenorquant_core::Error::InvalidInput(
                    "non-positive periodic yield factor".into(),
                ));
            }
            let mut pv = 0.0_f64;
            for (idx, (_, flow)) in live_periods.iter().enumerate() {
                let exponent = stub_v + idx as f64;
                pv += (100.0 * flow.amount / self.notional) * base.powf(-exponent);
            }
            Ok(pv - dirty)
        };

        let mut upper = freq.max(1.0);
        for _ in 0..12 {
            if let Ok(res) = brent(-0.95 * freq, upper, 1e-13, 200, residual) {
                return Ok(res.root);
            }
            upper *= 2.0;
        }
        Err(Error::NotConverged(
            "bond yield under requested convention could not be bracketed".into(),
        ))
    }

    /// Solves the AD-preserving continuously compounded Z-spread (measured `Act/365F` from
    /// `self.settlement`) that equates discounted bond cashflows to `target_clean_price` per 100 face.
    ///
    /// # Errors
    ///
    /// Returns an error for non-positive `target_clean_price`, missing discount curve, or
    /// failure to bracket a spread.
    pub fn z_spread<T: Real>(
        &self,
        target_clean_price: T,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        if !target_clean_price.value().is_finite() || target_clean_price.value() <= 0.0 {
            return Err(Error::InvalidSpecification(
                "bond target_clean_price must be positive and finite".into(),
            ));
        }
        let discount = market.discount(self.currency, self.currency)?;
        let settle_df = discount.value(self.settlement)?;
        let accrued = self.accrued_interest(self.settlement, context)?;
        let target_dirty = target_clean_price + T::from_f64(accrued);
        let flows: Vec<(f64, f64, T)> = self
            .cashflows(context)?
            .into_iter()
            .filter(|flow| flow.payment > self.settlement)
            .map(|flow| -> Result<(f64, f64, T)> {
                let t = f64::from(self.settlement.days_until(flow.payment)) / 365.0;
                let df = discount.value(flow.payment)? / settle_df.clone();
                Ok((100.0 * flow.amount / self.notional, t, df))
            })
            .collect::<Result<_>>()?;
        if flows.is_empty() {
            return Err(Error::InvalidSpecification(
                "bond Z-spread requires at least one cashflow strictly after settlement".into(),
            ));
        }

        let target_p = target_dirty.value();
        let primal_fn = |z: f64| -> tenorquant_core::Result<f64> {
            let mut pv = 0.0_f64;
            for (amt, t, df) in &flows {
                pv += amt * df.value() * (-z * t).exp();
            }
            Ok(pv - target_p)
        };
        let mut lo = -0.20_f64;
        let mut hi = 0.50_f64;
        for _ in 0..8 {
            if primal_fn(lo)? * primal_fn(hi)? <= 0.0 {
                break;
            }
            lo *= 2.0;
            hi *= 2.0;
        }
        let z_p = brent(lo, hi, 1e-14, 200, primal_fn)?.root;

        // Two analytical Newton steps in `T` propagate exact Dual gradients and Dual2 Hessians!
        let mut z = T::from_f64(z_p);
        for _ in 0..2 {
            let mut pv = T::from_f64(0.0);
            let mut dpv_dz = T::from_f64(0.0);
            for (amt, t, df) in &flows {
                let term = T::from_f64(*amt) * df.clone() * (-z.clone() * T::from_f64(*t)).exp();
                dpv_dz = dpv_dz - term.clone() * T::from_f64(*t);
                pv = pv + term;
            }
            if dpv_dz.value().abs() > 1e-16 {
                z = z - (pv - target_dirty.clone()) / dpv_dz;
            }
        }
        Ok(z)
    }

    /// Returns the interpolated/benchmark I-spread (`YTM - par_swap_rate`) against `benchmark_swap`.
    ///
    /// # Errors
    ///
    /// Propagates yield or swap par-rate errors.
    pub fn i_spread<T: Real>(
        &self,
        clean_price: f64,
        benchmark_swap: &Ois,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        let ytm =
            self.yield_with_convention(clean_price, BondYieldConvention::CompoundedIcma, context)?;
        let swap_par = benchmark_swap.par_rate(market, context)?;
        Ok(T::from_f64(ytm) - swap_par)
    }
}

/// Zero-coupon money-market Treasury/sovereign bill (`RT04`).
#[derive(Debug, Clone, PartialEq)]
pub struct ZeroCouponBill {
    /// Bill currency.
    pub currency: Currency,
    /// Settlement date.
    pub settlement: Date,
    /// Maturity date (`> settlement`).
    pub maturity: Date,
    /// Positive face notional.
    pub notional: f64,
    /// Money-market day count (`Act360` US/EUR, `Act365F` UK/JPY).
    pub day_count: DayCount,
    /// Redemption per unit face (`1.0`).
    pub redemption: f64,
    /// Calibration quote key (`Price`, `Yield`, or `ParRate`).
    pub quote_key: QuoteKey,
}

impl ZeroCouponBill {
    fn validate(&self) -> Result<()> {
        if !self.notional.is_finite()
            || self.notional <= 0.0
            || !self.redemption.is_finite()
            || self.redemption <= 0.0
            || self.maturity <= self.settlement
        {
            return Err(Error::InvalidSpecification(
                "zero-coupon bill notional, redemption, or dates are invalid".into(),
            ));
        }
        Ok(())
    }

    /// Converts a bank-discount rate `d` (decimal) to clean price per 100 face:
    /// `P = 100 * redemption * (1 - d * τ)`.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid bill terms or a non-positive resulting price.
    pub fn price_from_discount_rate(&self, discount_rate: f64) -> Result<f64> {
        self.validate()?;
        let tau = self.day_count.year_fraction(
            self.settlement,
            self.maturity,
            DayCountContext::default(),
        )?;
        let price = 100.0 * self.redemption * (1.0 - discount_rate * tau);
        if !price.is_finite() || price <= 0.0 {
            return Err(Error::InvalidSpecification(
                "bill discount rate implies a non-positive price".into(),
            ));
        }
        Ok(price)
    }

    /// Converts price per 100 face to bank-discount rate `d = (100 * R - P) / (100 * R * τ)`.
    ///
    /// # Errors
    ///
    /// Returns an error for non-positive `price_per_100` or invalid bill terms.
    pub fn discount_rate_from_price(&self, price_per_100: f64) -> Result<f64> {
        self.validate()?;
        if !price_per_100.is_finite() || price_per_100 <= 0.0 {
            return Err(Error::InvalidSpecification(
                "bill price_per_100 must be positive and finite".into(),
            ));
        }
        let tau = self.day_count.year_fraction(
            self.settlement,
            self.maturity,
            DayCountContext::default(),
        )?;
        let par = 100.0 * self.redemption;
        Ok((par - price_per_100) / (par * tau))
    }

    /// Converts price per 100 face to money-market add-on yield `(100 * R - P) / (P * τ)`.
    ///
    /// # Errors
    ///
    /// Returns an error for non-positive `price_per_100` or invalid bill terms.
    pub fn money_market_yield_from_price(&self, price_per_100: f64) -> Result<f64> {
        self.validate()?;
        if !price_per_100.is_finite() || price_per_100 <= 0.0 {
            return Err(Error::InvalidSpecification(
                "bill price_per_100 must be positive and finite".into(),
            ));
        }
        let tau = self.day_count.year_fraction(
            self.settlement,
            self.maturity,
            DayCountContext::default(),
        )?;
        Ok((100.0 * self.redemption - price_per_100) / (price_per_100 * tau))
    }

    /// Computes official US Treasury / MSRB Bond Equivalent Yield (BEY):
    /// simple `Act/365` (or `366` in a leap window) for `<= 182` days, and exact semi-annual
    /// quadratic compounding for `> 182` days.
    ///
    /// # Errors
    ///
    /// Returns an error for non-positive `price_per_100` or invalid bill terms.
    pub fn bond_equivalent_yield(&self, price_per_100: f64) -> Result<f64> {
        self.validate()?;
        if !price_per_100.is_finite() || price_per_100 <= 0.0 {
            return Err(Error::InvalidSpecification(
                "bill price_per_100 must be positive and finite".into(),
            ));
        }
        let days = self.settlement.days_until(self.maturity);
        let year_days = if tenorquant_core::is_leap_year(self.maturity.year()) {
            366.0
        } else {
            365.0
        };
        let par = 100.0 * self.redemption;
        if days <= 182 {
            Ok(((par - price_per_100) / price_per_100) * (year_days / f64::from(days)))
        } else {
            let x = f64::from(days) / year_days;
            let a = x - 0.5;
            let disc = 0.25 + 2.0 * a * (par / price_per_100 - 1.0);
            if disc < 0.0 {
                return Err(Error::InvalidSpecification(
                    "negative discriminant in bond-equivalent yield".into(),
                ));
            }
            Ok((-0.5 + disc.sqrt()) / a)
        }
    }

    /// Curve-implied clean price per 100 face at `self.settlement`.
    ///
    /// # Errors
    ///
    /// Propagates validation or discounting errors.
    pub fn clean_price<T: Real>(&self, market: &Market<T>, _context: &MarketContext) -> Result<T> {
        self.validate()?;
        let discount = market.discount(self.currency, self.currency)?;
        let df_settle = discount.value(self.settlement)?;
        let df_mat = discount.value(self.maturity)?;
        Ok(T::from_f64(100.0 * self.redemption) * df_mat / df_settle)
    }

    /// Curve-implied money-market yield `(DF(settle)/DF(maturity) - 1) / τ`.
    ///
    /// # Errors
    ///
    /// Propagates validation or discounting errors.
    pub fn fair_money_market_yield<T: Real>(
        &self,
        market: &Market<T>,
        _context: &MarketContext,
    ) -> Result<T> {
        self.validate()?;
        let tau = self.day_count.year_fraction(
            self.settlement,
            self.maturity,
            DayCountContext::default(),
        )?;
        let discount = market.discount(self.currency, self.currency)?;
        let df_settle = discount.value(self.settlement)?;
        let df_mat = discount.value(self.maturity)?;
        Ok((df_settle / df_mat - T::from_f64(1.0)) / T::from_f64(tau))
    }

    /// Present value of the zero-coupon bill in currency units at `context.valuation`.
    ///
    /// # Errors
    ///
    /// Propagates validation or discounting errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        self.validate()?;
        if self.maturity < context.valuation {
            return Ok(PricingResult::new(T::from_f64(0.0)));
        }
        let discount = market.discount(self.currency, self.currency)?;
        Ok(PricingResult::new(
            T::from_f64(self.notional * self.redemption) * discount.value(self.maturity)?,
        ))
    }
}

impl Priceable for ZeroCouponBill {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        ZeroCouponBill::price(self, market, context)
    }
}

impl<T: Real> CalibrationInstrument<T> for ZeroCouponBill {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        match self.quote_key.measure {
            Measure::Price => self.clean_price(market, context),
            Measure::Yield | Measure::ParRate => self.fair_money_market_yield(market, context),
            other => Err(Error::InvalidSpecification(format!(
                "ZeroCouponBill calibration requires Price, Yield, or ParRate, found {other}"
            ))),
        }
    }
}

/// Floating-rate index specification for a [`FloatingRateNote`].
#[derive(Debug, Clone, PartialEq)]
pub enum FrnIndex {
    /// Daily compounded or averaged overnight RFR (e.g. US Treasury SOFR FRN, SONIA FRN).
    CompoundedRfr {
        /// Overnight RFR index ID.
        index: IndexId,
        /// Fixing/lookback/lockout/rounding rule.
        fixing: RfrFixingMethod,
    },
    /// Term IBOR index (e.g. 3M EURIBOR FRN).
    Ibor {
        /// Term index ID.
        index: IndexId,
        /// Index tenor.
        tenor: Tenor,
    },
}

/// Sovereign or corporate floating-rate note (`FRN`) paying `index + quoted_margin` plus par
/// redemption (`RT04`).
#[derive(Debug, Clone)]
pub struct FloatingRateNote {
    /// Coupon schedule.
    pub schedule: ScheduleSpec,
    /// Positive face notional.
    pub notional: f64,
    /// Contractual quoted margin (decimal) added to the reference rate.
    pub quoted_margin: f64,
    /// Coupon accrual day count.
    pub day_count: DayCount,
    /// Note currency.
    pub currency: Currency,
    /// Settlement date for clean/dirty price and discount-margin analytics.
    pub settlement: Date,
    /// Redemption fraction (`1.0`).
    pub redemption: f64,
    /// Reference rate convention.
    pub index: FrnIndex,
    /// Calibration quote key (`Price` per 100 face).
    pub quote_key: QuoteKey,
}

impl FloatingRateNote {
    fn validate(&self) -> Result<()> {
        if !self.notional.is_finite()
            || self.notional <= 0.0
            || !self.quoted_margin.is_finite()
            || !self.redemption.is_finite()
            || self.redemption <= 0.0
        {
            return Err(Error::InvalidSpecification(
                "FRN notional, margin, or redemption is invalid".into(),
            ));
        }
        Ok(())
    }

    fn period_base_rate<T: Real>(
        &self,
        accrual_start: Date,
        accrual_end: Date,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        match &self.index {
            FrnIndex::CompoundedRfr { index, fixing } => {
                let coupon = RfrCoupon {
                    index: index.clone(),
                    calendar: self.schedule.accrual_calendar.clone(),
                    accrual_start,
                    accrual_end,
                    day_count: self.day_count,
                    spread: 0.0,
                    fixing: fixing.clone(),
                };
                projected_rate(&coupon, market, context)
            }
            FrnIndex::Ibor { index, tenor } => {
                let coupon = IborCoupon {
                    index: index.clone(),
                    calendar: self.schedule.accrual_calendar.clone(),
                    accrual_start,
                    accrual_end,
                    tenor: *tenor,
                    day_count: self.day_count,
                    spread: 0.0,
                };
                ibor_rate(&coupon, market, context)
            }
        }
    }

    /// Returns accrued interest per 100 face at `date`.
    ///
    /// # Errors
    ///
    /// Propagates schedule, rate-projection/fixing, or day-count errors.
    pub fn accrued_interest<T: Real>(
        &self,
        date: Date,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        self.validate()?;
        let schedule = context.reference_data.make_schedule(&self.schedule)?;
        for period in schedule.periods() {
            if date > period.accrual_start && date < period.accrual_end {
                let elapsed = self.day_count.year_fraction(
                    period.accrual_start,
                    date,
                    DayCountContext {
                        schedule: Some(&schedule),
                        calendar: None,
                    },
                )?;
                let rate = match &self.index {
                    FrnIndex::CompoundedRfr { index, fixing } => {
                        let stub = RfrCoupon {
                            index: index.clone(),
                            calendar: self.schedule.accrual_calendar.clone(),
                            accrual_start: period.accrual_start,
                            accrual_end: date,
                            day_count: self.day_count,
                            spread: 0.0,
                            fixing: fixing.clone(),
                        };
                        projected_rate(&stub, market, context)?
                    }
                    FrnIndex::Ibor { .. } => self.period_base_rate(
                        period.accrual_start,
                        period.accrual_end,
                        market,
                        context,
                    )?,
                };
                return Ok((rate + T::from_f64(self.quoted_margin)) * T::from_f64(100.0 * elapsed));
            }
        }
        Ok(T::from_f64(0.0))
    }

    /// Dirty price per 100 face at `self.settlement`.
    ///
    /// # Errors
    ///
    /// Propagates schedule, projection, or discounting errors.
    pub fn dirty_price<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        self.validate()?;
        let schedule = context.reference_data.make_schedule(&self.schedule)?;
        let discount = market.discount(self.currency, self.currency)?;
        let df_settle = discount.value(self.settlement)?;
        let mut total = T::from_f64(0.0);
        let count = schedule.periods().len();
        for (idx, period) in schedule.periods().iter().enumerate() {
            if period.payment > self.settlement {
                let tau = self.day_count.year_fraction(
                    period.accrual_start,
                    period.accrual_end,
                    DayCountContext {
                        schedule: Some(&schedule),
                        calendar: None,
                    },
                )?;
                let base_rate = self.period_base_rate(
                    period.accrual_start,
                    period.accrual_end,
                    market,
                    context,
                )?;
                let mut cash_per_100 =
                    (base_rate + T::from_f64(self.quoted_margin)) * T::from_f64(100.0 * tau);
                if idx + 1 == count {
                    cash_per_100 = cash_per_100 + T::from_f64(100.0 * self.redemption);
                }
                total = total + cash_per_100 * discount.value(period.payment)? / df_settle.clone();
            }
        }
        Ok(total)
    }

    /// Clean price per 100 face at `self.settlement`.
    ///
    /// # Errors
    ///
    /// Propagates dirty-price or accrued-interest errors.
    pub fn clean_price<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        Ok(self.dirty_price(market, context)?
            - self.accrued_interest(self.settlement, market, context)?)
    }

    /// Solves the flat money-market discount margin (`dm`, decimal) over projected reference
    /// forwards such that discounting projected FRN cashflows by `∏ (1 + (r_i + dm) τ_i)^(-1)`
    /// matches `target_clean_price` per 100 face.
    ///
    /// # Errors
    ///
    /// Returns an error for non-positive `target_clean_price` or non-convergence.
    pub fn discount_margin(
        &self,
        target_clean_price: f64,
        market: &Market<f64>,
        context: &MarketContext,
    ) -> Result<f64> {
        self.validate()?;
        if !target_clean_price.is_finite() || target_clean_price <= 0.0 {
            return Err(Error::InvalidSpecification(
                "FRN target_clean_price must be positive and finite".into(),
            ));
        }
        let target_dirty =
            target_clean_price + self.accrued_interest(self.settlement, market, context)?;
        let schedule = context.reference_data.make_schedule(&self.schedule)?;
        let mut live = Vec::new();
        let count = schedule.periods().len();
        for (idx, period) in schedule.periods().iter().enumerate() {
            if period.payment > self.settlement {
                let full_tau = self.day_count.year_fraction(
                    period.accrual_start,
                    period.accrual_end,
                    DayCountContext {
                        schedule: Some(&schedule),
                        calendar: None,
                    },
                )?;
                let disc_tau = self.day_count.year_fraction(
                    self.settlement.max(period.accrual_start),
                    period.accrual_end,
                    DayCountContext {
                        schedule: Some(&schedule),
                        calendar: None,
                    },
                )?;
                let fwd = self.period_base_rate(
                    period.accrual_start,
                    period.accrual_end,
                    market,
                    context,
                )?;
                let mut cash = 100.0 * (fwd + self.quoted_margin) * full_tau;
                if idx + 1 == count {
                    cash += 100.0 * self.redemption;
                }
                live.push((cash, fwd, disc_tau));
            }
        }
        if live.is_empty() {
            return Err(Error::InvalidSpecification(
                "FRN has no remaining cashflows after settlement".into(),
            ));
        }

        let obj = |dm: f64| -> tenorquant_core::Result<f64> {
            let mut df = 1.0_f64;
            let mut pv = 0.0_f64;
            for &(cash, fwd, disc_tau) in &live {
                let step = 1.0 + (fwd + dm) * disc_tau;
                if step <= 0.0 {
                    return Err(tenorquant_core::Error::InvalidInput(
                        "non-positive FRN discount factor step".into(),
                    ));
                }
                df /= step;
                pv += cash * df;
            }
            Ok(pv - target_dirty)
        };
        Ok(brent(-0.20, 0.50, 1e-13, 200, obj)?.root)
    }

    /// Present value of all remaining FRN cashflows in currency units at `context.valuation`.
    ///
    /// # Errors
    ///
    /// Propagates schedule, projection, or discounting errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        self.validate()?;
        let schedule = context.reference_data.make_schedule(&self.schedule)?;
        let discount = market.discount(self.currency, self.currency)?;
        let mut pv = T::from_f64(0.0);
        let count = schedule.periods().len();
        for (idx, period) in schedule.periods().iter().enumerate() {
            if period.payment >= context.valuation {
                let tau = self.day_count.year_fraction(
                    period.accrual_start,
                    period.accrual_end,
                    DayCountContext {
                        schedule: Some(&schedule),
                        calendar: None,
                    },
                )?;
                let base_rate = self.period_base_rate(
                    period.accrual_start,
                    period.accrual_end,
                    market,
                    context,
                )?;
                let mut amount = (base_rate + T::from_f64(self.quoted_margin))
                    * T::from_f64(self.notional * tau);
                if idx + 1 == count {
                    amount = amount + T::from_f64(self.notional * self.redemption);
                }
                pv = pv + amount * discount.value(period.payment)?;
            }
        }
        Ok(PricingResult::new(pv))
    }
}

impl Priceable for FloatingRateNote {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        FloatingRateNote::price(self, market, context)
    }
}

impl<T: Real> CalibrationInstrument<T> for FloatingRateNote {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        match self.quote_key.measure {
            Measure::Price => self.clean_price(market, context),
            other => Err(Error::InvalidSpecification(format!(
                "FloatingRateNote calibration requires Price, found {other}"
            ))),
        }
    }
}

/// Asset-swap structural convention (`RT04`), complementing `tenorquant-credit::ParAssetSwap`'s
/// preserved new-issue par-asset-swap contract.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BondAssetSwapKind {
    /// Seasoned par-par asset swap: upfront `(dirty_price - 100) / 100 * N` exchanged on
    /// `bond.settlement`; floating leg accrues on par notional `N` starting `bond.settlement`.
    SeasonedParPar,
    /// Market-value (proceeds) asset swap: zero upfront exchange on `bond.settlement`; floating
    /// leg notional equals `N * (dirty_price / 100)` with final principal exchange `(N_float - N_bond)`.
    MarketValue,
    /// Geared market-value asset swap paying `gearing * index_rate + spread` on `N * (dirty_price / 100)`.
    Geared {
        /// Positive multiplier on the floating reference rate.
        gearing: f64,
    },
}

/// Valuation breakdown of a [`BondAssetSwap`].
#[derive(Debug, Clone, PartialEq)]
pub struct BondAssetSwapValuation<T: Real> {
    /// Present value of remaining fixed bond coupons and redemption (`payment > settlement`).
    pub fixed_leg_pv: T,
    /// Present value of floating coupons (excluding `spread`) plus final floating notional.
    pub floating_leg_pv: T,
    /// Present value of settlement-date upfront exchange (`0` for `MarketValue` and `Geared`).
    pub upfront_pv: T,
    /// Present value of `1.0` unit of annual floating spread on the floating notional.
    pub spread_annuity: T,
    /// Net present value to the fixed-bond-coupon payer / floating+spread receiver.
    pub npv: T,
}

/// Seasoned par-par, market-value (proceeds), or geared bond asset swap (`RT04`).
#[derive(Debug, Clone)]
pub struct BondAssetSwap {
    /// Underlying fixed-rate bond (`bond.settlement >= context.valuation`).
    pub bond: FixedRateBond,
    /// Floating-leg reference rate (`CompoundedRfr` or `Ibor`).
    pub floating_index: FrnIndex,
    /// Floating-leg accrual day count.
    pub floating_day_count: DayCount,
    /// Floating-leg schedule (whose periods at or before `bond.settlement` are skipped, and any
    /// straddling period is stubbed to start at `bond.settlement`).
    pub floating_schedule: ScheduleSpec,
    /// Package structure (`SeasonedParPar`, `MarketValue`, or `Geared`).
    pub kind: BondAssetSwapKind,
}

impl BondAssetSwap {
    /// Evaluates the asset-swap package at `bond_clean_price` (per 100 face) and floating `spread`.
    ///
    /// # Errors
    ///
    /// Propagates schedule, projection, or discounting errors.
    pub fn value<T: Real>(
        &self,
        bond_clean_price: T,
        spread: T,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<BondAssetSwapValuation<T>> {
        let eff_settle = self.bond.settlement.max(context.valuation);
        let gearing = match self.kind {
            BondAssetSwapKind::SeasonedParPar | BondAssetSwapKind::MarketValue => 1.0,
            BondAssetSwapKind::Geared { gearing } => {
                if !gearing.is_finite() || gearing <= 0.0 {
                    return Err(Error::InvalidSpecification(
                        "geared asset swap requires positive finite gearing".into(),
                    ));
                }
                gearing
            }
        };
        let discount = market.discount(self.bond.currency, self.bond.currency)?;
        let accrued = self.bond.accrued_interest(eff_settle, context)?;
        let dirty_price = bond_clean_price + T::from_f64(accrued);

        let flows = self.bond.cashflows(context)?;
        let final_payment = flows
            .last()
            .map(|f| f.payment)
            .ok_or_else(|| Error::InvalidSpecification("bond has no cashflows".into()))?;
        let mut fixed_leg_pv = T::from_f64(0.0);
        for flow in &flows {
            if flow.payment > eff_settle && flow.payment >= context.valuation {
                fixed_leg_pv =
                    fixed_leg_pv + T::from_f64(flow.amount) * discount.value(flow.payment)?;
            }
        }

        let (float_notional, upfront_pv) = match self.kind {
            BondAssetSwapKind::SeasonedParPar => (
                T::from_f64(self.bond.notional),
                if self.bond.settlement >= context.valuation {
                    (dirty_price - T::from_f64(100.0))
                        * T::from_f64(self.bond.notional / 100.0)
                        * discount.value(self.bond.settlement)?
                } else {
                    T::from_f64(0.0)
                },
            ),
            BondAssetSwapKind::MarketValue | BondAssetSwapKind::Geared { .. } => (
                dirty_price * T::from_f64(self.bond.notional / 100.0),
                T::from_f64(0.0),
            ),
        };

        let schedule = context
            .reference_data
            .make_schedule(&self.floating_schedule)?;
        let mut floating_coupons_pv = T::from_f64(0.0);
        let mut spread_annuity = T::from_f64(0.0);
        for period in schedule.periods() {
            if period.accrual_end <= eff_settle {
                continue;
            }
            let start = period.accrual_start.max(eff_settle);
            let tau = self.floating_day_count.year_fraction(
                start,
                period.accrual_end,
                DayCountContext {
                    schedule: Some(&schedule),
                    calendar: None,
                },
            )?;
            if tau <= 0.0 {
                continue;
            }
            let rate = match &self.floating_index {
                FrnIndex::CompoundedRfr { index, fixing } => {
                    let c = RfrCoupon {
                        index: index.clone(),
                        calendar: self.floating_schedule.accrual_calendar.clone(),
                        accrual_start: start,
                        accrual_end: period.accrual_end,
                        day_count: self.floating_day_count,
                        spread: 0.0,
                        fixing: fixing.clone(),
                    };
                    projected_rate(&c, market, context)?
                }
                FrnIndex::Ibor { index, tenor } => {
                    let c = IborCoupon {
                        index: index.clone(),
                        calendar: self.floating_schedule.accrual_calendar.clone(),
                        accrual_start: start,
                        accrual_end: period.accrual_end,
                        tenor: *tenor,
                        day_count: self.floating_day_count,
                        spread: 0.0,
                    };
                    ibor_rate(&c, market, context)?
                }
            };
            let annuity_i =
                float_notional.clone() * T::from_f64(tau) * discount.value(period.payment)?;
            floating_coupons_pv =
                floating_coupons_pv + rate * T::from_f64(gearing) * annuity_i.clone();
            spread_annuity = spread_annuity + annuity_i;
        }
        let floating_leg_pv =
            floating_coupons_pv + float_notional * discount.value(final_payment)?;
        let npv = floating_leg_pv.clone() + upfront_pv.clone() + spread * spread_annuity.clone()
            - fixed_leg_pv.clone();
        Ok(BondAssetSwapValuation {
            fixed_leg_pv,
            floating_leg_pv,
            upfront_pv,
            spread_annuity,
            npv,
        })
    }

    /// AD-preserving fair asset-swap spread making [`BondAssetSwapValuation::npv`] equal zero.
    ///
    /// # Errors
    ///
    /// Propagates valuation errors or rejects a zero spread annuity.
    pub fn fair_spread<T: Real>(
        &self,
        bond_clean_price: T,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        let val = self.value(bond_clean_price, T::from_f64(0.0), market, context)?;
        if val.spread_annuity.value().abs() <= 1e-14 {
            return Err(Error::InvalidSpecification(
                "BondAssetSwap spread annuity is zero".into(),
            ));
        }
        Ok(-val.npv / val.spread_annuity)
    }
}

/// Classic bond repurchase agreement (`RepoContract`) with haircut and interim coupon pass-through (`RT04`).
#[derive(Debug, Clone)]
pub struct RepoContract {
    /// Underlying collateral bond.
    pub bond: FixedRateBond,
    /// Repo purchase / start date (`>= context.valuation`).
    pub start_date: Date,
    /// Repo repurchase / end date (`> start_date`).
    pub end_date: Date,
    /// Contracted simple annualised repo rate (decimal).
    pub repo_rate: f64,
    /// Fractional haircut `h` in `[0, 1)` (`cash_lent = market_dirty_value * (1 - haircut)`).
    pub haircut: f64,
    /// Repo interest day-count basis (`Act360` US/EUR, `Act365F` UK/JPY).
    pub day_count: DayCount,
    /// True for reverse repo (cash lender / collateral buyer); false for repo (cash borrower).
    pub reverse_repo: bool,
}

impl RepoContract {
    fn validate(&self) -> Result<()> {
        if self.end_date <= self.start_date
            || !self.repo_rate.is_finite()
            || !self.haircut.is_finite()
            || !(0.0..1.0).contains(&self.haircut)
        {
            return Err(Error::InvalidSpecification(
                "RepoContract dates, repo_rate, or haircut in [0, 1) are invalid".into(),
            ));
        }
        Ok(())
    }

    /// Repo-implied forward dirty bond price per 100 face on `self.end_date`, accounting for
    /// interim coupons reinvested at `self.repo_rate` (under zero haircut carry parity).
    ///
    /// # Errors
    ///
    /// Propagates bond pricing or day-count errors.
    pub fn forward_dirty_price<T: Real>(
        &self,
        spot_clean_price: T,
        context: &MarketContext,
    ) -> Result<T> {
        self.validate()?;
        let spot_dirty =
            spot_clean_price + T::from_f64(self.bond.accrued_interest(self.start_date, context)?);
        let full_tau = self.day_count.year_fraction(
            self.start_date,
            self.end_date,
            DayCountContext::default(),
        )?;
        let mut reinvested_coupons = 0.0_f64;
        for flow in self.bond.cashflows(context)? {
            if flow.payment > self.start_date && flow.payment <= self.end_date {
                let c_per_100 = 100.0 * flow.amount / self.bond.notional;
                let rem_tau = self.day_count.year_fraction(
                    flow.payment,
                    self.end_date,
                    DayCountContext::default(),
                )?;
                reinvested_coupons += c_per_100 * (1.0 + self.repo_rate * rem_tau);
            }
        }
        Ok(spot_dirty * T::from_f64(1.0 + self.repo_rate * full_tau)
            - T::from_f64(reinvested_coupons))
    }

    /// Repo-implied forward clean bond price per 100 face on `self.end_date`.
    ///
    /// # Errors
    ///
    /// Propagates forward dirty-price or accrued-interest errors.
    pub fn forward_clean_price<T: Real>(
        &self,
        spot_clean_price: T,
        context: &MarketContext,
    ) -> Result<T> {
        let fwd_dirty = self.forward_dirty_price(spot_clean_price, context)?;
        let end_accrued = self.bond.accrued_interest(self.end_date, context)?;
        Ok(fwd_dirty - T::from_f64(end_accrued))
    }

    /// Prices the financing leg PV (cash lent at `start_date` vs repurchase proceeds at `end_date`)
    /// discounted on the currency discount curve.
    ///
    /// # Errors
    ///
    /// Propagates bond pricing or discounting errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        self.validate()?;
        let discount = market.discount(self.bond.currency, self.bond.currency)?;
        let mut start_bond = self.bond.clone();
        start_bond.settlement = self.start_date;
        let start_dirty = start_bond.dirty_price(market, context)?;
        let cash_principal =
            start_dirty * T::from_f64(self.bond.notional / 100.0 * (1.0 - self.haircut));
        let tau = self.day_count.year_fraction(
            self.start_date,
            self.end_date,
            DayCountContext::default(),
        )?;
        let repayment = cash_principal.clone() * T::from_f64(1.0 + self.repo_rate * tau);
        let lender_pv = repayment * discount.value(self.end_date)?
            - if self.start_date >= context.valuation {
                cash_principal * discount.value(self.start_date)?
            } else {
                T::from_f64(0.0)
            };
        let sign = if self.reverse_repo { 1.0 } else { -1.0 };
        Ok(PricingResult::new(lender_pv * T::from_f64(sign)))
    }
}

impl Priceable for RepoContract {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        RepoContract::price(self, market, context)
    }
}

/// Official exchange bond-future conversion-factor rule (`RT04`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ConversionFactorConvention {
    /// CME Group US Treasury futures 6% semi-annual conversion factor rule (rounded to 4 decimals).
    CmeUsTreasury {
        /// Notional futures coupon rate (`0.06` = 6%).
        notional_coupon: f64,
    },
    /// Eurex Euro-Bund/Bobl/Schatz annual conversion factor rule (rounded to 6 decimals).
    EurexEuroGov {
        /// Notional futures coupon rate (`0.06` = 6% for Bund/Bobl/Schatz, `0.04` for Buxl).
        notional_coupon: f64,
    },
}

/// Computes the official CME or Eurex deliverable-bond conversion factor as of `first_delivery_date`.
///
/// # Errors
///
/// Returns an error if `bond` matures at or before `first_delivery_date` or `notional_coupon <= 0`.
pub fn calculate_conversion_factor(
    bond: &FixedRateBond,
    first_delivery_date: Date,
    convention: ConversionFactorConvention,
    context: &MarketContext,
) -> Result<f64> {
    let maturity = bond.schedule.termination_date;
    if maturity <= first_delivery_date {
        return Err(Error::InvalidSpecification(
            "deliverable bond must mature strictly after first_delivery_date".into(),
        ));
    }
    match convention {
        ConversionFactorConvention::CmeUsTreasury { notional_coupon } => {
            if !notional_coupon.is_finite() || notional_coupon <= 0.0 {
                return Err(Error::InvalidSpecification(
                    "CME notional_coupon must be positive".into(),
                ));
            }
            // CME rule: whole years `n` and whole months rounded down to a multiple of 3 (`z` in {0, 3, 6, 9})
            let total_months = (maturity.year() - first_delivery_date.year()) * 12
                + (maturity.month() as i32 - first_delivery_date.month() as i32);
            if total_months <= 0 {
                return Err(Error::InvalidSpecification(
                    "CME deliverable bond requires positive remaining months".into(),
                ));
            }
            let n = (total_months / 12) as f64;
            let z = ((total_months % 12) / 3) * 3;
            let v = if z < 7 { z } else { z - 6 } as f64;
            let r_semi = notional_coupon / 2.0;
            let a = 1.0 / (1.0 + r_semi).powf(v / 6.0);
            let c = bond.coupon_rate;
            let b = (c / 2.0) * (6.0 - v) / 6.0;
            let d = if z < 7 {
                1.0 / (1.0 + r_semi).powf(2.0 * n)
            } else {
                1.0 / (1.0 + r_semi).powf(2.0 * n + 1.0)
            };
            let factor = a * ((c / 2.0) + (c / notional_coupon) * (1.0 - d) + d) - b;
            Ok((factor * 10_000.0).round() / 10_000.0)
        }
        ConversionFactorConvention::EurexEuroGov { notional_coupon } => {
            if !notional_coupon.is_finite() || notional_coupon <= 0.0 {
                return Err(Error::InvalidSpecification(
                    "Eurex notional_coupon must be positive".into(),
                ));
            }
            let mut delivery_bond = bond.clone();
            delivery_bond.settlement = first_delivery_date;
            let schedule = context
                .reference_data
                .make_schedule(&delivery_bond.schedule)?;
            let flows = delivery_bond.cashflows(context)?;
            let live: Vec<_> = schedule
                .periods()
                .iter()
                .zip(&flows)
                .filter(|(_, f)| f.payment > first_delivery_date)
                .collect();
            if live.is_empty() {
                return Err(Error::InvalidSpecification(
                    "Eurex deliverable bond has no post-delivery cashflows".into(),
                ));
            }
            let (first_p, _) = live[0];
            let full_y = delivery_bond.day_count.year_fraction(
                first_p.accrual_start,
                first_p.accrual_end,
                DayCountContext {
                    schedule: Some(&schedule),
                    calendar: None,
                },
            )?;
            let rem_y = delivery_bond.day_count.year_fraction(
                first_delivery_date.max(first_p.accrual_start),
                first_p.accrual_end,
                DayCountContext {
                    schedule: Some(&schedule),
                    calendar: None,
                },
            )?;
            let delta = if full_y > 0.0 { rem_y / full_y } else { 0.0 };
            let mut dirty_at_notional = 0.0_f64;
            for (idx, (_, f)) in live.iter().enumerate() {
                dirty_at_notional += (f.amount / delivery_bond.notional)
                    / (1.0 + notional_coupon).powf(delta + idx as f64);
            }
            let accrued = delivery_bond.accrued_interest(first_delivery_date, context)? / 100.0;
            let clean_unit = dirty_at_notional - accrued;
            Ok((clean_unit * 1_000_000.0).round() / 1_000_000.0)
        }
    }
}

/// Candidate deliverable bond in a bond-future delivery basket.
#[derive(Debug, Clone)]
pub struct DeliverableBond {
    /// Deliverable fixed-rate bond (`settlement` = spot settlement date).
    pub bond: FixedRateBond,
    /// Official exchange conversion factor.
    pub conversion_factor: f64,
}

/// Cheapest-to-deliver (`CTD`) selection summary for a bond-future basket.
#[derive(Debug, Clone, PartialEq)]
pub struct CtdSelection {
    /// Index of the selected CTD bond in the supplied basket.
    pub basket_index: usize,
    /// Conversion factor of the CTD bond.
    pub conversion_factor: f64,
    /// Gross basis (`clean_spot - futures_price * CF`, per 100 face).
    pub gross_basis: f64,
    /// Net basis (`forward_clean(repo_rate) - futures_price * CF`, per 100 face).
    pub net_basis: f64,
    /// Implied repo rate (decimal).
    pub implied_repo: f64,
}

/// Evaluates a deliverable bond basket and selects the Cheapest-to-Deliver (`CTD`) bond
/// maximising implied repo rate (and breaking exact ties by minimum net basis).
///
/// # Errors
///
/// Returns an error if `basket` is empty or bond/repo calculations fail.
pub fn select_cheapest_to_deliver(
    basket: &[DeliverableBond],
    futures_price: f64,
    delivery_date: Date,
    financing_repo_rate: f64,
    repo_day_count: DayCount,
    market: &Market<f64>,
    context: &MarketContext,
) -> Result<CtdSelection> {
    if basket.is_empty() {
        return Err(Error::InvalidSpecification(
            "CTD selection requires at least one deliverable bond".into(),
        ));
    }
    let mut best: Option<CtdSelection> = None;
    for (idx, item) in basket.iter().enumerate() {
        let fut = BondFuture {
            bond: item.bond.clone(),
            conversion_factor: item.conversion_factor,
            futures_price,
            delivery_date,
            notional: item.bond.notional,
        };
        let gross_basis = fut.basis(market, context)?;
        let implied_repo = fut.implied_repo(market, context)?;
        let spot_clean = item.bond.clean_price(market, context)?;
        let repo = RepoContract {
            bond: item.bond.clone(),
            start_date: item.bond.settlement,
            end_date: delivery_date,
            repo_rate: financing_repo_rate,
            haircut: 0.0,
            day_count: repo_day_count,
            reverse_repo: true,
        };
        let fwd_clean = repo.forward_clean_price(spot_clean, context)?;
        let net_basis = fwd_clean - futures_price * item.conversion_factor;
        let candidate = CtdSelection {
            basket_index: idx,
            conversion_factor: item.conversion_factor,
            gross_basis,
            net_basis,
            implied_repo,
        };
        let replace = match &best {
            None => true,
            Some(prev) => {
                candidate.implied_repo > prev.implied_repo + 1e-12
                    || ((candidate.implied_repo - prev.implied_repo).abs() <= 1e-12
                        && candidate.net_basis < prev.net_basis)
            }
        };
        if replace {
            best = Some(candidate);
        }
    }
    best.ok_or_else(|| Error::InvalidSpecification("empty deliverable basket".into()))
}
