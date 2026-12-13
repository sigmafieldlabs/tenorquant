---
description: Understand TenorQuant's semantic versioning, schema_version=1 JSON persistence guarantees across all 25 envelope schemas, and key 0.1.0 to 0.2.0 upgrades including deal-level ValuationPolicy and DirectRateCurve / DirectCreditCurve calibration.
numbers: [0.1, 1, 2, 12, 25, 56, 80, 256]
---

# Track releases and schema migration

Production risk engines live across multi-year audit horizons: a market snapshot, structured-note
template, or trading book archived on a regulatory close date must deserialize deterministically
months or years later — or fail fast with an explicit schema-version diagnostic rather than silently
misinterpreting a field.

Consult the authoritative policy and release logs alongside this chapter:

- [Schema versioning and migration policy](../../reference/migration.md) — full `25`-schema catalogue,
  `tenorquant-codegen` CI drift checks, and `v1 -> v2` transformer rules.
- [CHANGELOG.md](../../../CHANGELOG.md) — complete release history across `0.1.0`, `0.1.1`, and
  `0.2.0`.

## Semantic versioning and `schema_version = 1` persistence contracts

TenorQuant separates **library API versioning** from **persisted JSON document versioning**:

1. **Crate, PyPI, and npm Semantic Versioning (`0.2.0`):** Follows SemVer `2.0.0`. While in the `0.x`
   series, minor releases (`0.1.0 -> 0.2.0`) may refine Rust builder signatures or remove deprecated
   internal helpers, whereas patch releases (`0.1.1`) contain strictly backward-compatible additions
   and bug fixes. Public Rust structs and extensible enums carry `#[non_exhaustive]` so additive
   fields do not break downstream pattern matches.
2. **Persisted JSON envelope `schema_version` (`1` across all `25` `schema/*.schema.json` files):**
   Every serialized root document — including `SnapshotDocument` (`quotes.to_snapshot_json()`),
   `MarketSpec`, `TradeEnvelope` (`trade.to_json()`), `BookEnvelope` (`book.to_json()`), `Payoff`,
   `PricingSetup`, `ModelTemplate`, `StructuredTemplate`, and `CrifDocument` — carries
   `"schema_version": 1` and `"type"`-tagged `snake_case` discriminated unions.

> [!IMPORTANT]
> **Fail-fast `schema_version` gating & `SHA-256` snapshot integrity:** Before interpreting any
> payload fields, TenorQuant's deserializers verify `schema_version == 1` (returning a structured
> `ValidationError` on `path = "schema_version"` if presented with an unsupported future version)
> and `Quotes.from_snapshot_json` re-verifies the canonical `SHA-256` content hash across sorted
> quote keys, fixing vintages, and metadata so tampered or truncated snapshots cannot enter valuation.

Run the script below to inspect `version()`, verify lossless `schema_version = 1` round-tripping
across `Quotes`, `Trade`, and `Book`, and confirm fail-fast `ValidationError` rejection of an unknown
`"schema_version": 99` envelope:

[schema-version-and-envelope-check.py](../../examples/releases-and-migration/schema-version-and-envelope-check.py)

Every check confirms deterministic persistence invariants: `snap=1 trade=1 book=1`, preserved
`SHA-256` digest, `0.00000000 USD` `Book` round-trip difference, and `rejected=true` with
`path == "schema_version"` on version `99`.

## What's new from `0.1.0` to `0.2.0`

Upgrading from `0.1.0` / `0.1.1` to **`0.2.0`** leaves all `schema_version = 1` stored snapshots and
vanilla trade payloads backward-compatible while introducing four major desk capabilities:

1. **Deal-level curve routing, foreign-`CSA`, and treasury funding (`ValuationPolicySpec` &
   `ConventionOverridesSpec`):** Individual trades and `TradeEnvelope`s now accept `.with_policy(...)`
   (`with_valuation_policy` / `with_convention_overrides` in Rust) supporting `mono_curve`,
   `bi_curve`, `multi_curve_csa` (foreign-currency collateral discounting via `XCS` basis curves),
   `custom_curves`, own-treasury `explicit_fva` / `discount_on_funding`, amortizing notional profiles,
   `RFR` lookback/lockout overrides, and discrete equity dividends + repo spreads.
