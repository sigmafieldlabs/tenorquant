//! Credit survival curves, CDS models, risky bonds, events, and credit-risk analytics.
//!
//! Midpoint and ISDA-compatible standard CDS implementations remain separate. Credit events expose
//! recovery and accrued-premium settlement explicitly and never apply the same event twice.

mod asset_swap;
mod basis;
mod bond;
mod cds;
mod curve;
mod events;
mod index;
mod models;
mod options;
mod reference;
mod risk;
mod standard;
mod strategy;
mod structured;

pub use asset_swap::{AssetSwapConventions, AssetSwapValuation, ParAssetSwap};
pub use basis::{
    BondCdsBasisReport, PricedBondCdsBasisReport, bond_cds_basis, bond_cds_basis_with_asset_swap,
};
pub use bond::RiskyBond;
pub use cds::{CdsIndex, CdsIndexConstituent, CdsValuation, CreditDefaultSwap, ProtectionSide};
pub use curve::{
    CreditCurveKey, HazardShiftedCurve, SURVIVAL_ROUTING_ID, SurvivalCurve, SurvivalCurveBuilder,
    SurvivalCurveRouting, SurvivalRoutingKind, survival_curve,
};
pub use events::{
    CreditEvent, CreditEventApplication, CreditEventBook, CreditEventKind, CreditEventStatus,
    DefaultEventPosition, DefaultEventSettlement,
};
pub use index::{
    CdsIndexDefaultApplication, CreditIndexRollReport, DatedCdsIndex, evaluate_index_roll,
};
pub use models::{
    BASE_CORR_NON_MONOTONE_DIAGNOSTIC, BaseCorrelationArbitrageReport,
    BaseCorrelationCalibrationSpec, BaseCorrelationCurve, CopulaConstituent,
    GaussianCopulaDefaultModel, McDefaultValuation, OneFactorGaussianCopula,
    TrancheCalibrationTarget, calibrate_base_correlation, check_base_correlation_monotonicity,
    inv_normal_cdf_real,
};
pub use options::{
    CREDIT_VOL_STORE_ID, CdsIndexOption, CdsOptionStrike, CdsOptionValuation, CreditVolStore,
    CreditVolStoreKind, CreditVolSurface, SingleNameCdsOption,
};
pub use reference::{
    AuctionEventTrigger, CdsLegalConvention, CdsLegalConventionCatalogue, CreditAuctionCatalogue,
    CreditAuctionRecord, CreditDocument, CreditIndexSeriesCatalogue, CreditIndexSeriesSpec,
    EntityCreditFact, EntityCreditFactCatalogue, RestructuringClause, cds_legal_convention,
    credit_auction_record, credit_index_series, entity_credit_fact,
};
pub(crate) use risk::accrued_premium_for_periods;
pub use risk::{CreditProduct, cs01, jump_to_default_pnl, recovery_risk};
pub use standard::{StandardCds, StandardCdsConvention, StandardCdsDates, StandardCdsValuation};
pub use strategy::{
    CreditCarryRollReport, CreditCurveTradeReport, CreditCurveWeighting, CreditHedgeBenchmark,
    CreditRollRule, IndexIntrinsicBasisReport, build_credit_hedge_set, evaluate_credit_carry_roll,
    evaluate_credit_curve_trade, evaluate_index_intrinsic_basis,
};
pub use structured::{
    CLN_INDEPENDENT_ISSUER_DIAGNOSTIC, CdsIndexTranche, ClnCouponKind, ClnValuation,
    CreditLinkedNote, NthToDefaultBasket, TrancheCorrelationSpec, TrancheValuation,
};
