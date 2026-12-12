//! Generic products, pricing contexts, notes, structured payoffs, models, numerical engines, and
//! type-erased instruments (`PR01`–`PR03`).
//!
//! Products implement [`Priceable`] for direct generic pricing. [`Instrument`] erases a product's
//! concrete type for heterogeneous portfolios while preserving all five supported derivative
//! scalars (`f64`, `Dual`, `Dual2`, `DenseDual`, and `Adjoint`).

mod asset_support;
mod cashflow;
pub mod engines;
mod exposure;
mod instrument;
mod leg;
mod model;
mod note;
pub mod payoff;
mod saccr;
mod setup;
mod state;

use tenorquant_core::Real;
use tenorquant_market::{Market, Result};

pub use asset_support::{
    AssetSettlementType, AveragingKind, AveragingSchedule, CorporateAction,
    CorporateActionAdjustment, CorporateActionMethod, DiscreteDividendJump,
    DiscreteDividendOptionInput, DisruptedDayPolicy, ForwardCurveModel,
    price_discrete_dividend_pde1d, price_discrete_dividend_tree,
};
pub use cashflow::{CASHFLOW_SCHEMA_VERSION, CashflowKind, CashflowRow, CashflowTable};
pub use engines::{
    BarrierDirection, BarrierKnock, BarrierMonitoring, BarrierSpec, CarrMadanEngine, CosEngine,
    ExerciseStyle, LsmcResult, MonteCarloAdjointResult, MonteCarloEngine, MonteCarloResult,
    Pde1DEngine, Pde2DEngine, TrinomialTreeEngine, VanillaOptionSpec, price_vanilla_with_engine,
};
pub use exposure::{
    ExposureCube, ExposureMarketBinding, ExposurePosition, ExposureSimulationConfig, StateCurve,
    simulate_exposure_cube,
};
pub use instrument::{Instrument, MarketTransform};
#[doc(hidden)]
pub use instrument::InstrumentScalar;
pub use leg::{CurveForwardCoupon, GenericLeg, LegPeriod, ProjectedCoupon};
pub use model::{
    BlackScholesModel, CompositeModel, EngineKind, MODEL_STORE_ID, Model, ModelStore,
    ModelStoreKind, Pde1DCoefficients, Pde2DCoefficients, TreeSlice1D, TrinomialBranch,
    model_store_id,
};
pub use note::Note;
pub use payoff::{
    BinaryOp, CompareOp, Cond, Expr, ObservableKind, ObservableRegistry, ObservableSpec,
    PAYOFF_SCHEMA_VERSION, Payoff, PayoffAnalysis, PayoffEvaluation, PayoffEvent, PayoffParseError,
    PayoffPathProvider, PayoffTemplate, SharpAndSmoothedPv, SmoothingConfig, Stmt, UnaryOp,
    analyse_payoff, evaluate_payoff, evaluate_payoff_sharp_and_smoothed, format_payoff,
    parse_payoff, smooth_heaviside,
};
pub use saccr::{SaCcrAssetClass, SaCcrCreditQuality, SaCcrDecomposable, SaCcrTradeAttributes};
pub use setup::{
    EngineSpec, LsmcBasisSpec, ModelId, ModelIdTag, PRICING_SETUP_SCHEMA_VERSION, PricingSetup,
    ProductModelAssignment,
};
pub use state::{PRODUCT_STATE_SCHEMA_VERSION, ProductState};
pub use tenorquant_market::MarketContext as PricingContext;

/// The result of pricing one product with scalar `T`.
#[derive(Debug, Clone, PartialEq)]
pub struct PricingResult<T: Real> {
    pv: T,
}

impl<T: Real> PricingResult<T> {
    /// Creates a result from a present value.
    pub fn new(pv: T) -> Self {
        Self { pv }
    }

    /// Returns the present value.
    pub fn pv(&self) -> &T {
        &self.pv
    }
}

/// A product that can be priced with every supported scalar type.
///
/// This trait is intentionally not object-safe because of its generic method. [`Instrument`]
/// provides the object-safe portfolio boundary without changing product implementations.
pub trait Priceable: Send + Sync + 'static {
    /// Prices the product against `market` using the explicit `context`.
    ///
    /// # Errors
    ///
    /// Returns an error when required market data is invalid or unavailable, or when the
    /// calculation cannot produce a valid result.
    fn price<T: Real>(
        &self,
        market: &Market<T>,
        context: &PricingContext,
    ) -> Result<PricingResult<T>>;
}
