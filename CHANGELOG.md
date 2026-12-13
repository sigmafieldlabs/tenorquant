# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project
adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.2.0] - 2026-12-12

### Added

- **Deal-Level Curve Routing, Treasury Funding Policy & Direct Pillar Curves (`tenorquant-api`, `tenorquant-market`, `tenorquant-rates`, `tenorquant-credit`):**
  - Added `ValuationPolicySpec` (`mono_curve`, `bi_curve`, `multi_curve_csa`, `custom_curves`, plus `FundingPolicyMode` for own-treasury uncollateralized funding and explicit FVA) and `ConventionOverridesSpec` across `Trade` and `TradeEnvelope`.
  - Added `MarketStageSpec::DirectRateCurve` (`ZERO:<ID>:<TENOR>`, `DF:<ID>:<TENOR>`) and `MarketStageSpec::DirectCreditCurve` (`HAZARD:<ID>:<TENOR>`, `SURV:<ID>:<TENOR>`) with configurable compounding and interpolation (`LogLinearDf`, `LinearZero`, `PiecewiseFlatForward`, `MonotoneConvex`).
- **Full Three-Language Practitioner Front-Door Parity (`tenorquant`, `bindings/python`, `bindings/wasm`):**
  - Exposed full `Market` curve/forward/surface/credit/CPI inspection, expanded `Trade` product constructors and `with_policy` / `required_dependencies` helpers, `Book` `theta` / `scenarios` / `parametric_var`, and `Report`-backed domain analytics workflows (`inspect_schedule_report`, `analyze_sabr_smile_report`, `analyze_credit_event_report`, `analyze_base_correlation_report`, `compare_pricing_engines_report`, `analyze_book_var_report`, `analyze_xva_report`, `analyze_regulatory_capital_report`, and `analyze_qis_and_hedging_report`) across Rust, Python, and JavaScript/TypeScript.
- **Library Guides & Generated API References (`docs/guides`, `docs/examples`, `docs/reference`):**
  - Added a 12-module, 56-chapter Derivatives Theory & Trading-Desk Practice Workbook with CI-verified, character-for-character matching examples in Python, JavaScript, and Rust, plus AST/declaration-generated Python and TypeScript API references.

### Changed

- **Clean Library Boundary (`tenorquant-api`):** Removed private UI workstation orchestration modules from `tenorquant-api` so the open-source engine remains strictly UI-agnostic while exposing clean `Market`, `Trade`, and `Book` introspection primitives.

## [0.1.1] - 2026-12-08

### Added

- **Workstation Multi-Asset Serialization & Analytical Endpoints (`tenorquant-api`, `bindings/wasm`, `bindings/python`):**
  - Expanded `TradeEnvelope` and `BookEnvelope` to support lossless round-trip serialization across all 56 individual vanilla, listed, exotic, and Payoff DSL derivatives products spanning Rates & Inflation, FX & Cross-Currency, Credit, Equities & Systematic, Commodities, and Hybrids.
  - Added eight structured JSON workstation RPCs across Rust, WebAssembly (`TenorQuantWorkerClient` / `worker.js`), and Python: `reference_catalogue_json`, `inspect_market_json`, `price_trade_detailed_json`, `evaluate_pre_trade_json`, `explain_book_json`, `analyze_book_risk_json`, `analyze_book_xva_and_capital_json`, and `validate_trade_import_json`.
  - Added the `python -m tenorquant.bridge` (`127.0.0.1:7840`) local loopback Open Feed Protocol gateway (`GET /v1/health`, `/v1/quotes`, `/v1/fixings`, `/v1/books`) with CORS and Chrome Private Network Access headers.

### Fixed

- **Single-stock forward-curve dividend calibration (`tenorquant-equity`):** `IndexForward::validate` now resolves single-stock underlyings (`AAPL`, `MSFT`, `NVDA`, `0700.HK`) alongside equity indices via `equity_underlying_currency_and_calendar`.
- **Bundled Brent commodity calendar (`tenorquant-data`, `tenorquant-api`):** Aligned `BRENT` and `ICE.BRN.FUT` `pricing_calendar` in `commodity.json` to bundled `GB.LONDON`.
- **Seasoned asset-swap close-to-close roll (`tenorquant-rates`):** Clamped `BondAssetSwap::value` settlement to `max(bond.settlement, context.valuation)` so close-to-close EOD P&L explain (`T-1 → T`) evaluates cleanly on seasoned positions.
- **SA-CCR reporting-currency & unit-quantity scaling (`tenorquant-api`):** Normalized `SaCcrTradeAttributes` notional into the requested reporting currency and prevented double-`quantity` scaling on unit-quoted contracts (`ConvertibleBond`, futures).

## [0.1.0] - 2026-12-07

### Added

