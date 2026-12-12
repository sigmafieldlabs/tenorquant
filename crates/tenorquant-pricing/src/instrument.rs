//! Object-safe portfolio instruments over a fixed set of generic scalars.

use std::sync::Arc;

use tenorquant_core::{Adjoint, DenseDual, Dual, Dual2, Real};
use tenorquant_market::{Market, Result};

use crate::{Priceable, PricingContext, PricingResult};

/// The object-safe adapter implemented automatically for every [`Priceable`] product.
trait ErasedInstrument: Send + Sync {
    fn price_f64(
        &self,
        market: &Market<f64>,
        context: &PricingContext,
    ) -> Result<PricingResult<f64>>;

    fn price_dual(
        &self,
        market: &Market<Dual>,
        context: &PricingContext,
    ) -> Result<PricingResult<Dual>>;

    fn price_dual2(
        &self,
        market: &Market<Dual2>,
        context: &PricingContext,
    ) -> Result<PricingResult<Dual2>>;

    fn price_dense_dual(
        &self,
        market: &Market<DenseDual>,
        context: &PricingContext,
    ) -> Result<PricingResult<DenseDual>>;

    fn price_adjoint(
        &self,
        market: &Market<Adjoint>,
        context: &PricingContext,
    ) -> Result<PricingResult<Adjoint>>;
}

impl<P: Priceable> ErasedInstrument for P {
    fn price_f64(
        &self,
        market: &Market<f64>,
        context: &PricingContext,
    ) -> Result<PricingResult<f64>> {
        self.price(market, context)
    }

    fn price_dual(
        &self,
        market: &Market<Dual>,
        context: &PricingContext,
    ) -> Result<PricingResult<Dual>> {
        self.price(market, context)
    }

    fn price_dual2(
        &self,
        market: &Market<Dual2>,
        context: &PricingContext,
    ) -> Result<PricingResult<Dual2>> {
        self.price(market, context)
    }

    fn price_dense_dual(
        &self,
        market: &Market<DenseDual>,
        context: &PricingContext,
    ) -> Result<PricingResult<DenseDual>> {
        self.price(market, context)
    }

    fn price_adjoint(
        &self,
        market: &Market<Adjoint>,
        context: &PricingContext,
    ) -> Result<PricingResult<Adjoint>> {
        self.price(market, context)
    }
}

/// Scalar dispatch for the generic [`Instrument::price`] method.
///
/// This trait is public only because it appears in a public method bound. It is sealed by [`Real`]
/// and is not intended for downstream implementation or direct use.
#[doc(hidden)]
pub trait InstrumentScalar: Real {
    /// Dispatches one instrument call to the adapter method for this scalar.
    fn price_instrument(
        instrument: &Instrument,
        market: &Market<Self>,
        context: &PricingContext,
    ) -> Result<PricingResult<Self>>;

    /// Dispatches one projected coupon call to the adapter method for this scalar.
    fn eval_projected_coupon(
        coupon: &dyn crate::ProjectedCoupon,
        market: &Market<Self>,
        context: &PricingContext,
    ) -> Result<Self>;
}

/// A shareable, immutable, type-erased product.
///
/// Cloning an instrument shares the product and introduces no mutable state. Pricing uses the same
/// generic product implementation as a direct call.
#[derive(Clone)]
pub struct Instrument {
    inner: Arc<dyn ErasedInstrument>,
}

impl Instrument {
    /// Erases the concrete type of `product` while preserving generic pricing.
    pub fn new<P: Priceable>(product: P) -> Self {
        Self {
            inner: Arc::new(product),
        }
    }

    /// Prices the product with scalar `T`.
    ///
    /// # Errors
    ///
    /// Propagates any error returned by the product's pricing implementation.
    pub fn price<T: InstrumentScalar>(
        &self,
        market: &Market<T>,
        context: &PricingContext,
    ) -> Result<PricingResult<T>> {
        T::price_instrument(self, market, context)
    }

    /// Wraps this instrument with a scalar-generic [`MarketTransform`] applied prior to valuation.
    pub fn with_market_transform<M: MarketTransform>(self, transform: M) -> Self {
        Self {
            inner: Arc::new(TransformedInstrument {
                inner: self,
                transform,
            }),
        }
    }
}

