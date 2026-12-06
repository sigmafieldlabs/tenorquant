//! Idempotent credit-event registration and recovery/accrued settlement.

use std::collections::BTreeMap;

use tenorquant_core::{Date, Real};
use tenorquant_data::EntityId;
use tenorquant_market::{Error, Market, MarketContext, Result};
use tenorquant_pricing::{Priceable, PricingResult};

use crate::CreditProduct;

/// Kind of credit event and the recovery information it supplies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CreditEventKind {
    /// A default determination. The product's recovery assumption is used unless an event recovery
    /// is explicitly supplied.
    Default,
    /// An auction settlement with an explicitly determined recovery rate.
    AuctionSettlement,
}

/// A dated default or auction settlement event.
#[derive(Debug, Clone, PartialEq)]
pub struct CreditEvent {
    /// Stable event identifier used for idempotent application.
    pub id: String,
    /// Reference entity affected by the event.
    pub entity: EntityId,
    /// Event determination date.
    pub determination_date: Date,
    /// Cash/auction settlement date.
    pub settlement_date: Date,
    /// Event type.
    pub kind: CreditEventKind,
    /// Optional event-specific recovery in `[0, 1)`; auction recovery is mandatory.
    pub recovery_rate: Option<f64>,
    /// Optional caller-assigned sequence for events sharing a determination date.
    pub sequence: Option<u64>,
}

impl CreditEvent {
    fn validate(&self) -> Result<()> {
        if self.id.trim().is_empty()
            || self.settlement_date < self.determination_date
            || self
                .recovery_rate
                .is_some_and(|rate| !rate.is_finite() || !(0.0..1.0).contains(&rate))
        {
            return Err(Error::InvalidSpecification(
                "credit-event identity, dates, or recovery is invalid".into(),
            ));
        }
        Ok(())
    }
}

/// Result of registering an event in a `CreditEventBook`.
#[derive(Debug, Clone, PartialEq)]
pub struct CreditEventApplication {
    /// Whether this call inserted a new event or found an identical existing event.
    pub status: CreditEventStatus,
    /// Event that was registered or found.
    pub event: CreditEvent,
}

/// Idempotence status for event registration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreditEventStatus {
    /// The event was inserted for the first time.
    Applied,
    /// An identical event was already registered; no second effect was applied.
    AlreadyApplied,
}

/// An immutable-by-convention event registry. Repeated identical events have no extra effect.
#[derive(Debug, Clone, Default)]
pub struct CreditEventBook {
    events: BTreeMap<String, CreditEvent>,
}

impl CreditEventBook {
    /// Creates an empty event book.
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers an event, rejecting conflicting reuse of an event ID.
    ///
    /// # Errors
    ///
    /// Returns an error for invalid event data or an ID already associated with different data.
    pub fn apply(&mut self, event: CreditEvent) -> Result<CreditEventApplication> {
        event.validate()?;
        if let Some(existing) = self.events.get(&event.id) {
            if existing == &event {
                return Ok(CreditEventApplication {
                    status: CreditEventStatus::AlreadyApplied,
                    event,
                });
            }
            return Err(Error::InvalidSpecification(format!(
                "credit-event ID {} is already associated with different data",
                event.id
            )));
        }
        if event.sequence.is_some()
            && self.events.values().any(|existing| {
                existing.determination_date == event.determination_date
                    && existing.sequence == event.sequence
            })
        {
            return Err(Error::InvalidSpecification(format!(
                "credit-event sequence {:?} is already used on {}",
                event.sequence, event.determination_date
            )));
        }
        self.events.insert(event.id.clone(), event.clone());
        Ok(CreditEventApplication {
            status: CreditEventStatus::Applied,
            event,
        })
    }

    /// Returns registered events in stable ID order.
    pub fn events(&self) -> impl Iterator<Item = (&String, &CreditEvent)> {
        self.events.iter()
    }

    /// Returns events by determination date, explicit sequence, and stable event ID.
    pub fn events_in_order(&self) -> Vec<&CreditEvent> {
        let mut events: Vec<_> = self.events.values().collect();
        events.sort_by(|left, right| {
            left.determination_date
                .cmp(&right.determination_date)
                .then_with(|| left.sequence.unwrap_or(0).cmp(&right.sequence.unwrap_or(0)))
                .then_with(|| left.id.cmp(&right.id))
        });
        events
    }

