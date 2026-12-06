# API and bindings

Rust is the single source of truth for TenorQuant's calculations, reports, validation, and schemas. Python (`PyO3`) and JavaScript/TypeScript (`wasm-bindgen` + Web Worker) bindings are thin conversion layers over the same Rust facade with zero duplicated financial logic.

## Rust

The `tenorquant` facade organises its public API in two tiers (`ADR-0021`):

### Tier 1 — Practitioner front door (`tenorquant` root & `tenorquant::prelude`)

| Entry point | Purpose |
| --- | --- |
| `Quotes`, `QuotesBuilder` | Compact shorthand market quotes (`"USD.SOFR.OIS:5Y"`, `"FX.SPOT:EURUSD"`, `"FXOPT:EURUSD:3M:25RR"`, `"GBPUSD.XCS:2Y"`, `"CDS.ACME.SNRFOR.USD.XR14:5Y"`, `"SWAPTION:USD.SOFR.OIS:1Yx5Y"`, `"EQ.SPOT:SPX"`, `"EQ.SPOT:AAPL"`, `"EQ.FWD:AAPL:1Y"`), CSV shorthand ingestion, fixings, overrides, and lossless `MarketSnapshot` round trips |
| `Market`, `MarketCalibrator`, `MarketSpec` | Convention-driven multi-stage calibration (`rate_curve`, `fx_spot`, `xcs_curve`, `cds_curve`, `cds_upfront_curve`, `swaption_atm_cube`, `caplet_surface`, `fx_vol_surface`, `equity_spot`, `equity_dividend_curve`, `equity_ssvi_surface`, plus JSON-driven `MarketSpec`), topological `SolverChain` staging, `ReferenceData::standard()` with opt-in `Provisional` gating, and lazy `OnceLock` `Dual2` Hessian lifting |
| `Trade` | Convention-aware derivative builders (`ois`, `deposit`, `fra`, `fixed_bond`, `bill`, `frn`, `swaption`, `cap`, `floor`, `cms_swap`, `fx_forward`, `fx_swap`, `fx_option`, `fx_digital`, `cross_currency_swap`, `standard_cds`, `risky_bond`, `index_forward`, `index_future`, `index_option`, `structured`, `from_instrument`, `from_json` / `to_json`) with par/fair solving, `.valuation(&market)`, and `.risk(&market, options)` |
| `Book`, `BookBuilder` | Ordered multi-currency trading book (`Book::new`, `from_trades`, `from_json` / `to_json`) supporting `.valuation(&market, ccy)` (with desk/strategy/currency subtotals), `.theta(...)`, `.risk(...)` (full-chain quote delta and lazy cross-stage gamma), `.scenarios(...)`, `.historical_var(...)`, `.parametric_var(...)`, and `.explain(&prev, &curr, ccy, second_order)` |
| `Report`, `set_show_handler` | Deterministic 80-column plain-text desk blotters (`Display` / `to_text`) and self-contained light/dark HTML5 + inline SVG reports (`to_html` / `show` / `show_with`, plus `Show::write_html` under the native `io` feature) |
| `ValidationReport`, `Error` | Multi-issue field- and row-indexed input validation reports (`quotes[2].value`, `rows[1].instrument`) |
| `datasets` | Zero-I/O synthetic snapshots and sample multi-currency books (`usd_rates_quotes`, `g10_cross_currency_quotes`, `g10_cross_currency_next_quotes`, `calibrate_g10_market`, `sample_book`, `equity_and_single_stock_quotes`, `hybrid_cross_asset_quotes`) |

### Tier 2 — Engine building-block submodules

