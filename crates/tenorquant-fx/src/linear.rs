//! Deliverable and non-deliverable FX linear products.

use tenorquant_core::{Currency, Date, DayCount, DayCountContext, Real};
use tenorquant_data::{CurrencyPair, IndexId, Measure, QuoteKey};
use tenorquant_market::{
    CalibrationInstrument, Curve, Error, Market, MarketContext, MissingFixingPolicy, Result,
    fx_fixing_date, fx_forward_curve, fx_spot,
};
use tenorquant_pricing::{Priceable, PricingResult};

fn validate_notional(notional: f64) -> Result<()> {
    if !notional.is_finite() || notional <= 0.0 {
        return Err(Error::InvalidSpecification(
            "FX notional must be positive and finite".into(),
        ));
    }
    Ok(())
}

fn validate_rate(rate: f64, name: &str) -> Result<()> {
    if !rate.is_finite() || rate <= 0.0 {
        return Err(Error::InvalidSpecification(format!(
            "{name} must be positive and finite"
        )));
    }
    Ok(())
}

/// A directly quoted FX spot rate used as a calibration instrument.
#[derive(Debug, Clone)]
pub struct FxSpotQuote {
    /// Currency pair.
    pub pair: CurrencyPair,
    /// Spot quote key, normally with [`Measure::FxRate`].
    pub quote_key: QuoteKey,
}

impl<T: Real> CalibrationInstrument<T> for FxSpotQuote {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, _context: &MarketContext) -> Result<T> {
        fx_spot(market, &self.pair)
    }
}

/// A deliverable forward exchange of base currency for quote currency.
#[derive(Debug, Clone)]
pub struct FxForward {
    /// Base/quote currency pair.
    pub pair: CurrencyPair,
    /// Positive base-currency notional.
    pub base_notional: f64,
    /// Contracted quote-currency units per base-currency unit.
    pub fixed_forward: f64,
    /// Exchange and settlement date.
    pub settlement: Date,
    /// Forward outright or forward-points calibration quote key.
    pub quote_key: QuoteKey,
}

impl FxForward {
    /// Returns the covered-interest-parity forward outright.
    ///
    /// # Errors
    ///
    /// Propagates missing FX and discount-curve errors.
    pub fn fair_forward<T: Real>(&self, market: &Market<T>, _context: &MarketContext) -> Result<T> {
        fx_forward_curve(market, &self.pair)?.value(self.settlement)
    }

    /// Returns model forward points in quote-currency units per base-currency unit.
    ///
    /// # Errors
    ///
    /// Propagates market-data errors.
    pub fn fair_points<T: Real>(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        Ok(self.fair_forward(market, context)? - fx_spot(market, &self.pair)?)
    }

    /// Prices a base-currency purchase in quote-currency present-value units.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid inputs, a matured contract, or missing market data.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        validate_notional(self.base_notional)?;
        validate_rate(self.fixed_forward, "fixed FX forward")?;
        if self.settlement < context.valuation {
            return Err(Error::InvalidSpecification(
                "cannot price an FX forward before its settlement without lifecycle cashflows"
                    .into(),
            ));
        }
        let discount = market
            .discount(self.pair.quote, self.pair.quote)?
            .value(self.settlement)?;
        Ok(PricingResult::new(
            T::from_f64(self.base_notional)
                * (self.fair_forward(market, context)? - T::from_f64(self.fixed_forward))
                * discount,
        ))
    }
}

impl Priceable for FxForward {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        FxForward::price(self, market, context)
    }
}

impl<T: Real> CalibrationInstrument<T> for FxForward {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        match self.quote_key.measure {
            Measure::FxRate => self.fair_forward(market, context),
            Measure::FxPoints => self.fair_points(market, context),
            _ => Err(Error::InvalidSpecification(
                "FX forward calibration requires an FxRate or FxPoints quote".into(),
            )),
        }
    }
}

