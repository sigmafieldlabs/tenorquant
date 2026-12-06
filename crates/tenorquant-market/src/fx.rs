//! FX spot, dated forward points, forward curves, and calibration builders.

use std::collections::BTreeMap;
use std::sync::Arc;

use tenorquant_core::{Calendar, CalendarId, Currency, Date, Real, VariableId};
use tenorquant_data::{CurrencyPair, IndexId, ReferenceData, UsdHolidayRule};

use crate::{
    Curve, CurveValueKind, Market, MarketBuilder, MarketContext, MarketObjectBuilder,
    MarketObjectId, MarketObjectKind, Result,
};

/// The standard ID of the FX market extension object.
pub const FX_RATES_ID: &str = "FX.RATES";

/// FX spot and dated forward-point data for currency pairs.
///
/// Rates are expressed in quote-currency units per base-currency unit. Forward points are stored
/// as actual quote-currency amounts, not pips, and each point applies to one settlement date.
#[derive(Debug, Clone)]
pub struct FxRates<T: Real> {
    /// Spot rates keyed by currency pair.
    pub spot: BTreeMap<CurrencyPair, T>,
    /// Forward points keyed by currency pair and settlement date.
    pub forward_points: BTreeMap<(CurrencyPair, Date), T>,
}

impl<T: Real> Default for FxRates<T> {
    fn default() -> Self {
        Self {
            spot: BTreeMap::new(),
            forward_points: BTreeMap::new(),
        }
    }
}

impl<T: Real> FxRates<T> {
    /// Creates FX rates with explicit spot and dated forward-point maps.
    pub fn new(
        spot: BTreeMap<CurrencyPair, T>,
        forward_points: BTreeMap<(CurrencyPair, Date), T>,
    ) -> Self {
        Self {
            spot,
            forward_points,
        }
    }

    /// Returns spot for `pair`.
    ///
    /// # Errors
    ///
    /// Returns an error for an unknown pair.
    pub fn spot(&self, pair: &CurrencyPair) -> Result<T> {
        self.spot
            .get(pair)
            .cloned()
            .ok_or_else(|| crate::Error::MissingData(format!("FX spot for {}", pair.code())))
    }

    /// Returns forward points for `pair` and `settlement`.
    ///
    /// # Errors
    ///
    /// Returns an error for an unknown pair/date combination.
    pub fn forward_points(&self, pair: &CurrencyPair, settlement: Date) -> Result<T> {
        self.forward_points
            .get(&(*pair, settlement))
            .cloned()
            .ok_or_else(|| {
                crate::Error::MissingData(format!(
                    "FX forward points for {} on {settlement}",
                    pair.code()
                ))
            })
    }
}

/// The extension kind for [`FxRates`].
#[derive(Debug)]
pub struct FxRatesKind;

impl MarketObjectKind for FxRatesKind {
    type Object<T: Real> = FxRates<T>;
}

/// Returns spot FX for a currency pair.
///
/// # Errors
///
/// Returns an error for missing FX data or an unknown pair.
pub fn fx_spot<T: Real>(market: &Market<T>, pair: &CurrencyPair) -> Result<T> {
    let rates = market.get::<FxRatesKind>(&MarketObjectId::new(FX_RATES_ID)?)?;
    rates.spot(pair)
}

/// Returns forward points for a currency pair and settlement date.
///
/// # Errors
///
/// Returns an error for missing FX data or an unknown pair/date combination.
pub fn fx_forward_points<T: Real>(
    market: &Market<T>,
    pair: &CurrencyPair,
    settlement: Date,
) -> Result<T> {
    let rates = market.get::<FxRatesKind>(&MarketObjectId::new(FX_RATES_ID)?)?;
    rates.forward_points(pair, settlement)
}

/// A forward FX curve from spot and two currency discount curves.
pub struct FxForwardCurve<T: Real> {
    pair: CurrencyPair,
    spot: T,
    base_curve: Arc<dyn Curve<T>>,
    quote_curve: Arc<dyn Curve<T>>,
}

impl<T: Real> FxForwardCurve<T> {
    /// Creates a forward curve using covered-interest parity.
    pub fn new(
        pair: CurrencyPair,
        spot: T,
        base_curve: Arc<dyn Curve<T>>,
        quote_curve: Arc<dyn Curve<T>>,
    ) -> Self {
        Self {
            pair,
            spot,
            base_curve,
            quote_curve,
        }
    }

    /// Returns the currency pair.
    pub fn pair(&self) -> CurrencyPair {
        self.pair
    }
}

