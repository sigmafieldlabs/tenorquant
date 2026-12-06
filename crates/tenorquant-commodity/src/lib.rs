//! Commodity contract conventions (`NYMEX`, `ICE`, `COMEX`, `LME`), seasonal/basis forward curves,
//! linear forwards/futures/APS/crack/calendar spreads, futures/APO/spread options, Schwartz–Smith /
//! Gabillon / multi-factor forward-curve models, structured producer/consumer hedges, and roll/stack
//! analytics (`CM01`–`CM07`).

mod conventions;
mod curves;
mod linear;
mod models;
mod options;
mod strategy;
mod structured;

pub use conventions::{
    CommodityDocument, CommodityExerciseStyle, CommodityFutureCatalogue, CommodityFutureContract,
    CommodityIndex, CommodityIndexCatalogue, CommodityOptionCatalogue, CommodityOptionContract,
    CommoditySector, PromptDateRule, commodity_future_contract, commodity_index,
    commodity_option_contract,
};
pub use curves::{
    COMMODITY_BASIS_ID, COMMODITY_FORWARDS_ID, CommodityBasisCurve, CommodityBasisCurveBuilder,
    CommodityBasisPillar, CommodityBasisStore, CommodityBasisStoreKind, CommodityCurvePillar,
    CommodityForwardCurve, CommodityForwardCurveBuilder, CommodityForwardQuote,
    CommodityForwardStore, CommodityForwardStoreKind, MonthlySeasonalityProfile,
    commodity_forward_curve, location_forward_price,
};
pub use linear::{
    AveragePriceSwap, CommodityBasisSwap, CommodityCalendarSpread, CommodityForward,
    CommodityFuture, CrackSpread,
};
pub use models::{
    ForwardCurveFactorSpec, GabillonModel, GabillonParams, MultiFactorForwardCurveModel,
    SchwartzSmithModel, SchwartzSmithParams,
};
pub use options::{
    AveragePriceOption, COMMODITY_VOL_SURFACES_ID, CommodityFutureOption, CommoditySpreadOption,
    CommodityVolSurfaceStore, CommodityVolSurfaceStoreKind, ContractMonthVolSlice,
    ContractMonthVolSurface,
};
pub use strategy::{
    CommodityRollSchedule, CommodityRollYieldReport, StackAndRollHedgeReport,
    evaluate_commodity_roll_yield, simulate_stack_and_roll_hedge,
};
pub use structured::{
    CommodityAccumulator, CommodityLinkedNote, SwingContractScopeSpec, ThreeWayProducerHedge,
    ZeroCostCollar,
};