/// An FX swap buying base currency at the near date and selling it at the far date.
#[derive(Debug, Clone)]
pub struct FxSwap {
    /// Base/quote currency pair.
    pub pair: CurrencyPair,
    /// Positive base-currency notional at both exchanges.
    pub base_notional: f64,
    /// Contracted near-leg exchange rate.
    pub near_rate: f64,
    /// Contracted far-leg exchange rate.
    pub far_rate: f64,
    /// Near exchange date.
    pub near_date: Date,
    /// Far exchange date.
    pub far_date: Date,
}

impl FxSwap {
    /// Prices the near purchase and far sale in quote-currency present-value units.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid dates/rates or missing market data.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        if self.near_date >= self.far_date {
            return Err(Error::InvalidSpecification(
                "FX swap near date must precede its far date".into(),
            ));
        }
        let key = QuoteKey {
            instrument: tenorquant_data::InstrumentKey::Security("FX.SWAP.INTERNAL".parse()?),
            measure: Measure::FxRate,
            side: tenorquant_data::Side::Mid,
        };
        let near = FxForward {
            pair: self.pair,
            base_notional: self.base_notional,
            fixed_forward: self.near_rate,
            settlement: self.near_date,
            quote_key: key.clone(),
        }
        .price(market, context)?
        .pv()
        .clone();
        let far = FxForward {
            pair: self.pair,
            base_notional: self.base_notional,
            fixed_forward: self.far_rate,
            settlement: self.far_date,
            quote_key: key,
        }
        .price(market, context)?
        .pv()
        .clone();
        Ok(PricingResult::new(near - far))
    }
}

impl Priceable for FxSwap {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        FxSwap::price(self, market, context)
    }
}

/// A non-deliverable forward settled in the pair's quote currency.
#[derive(Debug, Clone)]
pub struct NonDeliverableForward {
    /// Non-deliverable base/settlement quote currency pair.
    pub pair: CurrencyPair,
    /// Positive base-currency notional used to calculate the settlement amount.
    pub base_notional: f64,
    /// Contracted forward rate.
    pub fixed_forward: f64,
    /// Published FX fixing index.
    pub fixing_index: IndexId,
    /// Fixing observation date.
    pub fixing_date: Date,
    /// Cash settlement date in quote currency.
    pub settlement: Date,
    /// Forward calibration quote key.
    pub quote_key: QuoteKey,
}

impl NonDeliverableForward {
    /// Returns a stored fixing or a projected forward when policy permits.
    ///
    /// # Errors
    ///
    /// Returns an error for an incompatible fixing index, missing historical fixing, or market data.
    pub fn fixing_or_forward<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        let index = context.reference_data.fx_fixing(&self.fixing_index)?;
        if index.pair != self.pair {
            return Err(Error::InvalidSpecification(format!(
                "fixing index {} does not match {}",
                self.fixing_index,
                self.pair.code()
            )));
        }
        let fixing_date = fx_fixing_date(
            &context.reference_data,
            &self.fixing_index,
            self.fixing_date,
        )?;
        if let Some(fixing) = market.fixings().get(&self.fixing_index, fixing_date) {
            return Ok(T::from_f64(fixing.value));
        }
        if fixing_date < context.valuation
            && context.missing_fixing_policy == MissingFixingPolicy::Error
        {
            return Err(Error::MissingData(format!(
                "fixing {} on {}",
                self.fixing_index, self.fixing_date
            )));
        }
        fx_forward_curve(market, &self.pair)?.value(fixing_date)
    }

    /// Prices the quote-currency settlement amount and discounts it to valuation.
    ///
    /// # Errors
    ///
    /// Propagates validation, fixing, FX, and discounting errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        validate_notional(self.base_notional)?;
        validate_rate(self.fixed_forward, "fixed NDF forward")?;
        if self.settlement < context.valuation || self.fixing_date > self.settlement {
            return Err(Error::InvalidSpecification(
                "NDF dates are inconsistent with valuation or settlement".into(),
            ));
        }
        let discount = market
            .discount(self.pair.quote, self.pair.quote)?
            .value(self.settlement)?;
        Ok(PricingResult::new(
            T::from_f64(self.base_notional)
                * (self.fixing_or_forward(market, context)? - T::from_f64(self.fixed_forward))
                * discount,
        ))
    }
}