impl<T: Real> Curve<T> for FxForwardCurve<T> {
    fn valuation_date(&self) -> Date {
        self.base_curve.valuation_date()
    }

    fn value_kind(&self) -> CurveValueKind {
        CurveValueKind::Line
    }

    fn value(&self, date: Date) -> Result<T> {
        Ok(self.spot.clone() * self.base_curve.value(date)? / self.quote_curve.value(date)?)
    }
}

/// Returns a covered-interest-parity forward curve for a currency pair.
///
/// For `F(t) = S × DF_base(t) / DF_quote(t)`, rates are quote units per base unit.
///
/// # Errors
///
/// Returns an error for missing FX data, mismatched curve dates, or missing discount curves.
pub fn fx_forward_curve<T: Real>(
    market: &Market<T>,
    pair: &CurrencyPair,
) -> Result<FxForwardCurve<T>> {
    let spot = fx_spot(market, pair)?;
    let base = market.discount(pair.base, pair.base)?;
    let quote = market.discount(pair.quote, pair.quote)?;
    if base.valuation_date() != quote.valuation_date() {
        return Err(crate::Error::InvalidSpecification(
            "FX discount curves have different valuation dates".into(),
        ));
    }
    Ok(FxForwardCurve::new(*pair, spot, base, quote))
}

/// Returns `spot × base_discount_factor / quote_discount_factor` with AD preserved.
///
/// This scalar convenience function uses the same convention as [`fx_forward_curve`] and is useful
/// at binding boundaries where discount factors have already been evaluated.
///
/// # Errors
///
/// Returns an error when any input is non-finite or not strictly positive.
pub fn covered_interest_forward<T: Real>(spot: T, base_df: T, quote_df: T) -> Result<T> {
    if !spot.value().is_finite()
        || spot.value() <= 0.0
        || !base_df.value().is_finite()
        || base_df.value() <= 0.0
        || !quote_df.value().is_finite()
        || quote_df.value() <= 0.0
    {
        return Err(crate::Error::InvalidSpecification(
            "covered-interest inputs must be positive and finite".into(),
        ));
    }
    Ok(spot * base_df / quote_df)
}

/// Converts an amount from base currency to quote currency using covered-interest forward FX.
///
/// # Errors
///
/// Returns an error for missing FX data or curves.
pub fn convert_to_quote<T: Real>(
    market: &Market<T>,
    pair: &CurrencyPair,
    amount: T,
    date: Date,
) -> Result<T> {
    if pair.base == pair.quote {
        return Ok(amount);
    }
    Ok(amount * fx_forward_curve(market, pair)?.value(date)?)
}

/// Returns a currency pair from base and quote codes.
///
/// # Errors
///
/// Propagates invalid currency and pair errors.
pub fn currency_pair(base: &str, quote: &str) -> Result<CurrencyPair> {
    CurrencyPair::new(Currency::new(base)?, Currency::new(quote)?).map_err(Into::into)
}

/// Resolves a fixing date using only the adjustment declared by its administrator index.
///
/// # Errors
///
/// Returns an error for an unknown index/calendar or invalid adjusted date.
pub fn fx_fixing_date(reference: &ReferenceData, index: &IndexId, requested: Date) -> Result<Date> {
    let convention = reference.fx_fixing(index)?;
    Ok(reference
        .calendar(&convention.calendar)?
        .adjust(requested, convention.adjustment)?)
}

/// Constructs the joint settlement calendar for a currency pair.
///
/// `UsdHolidayRule::Ignore` removes the US calendar from the joint set. `Include` retains the
/// configured calendars and requires a US settlement calendar whenever one leg is USD, making the
/// USD valuation center explicit rather than implicit.
///
/// # Errors
///
/// Returns an error for missing pair/calendar data or an empty joint calendar.
pub fn fx_settlement_calendar(reference: &ReferenceData, pair: &CurrencyPair) -> Result<Calendar> {
    let convention = reference.currency_pair(pair)?;
    let mut calendars = Vec::new();
    let mut has_us = false;
    for id in &convention.settlement_calendars {
        if id.as_str() == "US.SETTLEMENT" {
            has_us = true;
            if convention.usd_holiday_rule == UsdHolidayRule::Ignore {
                continue;
            }
        }
        calendars.push(reference.calendar(id)?.clone());
    }
    let involves_usd = pair.base.code() == "USD" || pair.quote.code() == "USD";
    if involves_usd && convention.usd_holiday_rule == UsdHolidayRule::Include && !has_us {
        return Err(crate::Error::MissingData(format!(
            "US settlement calendar for {}",
            pair.code()
        )));
    }
    if calendars.is_empty() {
        return Err(crate::Error::MissingData(format!(
            "joint settlement calendar for {}",
            pair.code()
        )));
    }
    Ok(Calendar::union_holidays(
        CalendarId::new(format!("FX.{}.SETTLEMENT", pair.code()))?,
        calendars,
    ))
}

