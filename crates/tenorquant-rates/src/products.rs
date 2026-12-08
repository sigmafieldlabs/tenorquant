//! Remaining P1 linear products and explicit package weights.

use tenorquant_core::{CalendarId, Currency, Date, DayCount, DayCountContext, Real, Tenor};
use tenorquant_data::{IndexId, QuoteKey};
use tenorquant_market::{CalibrationInstrument, Market, MarketContext, Result};
use tenorquant_pricing::{Priceable, PricingResult};

use crate::{Ois, RfrCoupon, RfrFixingMethod, RfrLeg, forward_rate, projected_rate};

/// A term-rate or IBOR coupon observation.
#[derive(Debug, Clone)]
pub struct IborCoupon {
    /// Published index.
    pub index: IndexId,
    /// Fixing calendar.
    pub calendar: CalendarId,
    /// Accrual start.
    pub accrual_start: Date,
    /// Accrual end.
    pub accrual_end: Date,
    /// Index tenor.
    pub tenor: Tenor,
    /// Accrual day count.
    pub day_count: DayCount,
    /// Spread as a decimal.
    pub spread: f64,
}

/// Returns a term-rate fixing or forecast, with curve-based stub interpolation.
///
/// # Errors
///
/// Returns an error for missing historical fixings under the strict policy or invalid periods.
pub fn ibor_rate<T: Real>(
    coupon: &IborCoupon,
    market: &Market<T>,
    context: &MarketContext,
) -> Result<T> {
    if coupon.accrual_start >= coupon.accrual_end {
        return Err(tenorquant_market::Error::InvalidSpecification(
            "IBOR accrual period must be positive".into(),
        ));
    }
    if let Some(fixing) = market.fixings().get(&coupon.index, coupon.accrual_start) {
        return Ok(T::from_f64(fixing.value + coupon.spread));
    }
    if coupon.accrual_start < context.valuation {
        return Err(tenorquant_market::Error::MissingData(format!(
            "fixing {} on {}",
            coupon.index, coupon.accrual_start
        )));
    }
    let curve = crate::forecast_curve(market, &coupon.index)?;
    let fraction = coupon.day_count.year_fraction(
        coupon.accrual_start,
        coupon.accrual_end,
        DayCountContext::default(),
    )?;
    Ok(
        (curve.value(coupon.accrual_start)? / curve.value(coupon.accrual_end)? - T::from_f64(1.0))
            / T::from_f64(fraction)
            + T::from_f64(coupon.spread),
    )
}

/// A single fixed-rate deposit.
#[derive(Debug, Clone)]
pub struct Deposit {
    /// Start date.
    pub start: Date,
    /// End date.
    pub end: Date,
    /// Payment date.
    pub payment: Date,
    /// Notional in currency units.
    pub notional: f64,
    /// Fixed deposit rate as a decimal.
    pub rate: f64,
    /// Accrual day count.
    pub day_count: DayCount,
    /// Deposit currency.
    pub currency: Currency,
    /// Calibration quote key.
    pub quote_key: QuoteKey,
}

impl Deposit {
    /// Prices the deposit in its currency.
    ///
    /// # Errors
    ///
    /// Propagates day-count and discounting errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        if self.payment < context.valuation {
            return Ok(PricingResult::new(T::from_f64(0.0)));
        }
        let fraction =
            self.day_count
                .year_fraction(self.start, self.end, DayCountContext::default())?;
        let curve = market.discount(self.currency, self.currency)?;
        Ok(PricingResult::new(
            T::from_f64(self.notional * (1.0 + self.rate * fraction))
                * curve.value(self.payment)?,
        ))
    }

    /// Returns the simple par deposit rate.
    ///
    /// # Errors
    ///
    /// Propagates discounting errors.
    pub fn par_rate<T: Real>(&self, market: &Market<T>, _context: &MarketContext) -> Result<T> {
        let curve = market.discount(self.currency, self.currency)?;
        let fraction =
            self.day_count
                .year_fraction(self.start, self.end, DayCountContext::default())?;
        Ok((T::from_f64(1.0) / curve.value(self.end)? - T::from_f64(1.0)) / T::from_f64(fraction))
    }
}

impl Priceable for Deposit {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        Deposit::price(self, market, context)
    }
}

impl<T: Real> CalibrationInstrument<T> for Deposit {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        self.par_rate(market, context)
    }
}

/// A forward rate agreement with settlement discounting.
#[derive(Debug, Clone)]
pub struct Fra {
    /// Accrual start.
    pub accrual_start: Date,
    /// Accrual end.
    pub accrual_end: Date,
    /// Settlement/payment date.
    pub payment: Date,
    /// Notional in currency units.
    pub notional: f64,
    /// Fixed FRA rate as a decimal.
    pub fixed_rate: f64,
    /// Floating index.
    pub index: IndexId,
    /// Fixing calendar.
    pub calendar: CalendarId,
    /// Accrual day count.
    pub day_count: DayCount,
    /// FRA currency.
    pub currency: Currency,
    /// Calibration quote key.
    pub quote_key: QuoteKey,
}

