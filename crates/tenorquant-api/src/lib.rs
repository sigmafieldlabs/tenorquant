//! Explicit registration and practitioner front-door workflows for TenorQuant.

mod book;
mod conventions;
pub mod datasets;
mod error;
mod interop;
mod market;
mod quotes;
mod registration;
mod reports;
mod specialized;
mod structured;
mod trade;
mod workstation;

pub use book::{Book, BookBuilder, BookExplain, BookRisk, BookValuation};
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
    MARKET_SPEC_SCHEMA_VERSION, Market, MarketCalibrator, MarketSpec, MarketStageSpec, StageSummary,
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
pub use tenorquant_market::VolatilityModel;
pub use tenorquant_rates::{CmsReplicationConfig, SwaptionSettlement};
pub use trade::{
    BillTradeBuilder, CapFloorTradeBuilder, CmsSwapTradeBuilder, CustomTradeBuilder,
    DepositTradeBuilder, FixedBondTradeBuilder, FraTradeBuilder, FrnTradeBuilder,
    FxDigitalTradeBuilder, FxForwardTradeBuilder, FxOptionTradeBuilder, FxSwapTradeBuilder,
    IndexForwardTradeBuilder, IndexFutureTradeBuilder, IndexOptionTradeBuilder, OisTradeBuilder,
    RiskOptions, RiskyBondTradeBuilder, StandardCdsTradeBuilder, SwaptionTradeBuilder, Trade,
    TradeMetadata, TradeRisk, TradeValuation, XcsTradeBuilder,
};
pub use workstation::{
    analyze_book_risk_json, analyze_book_risk_with_market_json, analyze_book_xva_and_capital_json,
    analyze_book_xva_with_market_json, evaluate_pre_trade_json,
    evaluate_pre_trade_with_market_json, explain_book_json, explain_book_with_markets_json,
    inspect_market_json, price_trade_detailed_json, reference_catalogue_json,
    value_book_detailed_json,
};
