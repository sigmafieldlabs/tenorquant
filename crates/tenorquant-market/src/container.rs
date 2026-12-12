//! Immutable typed market storage and copy-on-write builders.

use std::any::{Any, TypeId};
use std::collections::{BTreeMap, BTreeSet};
use std::marker::PhantomData;
use std::sync::Arc;

use tenorquant_core::{Currency, Date, Real, StrongId};
use tenorquant_data::{FixingStore, IndexId};

use crate::{Curve, Error, Result, RolledCurve};

/// Type tag for curve identifiers.
#[derive(Debug)]
pub struct CurveKindTag;

/// A strongly typed curve identifier.
pub type CurveId = StrongId<CurveKindTag>;

/// Type tag for an extension market-object identifier.
pub struct MarketObjectTag<K: MarketObjectKind>(PhantomData<fn() -> K>);

/// A strongly typed extension market-object identifier.
pub type MarketObjectId<K> = StrongId<MarketObjectTag<K>>;

/// A kind of extension object stored in a market.
pub trait MarketObjectKind: Send + Sync + 'static {
    /// The owned object type for scalar `T`.
    type Object<T: Real>: Send + Sync + 'static;
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct ErasedObjectKey {
    kind: TypeId,
    kind_name: &'static str,
    id: String,
}

impl ErasedObjectKey {
    fn new<K: MarketObjectKind>(id: &MarketObjectId<K>) -> Self {
        Self {
            kind: TypeId::of::<K>(),
            kind_name: std::any::type_name::<K>(),
            id: id.to_string(),
        }
    }
}

/// Market objects and fixings required by a calculation.
#[derive(Debug, Clone, Default)]
pub struct MarketRequirements {
    curves: BTreeSet<CurveId>,
    objects: BTreeSet<ErasedObjectKey>,
    discount_routes: BTreeSet<(Currency, Currency)>,
    fixings: BTreeSet<(IndexId, Date)>,
}

impl MarketRequirements {
    /// Creates an empty requirement set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a required curve.
    pub fn add_curve(&mut self, id: CurveId) {
        self.curves.insert(id);
    }

    /// Adds a required extension object.
    pub fn add_object<K: MarketObjectKind>(&mut self, id: MarketObjectId<K>) {
        self.objects.insert(ErasedObjectKey::new::<K>(&id));
    }

    /// Adds a required discount route.
    pub fn add_discount_route(&mut self, currency: Currency, collateral: Currency) {
        self.discount_routes.insert((currency, collateral));
    }

    /// Adds a required historical fixing.
    pub fn add_fixing(&mut self, index: IndexId, date: Date) {
        self.fixings.insert((index, date));
    }
}

/// An immutable bundle of curves, extension objects, fixings, and discount routing.
pub struct Market<T: Real> {
    curves: BTreeMap<CurveId, Arc<dyn Curve<T>>>,
    objects: BTreeMap<ErasedObjectKey, Arc<dyn Any + Send + Sync>>,
    discount_routes: BTreeMap<(Currency, Currency), CurveId>,
    fixings: Arc<FixingStore>,
}

impl<T: Real> Clone for Market<T> {
    fn clone(&self) -> Self {
        Self {
            curves: self.curves.clone(),
            objects: self.objects.clone(),
            discount_routes: self.discount_routes.clone(),
            fixings: Arc::clone(&self.fixings),
        }
    }
}

impl<T: Real> Market<T> {
    /// Starts an empty market builder.
    pub fn builder() -> MarketBuilder<T> {
        MarketBuilder::new()
    }

    /// Returns a curve by ID.
    ///
    /// # Errors
    ///
    /// Returns an error when the curve is absent.
    pub fn curve(&self, id: &CurveId) -> Result<Arc<dyn Curve<T>>> {
        self.curves
            .get(id)
            .cloned()
            .ok_or_else(|| Error::MissingData(format!("curve {id}")))
    }

    /// Returns the curve used to discount `currency` under `collateral`.
    ///
    /// # Errors
    ///
    /// Returns an error when the route or its curve is absent.
    pub fn discount(&self, currency: Currency, collateral: Currency) -> Result<Arc<dyn Curve<T>>> {
        let id = self
            .discount_routes
            .get(&(currency, collateral))
            .ok_or_else(|| Error::MissingData(format!("discount route {currency}/{collateral}")))?;
        self.curve(id)
    }