- Initial full-scope `0.1.0` derivatives pricing, calibration, risk, XVA, margin, and analytics
  engine across all 65 planned modules (`P0`–`P7`):
  - **Two-tier practitioner & engine API (`tenorquant`):** `Quotes`, `Market`, `Trade`, `Book`,
    `Report`, `ValidationReport`, `ReferenceData::standard()` with explicit `Provisional`
    convention gating, bundled `datasets`, and Tier 2 submodules (`core`, `data`, `market`,
    `pricing`, `analytics`, `rates`, `fx`, `credit`, `equity`, `commodity`, `hybrids`, `api`).
  - **Automatic differentiation & numerics (`tenorquant-core`, `tenorquant-pricing`):** scalar-generic
    `f64`, `Dual`, `DenseDual`, `Dual2`, and arena-backed reverse-mode `Adjoint` (`AdjointTape`)
    with $O(1)$ checkpointed Monte Carlo path memory; 25 calendars (9 statutory rule-backed through
    2060); four-zone Hagan–West monotone-convex splines; column-pivoted QR and SVD least squares;
    causal `Payoff` AST/DSL with Savine–Andreasen indicator smoothing; and shared `CosEngine`,
    `CarrMadanEngine`, `TrinomialTreeEngine`, 1D/2D ADI PDE, and two-pass `LSMC`
    `MonteCarloEngine` (`Pcg64` and 64-D scrambled Sobol + Brownian bridge).
  - **Rates & inflation (`tenorquant-rates`):** G10 and verified APAC RFR/OIS (`SOFR`, `ESTR`,
    `SONIA`, `TONA`, `SARON`, `CORRA`, `AONIA`, `SORA`, `HONIA`, `FR007`, `KOFR`), IBOR swaps,
    deposits, FRAs, STIR and bond futures (`CTD`), fixed/floating/zero-coupon bonds, par asset
    swaps, repos, turns, meeting curves, Bachelier and Hagan finite-volume `ArbitrageFreeSabr`
    cubes, caplet stripping, in-advance and RFR in-arrears caps/floors, static-replication CMS,
    `HullWhite1F`, `G2PlusPlus`, `CheyetteModel`, `ForwardMarketModel`, `JarrowYildirimModel`,
    Bermudans, callable bonds, range accruals, snowballs, TARNs, and ZC/YoY CPI swaps, indexed
    bonds, and inflation caps/floors.
  - **FX & cross-currency (`tenorquant-fx`):** deliverable and NDF forwards/swaps, FX deposits,
    principal-reset and MTM cross-currency swaps, onshore/offshore/NDF EM routing,
    cheapest-to-deliver multi-currency `CSA` discounting, pair-specific delta/ATM/cut conventions,
    `ATM`/`25RR`/`25BF` smile surfaces, `GarmanKohlhagenModel`, `DupireLocalVol`, Little-Heston-Trap
    `HestonModel`, `LocalStochasticVol`, vanillas, digitals, Reiner–Rubinstein + BGK barriers,
    touches, DCIs, accumulators, TARFs, pivots, and KIKO structures.
  - **Credit (`tenorquant-credit`):** regional ISDA 2014 CDS conventions, par-spread and upfront
    survival curves, midpoint and standard IMM CDS, risky bonds, bond–CDS basis, idempotent
    credit-event and auction settlement, dated indices and rolls, single-name and index CDS options
    with front-end protection, Andersen–Sidenius–Basu one-factor Gaussian copula, base-correlation
    calibration, credit-linked notes, $k$-th-to-default baskets, and CDS index tranches.
  - **Equity, commodities & hybrids (`tenorquant-equity`, `tenorquant-commodity`,
    `tenorquant-hybrids`):** listed index (`SPX`, `HSI`, `NKY`, `SX5E`) and single-stock (`AAPL`,
    `0700.HK`) forwards/futures, TRS, dividend swaps, discrete-dividend American PDE/tree options,
    SSVI surfaces, variance/dispersion swaps, equity Heston/Dupire/LSV/Merton models,
    autocallables, ELNs, cliquets, worst-ofs; commodity seasonal/basis forward curves, `LME`
    prompts, WTI CMA swaps, crack/spark/calendar spreads, swing contracts, Turnbull–Wakeman APOs,
    Kirk/Margrabe spread options, Schwartz 1F, Gibson–Schwartz 2F, Clewlow–Strickland; causal
    volatility-target strategy indices (`HKEX.HSI.VT15`); and joint `TwoCurrencyRatesFxModel`,
    `AssetStochasticRatesModel`, `CreditEquityJumpToDefaultModel`, quanto/composite derivatives,
    callable/TARN PRDCs, defaultable convertible bonds, contingent CDS, and cross-asset worst-ofs.
  - **Portfolio risk, XVA, margin & interop (`tenorquant-analytics`, `tenorquant-api`):** chained
    `Dual` quote delta and `Dual2` cross-gamma, first/second-order EOD P&L explain, 252-day
    full-revaluation historical VaR/ES, sample/EWMA/Ledoit–Wolf covariance, cyclic-Jacobi PCA,
    Euler component VaR, Kupiec/Christoffersen backtesting, BCBS d457 `FRTB SBM`, $T^*$-forward
    `ExposureCube` with MPOR margin lag, unilateral/bilateral `CVA`/`DVA`/`FVA`/`MVA`, Hull–White
    (2012) WWR CVA, BCBS 279 `SA-CCR`, `CRIF`-based `ISDA SIMM`, static/dynamic hedge replication,
    Deflated Sharpe Ratio backtesting, electronic swap quoting, and `TradeEnvelope` / `CDM` /
    `FpML 5.x` trade validation.
  - **Language bindings, Web Worker & reports (`bindings/python`, `bindings/wasm`,
    `tools/codegen`):** typed `PyO3` package (GIL release, PEP 3118 / optional `numpy`/`pandas`,
    Pyodide wheel support, generated `tenorquant.types`), `wasm-bindgen` package (`tenorquant`,
    synchronous Node auto-init, `Float64Array` transfers, `TenorQuantWorkerClient` over
    `tenorquant/worker.js`, generated `tenorquant/types`), 25 versioned JSON Schemas, and
    deterministic 80-column plain-text plus self-contained light/dark HTML5 + inline SVG reports.

[Unreleased]: https://github.com/sigmafieldlabs/tenorquant/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/sigmafieldlabs/tenorquant/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/sigmafieldlabs/tenorquant/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/sigmafieldlabs/tenorquant/releases/tag/v0.1.0
