//! Quote-coordinate risk, synthetic markets, market risk, strategy, hedging, and portfolio
//! analytics for TenorQuant.

mod hedging;
mod margin;
mod market_risk;
mod model_risk;
mod pnl;
mod portfolio;
mod regulatory_market_risk;
mod replication;
mod risk;
mod strategy;
mod strategy_engine;
mod structured_lifecycle;
mod synthetic;
mod systematic_index;
mod xva;

pub use hedging::{
    HedgeInstrumentSpec, HedgeObjective, HedgeOrder, HedgeSet, HedgeSolution, PreTradeBookState,
    PreTradeCandidate, PreTradeImpactReport, PreTradeRiskModel, evaluate_pre_trade_impact,
    risk_based_bid_offer_charge, solve_hedge,
};
pub use margin::{
    CRIF_SCHEMA_VERSION, CrifDocument, CrifRecord, CrifRiskType, PreTradeMarginReport, SACCR_ALPHA,
    SaCcrNettingSetSpec, SaCcrResult, SimmParameterSet, SimmResult, SimmRiskClass,
    compute_saccr_ead, compute_simm, evaluate_pre_trade_margin_and_saccr, risk_vector_to_crif,
};
pub use market_risk::{
    ChristoffersenBacktestResult, ComponentVarReport, HistoricalSimConfig, HistoricalSimReport,
    KupiecBacktestResult, PcaDecomposition, PcaRiskProjection, QuoteShock, Scenario, ScenarioBatch,
    ScenarioFailure, ScenarioOutcome, ScenarioResult, ShockType, VarResult, apply_scenario,
    butterfly_curve_stress, christoffersen_backtest, component_covariance_var, covariance_var,
    evaluate_scenarios, ewma_covariance, historical_chain_full_revaluation,
    historical_full_revaluation, historical_var, kupiec_pof_backtest, parallel_curve_stress,
    parametric_var, pca_covariance, pca_history, project_risk_onto_pca, run_scenario,
    sample_covariance, scenario_pnl, steepener_flattener_stress,
};
pub use model_risk::{
    ModelRiskReport, MonteCarloGreeks, SetupValuationRow, adjoint_chain_delta, adjoint_delta,
    adjoint_portfolio_delta, adjoint_solve_delta, compare_model_setups, compute_mc_adjoint_greeks,
    crn_bump_and_revalue_mc_greeks,
};
pub use pnl::{
    PnlExplain, PnlMarket, PreSolvedPrevious, SecondOrderPnlExplain, explain, explain_chain,
    explain_chain_second_order, explain_second_order, explain_solved_second_order,
};
pub use portfolio::{
    AppliedFixing, EodReport, Portfolio, PortfolioCashflow, PortfolioValue, PositionValue,
    ScheduledCashflow, Trade, end_of_day,
};
pub use regulatory_market_risk::{
    FrtbCorrelationScenario, FrtbCorrelationSpec, FrtbCurvatureInput, FrtbRiskClass, FrtbSbmResult,
    FrtbWeightedSensitivity, compute_frtb_sbm, estimate_history_correlation,
};
pub use replication::{
    AvellanedaStoikovQuote, AvellanedaStoikovSpec, CarrMadanStaticPortfolio, DynamicHedgeConfig,
    DynamicHedgeReport, ScenarioReplicationResult, StaticOptionLeg, avellaneda_stoikov_quotes,
    replicate_scenario_least_squares, replicate_static_carr_madan, simulate_dynamic_hedge,
};
pub use risk::{
    RiskMatrix, RiskUnit, RiskVector, bump_and_revalue_chain_delta, bump_and_revalue_chain_gamma,
    bump_and_revalue_delta, bump_and_revalue_gamma, chain_delta, chain_gamma, delta,
    filter_risk_by_measure, gamma, parallel_convention_sensitivity,
};
pub use strategy::{
    PositionStrategyReport, RollHorizonRule, StrategyHorizonSpec, StrategyReport,
    evaluate_carry_and_roll, populate_forward_fixings, with_risk_adjusted_return,
};
pub use strategy_engine::{
    FixedWeightRebalanceRule, MomentumCarrySignalRule, StrategyCostModel, StrategyPath,
    StrategyPerformanceReport, StrategySignalRule, StrategyStepInput, run_strategy_multi_path,
    run_strategy_single_path,
};
pub use structured_lifecycle::{
    LifecycleEventKind, StructuredEodResult, StructuredLifecycleEvent, StructuredLifecycleSpec,
    StructuredPnlExplain, StructuredPnlMarkets, apply_structured_eod, explain_structured_eod,
};
pub use synthetic::{
    CommodityForwardTruthSpec, DeterministicRng, EquityChainTruthSlice, EquityChainTruthSpec,
    FactorHistorySpec, QuoteNoiseSpec, SabrSwaptionTruthSlice, SingleStockParityTruthSpec,
    SyntheticFactorHistory, TruthMarket, build_truth_market, synthesise,
    synthesise_commodity_forward_snapshot, synthesise_equity_option_chain,
    synthesise_factor_history, synthesise_noisy, synthesise_sabr_swaption_snapshot,
    synthesise_single_stock_parity_snapshot,
};
pub use systematic_index::{
    CommodityRollYieldSignalRule, CreditRollCarrySignalRule, EquityVolTargetRollRule,
    FxCarryMomentumSignalRule, RatesCarryRollSignalRule, RollingFuturesObservation,
    STRATEGY_INDEX_SCHEMA_VERSION, StrategyIndexSpec, StrategyLinkedNote, VolControlMcConfig,
    VolatilityTargetIndexSeries, compute_rolling_futures_er_index, compute_volatility_target_index,
};
pub use xva::{
    HullWhiteWwrResult, HullWhiteWwrSpec, PreTradeXvaInputs, PreTradeXvaReport,
    XVA_INDEPENDENT_CREDIT_DIAGNOSTIC, XvaCreditSpec, XvaFundingAndCapitalSpec, XvaResult,
    adjoint_cva_survival_node_sensitivities, compute_hull_white_wwr_cva, compute_xva,
    compute_xva_generic, evaluate_pre_trade_xva,
};
