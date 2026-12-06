# Architecture

TenorQuant is a Cargo workspace of layered computational crates, a public Rust facade, and thin Python and WebAssembly bindings. Products are data, markets are immutable, calculations receive their inputs explicitly, and automatic differentiation uses generic scalar types.

## Crates

| Crate | Responsibility |
|---|---|
| `tenorquant-core` | Errors, identifiers, dates, currencies, scalar traits, AD, and numerical building blocks |
| `tenorquant-data` | Reference data, quotes, fixings, snapshots, validation, and persisted formats |
| `tenorquant-market` | Immutable market objects, curves, calibration, FX rates, and volatility |
| `tenorquant-pricing` | Products, generic pricing, type-erased instruments, payoffs, models, and engines |
| `tenorquant-analytics` | Risk, portfolios, P&L, market risk, XVA, synthetic markets, strategies, and hedging |
| `tenorquant-rates` | Rates conventions, curves, products, models, and strategy knowledge |
| `tenorquant-fx` | FX conventions, products, models, and strategy knowledge |
| `tenorquant-credit` | Credit conventions, survival curves, products, models, and strategy knowledge |
| `tenorquant-equity` | Equity conventions, forwards, products, models, and strategy knowledge |
| `tenorquant-commodity` | Commodity conventions, curves, products, models, and strategy knowledge |
| `tenorquant-hybrids` | Joint models and products spanning asset classes |
| `tenorquant` | The supported Rust facade and feature selection |

Asset-neutral crates never depend on an asset-class crate. Credit and equity may use rates. Hybrids may use every asset-class crate. Bindings depend on the facade and contain no financial implementation.

## Scalar and instrument model

`Real` is a sealed trait implemented by `f64`, sparse forward `Dual`, second-order `Dual2`, contiguous forward `DenseDual`, and arena-backed reverse-mode `Adjoint` (`AdjointTape`). Pricing code is generic over `Real`. A public `Priceable` trait has a generic pricing method; a private object-safe adapter exposes one method per supported scalar. `Instrument` owns an `Arc` to that adapter and provides generic pricing through a sealed dispatch trait.

This split keeps direct pricing monomorphised while allowing heterogeneous portfolios. It also confines scalar-specific dispatch to one module. Adding a scalar requires an explicit architecture decision and dispatch tests.

Sparse `Dual` and `Dual2` use ordered maps so small-to-medium quote sets combine deterministically without variable-registration boilerplate, while `DenseDual` provides contiguous vector forward AD over `VariableSpace`, and `Adjoint` / `AdjointTape` provide zero-`unsafe` reverse-mode VJP with per-path checkpointing (`checkpoint` / `accumulate_and_rewind`) for $O(1)$ path memory in Monte Carlo simulations.

## Errors and validation

Expected failures return `Result`. Errors are structured values with stable categories and contextual information. Constructors and deserializers validate external input. Arithmetic and lookup APIs avoid operations that can panic on ordinary data. `unwrap`, `expect`, explicit panics, unfinished macros, and `unsafe` are rejected throughout the workspace, including tests.

## Serialization

Persisted types use Serde and versioned schemas. Deserialization reconstructs validated values. Internal AD state is not a persistence format: snapshots, specifications, seeds, and ordinary numeric results provide reproducibility.

## Parallelism and WebAssembly

Independent calculations may use Rayon natively through an ordered execution abstraction. The same functions run sequentially without the `parallel` feature. Results are collected in input order and reduced deterministically.

The baseline WebAssembly target is `wasm32-unknown-unknown`, with sequential execution inside each instance. Browser applications may distribute independent batches across workers without changing engine code.

## Bindings

The Python and WebAssembly crates convert values and call the facade. Rust types and schemas define shared data shapes. Dates use ISO 8601 strings, structured values use versioned JSON, and large numeric series use typed numeric buffers.

## Market and calibration

`Market<T>` has a dedicated curve store and a separate typed extension store. `MarketBuilder<T>` is the only mutable stage; built markets and their builders share unchanged `Arc` entries. Only discount routing is asset-neutral. Other routing belongs to extension objects owned by the relevant asset class.

`CalibrationInstrument<T>` and `MarketObjectBuilder<T>` are generic traits used by a scalar-specific solver. This is object-safe without the adapter used by the non-generic portfolio `Instrument`. Direct `SolverProgram<T>` construction and explicit registry-based `SolverSpec` resolution are both supported without global state.

Calibration uses `model(p) - q` residuals. Final sensitivity uses SVD with `(W J)⁺W`, while Dual2 instrument Hessians support second-order implicit risk. These sign and immutability rules are part of the public solver contract.

P2 adds `SolverStage<T>` and `ParentMarket<T>`. Parent builders reconstruct upstream objects with their original variable IDs; each receives a disjoint parameter slice. Parent sensitivity is `-S × J_parent`, composed with the previous cumulative matrix. Final chained markets merge upstream fixings and reject conflicts.

P3 adds `tenorquant-credit` for validated survival curves, midpoint CDS legs, an ISDA-compatible standard-CDS engine, clean/dirty upfront conversion, and intrinsic indices, and `tenorquant-equity` for sourced HSI/SPX contract metadata and forward-Black surfaces. Both reuse the shared scalar, curve, and calibration contracts. Credit routing is an asset-class extension object, not a hidden discount-route convention. Curve node dates and day-count metadata support standard-model integration without guessing interpolation behavior.

The shared least-squares optimiser uses an SVD step on the Jacobian, with scaled LM damping, rather than forming normal equations. SABR calibration uses a bounded hyperbolic-tangent correlation transform with an explicit default limit. `ScheduleConventions` separates accrual, payment, and fixing adjustments while retaining the legacy schedule path. `tenorquant-analytics` adds empirical and normal risk measures, deterministic quote scenarios that re-solve the ordinary calibration program, and ordered scenario batches with explicit rejection records.

## Portfolio and P&L

`Instrument` supplies scalar-preserving type erasure for heterogeneous trades. Portfolio valuation is ordered and optionally parallel, with explicit raw-PV currencies and conversion pairs. Market rolls preserve discount forwards without normalising line curves. P&L explain uses previous-day quote delta and exact snapshot diffs, separating carry, market move, realised cash, first-order risk, and unexplained convexity.

Single-program `explain_second_order` uses `Dual2` direct and implicit Hessians to add every ordered quote pair's Taylor contribution, including cross-gamma. It shares its second-derivative kernel with quote gamma and validates that kernel against diagonal and mixed full re-solve differences. Chained second-order composition is a separate design step rather than an implicit extension of the single-stage API.