| Submodule | Main entry points |
| --- | --- |
| `tenorquant::core` | `Date`, `Currency`, `ContractMonth`, `UnitOfMeasure`, `Quantity`, `LmePromptRule`, `DayCount`, `Calendar`, `ScheduleSpec`, `Interpolation`, `Real`, `Dual`, `Dual2`, `DenseDual`, `Adjoint`, `AdjointTape`, `least_squares_svd`, `least_squares_qr`, `Pcg64`, `SobolGenerator`, `BasisRegression` |
| `tenorquant::data` | `ReferenceData`, `MarketSnapshot`, `AssetHistoryDataset`, `ListedOptionChain`, `MarketHistory`, `ScenarioDataset`, `QuoteKey`, `FixingStore`, `SnapshotDiff`, `ConventionVerification` |
| `tenorquant::market` | `Market<T>`, `Curve`, `SlidCurve`, `CsaSpec`, `CheapestToDeliverCsaCurve`, `EmFxRouteStore`, `CorrelationMatrix`, `SolverProgram`, `SolverStage`, `CalibrationRegistry`, `solve`, `solve_chain`, `VolatilityModel`, `SabrParameters`, `ArbitrageFreeSabr` |
| `tenorquant::pricing` | `Priceable`, `SaCcrDecomposable`, `Instrument`, `Note`, `GenericLeg`, `CashflowTable`, `ProductState`, `PricingSetup`, `CorporateAction`, `AveragingSchedule`, `Payoff`, `Model<T>`, `ForwardCurveModel<T>`, `CosEngine`, `CarrMadanEngine`, `TrinomialTreeEngine`, `Pde1DEngine`, `Pde2DEngine`, `MonteCarloEngine`, `price_discrete_dividend_pde1d`, `price_discrete_dividend_tree` |
| `tenorquant::analytics` | `Portfolio`, `delta`, `chain_delta`, `gamma`, `chain_gamma`, `adjoint_solve_delta`, `adjoint_chain_delta`, `compute_mc_adjoint_greeks`, `compute_xva_generic`, `compute_hull_white_wwr_cva`, `compute_saccr_ead`, `CrifDocument`, `compute_simm`, `compute_frtb_sbm`, `StrategyIndexSpec`, `compute_volatility_target_index`, `StrategyLinkedNote`, `run_strategy_multi_path`, `replicate_static_carr_madan`, `simulate_dynamic_hedge`, `explain_chain_second_order` |
| `tenorquant::rates` | `Ois`, `Deposit`, `Fra`, `FixedRateBond`, `ZeroCouponBill`, `FloatingRateNote`, `BondAssetSwap`, `RepoContract`, `SwaptionCube`, `Swaption`, `CapletSurface`, `CapFloor`, `CmsSwap`, `HullWhite1F`, `G2PlusPlus`, `CheyetteModel`, `ForwardMarketModel`, `JarrowYildirimModel`, `BermudanSwaption`, `CallableSwap`, `CallableBond`, `RangeAccrualTemplate`, `SnowballTemplate`, `TargetRedemptionNoteTemplate`, `CpiCurve` |
| `tenorquant::fx` | `FxForward`, `FxSwap`, `FxDeposit`, `NonDeliverableForward`, `CrossCurrencySwap`, `NonDeliverableSwap`, `FxVanillaOption`, `FxDigitalOption`, `FxVolatilitySurface`, `GarmanKohlhagenModel`, `DupireLocalVol`, `HestonModel`, `LocalStochasticVol`, `FxBarrierOption`, `FxTouchOption`, `DualCurrencyInvestment`, `FxAccumulatorTemplate`, `FxTarfTemplate`, `FxPivotTemplate`, `FxKikoTemplate` |
| `tenorquant::credit` | `CdsLegalConvention`, `SurvivalCurve`, `StandardCds`, `CreditDefaultSwap`, `SingleNameCdsOption`, `CdsIndexOption`, `OneFactorGaussianCopula`, `calibrate_base_correlation`, `CreditLinkedNote`, `NthToDefaultBasket`, `CdsIndexTranche`, `RiskyBond`, `DatedCdsIndex`, `CreditEventBook` |
| `tenorquant::equity` | `SingleStockSpec`, `EquityIndex`, `DividendSchedule`, `BorrowCurve`, `SingleStockForward`, `IndexForward`, `IndexFuture`, `EquitySwap`, `DividendSwap`, `AmericanEquityOption`, `VarianceSwap`, `EquitySsviSurface`, `EquityBlackScholesModel`, `EquityDupireLocalVol`, `EquityHestonModel`, `EquityLocalStochasticVol`, `MertonJumpDiffusionModel`, `AutocallableNote`, `CliquetOption`, `WorstOfEquityNote`, `evaluate_dispersion_trade` |
| `tenorquant::commodity` | `CommodityDocument`, `CommodityForwardCurve`, `MonthlySeasonalityProfile`, `CommodityBasisCurve`, `CommodityFuture`, `AveragePriceSwap`, `CrackSpread`, `ContractMonthVolSurface`, `CommodityFutureOption`, `AveragePriceOption`, `CommoditySpreadOption`, `SchwartzSmithModel`, `GabillonModel`, `MultiFactorForwardCurveModel`, `CommodityLinkedNote`, `ZeroCostCollar`, `ThreeWayProducerHedge`, `SwingContractScopeSpec` |
| `tenorquant::hybrids` | `ThreeFactorCorrelation`, `TwoCurrencyRatesFxModel`, `AssetStochasticRatesModel`, `CreditEquityJumpToDefaultModel`, `QuantoForward`, `QuantoOption`, `CompositeOption`, `QuantoCmsCoupon`, `QuantoCds`, `LongDatedStochasticRatesFxOption`, `CallablePrdc`, `ContingentCds`, `ConvertibleBond`, `CrossAssetWorstOfNote`, `compute_three_factor_correlation_risk` |
| `tenorquant::api` | `Registration`, `FxRegistration`, `CreditRegistration`, `EquityRegistration`, `CommodityRegistration`, `HybridRegistration`, `ModelTemplate`, `StructuredTemplate`, `TradeEnvelope`, `BookEnvelope`, `import_cdm_trade_json`, `import_fpml_trade_xml`, `standard_observable_registry` |

