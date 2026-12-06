//! Interest-rate option volatility cubes/surfaces, caplet stripping, swaptions, caps/floors,
//! listed futures options, and static-replication CMS products (`RT06`).

mod cap_floor;
mod cms;
mod swaption;

pub use cap_floor::{
    BondFutureOption, CAPLET_SURFACES_ID, CapFloor, CapFloorKind, CapletObservation, CapletSurface,
    CapletSurfaceBuilder, CapletSurfaceSpec, CapletSurfaceStore, CapletSurfaceStoreKind,
    FuturesExerciseStyle, FuturesMarginStyle, StirFutureOption, TermCapQuote, caplet_surface,
    strip_caplet_volatilities, strip_smooth_caplet_volatilities,
};
pub use cms::{
    CmsCapFloor, CmsCoupon, CmsFundingLeg, CmsLeg, CmsLegSpec, CmsPayoffKind, CmsReplicationConfig,
    CmsSwap,
};
pub use swaption::{
    BartlettDelta, SWAPTION_CUBES_ID, SabrSliceRisk, SabrSwaptionSliceInput, Swaption,
    SwaptionAtmCubeBuilder, SwaptionAtmCubeSpec, SwaptionBucketVega, SwaptionCube,
    SwaptionCubeStore, SwaptionCubeStoreKind, SwaptionSabrCubeBuilder, SwaptionSabrCubeSpec,
    SwaptionSettlement, SwaptionStrategy, SwaptionStrike, SwaptionTrade, SwaptionValuation,
    calibrate_sabr_swaption_cube, sabr_parameter_risk, swaption_bucket_vega, swaption_cube,
};
