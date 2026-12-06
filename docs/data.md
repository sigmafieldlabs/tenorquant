# Data formats and conventions

TenorQuant consumes caller-supplied reference data, quotes, and fixings. Computational crates do not fetch data, read files, access a network, or consult a clock. Text parsers and serializers are separate from pricing calculations.

## Reference data

`ReferenceData` is an immutable, versioned catalogue containing:

- currency codes and minor units;
- holiday calendars and provenance;
- money-market conventions;
- FX pair settlement and point-scale conventions;
- FX fixing indices;
- typed extension catalogues owned by asset-class crates.

Overlays create a new catalogue without changing the original. Missing entries return an error naming the requested key, and referenced calendars are validated when the catalogue is built.

The current generated dataset has **25 calendars** covering G10, energy/metals (`US.NERC`, `UK.LME`), exchange (`US.NYSE`, `HK.HKEX`), and APAC markets, produced deterministically with QuantLib-Python 1.44 for 2024–2030. Nine statutory Gregorian/Easter calendars (`EUR.TARGET`, `US.SETTLEMENT`, `US.GOVERNMENT_BOND`, `US.SOFR`, `US.NYSE`, `US.NERC`, `UK.LME`, `CH.ZURICH`, and `CANADA.SETTLEMENT`) attach verified statutory recurrence rules (`rules_from_year: 2031`) checked day-for-day against QuantLib 1.44 through 2060. Lunar and royal/cabinet-proclaimed calendars remain bounded to their explicit 2024–2030 holiday tables and emit `time.calendar.outside-coverage` diagnostics (or strict errors under `CalendarCoveragePolicy::Error`) beyond declared table coverage.

Source files are `data/reference/initial.json`, `data/reference/rates.json`, `data/reference/fx.json`, `data/reference/credit.json`, `data/reference/equity.json`, and `data/reference/commodity.json`. Their provenance fields identify source and verification dates. FX pairs, FX fixing indices, FX option conventions, swap conventions, futures specifications, clearing profiles, CDS legal conventions, credit entities, single stocks, equity indices, listed equity contracts, commodity indices, and listed commodity contracts carry `ConventionVerification`; missing status deserialises as `provisional`. Verification is specific to the cited pair, venue, exchange, or administrator rule, never inferred from a shared currency. `ReferenceData::standard()` loads all bundled catalogues while Tier 1 workflows reject `Provisional` entries unless `allow_provisional(true)` is explicitly enabled. No proprietary Markit RED codes or licensed index constituent lists are bundled.

## Quotes and snapshots

A `QuoteKey` contains:

- a template or specific security identifier;
- a measure such as par rate, spread, price, yield, FX rate, or FX points;
- a side such as mid, bid, ask, or settlement.

Source, observation timestamp, and quality are provenance rather than identity. Quote values use the canonical unit of their measure; rates and volatilities are decimals, and FX rates are quote units per base unit.

A `MarketSnapshot` contains:

- as-of date and named close;
- canonical quotes;
- historical fixings;
- reference-data version;
- deterministic SHA-256 content hash.

Snapshots support versioned JSON and CSV round trips. The hash is calculated with the hash field empty. Duplicate quote keys, conflicting publications at the same timestamp and sequence, non-finite values, unsupported schema versions, and hash mismatches return errors.

## Input units

External quote input can be decimal, percent, basis points, or native price where compatible. Normalisation is explicit:

| Input | Canonical multiplier |
| --- | ---: |
| Decimal/native price | 1 |
| Percent | 0.01 |
| Basis points | 0.0001 |

Rate-style units are rejected for price measures, and native price is rejected for incompatible measures.

## Fixings and point-in-time history

Fixings are keyed by index and observation date. Each contains a value, publication timestamp, revision flag, and optional sequence. `FixingStore::as_known_at` returns only publications available at or before a chosen cutoff, preventing later revisions from leaking into a point-in-time calculation.

`EventOrder { timestamp, sequence }` distinguishes same-time publications. `get_ordered_at` and `as_ordered_at` select history at an explicit timestamp/sequence cutoff. Conflicting data at the same timestamp and sequence is rejected, while different sequences provide deterministic ordering without requiring sub-second timestamps. JSON and CSV preserve optional sequence values and accept legacy documents without them.

The default missing-fixing policy is an error. Forecast-with-warning must be selected explicitly. Current timestamps are UTC with whole-second precision; local close/time-zone and sub-second support are not implied.

## Snapshot diffs

`SnapshotDiff` compares two snapshots in canonical quote-key order. Each `QuoteChange` contains optional previous and current quotes:

- both present: changed value or provenance;
- previous absent: added quote;
- current absent: removed quote.

Unchanged quotes are omitted. P&L explain requires both sides of every changed quote and rejects added or removed quotes rather than assigning zero risk.

## Schemas and examples

Generated schemas live in `schema/`:

- `reference-data.schema.json`
- `rates.schema.json`
- `fx.schema.json`
- `credit.schema.json`
- `equity.schema.json`
- `commodity.schema.json`
- `asset-history.schema.json`
- `strategy-index.schema.json`
- `snapshot.schema.json`
- `curve.schema.json`
- `correlation.schema.json`
- `solver.schema.json`
- `rate-curve.schema.json`
- `market-spec.schema.json`
- `pricing-setup.schema.json`
- `payoff.schema.json`
- `cashflow-table.schema.json`
- `product-state.schema.json`
- `model-template.schema.json`
- `structured-template.schema.json`
- `csa.schema.json`
- `crif.schema.json`
- `wwr-cva.schema.json`
- `trade-envelope.schema.json`
- `book-envelope.schema.json`

Example documents live in `data/demo/`. Regenerate and validate them with:

```bash
cargo run -p tenorquant-codegen -- --check
.venv/bin/python scripts/check_schemas.py
.venv/bin/python scripts/reference/reference_data.py --check
```

Rust types generate the schemas; generated files are not edited manually. No licensed or private market data is included in the public examples.
