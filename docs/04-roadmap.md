# Roadmap

TenorQuant is built in dependency order. Each phase ends with numerical and engineering gates. WebAssembly compilation and binding tests begin with the first end-to-end calculation rather than waiting for a later front-end phase.

| Phase | Theme | Main scope | Exit gate |
|---|---|---|---|
| P0 | Foundations | Common types, time, AD, numerical methods, reference data, snapshots, initial rates conventions | AD properties pass; schedules match independent references; snapshots validate and round-trip; all crates compile to WASM |
| P1 | Linear rates | Market container, curves, calibration, products, SOFR and other single-currency instruments, delta and gamma | Synthetic curves recover to `1e-10`; AD risk matches re-solving; an end-to-end result agrees in Rust and WASM |
| P2 | Multi-currency and portfolios | FX, cross-currency chains, bonds, inflation, lifecycle, P&L explain, APAC conventions | Cross-currency chains and official examples pass; P&L explain meets its unexplained-P&L budget |
| P3 | Volatility and credit | Surfaces and cubes, SABR and SSVI, CDS, market risk, strategies, equity-index options | Independent volatility, CDS, VaR, and listed-surface references pass |
| P4 | Models and structured products | Payoff language, shared engines, deterministic Monte Carlo, reverse-mode AD | Products agree across suitable engines and adjoint risk is validated |
| P5 | Desk hardening | Structured credit, XVA, margin, hedging, replication, EM conventions | Independent XVA and regulatory examples pass; rates, FX, and credit meet desk-readiness criteria |
| P6 | Equity, commodity, systematic strategies | Full single-stock and commodity coverage and strategy indices | Cross-engine equity cases, commodity references, and reproducible index levels pass |
| P7 | Hybrids | Joint models, quanto products, structured hybrids, correlation and wrong-way risk | Components reprice their vanillas and hybrid risk is independently validated |

Python binding work follows the first coherent P1 API. The WebAssembly package grows with each vertical slice. Workstation applications consume the published Rust, Python, or JavaScript packages from separate repositories.

## P1 implementation slices

| Change | Scope | Gate |
|---|---|---|
| MK01-01 | Typed IDs, market storage, requirements, copy-on-write builder | External kind and missing-requirement tests; unchanged `Arc` identity |
| MK01-02 | Curve specifications, node/line curves, interpolation configuration | All-scalar node and schema tests |
| MK01-03 | Wrappers and discount routing | Product/shift/roll identities and finite differences |
| MK02-01 | Calibration traits, programs/specifications, registry, checked matrix and SVD | External builder tests, dimensions, rank and condition checks |
| MK02-02 | Global solve, diagnostics, warm starts | Synthetic `1e-10` recovery and deterministic iteration |
| MK02-03 | Bootstrap, quote sensitivity, Dual2 Hessians | Finite-difference and bump-quote/re-solve agreement |
| RT02/RT03 | SOFR curve and OIS vertical slice | End-to-end Rust/WASM agreement and published coupon examples |
| AN01 | Quote delta, gamma, and re-solve checks | `0.1%` risk agreement and symmetric Hessians |

## P2 implementation slices

| Change | Scope | Gate |
|---|---|---|
| DA01/DA02 | APAC reference data, FX metadata, snapshot diffs | Deterministic QuantLib 1.44 data; changed/added/removed quote tests |
| MK03/FX02 | Spot, dated points, FX forwards/swaps, NDF | Covered-interest and fixing/AD checks |
| MK02 chain | Parent reconstruction, solver chains, upstream risk | Truth recovery to `1e-10`; `0.1%` full-chain risk agreement |
| FX02 cross | Float/float XCS, MTM resets, NDS | Par/principal/reset and settlement identities |
| RT04 | Fixed-rate bonds and bond futures | Price/yield, accrued, basis, and implied-repo checks |
| RT05 | CPI curves, inflation swaps, indexed bonds | Interpolation/seasonality, par, AD, and indexation checks |
| AN02 | Portfolio, EOD, theta, P&L explain | Ordered conversion, lifecycle, accounting identity, first- and second-order budgets |

P2 implementation and the supplied review hardening are complete for owner review. Index-native turns and single-program second-order P&L are implemented. Provisional conventions and larger performance work remain explicit in the roadmap and method limitations.

## P3 implementation slices

