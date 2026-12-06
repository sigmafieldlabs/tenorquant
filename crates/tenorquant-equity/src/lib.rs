//! Single-stock and equity-index contract conventions, spot/dividend/borrow forward parity,
//! forwards/futures/equity-swaps/dividend-swaps, American stock options, SSVI/variance swaps,
//! local/stochastic/jump-diffusion models, structured notes, and dispersion/strategy analytics
//! (`EQ01`–`EQ07`).

mod american_and_varswap;
mod curves;
mod linear;
mod models;
mod options;
mod strategy;
mod structured;
mod surface;

pub use american_and_varswap::{
    AmericanStockOption, VarianceSwap, VolatilitySwap, fair_variance_strike_from_ssvi,
    vega_to_variance_notional,
};
pub use curves::{
    BorrowCurveBuilder, BorrowStore, BorrowStoreKind, DiscreteDividend, DividendSchedule,
    DividendStore, DividendStoreKind, DividendYieldCurveBuilder, EQUITY_BORROW_ID,
    EQUITY_DIVIDENDS_ID, EQUITY_SPOTS_ID, EquitySpotBuilder, EquitySpotQuote, EquitySpotStore,
    EquitySpotStoreKind, equity_forward_price, equity_spot,
};
pub use linear::{
    DividendSwap, EquityReturnKind, EquitySwap, EquitySwapPeriod, IndexForward, IndexFuture,
    SingleStockForward, SingleStockFuture,
};
pub use models::{
    EquityBlackScholesModel, EquityDupireLocalVol, EquityHestonModel, EquityHestonParams,
    EquityLocalStochasticVol, MertonJumpDiffusionModel, MertonJumpParams,
};
pub use options::{
    EquityDocument, EquityIndex, EquityIndexCatalogue, ExerciseStyle, ExpirationSession,
    ExpiryRule, IndexConstituent, IndexConstituentBasket, IndexConstituentBasketCatalogue,
    ListedFutureContract, ListedFutureContractCatalogue, ListedOptionContract,
    ListedOptionContractCatalogue, ListedOptionSurface, OptionType, SettlementPriceRule,
    SettlementType, SingleStock, SingleStockCatalogue, compute_eas_settlement_price, equity_index,
    equity_underlying_currency_and_calendar, listed_future_contract, listed_option_contract,
    parse_contract_month_code, price_european_index_option, single_stock,
};
pub use strategy::{
    DispersionTradeReport, EquityFutureRollRule, EquityRollCarryReport,
    EquityVolRelativeValueReport, ListedEquityHedgeLeg, build_equity_listed_hedge_set,
    evaluate_dispersion_trade, evaluate_equity_roll_carry, evaluate_equity_vol_relative_value,
};
pub use structured::{
    AutocallableNote, CliquetOption, EquityAccumulator, EquityBarrierOption, EquityLinkedNote,
    WorstOfBasketNote,
};
pub use surface::{
    ChainDataOrigin, ChainFitConfig, ChainFitReport, EQUITY_VOL_SURFACES_ID, EquitySsviSlice,
    EquitySsviSurface, EquitySsviSurfaceBuilder, EquityVolSurfaceStore, EquityVolSurfaceStoreKind,
    ListedIndexOption, PutCallParitySlice, QuotePriceUnit, calibrate_listed_option_chain,
    equity_vol_surface, extract_put_call_parity_slice,
};