Generate exact item-level documentation locally:

```bash
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --exclude tenorquant-py --no-deps --all-features
```

## Python (`bindings/python`)

`import tenorquant as tq` wraps the `PyO3` native extension (which releases the GIL via `py.detach` across calibration, portfolio valuation, AD sensitivity sweeps, P&L explain, SIMM, and WWR CVA) with a typed Python front door:

- **Front-door classes:** `tq.Quotes`, `tq.Market`, `tq.Trade`, `tq.Book`, `tq.Report` (`str(report)`, `report.to_html()`, Jupyter `report._repr_html_()`, `report.show()`), `tq.set_show_handler(fn)`, and `tq.ValidationError` (subclass of `ValueError` carrying `.issues: list[dict[str, str]]`).
- **Numeric buffers:** `Market.discount_factors(...)`, `Trade.risk(...)`, and `Book.risk(...)` return `numpy.ndarray` (`float64`) when `numpy` is installed or PEP 3118 `array('d')` buffers when running in zero-dependency / Pyodide environments.
- **Bundled datasets & generated types:** `tq.datasets` and `tq.types` (`bindings/python/tenorquant/_types.py`, generated by `tenorquant-codegen`).
- **JSON/DSL helpers:** `validate_payoff_dsl`, `expand_structured_payoff_json`, `price_structured_template_json`, `compute_simm_public_json`, `compute_hull_white_wwr_cva_json`, and `validate_trade_import_json`.

## JavaScript, TypeScript, and Web Worker (`bindings/wasm`)

The `tenorquant` npm package compiles to `wasm32-unknown-unknown` and ships:

- **Main & Node entrypoints (`index.js` / `node.js` / `index.d.ts`):** ready synchronously on import in Node.js and via `await init()` in browsers, exposing `Quotes`, `Market`, `Trade`, `Book`, `Report`, `datasets`, `setShowHandler`, `Float64Array` risk/discount transfers, `[Symbol.dispose]`, and multi-issue `ValidationError` (`err.issues`).
- **Generated schema types (`types.d.ts`):** TypeScript interfaces and `"type"`-discriminated unions generated by `tenorquant-codegen`.
- **Off-main-thread Web Worker (`client.js` / `worker.js`):** `TenorQuantWorkerClient` executes calibration, `Book` valuation/risk (`Float64Array` zero-copy buffer transfer), structured pricing, SIMM, WWR CVA, and EOD P&L explain inside a browser Web Worker or Node `worker_threads` worker while preserving `ValidationError.issues`.

```bash
bash bindings/wasm/build.sh
node --test bindings/wasm/test/*.test.mjs
npx --yes -p typescript@5.9.3 tsc -p bindings/wasm/test
```
