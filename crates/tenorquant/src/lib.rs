//! TenorQuant provides derivatives pricing, calibration, risk, and analytics for Rust, Python, and
//! WebAssembly.
//!
//! The public surface is organised in two tiers (`ADR-0021`):
//! 1. **Practitioner front door (root & [`prelude`]):** [`Quotes`], [`Market`], [`Trade`],
//!    [`Book`], [`Report`], [`datasets`], [`ReferenceData`], and [`ValidationReport`].
//! 2. **Engine building blocks:** explicit submodules ([`core`], [`data`], [`market`], [`pricing`],
//!    [`analytics`], [`rates`], [`fx`], [`credit`], [`equity`], [`commodity`], [`hybrids`], and [`api`]).

pub use tenorquant_api::{
    BillTradeBuilder, Book, BookBuilder, BookEnvelope, BookExplain, BookRisk, BookValuation,
    CapFloorTradeBuilder, ChartKind, ChartSeries, CmsReplicationConfig, CmsSwapTradeBuilder,
    CommodityRegistration, ConventionOverridesSpec, CopulaConstituentSpec, CreditKeyTemplateSpec,
    CreditRegistration, CurveFrameworkMode, CustomTradeBuilder, DealFixingOverrideSpec,
    DepositTradeBuilder, DigitalReplication, DirectCreditInputKind, DirectRateInputKind,
    DiscreteDividendOverrideSpec, EquityRegistration, Error, FixedBondTradeBuilder,
    FraTradeBuilder, FrnTradeBuilder, FundingPolicyMode, FxDigitalPayoff, FxDigitalTradeBuilder,
    FxForwardTradeBuilder, FxOptionTradeBuilder, FxRegistration, FxSwapTradeBuilder,
    HybridRegistration, IndexForwardTradeBuilder, IndexFutureTradeBuilder, IndexOptionTradeBuilder,
    InterpolationMethod, MARKET_SPEC_SCHEMA_VERSION, MAX_TEXT_WIDTH, Market, MarketCalibrator,
    MarketSpec, MarketStageSpec, ModelTemplate, ModelTemplateSpec, NotionalProfileSpec,
    OisTradeBuilder, PROVISIONAL_CONVENTION_DIAGNOSTIC_CODE, QuoteOverride, Quotes, QuotesBuilder,
    Report, ReportChart, ReportTable, Result, RiskOptions, RiskyBondTradeBuilder,
    STRUCTURED_TEMPLATE_SCHEMA_VERSION, ShowHandler, StageSummary, StandardCdsTradeBuilder,
    StandardReferenceData, StructuredTemplate, StructuredTemplateInstrument,
    StructuredTemplateSpec, SwaptionSettlement, SwaptionTradeBuilder,
    TRADE_ENVELOPE_SCHEMA_VERSION, Trade, TradeEnvelope, TradeMetadata, TradeMetadataSpec,
    TradePayloadSpec, TradeRisk, TradeValuation, ValidationIssue, ValidationReport,
    ValuationPolicySpec, VolatilityModel, XcsTradeBuilder, ZeroCompoundingKind,
    analyze_base_correlation_report, analyze_book_var_report, analyze_credit_event_report,
    analyze_qis_and_hedging_report, analyze_regulatory_capital_report, analyze_sabr_smile_report,
    analyze_xva_report, build_model_store, compare_pricing_engines_report,
    compute_hull_white_wwr_cva_json, compute_simm_public_json, conversion_factor,
    expand_structured_payoff_json, export_book_json, export_trade_json, format_shorthand_key,
    import_book_json, import_cdm_trade_json, import_fpml_trade_xml, import_trade_json,
    inspect_schedule_report, parse_shorthand_key, price_structured_template_json,
    register_commodity_observables, register_credit_observables, register_equity_observables,
    register_fx_observables, register_hybrid_observables, register_rates_observables,
    run_book_scenarios_report, set_show_handler, standard_observable_registry,
    standard_reference_data, validate_payoff_dsl_to_json, validate_trade_import_json,
};
pub use tenorquant_core::{
    Currency, Date, DayCount, Diagnostic, Diagnostics, Frequency, Money, Severity, Tenor,
};
pub use tenorquant_data::ReferenceData;