/// Computes an FX spot settlement date using the pair's joint settlement calendars.
///
/// `UsdHolidayRule::Ignore` removes the US calendar from the joint set. `Include` retains the
/// configured calendars and requires a US settlement calendar whenever one leg is USD, making the
/// USD valuation center explicit rather than implicit.
///
/// # Errors
///
/// Returns an error for missing pair/calendar data, an empty joint calendar, or date failure.
pub fn fx_settlement_date(
    reference: &ReferenceData,
    pair: &CurrencyPair,
    date: Date,
) -> Result<Date> {
    let convention = reference.currency_pair(pair)?;
    let joint = fx_settlement_calendar(reference, pair)?;
    Ok(joint.add_business_days(date, convention.spot_lag)?)
}

/// Builds or updates one FX spot rate as a calibration variable.
pub struct FxSpotBuilder {
    pair: CurrencyPair,
    variable: VariableId,
    initial: f64,
}

impl FxSpotBuilder {
    /// Creates a spot builder with a finite positive initial rate.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid initial rate or variable ID.
    pub fn new(pair: CurrencyPair, initial: f64) -> Result<Self> {
        if !initial.is_finite() || initial <= 0.0 {
            return Err(crate::Error::InvalidSpecification(
                "FX spot initial value must be positive and finite".into(),
            ));
        }
        Ok(Self {
            variable: VariableId::new(format!("FX.SPOT|{}", pair.code()))?,
            pair,
            initial,
        })
    }
}

impl<T: Real> MarketObjectBuilder<T> for FxSpotBuilder {
    fn variables(&self) -> &[VariableId] {
        std::slice::from_ref(&self.variable)
    }

    fn initial_values(&self) -> &[f64] {
        std::slice::from_ref(&self.initial)
    }

    fn build(
        &self,
        parameters: &[T],
        market: &mut MarketBuilder<T>,
        _context: &MarketContext,
    ) -> Result<()> {
        let value = one_parameter(parameters, "FX spot")?;
        market.update_object::<FxRatesKind>(
            MarketObjectId::new(FX_RATES_ID)?,
            FxRates::default,
            |rates| {
                rates.spot.insert(self.pair, value);
            },
        );
        Ok(())
    }
}

/// Builds or updates one dated FX forward-point quote as a calibration variable.
pub struct FxForwardPointBuilder {
    pair: CurrencyPair,
    settlement: Date,
    variable: VariableId,
    initial: f64,
}

impl FxForwardPointBuilder {
    /// Creates a dated forward-point builder with a finite initial value.
    ///
    /// # Errors
    ///
    /// Returns an error for an invalid initial value or variable ID.
    pub fn new(pair: CurrencyPair, settlement: Date, initial: f64) -> Result<Self> {
        if !initial.is_finite() {
            return Err(crate::Error::InvalidSpecification(
                "FX forward-point initial value must be finite".into(),
            ));
        }
        Ok(Self {
            variable: VariableId::new(format!("FX.POINTS|{}|{settlement}", pair.code()))?,
            pair,
            settlement,
            initial,
        })
    }
}

impl<T: Real> MarketObjectBuilder<T> for FxForwardPointBuilder {
    fn variables(&self) -> &[VariableId] {
        std::slice::from_ref(&self.variable)
    }

    fn initial_values(&self) -> &[f64] {
        std::slice::from_ref(&self.initial)
    }

    fn build(
        &self,
        parameters: &[T],
        market: &mut MarketBuilder<T>,
        _context: &MarketContext,
    ) -> Result<()> {
        let value = one_parameter(parameters, "FX forward point")?;
        market.update_object::<FxRatesKind>(
            MarketObjectId::new(FX_RATES_ID)?,
            FxRates::default,
            |rates| {
                rates
                    .forward_points
                    .insert((self.pair, self.settlement), value);
            },
        );
        Ok(())
    }
}

fn one_parameter<T: Real>(parameters: &[T], name: &str) -> Result<T> {
    if parameters.len() != 1 {
        return Err(crate::Error::InvalidSpecification(format!(
            "{name} builder requires exactly one parameter"
        )));
    }
    parameters.first().cloned().ok_or_else(|| {
        crate::Error::InvalidSpecification(format!("{name} builder parameter is missing"))
    })
}
