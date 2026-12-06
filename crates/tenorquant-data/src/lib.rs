//! Reference data, immutable market snapshots, validation, and versioned text formats.
//!
//! This crate parses and writes caller-supplied text. It performs no file, network, environment,
//! clock, or async-runtime operations and supports `wasm32-unknown-unknown`.

mod asset_history;
mod csv_format;
mod datasets;
mod error;
mod quotes;
mod reference;
mod snapshot;
mod validation;

pub use asset_history::{
    ASSET_HISTORY_SCHEMA_VERSION, AssetHistoryDataset, AssetHistoryDocument, BorrowRateObservation,
    CommodityPriceObservation, DividendHistoryEntry,
};
pub use csv_format::{parse_snapshot_csv, to_csv};
pub use datasets::{
    ListedOptionChain, ListedOptionChainDocument, ListedOptionObservation, ListedOptionRight,
    MarketHistory, MarketHistoryDocument, MissingHistoryPolicy, PointInTimeScenario,
    QuoteChangeSeries, ReturnTransform, ScenarioDataset, ScenarioDatasetDocument,
    ScenarioShockEntry, ScenarioShockKind, cap_floor_vol_key, cds_quote_key, fx_smile_key,
    swaption_vol_key,
};
pub use error::{Error, Result};
pub use quotes::{
    AsOf, CloseId, CloseIdTag, EventOrder, Fixing, FixingStore, InstrumentKey, Measure, Quote,
    QuoteKey, QuoteStatus, SecurityId, SecurityIdTag, Side, SourceId, SourceIdTag, Strike,
    StrikeKind, Template, Term, Timestamp,
};
pub use reference::{
    CalendarEntry, ConventionId, ConventionIdTag, ConventionVerification, CreditTierId,
    CreditTierIdTag, CurrencyInfo, CurrencyPair, CurrencyPairConvention, DocClauseId,
    DocClauseIdTag, EntityId, EntityIdTag, FallbackRule, FxFixingIndex, IndexId, IndexIdTag,
    Lifecycle, MoneyMarketConvention, Provenance, ReferenceData, ReferenceDataBuilder,
    ReferenceDataDocument, ReferenceKind, UsdHolidayRule,
};
pub use snapshot::{
    FixingEntry, InputUnit, MarketSnapshot, QuoteChange, QuoteEntry, QuoteOverride,
    SnapshotBuilder, SnapshotDiff, SnapshotDocument, template_key,
};
pub use validation::{ValidationRules, validate};