    /// Applies an event to a product and returns its default-settlement position.
    ///
    /// The event is registered before the position is constructed. Applying the same event again
    /// produces the same single position, never a second recovery payment.
    ///
    /// # Errors
    ///
    /// Returns an error for an entity mismatch, a future determination date, invalid recovery, or
    /// an accrual schedule that cannot value the event.
    pub fn apply_to_product<P: CreditProduct>(
        &mut self,
        product: P,
        event: CreditEvent,
        context: &MarketContext,
    ) -> Result<DefaultEventPosition<P>> {
        if product.credit_key().entity != event.entity {
            return Err(Error::InvalidSpecification(
                "credit-event entity does not match the product".into(),
            ));
        }
        if event.determination_date > context.valuation {
            return Err(Error::InvalidSpecification(
                "cannot apply a credit event before its determination date".into(),
            ));
        }
        self.apply(event.clone())?;
        DefaultEventPosition::new(product, event)
    }
}

/// A product wrapped by one registered default or auction event.
#[derive(Debug, Clone)]
pub struct DefaultEventPosition<P: CreditProduct> {
    /// Original product terms used for notional, recovery, and accrual conventions.
    pub product: P,
    /// Registered event.
    pub event: CreditEvent,
}

impl<P: CreditProduct> DefaultEventPosition<P> {
    pub(crate) fn new(product: P, event: CreditEvent) -> Result<Self> {
        event.validate()?;
        Ok(Self { product, event })
    }

    /// Returns recovery, accrued premium, and their total at the event settlement date.
    ///
    /// Recovery is discounted to the settlement date. Accrued premium is shown separately as a
    /// signed amount owed to the seller; the total is recovery plus that signed accrual.
    ///
    /// # Errors
    ///
    /// Propagates recovery, accrual, and discount-curve errors.
    pub fn settlement<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<DefaultEventSettlement<T>> {
        let recovery = match self.event.kind {
            CreditEventKind::Default => self
                .event
                .recovery_rate
                .unwrap_or(self.product.recovery_rate()),
            CreditEventKind::AuctionSettlement => self.event.recovery_rate.ok_or_else(|| {
                Error::InvalidSpecification("auction settlement requires a recovery rate".into())
            })?,
        };
        if !recovery.is_finite() || !(0.0..1.0).contains(&recovery) {
            return Err(Error::InvalidSpecification(
                "credit-event recovery must lie in [0, 1)".into(),
            ));
        }
        let discount = market.discount(
            self.product.credit_key().currency,
            self.product.credit_key().currency,
        )?;
        let settlement_discount = discount.value(self.event.settlement_date)?;
        let recovery_payment = T::from_f64(self.product.default_amount(recovery))
            * settlement_discount.clone()
            * T::from_f64(self.product.default_side());
        let accrued_premium = T::from_f64(
            self.product
                .accrued_premium_on_default(self.event.determination_date, context)?,
        ) * settlement_discount
            * T::from_f64(-self.product.default_side());
        Ok(DefaultEventSettlement {
            recovery_payment: recovery_payment.clone(),
            accrued_premium: accrued_premium.clone(),
            total: recovery_payment + accrued_premium,
            event: self.event.clone(),
        })
    }
}

impl<P: CreditProduct> Priceable for DefaultEventPosition<P> {
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &MarketContext,
    ) -> Result<PricingResult<T>> {
        Ok(PricingResult::new(self.settlement(market, context)?.total))
    }
}

/// Recovery and accrued-premium settlement amounts for one event.
#[derive(Debug, Clone, PartialEq)]
pub struct DefaultEventSettlement<T: Real> {
    /// Recovery amount discounted to settlement, signed by protection side.
    pub recovery_payment: T,
    /// Accrued premium discounted to settlement, signed by protection side.
    pub accrued_premium: T,
    /// `recovery_payment + accrued_premium`.
    pub total: T,
    /// Event used for the calculation.
    pub event: CreditEvent,
}