2. **Cold-start pre-bootstrapped pillar curves (`DirectRateCurve` & `DirectCreditCurve`):** Risk
   pipelines importing external vendor zero curves, discount factors, hazard rates, or survival
   probabilities can calibrate `ZERO:<ID>:<TENOR>`, `DF:<ID>:<TENOR>`, `HAZARD:<ID>:<TENOR>`, and
   `SURV:<ID>:<TENOR>` directly with selectable compounding and interpolation (`LogLinear`,
   `LinearZeroRate`, `PiecewiseFlatForward`, `MonotoneConvex`) while preserving exact `Dual` /
   `Dual2` quote `AAD`!
3. **Full three-language front-door & `Report` workflow parity:** Python, JavaScript/TypeScript, and
   Rust now share full parity across `Market` curve/surface/CPI/commodity queries, all `56`
   `"type"`-tagged `TradePayloadSpec` products, `Book.theta` / `Book.scenarios` / `Book.parametric_var`,
   and nine `Report`-backed domain analytics workflows (`inspect_schedule_report`,
   `analyze_sabr_smile_report`, `analyze_credit_event_report`, `analyze_base_correlation_report`,
   `compare_pricing_engines_report`, `analyze_book_var_report`, `analyze_xva_report`,
   `analyze_regulatory_capital_report`, and `analyze_qis_and_hedging_report`).
4. **Strict UI-agnostic open-source library boundary:** Private UI workstation state orchestration
   was decoupled from `tenorquant-api` in favor of clean, stateless `Market`, `Trade`, `Book`, and
   `Report` primitives accompanied by this `12`-module, `56`-chapter workbook.

> [!TIP]
> **Migrating `0.1.x` custom discount-curve workarounds to `0.2.0`:** If your `0.1.x` scripts
> constructed separate single-trade `Market` instances just to value uncollateralized corporate deals
> at a treasury funding spread over `SOFR`, consolidate onto a **single** shared `Market` in `0.2.0`
> and attach `.with_policy({"funding_mode": "discount_on_funding", "funding_spread": 0.0080})` to
> uncollateralized trades — keeping collateralized and uncollateralized positions inside one unified
> `Book` risk run!

Run the script below to combine both flagship `0.2.0` additions — calibrating cold-start
`ZERO:USD.DIRECT:*` and `HAZARD:ACME.SNRFOR.USD.XR14:*` curves and comparing `CSA`-discounted versus
`+80 bp` treasury-funded swap valuation with direct-pillar `AAD` risk:

[v020-policy-and-direct-curves.py](../../examples/releases-and-migration/v020-policy-and-direct-curves.py)

Inspect the printed `0.2.0` outputs:

- **Explicit `+80 bp` funding valuation discount (`+3,474.67 USD`):** Discounting the in-the-money
  (`+175,663.53 USD`) `5Y` `USD` swap at `SOFR + 80 bps` lowers present value to **`+172,188.86 USD`**
  (`~ $175.7k * 5Y_eff_dur * 0.0080 ≈ $3.47k` uncollateralized funding drag!).
- **Direct-curve `AAD` quote deltas:** Even without par-swap root-finding, `DirectRateCurve` exposes
  exact analytical `+1 bp` zero-rate sensitivities (`+$42.73`, `+$202`, `+$4,231` across `1Y`, `2Y`,
  `5Y` `ZERO:USD.DIRECT` pillars) while leaving unreferenced `HAZARD:ACME` buckets cleanly at zero.

## Try it live — Day-1 desk drills

1. **Compare `explicit_fva` vs `discount_on_funding`:** In `v020-policy-and-direct-curves.py`, change
   `"funding_mode": "discount_on_funding"` to `"funding_mode": "explicit_fva"` and observe `pv` stay
   at the clean `CSA` mark (`+175,663.53 USD`) while the funding drag separates cleanly for `XVA`
   desk accounting!
2. **Test tamper detection on `SnapshotDocument`:** In `schema-version-and-envelope-check.py`, parse
   `snap_doc = json.loads(snap_json)`, alter `"hash"` by a single hex character, and verify that
   `tq.Quotes.from_snapshot_json(json.dumps(snap_doc))` immediately raises a hash-mismatch error!