| Change | Scope | Gate |
|---|---|---|
| P3-00 Numerical readiness — complete | SVD least-squares fitting, sparse versus dense/VJP AD benchmark, larger chained calibration profile | Ill-conditioned reference agreement; documented memory/time baseline before model expansion |
| P3-01 Convention readiness — complete | Calendar coverage diagnostics, schedule-collapse policy ADR, clearing profiles, NDF calendar/fixing examples, independent XCS example | No silent out-of-coverage holidays or cross-leg schedule mismatch; official references pass |
| MK04 — complete for review | Volatility surfaces/cubes, Black/SABR/SSVI, calibration and AD diagnostics | Node/AD/schema tests and independent model references |
| RT06/FX03 shared methods — complete for review | SABR and SSVI calibration, forward Black pricing and vega; asset-specific options remain follow-up | Published/independent model examples and bump-and-revalue risk agreement |
| CR01/CR02/CR03 initial slice — complete for review | Credit-key conventions, survival curves, midpoint CDS, ISDA-compatible standard CDS, clean/dirty conversion and intrinsic indices | Independent hazard/survival and CDS examples; calibration recovery |
| AN03 initial slice — complete for review | Historical/parametric market risk and deterministic scenarios | Independently checked VaR/scenario examples and deterministic execution |
| EQ01/EQ04 initial slice — complete for review | HSI/SPX listed equity-index option surface references | Contract mapping and independent listed-surface agreement |
| P2 follow-up | Chained second-order Hessian composition and official RFR/MTM/CPI examples | Mixed cross-stage gamma and full-chain re-solve agreement |

P3-00 numerical readiness, P3-01 convention readiness, and all P3 model slices (`RT04`, `RT06`, `RT09`, `FX01–03/AP03`, `CR01–03/AP04`, `MK01`, `AN03/05/06/07`, `EQ01–04/AP05`) are complete.

## P4 implementation slices

| Change | Scope | Gate |
|---|---|---|
| D1/CO03 — complete | Arena-backed `AdjointTape`, `Adjoint`, `DenseDual`, checkpointed MC AD, Thomas/banded solvers, `Pcg64`, 64-D `SobolGenerator`, Gauss–Legendre/Hermite quadrature, SVD `BasisRegression` | `87.7x` `AdjointTape` speedup vs sparse `Dual`; exact gradient parity across all 5 scalars |
| MK04/PR01–03 — complete | Finite-volume `ArbitrageFreeSabr`, `SmileDynamics`, `Note`/`PricingSetup`/`ProductState`/`CashflowTable`, causal `Payoff` DSL & smoothing, `CosEngine`/`CarrMadanEngine`/`TrinomialTreeEngine`/`Pde1DEngine`/`Pde2DEngine`/`MonteCarloEngine` | Non-negative SABR density; DSL parser bijection & fuzz target; cross-engine agreement |
| AN01/AN02 — complete | `adjoint_solve_delta`, `adjoint_chain_delta`, `compute_mc_adjoint_greeks`, `ModelRiskReport`, `apply_structured_eod`, telescoping `explain_structured_eod` | MC adjoint Greeks match CRN bump-and-revalue; zero-residual telescoping EOD explain |
| RT05/RT07/RT08 — complete | `HullWhite1F`, `G2PlusPlus`, `CheyetteModel`, `ForwardMarketModel`, `JarrowYildirimModel`, inflation caps/floors, `BermudanSwaption`, `CallableSwap`, `CallableBond`, `CmsSpreadOption`, range accruals, snowballs, TARNs | QuantLib 1.44 Jamshidian/G2++/Bermudan/inflation agreement across Tree, PDE1D, PDE2D, and LSMC |
| FX04/FX05/AP02–03 — complete | `GarmanKohlhagenModel`, `DupireLocalVol`, `HestonModel`, `LocalStochasticVol`, `FxBarrierOption`, `FxTouchOption`, `DualCurrencyInvestment`, accumulators, TARFs, pivots, KIKO, `ModelTemplate`, `StructuredTemplate`, `Trade::structured` | QuantLib 1.44 Heston/barrier/touch agreement; thin JSON/DSL WASM & Python bindings |

## P5 implementation slices

