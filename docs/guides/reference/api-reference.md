---
description: Navigate TenorQuant's unified two-tier Rust, Python, and JavaScript/WebAssembly public API surface, zero-GIL and Web Worker concurrency models, and generated type definitions.
numbers: [1, 2, 11, 25, 56, 64, 80, 256, 3118]
---

# Navigate the API reference

TenorQuant compiles a **single pure-Rust analytical engine** into native Rust libraries, a `PyO3`
Python extension (`import tenorquant as tq`), and a `wasm32-unknown-unknown` WebAssembly package
(`import { ... } from "tenorquant"`). Neither the Python package nor the JavaScript package
re-implements a single day-count rule, curve interpolator, or Black-76 formula: every calculation,
calibration residual, automatic-differentiation Jacobian, and `80`-column or HTML/SVG `Report` flows
through the exact same Rust code path.

For exhaustive symbol-by-symbol signatures across all three languages, consult the maintained
reference manuals:

- [API and bindings overview](../../reference/api.md) — complete two-tier Rust architecture and
  cross-language binding design.
- [Python API reference](../../reference/python.md) — full `tenorquant`, `tenorquant.datasets`, and
  `tenorquant.types` class and function signatures.
- [JavaScript and TypeScript API reference](../../reference/javascript.md) — Node.js, browser ESM,
  TypeScript interfaces (`index.d.ts`, `types.d.ts`), and `TenorQuantWorkerClient` RPC signatures.
- [Market conventions catalogue](../../reference/conventions.md) — sourced calendar, OIS/IBOR, FX,
  CDS, equity, and commodity convention identifiers.

## Two-tier public surface (`Tier 1` practitioner vs `Tier 2` engine)

To keep daily desk scripts concise without hiding institutional engine internals, TenorQuant
organizes its public surface into two explicit tiers:

1. **Tier `1` — Practitioner front door (`use tenorquant::prelude::*;` / `tenorquant` root):**
   Centers on five immutable value and workflow types that carry `95%` of trading-desk tasks from raw
   screen quotes to interactive risk tearsheets:
   - **`Quotes`:** Market quote and fixing ingestion (`from_pairs`, `from_csv`, `from_snapshot_json`),
     point-in-time fixing vintages, and canonical `SHA-256` content hashing (`.hash()`).
   - **`Market`:** Multi-stage topological `SolverChain` calibration (`Market.calibrate`), curve and
     volatility surface queries (`curve_discount_factor`, `curve_zero_rate`, `fx_vol`, `equity_vol`,
     `commodity_forward`, `cpi_value`), and lazy `OnceLock` `Dual2` Hessian lifting.
   - **`Trade`:** Convention-aware product builders (`ois`, `fx_forward`, `fx_option`, `rfr_xcs`,
     `cds`, `swaption`, `index_option`, `structured`), `"type"`-tagged `from_payload` / `from_json`
     envelopes covering all `56` derivatives products, deal-level `with_policy` routing, `.valuation`,
     and `.risk`.
   - **`Book`:** Ordered multi-currency portfolio (`from_trades`, `from_csv`, `from_json`) supporting
     `.valuation`, `.risk`, `.theta`, `.scenarios`, `.historical_var`, `.parametric_var`, `.explain`,
     and `.report`.
   - **`Report` & `ValidationReport`:** Deterministic `80`-column terminal tables (`Display` / `str`)
     paired with self-contained HTML5 + inline SVG tearsheets (`.to_html()`, `.show()`,
     `set_show_handler`), plus structured multi-issue validation errors.
2. **Tier `2` — Domain & numerical submodules (Rust `tenorquant::{core, data, market, pricing,
   analytics, rates, fx, credit, equity, commodity, hybrids, api}`):** Exposes scalar-generic `Real`
   (`f64`, `Dual`, `Dual2`, `Adjoint`), custom `Priceable` traits, `SolverProgram` internals, `64`-D
   scrambled Sobol generators, Fourier/Tree/PDE/LSMC engines, and `ObservableRegistry` extensions
   (explored in Module `9`).

Run the `30`-line tour below to trace the Tier-`1` pipeline end-to-end across Python, JavaScript, and
Rust:

[front-door-tour.py](../../examples/api-reference/front-door-tour.py)

Notice that `quotes.hash()` produces the exact same `befa0c7c7adc4a6b...` `SHA-256` content digest in
Python, Node.js/browser WASM, and native Rust — guaranteeing cryptographic market-input provenance
across research notebooks, UI dashboards, and batch risk servers.

## Language-idiomatic bindings, buffers, and concurrency

While financial semantics and numeric results stay bit-for-bit aligned, each binding adopts the
native memory, typing, and concurrency idioms of its host runtime:

| Capability | Rust (`tenorquant`) | Python (`PyO3` / `tq`) | JavaScript / TypeScript (`WASM`) |
| --- | --- | --- | --- |
| Naming style | `snake_case` builders & `Result<T>` | `snake_case` kwargs & `tq.types` dataclasses | `camelCase` methods + `snake_case` JSON schemas |
| Risk & curve arrays | `RiskVector` / `RiskMatrix` (`BTreeMap`) | `numpy.ndarray` (`float64`) or PEP `3118` `array('d')` | Contiguous `Float64Array` (`delta`, row-major `gamma`) |
| Concurrency | Thread-safe `Send + Sync` immutable `Market` | Releases Python GIL via `py.detach` across calibration & risk | `TenorQuantWorkerClient` off-main-thread Web Worker RPC |
| Memory cleanup | Automatic RAII stack/heap drop | Reference-counted Python GC | Explicit `.free()` or ES `using` (`[Symbol.dispose]`) |
| Validation errors | `Error::Validation(ValidationReport)` | `tq.ValidationError` (`ValueError` subclass with `.issues`) | `Error` instance carrying structured `err.issues` array |

> [!TIP]
> **Deterministic WASM memory management in long-lived JS services:** JavaScript `FinalizationRegistry`
> garbage collection runs non-deterministically. When running thousands of calibrations inside a
> browser tab or Node.js service, declare `using market = Market.calibrate(...)` (ES2023 explicit
> resource management via `[Symbol.dispose]`) or call `.free()` once finished so linear WASM heap
> pages recycle immediately!

## Code-generated types, lossless JSON envelopes, and `ValidationError`

A single code generator (`tenorquant-codegen`) derives `25` JSON Schemas (`schema/*.schema.json`),
frozen Python dataclasses (`tq.types`), and TypeScript discriminated unions (`types.d.ts`) directly
from Rust `schemars::JsonSchema` definitions. Every `Trade` and `Book` round-trips losslessly through
`to_json()` / `from_json()`, and malformed inputs return **all** field-indexed issues in one
pass rather than failing opaque string parses:

[typed-envelopes-and-risk-buffers.py](../../examples/api-reference/typed-envelopes-and-risk-buffers.py)

Verify all three cross-language guarantees in the output:

- **Exact `0.00000000` JSON round-trip:** Serializing `USD-OIS-10Y` to a versioned `TradeEnvelope`
  JSON document and reloading via `Trade.from_json` / `Trade.fromJson` reproduces valuation to full
  `IEEE-754` precision (`0.00000000` difference).
- **Zero-copy `float64` risk buffer:** `risk.delta` exposes all calibrated quote sensitivities
  (`8,202.39 USD / +1 bp` peak `10Y` DV01) directly as a contiguous `float64` buffer.
- **Structured multi-issue diagnostics:** Passing `"BAD.KEY"` triggers `ValidationError` carrying
  machine-readable `.issues` entries pinpointing the offending field path.

## Try it live — Day-1 desk drills

1. **Inspect structured validation issues:** In `typed-envelopes-and-risk-buffers.py`, print
   `err.issues` inside the `except tq.ValidationError as err:` block to inspect the exact field path
   and diagnostic message returned by Rust's `ValidationReport`.
2. **Capture HTML tearsheets via `set_show_handler`:** In `front-door-tour.py`, register
   `tq.set_show_handler(lambda html: print("HTML bytes:", len(html)))` before `rep.show()` to see how
   web workstations and notebook frontends intercept self-contained SVG/HTML reports without disk I/O.
