//! FX forwards, swaps, deposits, option conventions/surfaces/vanillas/digitals, non-deliverable
//! products, and cross-currency swaps.

mod conventions;
mod cross_currency;
mod linear;
mod models;
mod mtm;
mod options;
mod strategy;
mod structured;

pub use conventions::{
    FxAtmType, FxButterflyConvention, FxDeltaType, FxDocument, FxExpiryCut, FxOptionConvention,
    FxOptionConventionCatalogue, fx_option_convention,
};
pub use cross_currency::{CrossCurrencySwap, NonDeliverableSwap, RfrXcsTrade};
pub use linear::{FxDeposit, FxForward, FxSpotQuote, FxSwap, NonDeliverableForward};
pub use models::{
    DupireLocalVol, GarmanKohlhagenModel, HestonModel, HestonParams, LocalStochasticVol,
    calibrate_heston_fx_vanillas,
};
pub use mtm::MtmReset;
pub use options::{
    DigitalReplication, FX_VOL_SURFACES_ID, FxDigitalOption, FxDigitalPayoff, FxMarketInputs,
    FxOptionStrategy, FxSmileConventions, FxSmileObservable, FxSmileQuoteSlice,
    FxSmileSurfaceBuilder, FxVanillaOption, FxVolatilitySlice, FxVolatilitySurface,
    FxVolatilitySurfaceStore, FxVolatilitySurfaceStoreKind, calibrate_fx_smile_slice,
    fx_atm_strike, fx_delta_from_strike, fx_sabr_wing_volatility, fx_strike_from_delta,
    fx_vol_surface, fx_vol_surface_by_id,
};
pub use strategy::{
    FxCarryBasketLeg, FxCarryReport, FxForwardRollRule, FxSurfaceRollRule, FxVanillaHedgeSet,
    FxVolRelativeValueReport, build_fx_carry_basket, build_fx_vanilla_hedge_set, evaluate_fx_carry,
    evaluate_fx_vol_relative_value,
};
pub use structured::{
    BGK_CONTINUITY_BETA, DualCurrencyInvestment, FxAccumulatorTemplate, FxBarrierOption,
    FxKikoTemplate, FxPivotTemplate, FxTarfTemplate, FxTouchKind, FxTouchOption,
};
