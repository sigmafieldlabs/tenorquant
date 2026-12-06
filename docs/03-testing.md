# Testing strategy

Correctness is established by independent evidence, explicit tolerances, and the same checks on native Rust and WebAssembly. Test targets follow the same lint policy as library targets.

## Test levels

| Level | Evidence | Rust implementation |
|---|---|---|
| Unit | Published or hand-derived result | Module tests, integration tests, and rustdoc examples |
| Property | An invariant over valid generated inputs | `proptest` domain generators and persisted regressions |
| Synthetic round trip | A known market truth is recovered | End-to-end tests using ordinary snapshots and calibration |
| External validation | An independent implementation agrees | Pinned offline generators and committed provenance-rich fixtures |
| Golden regression | A reviewed result does not change silently | Versioned JSON results and explicit review of every change |

## Cross-cutting checks

- Every pricer runs with `f64`, `Dual`, and `Dual2` where applicable.
- Direct generic pricing and type-erased instrument pricing return identical values and derivatives.
- AD gradients and Hessians are checked against central finite differences over suitable domains.
- Sequential and native parallel runs return identical ordered results.
- Numerical scenarios run in a WebAssembly runtime, not only through host compilation.
- Parsers are fuzzed and malformed input returns structured errors.
- Hot paths have benchmarks and explicit regression budgets.

## Standard tolerances

| Comparison | Tolerance |
|---|---|
| Internal identities and exact round trips | `1e-12` relative, with an absolute tolerance near zero |
| Calibration residuals | `1e-10` in quote units |
| AD against finite differences | `1e-6` relative where the function is smooth |
| AD risk against full re-solving | `0.1%` |
| Second-order P&L moderate synthetic shock | `0.5%` of market move, test-specific |
| Independent rates references | `0.01 bp` on identical conventions |
| Monte Carlo against analytic values | Three standard errors |

A discrepancy is explained, not hidden by widening a tolerance.

## Organisation

Unit tests live beside implementation where private invariants matter. Public behaviour is tested in each crate's `tests/` directory. Cross-crate scenarios live in `tests/end-to-end/`; shared generators live in the unpublished `tenorquant-testkit` crate. Reference and golden fixtures record source, generation method, licence, and date.

## Definition of done

1. Unit and property tests cover the new behaviour.
2. Direct and binding-adjacent APIs agree where both exist.
3. Synthetic and independent references are included where applicable.
4. Golden changes are deliberate and explained.
5. Benchmarks cover new hot paths.
6. Formatting, all-target Clippy, tests, rustdoc, and WASM compilation pass.
7. Public documentation, specifications, status, and the review guide are current.
