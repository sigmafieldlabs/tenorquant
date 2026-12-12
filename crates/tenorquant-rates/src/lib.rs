//! Interest-rate conventions, indices, and market conventions for TenorQuant.

mod bonds;
mod conventions;
mod curves;
mod error;
mod etrading;
mod inflation;
mod inflation_conventions;
mod inflation_options;
mod linear;
mod models;
mod options;
mod products;
mod strategy;
mod structured;

pub use bonds::{
    BondAssetSwap, BondAssetSwapKind, BondAssetSwapValuation, BondCashflow, BondFuture,
    BondYieldConvention, ConversionFactorConvention, CtdSelection, DeliverableBond, FixedRateBond,
    FloatingRateNote, FrnIndex, RepoContract, ZeroCouponBill, calculate_conversion_factor,
    select_cheapest_to_deliver,
};
pub use conventions::{
    ClearingProfile, ClearingProfileCatalogue, CompoundingMethod, FuturesQuote, FuturesSpec,
    FuturesSpecCatalogue, InstrumentConvention, InstrumentConventionCatalogue, RateIndex,
    RateIndexCatalogue, RateIndexKind, RatesDocument, RfrFixingMethod, SpreadHandling,
    fallback_diagnostic,
};
pub use curves::{
    FORECAST_ROUTING_ID, ForecastRouting, ForecastRoutingKind, MeetingCurve, RateCurveBuilder,
    RateCurveSpec, Turn, TurnCurve, forecast_curve, forward_rate,
};
pub use error::{Error, Result};
pub use etrading::{
    CachedSwapBookRepricer, ElectronicSwapQuote, ElectronicSwapQuoteSpec, quote_ois_electronic,
};
pub use inflation::{
    CpiCurve, CpiCurveBuilder, InflationLinkedBond, ReferenceMonth, YearOnYearInflationSwap,
    ZeroCouponInflationSwap,
};
pub use inflation_conventions::{CpiInterpolation, InflationObservation, InflationRateBounds};
pub use inflation_options::{
    InflationCapFloorKind, JarrowYildirimModel, JarrowYildirimParams, YoYCapFloorPeriod,
    YoYInflationCapFloor, ZeroCouponInflationCapFloor,
};
pub use linear::{
    FixedLeg, FixedVsIborSwap, IborLeg, Ois, OisTrade, RfrCoupon, RfrLeg, projected_rate,
};
pub use models::{
    CheyetteModel, ForwardMarketModel, G2Parameters, G2PlusPlus, HullWhite1F, HullWhite1FBuilder,
    ModelSwaptionSpec, calibrate_hull_white_swaptions,
};
pub use options::{
    BartlettDelta, BondFutureOption, CAPLET_SURFACES_ID, CapFloor, CapFloorKind, CapletObservation,
    CapletSurface, CapletSurfaceBuilder, CapletSurfaceSpec, CapletSurfaceStore,
    CapletSurfaceStoreKind, CmsCapFloor, CmsCoupon, CmsFundingLeg, CmsLeg, CmsLegSpec,
    CmsPayoffKind, CmsReplicationConfig, CmsSwap, FuturesExerciseStyle, FuturesMarginStyle,
    SWAPTION_CUBES_ID, SabrSliceRisk, SabrSwaptionSliceInput, StirFutureOption, Swaption,
    SwaptionAtmCubeBuilder, SwaptionAtmCubeSpec, SwaptionBucketVega, SwaptionCube,
    SwaptionCubeStore, SwaptionCubeStoreKind, SwaptionSabrCubeBuilder, SwaptionSabrCubeSpec,
    SwaptionSettlement, SwaptionStrategy, SwaptionStrike, SwaptionTrade, SwaptionValuation,
    TermCapQuote, calibrate_sabr_swaption_cube, caplet_surface, sabr_parameter_risk,
    strip_caplet_volatilities, strip_smooth_caplet_volatilities, swaption_bucket_vega,
    swaption_cube,
};
pub use products::{
    BasisSwap, Deposit, Fra, IborCoupon, InstrumentPackage, StirFuture, StirFutureKind,
    ZeroCouponSwap, ibor_rate,
};
pub use strategy::{
    ButterflyWeighting, CurveButterflyPackage, CurveButterflySpec, CurveSwitchPackage,
    CurveSwitchSpec, RatesRollRule, RatesStrategyEvalSpec, RatesStrategyReport, StirOisBasisReport,
    SwapSpreadReport, SwitchWeighting, build_curve_butterfly, build_curve_switch,
    evaluate_rates_strategy, evaluate_stir_ois_basis, evaluate_swap_spread,
};
pub use structured::{
    BermudanSwaption, CallableBond, CallableSwap, CmsSpreadOption, RangeAccrualPeriod,
    RangeAccrualTemplate, SnowballTemplate, TargetRedemptionNoteTemplate, wrap_payoff_in_note,
};
