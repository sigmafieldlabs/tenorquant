# Performance baseline

Measurements are local evidence, not cross-platform guarantees or automatic production targets. Unless stated otherwise, results use release builds and 100 Criterion samples on the local macOS ARM development machine.

## Thirty-instrument calibration

**Benchmark:** `calibrate_30_instruments` in `crates/tenorquant-market/benches/calibration.rs`

**Measured:** 2026-11-17, sparse AD maps and SVD pseudo-inverse.

| Statistic | Time |
|---|---:|
| Minimum sample | 1.6479 ms |
| Median sample | 1.7949 ms |
| Maximum sample | 2.0269 ms |
| Reference target | 20.0000 ms |

The benchmark recovered a known curve from 30 non-origin instruments. Criterion reported six high outliers (5.00% high mild, 1.00% high severe).

## AD representation comparison

**Benchmark:** `ad_representation` in `crates/tenorquant-core/benches/ad_representation.rs`

**Measured:** 2026-12-06. The primary workload propagates 30 independent gradients through 1,920 arithmetic operations and a final transcendental evaluation across the three production first-order scalar engines (`Dual`, `DenseDual`, and `AdjointTape`), plus a 64-path checkpointed reverse-mode Monte Carlo workload (`ad_adjoint_checkpoint_mc_30x64`) verifying $O(1)$ per-path arena rewinding. Values and all 30 partial derivatives are verified to agree within `1e-11` before timing.

| Representation | Minimum | Median | Maximum |
|---|---:|---:|---:|
| Sparse named-variable `Dual` (`BTreeMap`) | 4.3490 ms | 4.5085 ms | 4.5483 ms |
| Contiguous forward `DenseDual` (`VariableSpace`) | 98.494 µs | 99.145 µs | 101.75 µs |
| Production reverse-mode `AdjointTape` (`Adjoint`) | 51.241 µs | 51.395 µs | 52.011 µs |
| Checkpointed 64-path MC `AdjointTape` (`30` vars) | 31.343 µs | 31.357 µs | 31.412 µs |

Production `AdjointTape` is **87.7× faster** by median than sparse `Dual` and **1.93× faster** than contiguous forward `DenseDual` on the 30-variable workload, with zero `unsafe` code and deterministic `VariableId` mapping.

For context, the repeated sparse run reported 42.5 MB maximum resident set size versus 50.5 MB for dense. Their peak-memory-footprint readings were approximately 30.1 MB and 30.5 MB respectively. These process-level readings include runtime and allocator behavior and are not allocation counts, so no memory-winner claim is made. The sparse run had 2 high-mild outliers; dense had 2 high-mild and 3 high-severe outliers.

## Three-stage chained calibration

**Benchmark:** `calibrate_chain_3x20_parameters` in `crates/tenorquant-market/benches/chained_calibration.rs`

**Measured:** 2026-11-19. Three dependent stages each calibrate 20 non-origin parameters, for 60 total parameters. Each stage's quotes include a dependency on the preceding curve. The benchmark asserts residual norm below `1e-8` in every stage before timing.

| Minimum | Median | Maximum |
|---:|---:|---:|
| 2.6060 ms | 2.6169 ms | 2.6285 ms |

A repeated no-compiler-overhead process measurement reported approximately 50.0 MB maximum resident set size and 28.2 MB peak memory footprint. Criterion reported two high-mild outliers. This establishes a larger-chain timing and process-memory baseline, not a latency or memory ceiling.

## Volatility calibration grids

**Benchmark:** `volatility_calibration` in `crates/tenorquant-market/benches/volatility_calibration.rs`

**Measured:** release build, 20 Criterion samples per grid on the local macOS ARM development machine. Each case fits the same synthetic parameters used by the volatility tests and asserts convergence on every iteration. These measurements cover the current SVD-based LM implementation, including bounded SABR correlation transforms and AD residual evaluation.

| Model | 16 strikes | 64 strikes | 256 strikes |
| --- | ---: | ---: | ---: |
| SABR | 1.1148 ms | 5.3251 ms | 21.265 ms |
| Natural SSVI | 287.59 µs | 1.1320 ms | 4.4789 ms |

The SABR grid scales approximately linearly with strike count in this small three-parameter experiment; this is not a full volatility-cube benchmark and does not establish a production latency ceiling. SSVI is faster here because it has two fitted parameters and a cheaper residual.

## QR versus SVD least-squares comparison

**Benchmark:** `d8_qr_vs_svd` in `crates/tenorquant-core/benches/d8_qr_vs_svd.rs`

**Measured:** 2026-12-06 on a $24 \times 12$ Chebyshev design matrix with condition number $10^5$, comparing one-sided Jacobi `least_squares_svd` against column-pivoted Householder `least_squares_qr` in both primal `f64` and differentiated 24-variable `Dual`. Accuracy and `Dual` sensitivity parity up to condition number $10^8$ (plus explicit rank-deficiency rejection) are verified in `crates/tenorquant-core/tests/d8_qr_vs_svd.rs`.

| Solver & scalar | Minimum | Median | Maximum |
| --- | ---: | ---: | ---: |
| `least_squares_svd` (`f64`) | 135.36 µs | 135.47 µs | 135.88 µs |
| `least_squares_qr` (`f64`, column-pivoted) | 14.332 µs | 14.358 µs | 14.364 µs |
| `least_squares_svd` (`Dual`, 24 vars) | 344.07 µs | 346.18 µs | 354.59 µs |
| `least_squares_qr` (`Dual`, 24 vars) | 1.8706 ms | 1.8854 ms | 1.8891 ms |

Column-pivoted Householder QR is **9.44× faster** on primal `f64` regression, whereas `least_squares_svd` is **5.45× faster** on differentiated `Dual` solves because forming the `f64` pseudo-inverse $A^+$ once reduces derivative propagation to $n \times m$ scalar-multiply-adds rather than $O(m n^2)$ sparse `BTreeMap` Householder reflections. Both solvers remain available in `tenorquant::core`; `least_squares_svd` is retained as the calibration sensitivity baseline.

## Multi-stage desk, book, Monte Carlo, and WWR CVA workloads

**Benchmark:** `desk_workloads` in `crates/tenorquant-api/benches/desk_workloads.rs`

**Measured:** 2026-12-06, release build on the local macOS ARM development machine.

| Workload | Minimum | Median | Maximum |
| --- | ---: | ---: | ---: |
| 4-stage G10 + XCS + ISDA CDS `SolverChain` (`calibrate_g10_market`) | 56.499 ms | 56.590 ms | 56.953 ms |
| 200-trade multi-currency `Book` valuation (`OIS`, `FXFwd`, `StandardCds`) | 22.716 ms | 22.737 ms | 22.818 ms |
| 200-trade full-chain analytical quote delta (`Book::risk`) | 39.617 ms | 39.639 ms | 39.725 ms |
| Sobol QMC Phoenix `AutocallableNote` (`1,024` paths × `16` steps) | 1.9381 ms | 1.9399 ms | 1.9403 ms |
| Hull–White (2012) WWR CVA (`256` paths × `5` grid horizons) | 797.72 µs | 798.85 µs | 799.13 µs |

Full-chain analytical quote delta across all 200 trades adds 1.74× over pure valuation (versus $17\times$ for 17-quote bump-and-revalue). No unmeasured 10,000-swap latency claim is made; future hardware-specific SLAs should be established from explicit caller book compositions.
