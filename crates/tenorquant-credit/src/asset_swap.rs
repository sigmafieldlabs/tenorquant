//! New-issue par asset swaps with explicit discounting, projection, and upfront conventions.

use tenorquant_core::{DayCount, DayCountContext, Real, ScheduleSpec, Tenor};
use tenorquant_data::IndexId;
use tenorquant_market::{Error, Market, MarketContext, Result};
use tenorquant_rates::{FixedRateBond, IborCoupon, ibor_rate};

/// Floating-leg conventions for a par asset swap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetSwapConventions {
    /// Published term-rate index used by the floating coupons.
    pub floating_index: IndexId,
    /// Index tenor, retained explicitly for term-rate convention identity.
    pub floating_tenor: Tenor,
    /// Floating-coupon accrual day count.
    pub floating_day_count: DayCount,
}

/// A new-issue par asset swap exchanging bond cashflows for floating coupons plus spread.
///
/// The fixed receiver's clean bond price is an input so risky-bond and discount-curve AD values can
/// flow through the calculation. Both legs use the bond notional and, by default, its schedule.
/// The current contract is new-issue only: valuation, bond settlement, and schedule effective dates
/// must agree. Seasoned settlement, ex-coupon, non-par repayment, gearing, and exercise are not
/// inferred.
#[derive(Debug, Clone)]
pub struct ParAssetSwap {
    /// Fixed-rate bullet bond supplying the contractual fixed-leg cashflows.
    pub bond: FixedRateBond,
    /// Floating-leg index and accrual conventions.
    pub conventions: AssetSwapConventions,
    /// Floating schedule; initially the bond schedule.
    pub floating_schedule: ScheduleSpec,
    /// Whether the valuation-date par upfront is included in NPV and fair-spread calculations.
    /// `true` represents the full new-issue package; `false` supports reference engines that
    /// exclude settlement-date flows by default.
    pub include_upfront: bool,
}

/// Signed components of a fixed-payer par asset swap in currency present-value units.
#[derive(Debug, Clone, PartialEq)]
pub struct AssetSwapValuation<T: Real> {
    /// Positive PV of bond coupons and contractual redemption.
    pub fixed_leg_pv: T,
    /// Positive PV of floating coupons without spread or final notional.
    pub floating_leg_pv: T,
    /// Par receipt `(clean_price - 100) × notional / 100`, discounted to valuation. A positive
    /// premium amount is received by the fixed payer when `include_upfront` is selected.
    pub upfront_pv: T,
    /// Positive PV of one unit of annual floating spread.
    pub spread_annuity: T,
    /// Floating, spread, and optionally upfront PV less fixed PV, plus final floating notional.
    pub npv: T,
}

impl ParAssetSwap {
    /// Creates a new-issue par asset swap using the bond schedule for both legs.
    #[must_use]
    pub fn new(bond: FixedRateBond, conventions: AssetSwapConventions) -> Self {
        let floating_schedule = bond.schedule.clone();
        Self {
            bond,
            conventions,
            floating_schedule,
            include_upfront: true,
        }
    }

    /// Uses a distinct floating schedule without changing the bond's contractual cashflows.
    #[must_use]
    pub fn with_floating_schedule(mut self, schedule: ScheduleSpec) -> Self {
        self.floating_schedule = schedule;
        self
    }

    /// Selects whether the valuation-date upfront belongs to the priced package.
    #[must_use]
    pub fn with_upfront_included(mut self, include: bool) -> Self {
        self.include_upfront = include;
        self
    }

    fn validate(&self, context: &MarketContext) -> Result<()> {
        if self.bond.settlement != context.valuation
            || self.bond.schedule.effective_date != context.valuation
            || self.floating_schedule.effective_date != context.valuation
            || self.floating_schedule.termination_date != self.bond.schedule.termination_date
        {
            return Err(Error::InvalidSpecification(
                "the par asset swap requires matching new-issue valuation/effective dates and maturities"
                    .into(),
            ));
        }
        Ok(())
    }