/// Scalar-generic market view transform applied before pricing an [`Instrument`].
pub trait MarketTransform: Send + Sync + 'static {
    /// Transforms `market` into an effective per-deal `Market<T>` view.
    fn transform<T: Real>(&self, market: &Market<T>, context: &PricingContext)
    -> Result<Market<T>>;
}

struct TransformedInstrument<M> {
    inner: Instrument,
    transform: M,
}

impl<M: MarketTransform> ErasedInstrument for TransformedInstrument<M> {
    fn price_f64(
        &self,
        market: &Market<f64>,
        context: &PricingContext,
    ) -> Result<PricingResult<f64>> {
        let routed = self.transform.transform(market, context)?;
        self.inner.inner.price_f64(&routed, context)
    }

    fn price_dual(
        &self,
        market: &Market<Dual>,
        context: &PricingContext,
    ) -> Result<PricingResult<Dual>> {
        let routed = self.transform.transform(market, context)?;
        self.inner.inner.price_dual(&routed, context)
    }

    fn price_dual2(
        &self,
        market: &Market<Dual2>,
        context: &PricingContext,
    ) -> Result<PricingResult<Dual2>> {
        let routed = self.transform.transform(market, context)?;
        self.inner.inner.price_dual2(&routed, context)
    }

    fn price_dense_dual(
        &self,
        market: &Market<DenseDual>,
        context: &PricingContext,
    ) -> Result<PricingResult<DenseDual>> {
        let routed = self.transform.transform(market, context)?;
        self.inner.inner.price_dense_dual(&routed, context)
    }

    fn price_adjoint(
        &self,
        market: &Market<Adjoint>,
        context: &PricingContext,
    ) -> Result<PricingResult<Adjoint>> {
        let routed = self.transform.transform(market, context)?;
        self.inner.inner.price_adjoint(&routed, context)
    }
}

impl InstrumentScalar for f64 {
    fn price_instrument(
        instrument: &Instrument,
        market: &Market<Self>,
        context: &PricingContext,
    ) -> Result<PricingResult<Self>> {
        instrument.inner.price_f64(market, context)
    }

    fn eval_projected_coupon(
        coupon: &dyn crate::ProjectedCoupon,
        market: &Market<Self>,
        context: &PricingContext,
    ) -> Result<Self> {
        coupon.project_f64(market, context)
    }
}

impl InstrumentScalar for Dual {
    fn price_instrument(
        instrument: &Instrument,
        market: &Market<Self>,
        context: &PricingContext,
    ) -> Result<PricingResult<Self>> {
        instrument.inner.price_dual(market, context)
    }

    fn eval_projected_coupon(
        coupon: &dyn crate::ProjectedCoupon,
        market: &Market<Self>,
        context: &PricingContext,
    ) -> Result<Self> {
        coupon.project_dual(market, context)
    }
}

impl InstrumentScalar for Dual2 {
    fn price_instrument(
        instrument: &Instrument,
        market: &Market<Self>,
        context: &PricingContext,
    ) -> Result<PricingResult<Self>> {
        instrument.inner.price_dual2(market, context)
    }

    fn eval_projected_coupon(
        coupon: &dyn crate::ProjectedCoupon,
        market: &Market<Self>,
        context: &PricingContext,
    ) -> Result<Self> {
        coupon.project_dual2(market, context)
    }
}

impl InstrumentScalar for DenseDual {
    fn price_instrument(
        instrument: &Instrument,
        market: &Market<Self>,
        context: &PricingContext,
    ) -> Result<PricingResult<Self>> {
        instrument.inner.price_dense_dual(market, context)
    }

    fn eval_projected_coupon(
        coupon: &dyn crate::ProjectedCoupon,
        market: &Market<Self>,
        context: &PricingContext,
    ) -> Result<Self> {
        coupon.project_dense_dual(market, context)
    }
}

impl InstrumentScalar for Adjoint {
    fn price_instrument(
        instrument: &Instrument,
        market: &Market<Self>,
        context: &PricingContext,
    ) -> Result<PricingResult<Self>> {
        instrument.inner.price_adjoint(market, context)
    }

    fn eval_projected_coupon(
        coupon: &dyn crate::ProjectedCoupon,
        market: &Market<Self>,
        context: &PricingContext,
    ) -> Result<Self> {
        coupon.project_adjoint(market, context)
    }
}