impl Priceable for NonDeliverableForward {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        NonDeliverableForward::price(self, market, context)
    }
}

impl<T: Real> CalibrationInstrument<T> for NonDeliverableForward {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        self.fixing_or_forward(market, context)
    }
}

/// An FX money-market deposit observable in one leg currency used to bootstrap short-end FX or
/// cross-currency discount curves (`FX02`).
#[derive(Debug, Clone)]
pub struct FxDeposit {
    /// Deposit currency.
    pub currency: Currency,
    /// Accrual start date (typically spot date).
    pub start: Date,
    /// Accrual end / maturity date.
    pub end: Date,
    /// Positive deposit principal in `currency`.
    pub notional: f64,
    /// Contracted simple annualised deposit rate as a decimal.
    pub rate: f64,
    /// Money-market day-count basis (`Act360` or `Act365F`).
    pub day_count: DayCount,
    /// Calibration quote key (`Measure::ParRate` or `Measure::Yield`).
    pub quote_key: QuoteKey,
}

impl FxDeposit {
    /// Returns the curve-implied simple money-market deposit rate.
    ///
    /// # Errors
    ///
    /// Returns an error for reversed dates, non-positive year fraction, or missing discount curve.
    pub fn fair_rate<T: Real>(&self, market: &Market<T>, _context: &MarketContext) -> Result<T> {
        if self.end <= self.start {
            return Err(Error::InvalidSpecification(
                "FX deposit maturity must follow start date".into(),
            ));
        }
        let tau = self
            .day_count
            .year_fraction(self.start, self.end, DayCountContext::default())?;
        if tau <= 0.0 {
            return Err(Error::InvalidSpecification(
                "FX deposit accrual fraction must be positive".into(),
            ));
        }
        let discount = market.discount(self.currency, self.currency)?;
        let df_start = discount.value(self.start)?;
        let df_end = discount.value(self.end)?;
        Ok((df_start / df_end - T::from_f64(1.0)) / T::from_f64(tau))
    }

    /// Prices the deposit (placer perspective: `-N * DF(start) + N * (1 + r * tau) * DF(end)`).
    ///
    /// # Errors
    ///
    /// Propagates validation or discounting errors.
    pub fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        validate_notional(self.notional)?;
        if !self.rate.is_finite() || self.end <= self.start || self.end < context.valuation {
            return Err(Error::InvalidSpecification(
                "FX deposit rate or dates are invalid".into(),
            ));
        }
        let tau = self
            .day_count
            .year_fraction(self.start, self.end, DayCountContext::default())?;
        let discount = market.discount(self.currency, self.currency)?;
        let redemption =
            T::from_f64(self.notional * (1.0 + self.rate * tau)) * discount.value(self.end)?;
        let initial = if self.start >= context.valuation {
            T::from_f64(self.notional) * discount.value(self.start)?
        } else {
            T::from_f64(0.0)
        };
        Ok(PricingResult::new(redemption - initial))
    }
}

impl Priceable for FxDeposit {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        FxDeposit::price(self, market, context)
    }
}

impl<T: Real> CalibrationInstrument<T> for FxDeposit {
    fn key(&self) -> &QuoteKey {
        &self.quote_key
    }

    fn value(&self, market: &Market<T>, context: &MarketContext) -> Result<T> {
        if !matches!(self.quote_key.measure, Measure::ParRate | Measure::Yield) {
            return Err(Error::InvalidSpecification(
                "FX deposit calibration requires a ParRate or Yield quote".into(),
            ));
        }
        self.fair_rate(market, context)
    }
}