    /// Prices the fixed-payer package and returns its explicit positive leg/upfront components.
    ///
    /// `bond_clean_price` is per 100 face and `spread` is a decimal annual floating spread. The
    /// upfront is positive when clean price exceeds par. The final floating notional and fixed
    /// redemption are separately included and therefore cancel for equal remaining notionals.
    /// Historical term-rate fixings use the shared `ibor_rate` policy; future coupons use the
    /// configured forecast curve and the bond-currency discount route.
    ///
    /// # Errors
    ///
    /// Returns an error for seasoned valuation, invalid schedules/day counts, missing routes or
    /// fixings, or non-finite/negative accrued periods.
    pub fn value<T: Real>(
        &self,
        bond_clean_price: T,
        spread: T,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<AssetSwapValuation<T>> {
        self.validate(context)?;
        let discount = market.discount(self.bond.currency, self.bond.currency)?;
        if discount.valuation_date() != context.valuation {
            return Err(Error::InvalidSpecification(
                "asset-swap discount curve must share the valuation date".into(),
            ));
        }
        let flows = self.bond.cashflows(context)?;
        let final_payment = flows.last().map(|flow| flow.payment).ok_or_else(|| {
            Error::InvalidSpecification("asset-swap bond has no cashflows".into())
        })?;
        let mut fixed_leg_pv = T::from_f64(0.0);
        for flow in flows {
            fixed_leg_pv =
                fixed_leg_pv + T::from_f64(flow.amount) * discount.value(flow.payment)?;
        }

        let schedule = context
            .reference_data
            .make_schedule(&self.floating_schedule)?;
        let mut floating_leg_pv = T::from_f64(0.0);
        let mut spread_annuity = T::from_f64(0.0);
        for period in schedule.periods() {
            let fraction = self.conventions.floating_day_count.year_fraction(
                period.accrual_start,
                period.accrual_end,
                DayCountContext {
                    schedule: Some(&schedule),
                    calendar: None,
                },
            )?;
            if fraction <= 0.0 {
                return Err(Error::InvalidSpecification(
                    "asset-swap floating accrual period must be positive".into(),
                ));
            }
            let coupon = IborCoupon {
                index: self.conventions.floating_index.clone(),
                calendar: self.floating_schedule.accrual_calendar.clone(),
                accrual_start: period.accrual_start,
                accrual_end: period.accrual_end,
                tenor: self.conventions.floating_tenor,
                day_count: self.conventions.floating_day_count,
                spread: 0.0,
            };
            let annuity =
                T::from_f64(self.bond.notional * fraction) * discount.value(period.payment)?;
            floating_leg_pv =
                floating_leg_pv + ibor_rate(&coupon, market, context)? * annuity.clone();
            spread_annuity = spread_annuity + annuity;
        }
        let upfront_pv = (bond_clean_price - T::from_f64(100.0))
            * T::from_f64(self.bond.notional / 100.0)
            * discount.value(self.bond.settlement)?;
        let final_floating_notional =
            T::from_f64(self.bond.notional) * discount.value(final_payment)?;
        let included_upfront = if self.include_upfront {
            upfront_pv.clone()
        } else {
            T::from_f64(0.0)
        };
        let npv = floating_leg_pv.clone() + included_upfront + spread * spread_annuity.clone()
            - fixed_leg_pv.clone()
            + final_floating_notional;
        Ok(AssetSwapValuation {
            fixed_leg_pv,
            floating_leg_pv,
            upfront_pv,
            spread_annuity,
            npv,
        })
    }

    /// Returns the floating spread that makes the new-issue par package zero NPV.
    ///
    /// The sign is `(fixed_leg_pv - floating_leg_pv - included_upfront - final_floating_notional)
    /// / annuity`. Fixed PV contains bond redemption; the final floating notional therefore cancels
    /// it for a unit-redemption bullet bond. No yield or z-spread proxy is used. The same
    /// clean-price and curve AD inputs are preserved in the result.
    ///
    /// # Errors
    ///
    /// Propagates valuation errors and rejects a numerically zero spread annuity.
    pub fn fair_spread<T: Real>(
        &self,
        bond_clean_price: T,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<T> {
        let valuation = self.value(bond_clean_price, T::from_f64(0.0), market, context)?;
        if valuation.spread_annuity.value().abs() <= 1e-14 {
            return Err(Error::InvalidSpecification(
                "asset-swap spread annuity is zero".into(),
            ));
        }
        Ok(-valuation.npv / valuation.spread_annuity)
    }
}