    /// Returns an extension object by typed ID.
    ///
    /// # Errors
    ///
    /// Returns an error when the object is absent or its stored kind differs.
    pub fn get<K: MarketObjectKind>(&self, id: &MarketObjectId<K>) -> Result<Arc<K::Object<T>>> {
        let key = ErasedObjectKey::new::<K>(id);
        let object = self
            .objects
            .get(&key)
            .cloned()
            .ok_or_else(|| Error::MissingData(format!("{} {}", key.kind_name, key.id)))?;
        Arc::downcast::<K::Object<T>>(object).map_err(|_| Error::TypeMismatch(key.kind_name.into()))
    }

    /// Returns historical fixings.
    pub fn fixings(&self) -> &FixingStore {
        &self.fixings
    }

    /// Iterates over all stored curve identifiers in deterministic order.
    pub fn curve_ids(&self) -> impl Iterator<Item = &CurveId> {
        self.curves.keys()
    }

    /// Returns the curve identifier routed for `(currency, collateral)`, if present.
    pub fn discount_route_id(&self, currency: Currency, collateral: Currency) -> Option<&CurveId> {
        self.discount_routes.get(&(currency, collateral))
    }

    /// Returns all `(cashflow_currency, collateral_currency) -> CurveId` discount routes.
    pub fn discount_routes(&self) -> &BTreeMap<(Currency, Currency), CurveId> {
        &self.discount_routes
    }

    /// Validates every required curve, object, route, and fixing in stable order.
    ///
    /// # Errors
    ///
    /// Returns all missing requirements in one error.
    pub fn validate(&self, requirements: &MarketRequirements) -> Result<()> {
        let mut missing = Vec::new();
        for id in &requirements.curves {
            if !self.curves.contains_key(id) {
                missing.push(format!("curve {id}"));
            }
        }
        for key in &requirements.objects {
            if !self.objects.contains_key(key) {
                missing.push(format!("{} {}", key.kind_name, key.id));
            }
        }
        for route in &requirements.discount_routes {
            if !self.discount_routes.contains_key(route) {
                missing.push(format!("discount route {}/{}", route.0, route.1));
            }
        }
        for (index, date) in &requirements.fixings {
            if self.fixings.get(index, *date).is_none() {
                missing.push(format!("fixing {index} on {date}"));
            }
        }
        if missing.is_empty() {
            Ok(())
        } else {
            Err(Error::MissingRequirements(missing))
        }
    }

    /// Rolls every curve to `valuation`, preserving objects, routes, fixings, and curve IDs.
    ///
    /// Discount-factor-like curves are divided by their value on the roll date, preserving their
    /// original forward shape. Line curves retain their original values and historical domain.
    /// The original market and all unchanged extension objects remain shared and immutable.
    ///
    /// # Errors
    ///
    /// Returns an error if any curve's valuation is later than `valuation`.
    pub fn rolled(&self, valuation: Date) -> Result<Self> {
        let mut curves = BTreeMap::new();
        for (id, curve) in &self.curves {
            curves.insert(
                id.clone(),
                Arc::new(RolledCurve::new(curve.clone(), valuation)?) as Arc<dyn Curve<T>>,
            );
        }
        Ok(Self {
            curves,
            objects: self.objects.clone(),
            discount_routes: self.discount_routes.clone(),
            fixings: Arc::clone(&self.fixings),
        })
    }

    /// Slides every curve's valuation date to `valuation` while holding the relative tenor shape
    /// immobile (`D_slid(valuation + Δd) = D_0(t_0 + Δd)`), preserving objects, routes, and fixings.
    ///
    /// # Errors
    ///
    /// Returns an error if any curve's valuation is later than `valuation`.
    pub fn slid(&self, valuation: Date) -> Result<Self> {
        let mut curves = BTreeMap::new();
        for (id, curve) in &self.curves {
            curves.insert(
                id.clone(),
                Arc::new(crate::SlidCurve::new(curve.clone(), valuation)?) as Arc<dyn Curve<T>>,
            );
        }
        Ok(Self {
            curves,
            objects: self.objects.clone(),
            discount_routes: self.discount_routes.clone(),
            fixings: Arc::clone(&self.fixings),
        })
    }