/// Compiled-in synthetic market snapshots and sample derivative books.
pub mod datasets {
    pub use tenorquant_api::datasets::*;
}

/// Returns the released crate version string (such as `"0.2.0"`).
pub const fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Ergonomic import bundle for Tier 1 practitioner workflows (`use tenorquant::prelude::*;`).
pub mod prelude {
    #[cfg(feature = "io")]
    pub use crate::Show;
    pub use crate::{
        Book, CmsReplicationConfig, CreditKeyTemplateSpec, Currency, Date, DayCount, Diagnostics,
        Error, Frequency, Market, MarketSpec, MarketStageSpec, ModelTemplate, ModelTemplateSpec,
        Money, Quotes, ReferenceData, Report, Result, RiskOptions, Severity, StandardReferenceData,
        StructuredTemplate, StructuredTemplateSpec, SwaptionSettlement, Tenor, Trade,
        ValidationReport, ValuationPolicySpec, VolatilityModel, analyze_base_correlation_report,
        analyze_book_var_report, analyze_credit_event_report, analyze_qis_and_hedging_report,
        analyze_regulatory_capital_report, analyze_sabr_smile_report, analyze_xva_report,
        compare_pricing_engines_report, compute_hull_white_wwr_cva_json, compute_simm_public_json,
        datasets, inspect_schedule_report, run_book_scenarios_report, set_show_handler,
        standard_reference_data, validate_payoff_dsl_to_json, validate_trade_import_json, version,
    };
}

/// Optional host file-writing extension enabled behind the native `io` feature.
#[cfg(feature = "io")]
pub trait Show {
    /// Writes the self-contained HTML report to `path`.
    ///
    /// # Errors
    ///
    /// Propagates filesystem write errors.
    fn write_html(&self, path: impl AsRef<std::path::Path>) -> std::io::Result<()>;
}

#[cfg(feature = "io")]
impl Show for Report {
    fn write_html(&self, path: impl AsRef<std::path::Path>) -> std::io::Result<()> {
        std::fs::write(path, self.to_html())
    }
}

/// Foundational scalars, automatic differentiation (`Dual`, `Dual2`), dates, calendars, and schedules.
pub mod core {
    pub use tenorquant_core::*;
}

/// Reference-data catalogues, canonical quotes, fixing history, and content-hashed `MarketSnapshot`s.
pub mod data {
    pub use tenorquant_data::*;
}

/// Immutable generic `Market<T>`, curves, FX rates, volatility surfaces, and `SolverChain` calibration.
pub mod market {
    pub use tenorquant_market::*;
}

/// Generic `Priceable` trait, scalar-preserving type-erased `Instrument`, and `PricingResult<T>`.
pub mod pricing {
    pub use tenorquant_pricing::*;
}

/// Quote-coordinate `delta`/`gamma`, scenarios, VaR/ES, EOD lifecycle, and first/second-order P&L explain.
pub mod analytics {
    pub use tenorquant_analytics::*;
}

/// Interest-rate conventions, OIS/IRS/FRA/deposit/futures/bond products, and inflation curves/swaps.
pub mod rates {
    pub use tenorquant_rates::*;
}

/// Deliverable and non-deliverable FX forwards, swaps, and cross-currency swaps with MTM resets.
pub mod fx {
    pub use tenorquant_fx::*;
}

/// Validated survival curves, ISDA standard & midpoint CDS, risky bonds, credit indices, and events.
pub mod credit {
    pub use tenorquant_credit::*;
}

/// Sourced single-stock and equity-index contracts, SSVI surfaces, American/variance/structured
/// products, and dispersion/strategy analytics.
pub mod equity {
    pub use tenorquant_equity::*;
}

/// Commodity contract conventions, seasonal/basis forward curves, linear/APO/spread options,
/// Schwartz–Smith / Gabillon / multi-factor forward-curve models, and structured hedges.
pub mod commodity {
    pub use tenorquant_commodity::*;
}

/// Cross-asset joint models, quanto/composite instruments, callable PRDCs, convertible bonds,
/// cross-asset worst-of notes, correlation risk, and Wrong-Way-Risk CVA (`HY01`–`HY03`).
pub mod hybrids {
    pub use tenorquant_hybrids::*;
}

/// Explicit pack registration and front-door workflow types.
pub mod api {
    pub use tenorquant_api::*;
}