| Change | Scope | Gate |
|---|---|---|
| MK03/DA01/PR03/AN04 — complete | `CsaSpec` (`schema/csa.schema.json`), `CheapestToDeliverCsaCurve`, `EmFxRouteStore`, `StateCurve` exposure cubes with seasoned resets & MPOR VM lag, CVA/DVA/FVA/MVA, `adjoint_cva_survival_node_sensitivities`, `evaluate_pre_trade_xva`, `compute_saccr_ead`, `CrifDocument` (`schema/crif.schema.json`) & `compute_simm` | QuantLib 1.44 Jamshidian swap CVA agreement; exact BCBS 279 SA-CCR & ISDA SIMM references |
| CR04/CR05/CR06/CR07/AP04 — complete | `SingleNameCdsOption`, `CdsIndexOption` (`FEP`), `OneFactorGaussianCopula` (ASB recursion), `calibrate_base_correlation` + monotonicity diagnostics, `CreditLinkedNote`, `NthToDefaultBasket` (semi-analytic & MC), `CdsIndexTranche`, credit curve/basis/hedge-set strategies, `StructuredTemplateSpec` credit variants | QuantLib 1.44 `BlackCdsOptionEngine`, ASB 25-name tranche conservation, and Hull–White $k$-th-to-default agreement |
| FX06/RT09/AN03/AN06/AN07/AN02 — complete | `FX06` carry/EM-venue/vol-RV/hedge-sets, verified `HKD`/`CNY`/`KRW` OIS conventions, `CachedSwapBookRepricer`, `quote_ois_electronic`, FRTB SBM & Ledoit–Wolf/PSD correlation, strategy engine + Deflated Sharpe Ratio, Carr–Madan/SVD static replication, two-model `simulate_dynamic_hedge`, `TradeEnvelope` (`schema/trade-envelope.schema.json`) + CDM/FpML import | Self-financing strategy identity, knot-exact static replication, LSV vs Heston dynamic hedge dispersion, and fuzz-checked zero-I/O interop |

## P6 implementation slices

| Change | Scope | Gate |
|---|---|---|
| CO02/DA01–02/PR01–03 — complete | `US.NERC` & `UK.LME` statutory calendars, `ContractMonth`/`UnitOfMeasure`/`Quantity`/`LmePromptRule`, `AssetHistoryDataset`, `CorporateAction`, `AveragingSchedule`, AD-preserving discrete-dividend American PDE/tree, `ForwardCurveModel<T>` | QuantLib 1.44 calendar/American discrete-dividend parity (`< 1e-2` price, `< 1e-10` tree vs FD delta) |
| EQ01–07/AP05 — complete | Single stocks & indices, borrow curves, equity/TRS & dividend swaps, ATM-split SSVI variance swaps, `EquityBlackScholesModel`/`EquityDupireLocalVol`/`EquityHestonModel`/`EquityLocalStochasticVol`/`MertonJumpDiffusionModel`, autocallables/cliquets/worst-ofs, dispersion | `scripts/reference/equity_full_p6.py --check` (`< 1e-11` variance swap, QuantLib Heston/Merton parity) |
| CM01–07/AP06/AN06 — complete | `CommodityDocument`, seasonal & basis forward curves, NYMEX CMA `AveragePriceSwap`, Turnbull–Wakeman/Kemna–Vorst `AveragePriceOption`, Kirk `CommoditySpreadOption`, `SchwartzSmithModel`/`GabillonModel`/`MultiFactorForwardCurveModel`, collars/hedges, causal `HKEX.HSI.VT15` vol-target index & `StrategyLinkedNote` | `scripts/reference/commodity_p6.py --check` & `scripts/reference/systematic_p6.py --check` |

## P7 implementation slices and cross-cutting completion

| Change | Scope | Gate |
|---|---|---|
| HY01–03/AN01/AN04/AP07 — complete | `ThreeFactorCorrelation`, `TwoCurrencyRatesFxModel`, `AssetStochasticRatesModel`, `CreditEquityJumpToDefaultModel`, `QuantoOption`, `CompositeOption`, `QuantoCmsCoupon`, `QuantoCds`, `CallablePrdc` (analytical + two-pass `LSMC`), `ConvertibleBond`, `ContingentCds`, `CrossAssetWorstOfNote`, `compute_hull_white_wwr_cva` | `scripts/reference/hybrids_p7.py --check`: QuantLib 1.44 quanto (`< 1e-12`), convertible (`< 0.01`), PRDC, and WWR CVA (`< 1e-10`) |
| Cross-cutting gates (`ADR-0021`, `D8`, `D11`) — complete | `"type"`-tagged `snake_case` schemas (`25` schemas), single-source `tenorquant-codegen` (`_types.py` & `types.d.ts`), Python `PyO3` (`py.detach`, PEP 3118 / NumPy buffers, `_repr_html_`, `ValidationError.issues`) & WASM (`Float64Array`, `worker.js` / `client.js`), `least_squares_qr` vs `least_squares_svd`, large-book & chain benchmarks | Full native + WASM + Python + Node Worker + TypeScript + schema + doc verification gate |