    /// Returns a copy-on-write builder sharing every existing entry.
    pub fn to_builder(&self) -> MarketBuilder<T> {
        MarketBuilder {
            curves: self.curves.clone(),
            objects: self.objects.clone(),
            discount_routes: self.discount_routes.clone(),
            fixings: Arc::clone(&self.fixings),
        }
    }
}

/// The only mutable stage of market construction.
pub struct MarketBuilder<T: Real> {
    curves: BTreeMap<CurveId, Arc<dyn Curve<T>>>,
    objects: BTreeMap<ErasedObjectKey, Arc<dyn Any + Send + Sync>>,
    discount_routes: BTreeMap<(Currency, Currency), CurveId>,
    fixings: Arc<FixingStore>,
}

impl<T: Real> Default for MarketBuilder<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Real> MarketBuilder<T> {
    /// Creates an empty builder.
    pub fn new() -> Self {
        Self {
            curves: BTreeMap::new(),
            objects: BTreeMap::new(),
            discount_routes: BTreeMap::new(),
            fixings: Arc::new(FixingStore::new()),
        }
    }

    /// Returns a curve currently held by the builder.
    ///
    /// # Errors
    ///
    /// Returns an error when the curve is absent.
    pub fn curve(&self, id: &CurveId) -> Result<Arc<dyn Curve<T>>> {
        self.curves
            .get(id)
            .cloned()
            .ok_or_else(|| Error::MissingData(format!("curve {id}")))
    }

    /// Inserts a curve and returns the builder.
    ///
    /// # Errors
    ///
    /// Returns an error for a duplicate curve ID.
    pub fn with_curve(mut self, id: CurveId, curve: Arc<dyn Curve<T>>) -> Result<Self> {
        if self.curves.insert(id.clone(), curve).is_some() {
            return Err(Error::InvalidSpecification(format!("duplicate curve {id}")));
        }
        Ok(self)
    }

    /// Replaces a curve without changing its ID and returns the builder.
    pub fn replace_curve(mut self, id: CurveId, curve: Arc<dyn Curve<T>>) -> Self {
        self.curves.insert(id, curve);
        self
    }

    /// Inserts a typed extension object and returns the builder.
    pub fn with_object<K: MarketObjectKind>(
        mut self,
        id: MarketObjectId<K>,
        object: K::Object<T>,
    ) -> Self {
        self.objects
            .insert(ErasedObjectKey::new::<K>(&id), Arc::new(object));
        self
    }

    /// Updates a typed extension object in place, inserting `default` when absent.
    ///
    /// This is used for routing objects assembled from several asset-class builders.
    pub fn update_object<K: MarketObjectKind>(
        &mut self,
        id: MarketObjectId<K>,
        default: impl FnOnce() -> K::Object<T>,
        update: impl FnOnce(&mut K::Object<T>),
    ) where
        K::Object<T>: Clone,
    {
        let key = ErasedObjectKey::new::<K>(&id);
        let mut object = self
            .objects
            .get(&key)
            .and_then(|value| value.downcast_ref::<K::Object<T>>())
            .cloned()
            .unwrap_or_else(default);
        update(&mut object);
        self.objects.insert(key, Arc::new(object));
    }

    /// Adds or replaces a discount route and returns the builder.
    pub fn with_discount_route(
        mut self,
        currency: Currency,
        collateral: Currency,
        curve: CurveId,
    ) -> Self {
        self.discount_routes.insert((currency, collateral), curve);
        self
    }

    /// Replaces the fixing store and returns the builder.
    pub fn with_fixings(mut self, fixings: FixingStore) -> Self {
        self.fixings = Arc::new(fixings);
        self
    }

    /// Validates routing and builds an immutable market.
    ///
    /// # Errors
    ///
    /// Returns an error for a route whose curve is absent.
    pub fn build(self) -> Result<Market<T>> {
        for (route, curve) in &self.discount_routes {
            if !self.curves.contains_key(curve) {
                return Err(Error::MissingData(format!(
                    "discount route {}/{} references missing curve {curve}",
                    route.0, route.1
                )));
            }
        }
        Ok(Market {
            curves: self.curves,
            objects: self.objects,
            discount_routes: self.discount_routes,
            fixings: self.fixings,
        })
    }
}