impl Fra {
    /// Returns the forward rate used by the FRA.
    ///
    /// # Errors
    ///
    /// Propagates fixing and curve errors.
    pub fn forward<T: Real>(&self, market: &Market<T>, _context: &MarketContext) -> Result<T> {
        forward_rate(
            market,
            &self.index,
            self.accrual_start,
            self.accrual_end,
            self.day_count,
        )
    }

    /// Prices the FRA with settlement discounting.
    ///
    /// # Errors
    ///
    /// Propagates forward, accrual, and discounting errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        let forward = self.forward(market, context)?;
        let fraction = self.day_count.year_fraction(
            self.accrual_start,
            self.accrual_end,
            DayCountContext::default(),
        )?;
        let discount = market
            .discount(self.currency, self.currency)?
            .value(self.payment)?;
        let settlement = (forward.clone() - T::from_f64(self.fixed_rate)) * T::from_f64(fraction)
            / (T::from_f64(1.0) + forward.clone() * T::from_f64(fraction));
        Ok(PricingResult::new(
            T::from_f64(self.notional) * settlement * discount,
        ))
    }

    /// Returns the par fixed rate, which is the forward rate.
    ///
    /// # Errors
    ///
    /// Propagates forward and curve errors.
    pub fn par_rate<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        self.forward(market, context)
    }
}

impl Priceable for Fra {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        Fra::price(self, market, context)
    }
}

impl<T: Real> CalibrationInstrument<T> for Fra {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        self.par_rate(market, context)
    }
}

/// The floating family of a STIR future.
#[derive(Debug, Clone)]
pub enum StirFutureKind {
    /// Overnight RFR with its fixing method.
    Rfr(RfrFixingMethod),
    /// Term rate or IBOR.
    Ibor,
}

/// A short-term interest-rate future with price `100 - rate`.
#[derive(Debug, Clone)]
pub struct StirFuture {
    /// Floating index.
    pub index: IndexId,
    /// Fixing calendar.
    pub calendar: CalendarId,
    /// Accrual start.
    pub accrual_start: Date,
    /// Accrual end.
    pub accrual_end: Date,
    /// Accrual day count.
    pub day_count: DayCount,
    /// Rate family.
    pub kind: StirFutureKind,
    /// Convexity adjustment in price points.
    pub convexity_adjustment: f64,
    /// Calibration quote key.
    pub quote_key: QuoteKey,
}

impl StirFuture {
    /// Returns the future's projected rate as a decimal.
    ///
    /// # Errors
    ///
    /// Propagates projection and curve errors.
    pub fn rate<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        match &self.kind {
            StirFutureKind::Rfr(fixing) => projected_rate(
                &RfrCoupon {
                    index: self.index.clone(),
                    calendar: self.calendar.clone(),
                    accrual_start: self.accrual_start,
                    accrual_end: self.accrual_end,
                    day_count: self.day_count,
                    spread: 0.0,
                    fixing: fixing.clone(),
                },
                market,
                context,
            ),
            StirFutureKind::Ibor => ibor_rate(
                &IborCoupon {
                    index: self.index.clone(),
                    calendar: self.calendar.clone(),
                    accrual_start: self.accrual_start,
                    accrual_end: self.accrual_end,
                    tenor: Tenor::Months(3),
                    day_count: self.day_count,
                    spread: 0.0,
                },
                market,
                context,
            ),
        }
    }

    /// Returns the futures price in price points.
    ///
    /// # Errors
    ///
    /// Propagates projection errors.
    pub fn price<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        Ok(T::from_f64(100.0)
            - self.rate(market, context)? * T::from_f64(100.0)
            - T::from_f64(self.convexity_adjustment))
    }
}

impl<T: Real> CalibrationInstrument<T> for StirFuture {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        self.price(market, context)
    }
}

/// A float/float basis swap with an explicit spread leg.
#[derive(Debug, Clone)]
pub struct BasisSwap {
    /// First floating leg.
    pub first: RfrLeg,
    /// Second floating leg.
    pub second: RfrLeg,
    /// Whether the spread is applied to the first leg; otherwise the second.
    pub spread_on_first: bool,
    /// Spread as a decimal.
    pub spread: f64,
    /// Calibration quote key.
    pub quote_key: QuoteKey,
}

