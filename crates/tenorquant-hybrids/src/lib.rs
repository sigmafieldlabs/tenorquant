//! Cross-asset hybrid joint models (`TwoCurrencyRatesFxModel`, `AssetStochasticRatesModel`,
//! `CreditEquityJumpToDefaultModel`), quanto and composite products (`QuantoForward`, `QuantoOption`,
//! `CompositeOption`, `QuantoCmsCoupon`, `QuantoCds`), structured hybrids (`LongDatedStochasticRatesFxOption`,
//! `CallablePrdc`, `ContingentCds`, `ConvertibleBond`, `CrossAssetWorstOfNote`), and PSD-safe
//! correlation risk (`HY01`–`HY03`, `AN01`, `AN04`).

mod models;
mod quanto_composite;
mod risk;
mod structured;

pub use models::{
    AssetStochasticRatesModel, AssetStochasticRatesParams, CreditEquityJumpToDefaultModel,
    CreditEquityJumpToDefaultParams, ThreeFactorCorrelation, TwoCurrencyCalibrationBase,
    TwoCurrencyRatesFxModel, TwoCurrencyRatesFxParams,
};
pub use quanto_composite::{
    CompositeOption, QuantoCds, QuantoCmsCoupon, QuantoForward, QuantoMarketInputs, QuantoOption,
    quanto_drift_adjustment,
};
pub use risk::{HybridCorrelationRiskReport, compute_three_factor_correlation_risk};
pub use structured::{
    CallablePrdc, ContingentCds, ConvertibleBond, ConvertibleCallPutEvent, CrossAssetLegSpec,
    CrossAssetWorstOfNote, LongDatedStochasticRatesFxOption,
};
pub use tenorquant_analytics::{HullWhiteWwrResult, HullWhiteWwrSpec, compute_hull_white_wwr_cva};
