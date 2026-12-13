//! Explicit registration and practitioner front-door workflows for TenorQuant.

mod book;
mod conventions;
pub mod datasets;
mod error;
mod interop;
mod market;
mod policy;
mod quotes;
mod registration;
mod reports;
mod specialized;
mod structured;
mod trade;
mod workflows;

pub use book::{Book, BookBuilder, BookExplain, BookRisk, BookValuation, conversion_factor};
pub use conventions::{
    PROVISIONAL_CONVENTION_DIAGNOSTIC_CODE, StandardReferenceData, standard_reference_data,
};
pub use error::{Error, Result, ValidationIssue, ValidationReport};
pub use interop::{
    BookEnvelope, TRADE_ENVELOPE_SCHEMA_VERSION, TradeEnvelope, TradeMetadataSpec,
    TradePayloadSpec, compute_simm_public_json, export_book_json, export_trade_json,
    import_book_json, import_cdm_trade_json, import_fpml_trade_xml, import_trade_json,
    validate_trade_import_json,
};
pub use market::{
    DirectCreditInputKind, DirectRateInputKind, MARKET_SPEC_SCHEMA_VERSION, Market,
    MarketCalibrator, MarketRecipe, MarketSpec, MarketStageSpec, StageSummary,
    ValidatedCapletSurface, ValidatedCdsCurve, ValidatedCommodityForwardCurve, ValidatedCpiCurve,
    ValidatedDirectCreditCurve, ValidatedDirectRateCurve, ValidatedEquityDivCurve,
    ValidatedEquitySpot, ValidatedEquityVolSurface, ValidatedFxSpot, ValidatedFxStrikeVolSurface,
    ValidatedFxVolSurface, ValidatedIborCurve, ValidatedRateCurve, ValidatedSwaptionCube,
    ValidatedXcsCurve, ZeroCompoundingKind,
};
pub use policy::{
    ConventionOverridesSpec, CurveFrameworkMode, DealFixingOverrideSpec,
    DiscreteDividendOverrideSpec, FundingPolicyMode, NotionalProfileSpec, PolicyRoutedPriceable,
    ValuationPolicySpec, ValuationRoutingHints, apply_deal_policy_to_engine_market,
    apply_overrides_to_rate_convention, apply_schedule_and_notional_overrides, resolve_curve_alias,
};
pub use quotes::{Quotes, QuotesBuilder, format_shorthand_key, parse_shorthand_key};
pub use registration::{
    CommodityRegistration, CreditRegistration, EquityRegistration, FxRegistration,
    HybridRegistration, QuoteOverride, Registration,
};
pub use reports::{
    ChartKind, ChartSeries, MAX_TEXT_WIDTH, Report, ReportChart, ReportTable, ShowHandler,
    set_show_handler,
};
pub use structured::{
    CopulaConstituentSpec, CreditKeyTemplateSpec, ModelTemplate, ModelTemplateSpec,
    STRUCTURED_TEMPLATE_SCHEMA_VERSION, StructuredTemplate, StructuredTemplateInstrument,
    StructuredTemplateSpec, build_model_store, compute_hull_white_wwr_cva_json,
    expand_structured_payoff_json, price_structured_template_json, register_commodity_observables,
    register_credit_observables, register_equity_observables, register_fx_observables,
    register_hybrid_observables, register_rates_observables, standard_observable_registry,
    validate_payoff_dsl_to_json,
};
pub use tenorquant_fx::{DigitalReplication, FxDigitalPayoff};
pub use tenorquant_market::{InterpolationMethod, VolatilityModel};
pub use tenorquant_rates::{CmsReplicationConfig, SwaptionSettlement};
pub use trade::{
    BillTradeBuilder, CapFloorTradeBuilder, CmsSwapTradeBuilder, CustomTradeBuilder,
    DepositTradeBuilder, FixedBondTradeBuilder, FraTradeBuilder, FrnTradeBuilder,
    FxDigitalTradeBuilder, FxForwardTradeBuilder, FxOptionTradeBuilder, FxSwapTradeBuilder,
    IndexForwardTradeBuilder, IndexFutureTradeBuilder, IndexOptionTradeBuilder, OisTradeBuilder,
    ResolvedTrade, RiskOptions, RiskyBondTradeBuilder, StandardCdsTradeBuilder,
    SwaptionTradeBuilder, Trade, TradeMetadata, TradeRisk, TradeValuation, XcsTradeBuilder,
};
pub use workflows::{
    analyze_base_correlation_report, analyze_book_var_report, analyze_credit_event_report,
    analyze_qis_and_hedging_report, analyze_regulatory_capital_report, analyze_sabr_smile_report,
    analyze_xva_report, compare_pricing_engines_report, inspect_schedule_report,
    run_book_scenarios_report,
};
