# Schema versioning and migration policy

TenorQuant persists market snapshots, curves, calibration specifications, payoff scripts, structured-product templates, collateral agreements, margin records, and trade/book envelopes as versioned, deterministic JSON documents validated against `schema/*.schema.json`.

## Core invariants

1. **Explicit `schema_version` (`1`):** Every root persistence envelope carries `"schema_version": 1`. Readers validate `schema_version` before interpreting payload fields and return a structured `ValidationReport` issue on `schema_version` when presented with an unknown future version.
2. **Canonical `"type"`-tagged `snake_case` unions:** Public front-door discriminated unions (`MarketStageSpec`, `TradePayloadSpec`, `ModelTemplateSpec`, `StructuredTemplateSpec`) use `"type"` as their discriminator and `snake_case` variant and field names.
3. **Single-source generation (`tenorquant-codegen`):** Rust types with `schemars::JsonSchema` generate all 25 `schema/*.schema.json` artifacts together with Python frozen dataclasses (`bindings/python/tenorquant/_types.py`) and TypeScript declarations (`bindings/wasm/types.d.ts`). CI runs `cargo run -p tenorquant-codegen -- --check` and `scripts/check_schemas.py` to reject hand-edited drift.
4. **Content-hashed market snapshots:** `MarketSnapshot` computes a canonical SHA-256 content hash over sorted quote keys, fixing vintages, `EventOrder` sequences, and metadata. Manual overrides (`with_overrides`) produce a new immutable snapshot with `Manual` provenance and a recomputed hash.

## Persisted schema catalogue (`schema_version = 1`)

| Schema | Rust root type | Purpose |
| --- | --- | --- |
| `reference-data.schema.json` | `ReferenceDataDocument` | Currencies, calendars, FX pairs, fixing indices, and money-market conventions |
| `rates.schema.json` | `RatesDocument` | Rate indices, OIS/IRS/FRA/deposit conventions, STIR/bond futures, and CCP clearing profiles |
| `fx.schema.json` | `FxDocument` | FX delta, ATM, cut, and deliverable/NDF option conventions |
| `credit.schema.json` | `CreditDocument` | Regional ISDA 2014 CDS conventions, entities, credit index series, and auction records |
| `equity.schema.json` | `EquityDocument` | Single stocks, equity indices, listed futures, and listed option contracts |
| `commodity.schema.json` | `CommodityDocument` | Commodity indices, futures, prompt rules, and listed futures/APO option contracts |
| `asset-history.schema.json` | `AssetHistoryDocument` | Dividend schedules, borrow histories, and commodity settlement histories |
| `strategy-index.schema.json` | `StrategyIndexSpec` | Causal rolling-futures excess-return and volatility-target strategy index rules |
| `snapshot.schema.json` | `SnapshotDocument` | Content-hashed `MarketSnapshot` quotes and point-in-time fixings |
| `curve.schema.json` | `CurveSpec` | Node dates, interpolation, extrapolation, and day count |
| `rate-curve.schema.json` | `RateCurveSpec` | Forecast/discount curve specification |
| `correlation.schema.json` | `CorrelationSpec` | Symmetric positive-definite correlation matrix |
| `solver.schema.json` | `SolverSpec` | Calibration algorithm and convergence tolerances |
| `market-spec.schema.json` | `MarketSpec` | Convention-driven multi-stage `Market` calibration recipe |
| `pricing-setup.schema.json` | `PricingSetup` | Category and trade-level `(ModelId, EngineSpec)` routing |
| `payoff.schema.json` | `Payoff` | Causal scripted payoff AST |
| `cashflow-table.schema.json` | `CashflowTable` | Contractual and projected leg cashflow schedule |
| `product-state.schema.json` | `ProductState` | Mid-life path-dependent state (`alive`, `knocked_in`, `paid_to_date`) |
| `model-template.schema.json` | `ModelTemplate` | Rates, FX, equity, and hybrid stochastic model parameters |
| `structured-template.schema.json` | `StructuredTemplate` | Structured product and payoff template envelope |
| `csa.schema.json` | `CsaSpec` | Bilateral/cleared CSA thresholds, MTA, MPOR, and eligible collateral |
| `crif.schema.json` | `CrifDocument` | ISDA SIMM Common Risk Interchange Format sensitivities |
| `wwr-cva.schema.json` | `HullWhiteWwrSpec` | Hull–White (2012) hazard-exposure Wrong-Way-Risk CVA inputs |
| `trade-envelope.schema.json` | `TradeEnvelope` | Portable single-trade economic and metadata envelope |
| `book-envelope.schema.json` | `BookEnvelope` | Ordered multi-trade `Book` persistence envelope |

## Forward compatibility and upgrade rules

- **Additive minor updates (`1.x`):** Optional fields with documented `#[serde(default)]` defaults and new `"type"` union variants may be added within `schema_version = 1` without breaking existing stored documents. Public option structs, result structs, and extensible enums carry `#[non_exhaustive]` in Rust.
- **Breaking structural changes (`schema_version = 2`):** Renaming or removing required fields, changing canonical units, or altering hash canonicalisation increments `schema_version` and ships an explicit `upgrade_v1_to_v2` pure-Rust transformer tested on golden v1 fixtures.