impl BasisSwap {
    /// Prices the basis swap.
    ///
    /// # Errors
    ///
    /// Propagates leg and discounting errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        Ok(PricingResult::new(
            self.first.pv(market, context)? - self.second.pv(market, context)?,
        ))
    }

    /// Returns the spread that makes the swap par.
    ///
    /// # Errors
    ///
    /// Propagates leg and discounting errors and rejects a zero annuity.
    pub fn par_spread<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        let annuity = spread_annuity(
            if self.spread_on_first {
                &self.first
            } else {
                &self.second
            },
            market,
            context,
        )?;
        if annuity.value().abs() <= 1e-14 {
            return Err(tenorquant_market::Error::InvalidSpecification(
                "basis-spread annuity is zero".into(),
            ));
        }
        Ok((self.second.pv(market, context)? - self.first.pv(market, context)?) / annuity)
    }
}

impl Priceable for BasisSwap {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        BasisSwap::price(self, market, context)
    }
}

impl<T: Real> CalibrationInstrument<T> for BasisSwap {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        self.par_spread(market, context)
    }
}

/// A zero-coupon fixed-versus-floating swap with a single compounded bullet payment.
#[derive(Debug, Clone)]
pub struct ZeroCouponSwap {
    /// Start date.
    pub start: Date,
    /// End date.
    pub end: Date,
    /// Payment date.
    pub payment: Date,
    /// Notional in currency units.
    pub notional: f64,
    /// Fixed compounded rate as a decimal.
    pub fixed_rate: f64,
    /// Accrual day count used for compounding years.
    pub day_count: DayCount,
    /// Swap currency.
    pub currency: Currency,
    /// Calibration quote key.
    pub quote_key: QuoteKey,
}

impl ZeroCouponSwap {
    /// Prices the zero-coupon swap.
    ///
    /// # Errors
    ///
    /// Propagates compounding and discounting errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        if self.payment < context.valuation {
            return Ok(PricingResult::new(T::from_f64(0.0)));
        }
        let curve = market.discount(self.currency, self.currency)?;
        let years =
            self.day_count
                .year_fraction(self.start, self.end, DayCountContext::default())?;
        let fixed_amount = (T::from_f64(1.0) + T::from_f64(self.fixed_rate)).powf(years)?;
        let eff_start = self.start.max(context.valuation);
        let floating_amount = if eff_start >= self.end {
            T::from_f64(1.0)
        } else {
            curve.value(eff_start)? / curve.value(self.end)?
        };
        Ok(PricingResult::new(
            T::from_f64(self.notional)
                * (fixed_amount - floating_amount)
                * curve.value(self.payment)?,
        ))
    }

    /// Returns the compounded par fixed rate.
    ///
    /// # Errors
    ///
    /// Propagates discounting and compounding errors.
    pub fn par_rate<T: Real>(&self, market: &Market<T>, _context: &MarketContext) -> Result<T> {
        let curve = market.discount(self.currency, self.currency)?;
        let years =
            self.day_count
                .year_fraction(self.start, self.end, DayCountContext::default())?;
        Ok(
            (curve.value(self.start)? / curve.value(self.end)?).powf(1.0 / years)?
                - T::from_f64(1.0),
        )
    }
}

impl Priceable for ZeroCouponSwap {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        ZeroCouponSwap::price(self, market, context)
    }
}

impl<T: Real> CalibrationInstrument<T> for ZeroCouponSwap {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        self.par_rate(market, context)
    }
}

/// A package of OIS instruments with explicit spread, fly, or custom weights.
#[derive(Debug, Clone)]
pub struct InstrumentPackage {
    /// `(weight, instrument)` pairs in package order.
    pub legs: Vec<(f64, Ois)>,
}

impl InstrumentPackage {
    /// Creates a package from weighted OIS legs.
    pub fn new(legs: Vec<(f64, Ois)>) -> Self {
        Self { legs }
    }

    /// Prices the weighted package.
    ///
    /// # Errors
    ///
    /// Propagates component pricing errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        let mut pv = T::from_f64(0.0);
        for (weight, instrument) in &self.legs {
            pv = pv + instrument.price(market, context)?.pv().clone() * T::from_f64(*weight);
        }
        Ok(PricingResult::new(pv))
    }

    /// Returns the weighted par rate.
    ///
    /// # Errors
    ///
    /// Propagates component pricing errors.
    pub fn par_rate<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        let mut rate = T::from_f64(0.0);
        for (weight, instrument) in &self.legs {
            rate = rate + instrument.par_rate(market, context)? * T::from_f64(*weight);
        }
        Ok(rate)
    }
}

impl Priceable for InstrumentPackage {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        InstrumentPackage::price(self, market, context)
    }
}

fn spread_annuity<T: Real>(leg: &RfrLeg, market: &Market<T>, context: &MarketContext) -> Result<T> {
    leg.annuity(market, context)
}
