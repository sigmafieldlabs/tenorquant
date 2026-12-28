<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/sigmafieldlabs/tenorquant/main/docs/assets/tenorquant-logo-dark.png">
  <img src="https://raw.githubusercontent.com/sigmafieldlabs/tenorquant/main/docs/assets/tenorquant-logo.png" alt="TenorQuant" width="420">
</picture>

[![CI](https://github.com/sigmafieldlabs/tenorquant/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/sigmafieldlabs/tenorquant/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/tenorquant)](https://crates.io/crates/tenorquant)
[![docs.rs](https://img.shields.io/docsrs/tenorquant)](https://docs.rs/tenorquant)
[![PyPI](https://img.shields.io/pypi/v/tenorquant)](https://pypi.org/project/tenorquant/)
[![npm](https://img.shields.io/npm/v/tenorquant)](https://www.npmjs.com/package/tenorquant)
[![Licence](https://img.shields.io/badge/licence-MIT%20OR%20Apache--2.0-blue)](#contributing-and-licence)
[![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange)](https://www.rust-lang.org)
[![Homepage](https://img.shields.io/badge/homepage-sigmafield.app-0b7a75)](https://sigmafield.app/libraries/tenorquant)

TenorQuant is a quantitative derivatives engine written in Rust, with bindings
for Python and JavaScript. It calibrates multi-currency curves, volatility
surfaces and credit hazard structures to trading-desk conventions, prices linear
and exotic trades across rates, FX, credit, equity, commodities and the hybrids
that join them, differentiates risk through every solver stage, attributes
day-over-day P&L, and computes XVA and regulatory initial margin.

| Language | Package | Install |
| --- | --- | --- |
| Rust | [`tenorquant`](https://crates.io/crates/tenorquant) | `cargo add tenorquant` |
| Python 3.10+ | [`tenorquant`](https://pypi.org/project/tenorquant/) | `pip install tenorquant` |
| JavaScript and TypeScript | [`tenorquant`](https://www.npmjs.com/package/tenorquant) | `npm install tenorquant` |

**Sample reports**, built by the programs below from the bundled datasets:
[calibration](https://sigmafieldlabs.github.io/tenorquant/reports/calibration.html) ·
[book](https://sigmafieldlabs.github.io/tenorquant/reports/book.html) ·
[risk](https://sigmafieldlabs.github.io/tenorquant/reports/risk.html) ·
[explain](https://sigmafieldlabs.github.io/tenorquant/reports/explain.html) ·
[hybrids](https://sigmafieldlabs.github.io/tenorquant/reports/hybrids.html)

**Interactive courses and practitioner essays**, with runnable browser code
backed by TenorQuant:
[SigmaField Learn — Derivatives, Curves & Volatility](https://sigmafield.app/learn?utm_source=github&utm_medium=oss_readme&utm_campaign=tenorquant_readme) ·
[Library guides](https://sigmafield.app/libraries/tenorquant?utm_source=github&utm_medium=oss_readme&utm_campaign=tenorquant_readme) ·
[Engineering & Quant Blog](https://sigmafield.app/blog?utm_source=github&utm_medium=oss_readme&utm_campaign=tenorquant_readme)

## Curves, option chains and volatility surfaces

Calibrate a multi-stage market from shorthand quotes, option chains, and
fixings. Stages run in topological dependency order: domestic RFR curves first,
then FX spot, cross-currency collateral, and ISDA standard CDS survival curves,
followed by `EUR/USD` SABR and `SPX` SSVI implied-volatility surfaces.

```rust
//! Calibrate multi-currency RFR curves, an SPX SSVI option-chain surface, an
//! EUR/USD SABR smile surface, and ISDA credit survival curves from CSV quotes.

use tenorquant::prelude::*;

fn main() -> Result<()> {
    let as_of = Date::from_ymd(2026, 11, 20)?;
    let csv = datasets::file("quotes.csv")?;
    let quotes = Quotes::from_csv_shorthand(as_of, csv)?;

    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["3M", "6M", "1Y", "2Y", "5Y", "10Y"])
        .rate_curve("EUR.ESTR.OIS", ["3M", "6M", "1Y", "2Y", "5Y", "10Y"])
        .rate_curve("GBP.SONIA.OIS", ["1Y", "2Y", "5Y", "10Y"])
        .rate_curve("JPY.TONA.OIS", ["1Y", "2Y", "5Y", "10Y"])
        .fx_spot("EURUSD")
        .fx_spot("GBPUSD")
        .fx_spot("USDJPY")
        .xcs_curve("GBP.SONIA.OIS", "USD.SOFR.OIS", ["1Y", "2Y", "5Y"])
        .cds_curve("ACME.SNRFOR.USD.XR14", ["1Y", "3Y", "5Y"], 0.01, 0.40)
        .fx_vol_surface("EURUSD", ["3M", "6M", "1Y"])
        .equity_spot("SPX")
        .equity_dividend_curve("SPX", ["3M", "6M", "1Y"])
        .equity_ssvi_surface(
            "CBOE.SPX.OPT",
            ["H27", "M27", "Z27"],
            [5500.0, 5900.0, 6300.0],
        )
        .build()?;

    market.report().show();
    Ok(())
}
```

<a href="https://sigmafieldlabs.github.io/tenorquant/reports/calibration.html"><img src="https://sigmafieldlabs.github.io/tenorquant/images/calibration-light.png" alt="The calibration report: multi-currency RFR zero curves, SPX SSVI option-chain smiles, EUR/USD SABR smiles, and stage convergence" width="760"></a>

Every workflow produces a `Report`: `println!("{}", market.report())` prints a
deterministic 80-column desk blotter, `market.report().to_html()` returns a
self-contained HTML5 tearsheet with light/dark inline SVG charts, and `.show()`
dispatches the page to any registered display handler. Conventions default to
cited, verified CCP and RFR working-group rules; provisional entries require
explicit `.allow_provisional(true)` opt-in and emit structured diagnostics.

<details>
<summary>The quotes.csv format and persisted market specifications</summary>

`Quotes` accepts pairs in code, compact CSV tables, or SHA-256 content-hashed
JSON snapshots:

```csv
instrument,value
USD.SOFR.OIS:5Y,0.0388
FX.SPOT:EURUSD,1.0850
FXOPT:EURUSD:6M:ATM,0.0805
FXOPT:EURUSD:6M:25RR,-0.0080
FXOPT:EURUSD:6M:25BF,0.0026
EQ.SPOT:SPX,5900.0
EQOPT:CBOE.SPX.OPT:M27:5500,0.2280
EQOPT:CBOE.SPX.OPT:M27:5900,0.1790
EQOPT:CBOE.SPX.OPT:M27:6300,0.1540
CDS.ACME.SNRFOR.USD.XR14:5Y,0.0108
FIXING:USD.SOFR:2026-11-20,0.0435
```

`Market::calibrate_from_json(&quotes, spec_json)` runs the same solver chain
from a versioned `"type"`-tagged `MarketSpec` JSON document. Invalid inputs
return a `ValidationReport` listing all field paths at once rather than stopping
at the first error. The [data guide](docs/data.md) documents every shorthand and
schema.

</details>

## Multi-desk books, Greeks and P&L explain

Load a multi-currency derivatives book from CSV — spanning Rates OIS and
swaptions, FX forwards and SABR options, cross-currency basis swaps, listed
`SPX` index options, and ISDA standard CDS — and report mark-to-market
valuation, desk exposure, chained quote Greeks, 99% Value-at-Risk, and
day-over-day P&L attribution:

```rust
//! Load a 20-trade multi-desk derivatives book from CSV and report valuation,
//! chained quote Greeks, 99% Value-at-Risk, and day-over-day P&L attribution.

use tenorquant::prelude::*;

fn main() -> Result<()> {
    let quotes = datasets::desk_quotes()?;
    let next_quotes = datasets::desk_next_quotes()?;
    let market = datasets::calibrate_desk_market(&quotes)?;
    let next_market = datasets::calibrate_desk_market(&next_quotes)?;

    let book = Book::from_csv(datasets::file("trades.csv")?)?;
    let usd = Currency::new("USD")?;

    book.report(&market, Some(&next_market), usd)?.show();
    Ok(())
}
```

<a href="https://sigmafieldlabs.github.io/tenorquant/reports/book.html"><img src="https://sigmafieldlabs.github.io/tenorquant/images/book-light.png" alt="The multi-desk book report: net present value, day-over-day P&L, DV01, vega, CS01, VaR, desk exposure, P&L waterfall, and top quote sensitivities" width="760"></a>

Currency conversion runs inside the scalar-generic pricing graph, so FX spot
delta and mixed rate-by-FX cross-gamma appear automatically alongside `CS01` and
jump-to-default. Behind the tearsheet, `book.valuation(&market, usd)`,
`book.risk(&market, usd, RiskOptions::new().with_gamma(true))`,
`book.scenarios(&market, usd, &shocks)`, and
`book.explain(&market, &next_market, usd, true)` return typed Rust structs for
programmatic pipelines, while `Trade::structured(...)`,
`validate_payoff_dsl_to_json(...)`, `compute_simm_public_json(...)`, and
`compute_hull_white_wwr_cva_json(...)` extend the same workflow to causal
scripted payoffs, cross-asset hybrids (such as callable PRDCs and defaultable
convertibles — see the
[hybrids report](https://sigmafieldlabs.github.io/tenorquant/reports/hybrids.html)),
`ISDA SIMM`, and Wrong-Way-Risk `CVA`.

<details>
<summary>The trades.csv blotter format and zero-booking trade interop</summary>

`datasets::file("trades.csv")` holds 20 positions across four desks and four
currencies:

```csv
id,type,instrument,term,notional,strike_or_rate,side,desk
USD-OIS-5Y,ois,USD.SOFR.OIS,5Y,25000000,0.0365,pay,Rates
USD-SWPT-1Yx5Y,swaption,USD.SOFR.OIS,1Yx5Y,15000000,0.0385,payer,Rates
EURUSD-CALL-6M,fx_option,EURUSD,6M,15000000,1.0850,call,FX & Basis
SPX-M27-5900C,index_option,CBOE.SPX.OPT,M27,22,5900.0,call,Equity Vol
ACME-CDS-5Y,cds,ACME.SNRFOR.USD.XR14,5Y,25000000,0.0100,buy,Credit
```

Books can also be built fluently in code (`Book::builder().trades(...)`),
serialized losslessly via `BookEnvelope` JSON (`Book::from_json` /
`book.to_json`), or imported trade-by-trade from `FINOS CDM` and `FpML 5.x` via
`validate_trade_import_json`.

</details>

## What is included

**Foundations, AD and engines**

- 25 exchange and settlement calendars (9 statutory rule-backed through 2060),
  day-count and schedule engines, four-zone Hagan–West monotone-convex splines,
  and column-pivoted QR / SVD least squares
- Scalar-generic `f64`, sparse `Dual`, contiguous `DenseDual`, second-order
  `Dual2`, and arena-backed reverse-mode `Adjoint` (`AdjointTape`) with $O(1)$
  checkpointed Monte Carlo path memory
- Causal `Payoff` AST and DSL with Savine–Andreasen indicator smoothing, plus
  shared `CosEngine`, `CarrMadanEngine`, `TrinomialTreeEngine`, 1D/2D ADI PDE,
  and two-pass `LSMC` `MonteCarloEngine` (`Pcg64` and 64-D scrambled Sobol +
  Brownian bridge)

**Rates and inflation**

- RFR/OIS (`SOFR`, `ESTR`, `SONIA`, `TONA`, `SARON`, `CORRA`, `AONIA`, `SORA`,
  `HONIA`, `FR007`, `KOFR`), IBOR swaps, deposits, FRAs, STIR and bond futures
  (`CTD`), fixed/floating/zero-coupon bonds, par asset swaps, repos, turns, and
  central-bank meeting curves
- Normal/shifted Bachelier and Hagan finite-volume `ArbitrageFreeSabr`, ATM/SABR
  swaption cubes, Bartlett delta, caplet stripping, in-advance and RFR
  in-arrears caps/floors, static-replication CMS, `HullWhite1F`, `G2PlusPlus`,
  `CheyetteModel`, `ForwardMarketModel`, `JarrowYildirimModel`, Bermudan
  swaptions, callable bonds, range accruals, snowballs, TARNs, and ZC/YoY CPI
  swaps, indexed bonds, and inflation caps/floors

**FX and cross-currency**

- Deliverable and non-deliverable forwards/swaps, FX deposits, principal-reset
  and MTM cross-currency swaps, onshore/offshore/NDF EM routing, and
  cheapest-to-deliver multi-currency `CSA` discounting
- Pair-specific delta/ATM/cut conventions, `ATM`/`25RR`/`25BF` smile surfaces,
  `GarmanKohlhagenModel`, `DupireLocalVol`, Little-Heston-Trap `HestonModel`,
  `LocalStochasticVol`, vanillas, digitals, Reiner–Rubinstein + BGK barriers,
  touches, DCIs, accumulators, TARFs, pivots, and KIKO structures

**Credit**

- Regional ISDA 2014 CDS conventions, par-spread and upfront survival-curve
  calibration, midpoint and standard IMM CDS, risky bonds, bond–CDS basis, and
  idempotent credit-event and auction settlement
- Dated credit indices and roll analytics, single-name and index CDS options
  with front-end protection, Andersen–Sidenius–Basu one-factor Gaussian copula,
  base-correlation calibration, credit-linked notes, $k$-th-to-default baskets,
  and synthetic CDS index tranches

**Equity, commodities and hybrids**

- Listed index (`SPX`, `HSI`, `NKY`, `SX5E`) and single-stock (`AAPL`,
  `0700.HK`) forwards, futures, TRS, dividend swaps, discrete-dividend American
  PDE/tree options, SSVI surfaces, variance and dispersion swaps, equity
  Heston/Dupire/LSV/Merton models, autocallables, ELNs, cliquets, and worst-ofs
- Commodity futures, seasonal/location-basis curves, `LME` prompt dates, WTI CMA
  average-price swaps, crack/spark/calendar spreads, swing contracts,
  Turnbull–Wakeman APOs, Kirk/Margrabe spread options, Schwartz 1F,
  Gibson–Schwartz 2F, Clewlow–Strickland, and causal volatility-target strategy
  indices (`HKEX.HSI.VT15`)
- Joint `TwoCurrencyRatesFxModel`, `AssetStochasticRatesModel`, and
  `CreditEquityJumpToDefaultModel`, quanto and composite forwards/options/CMS/CDS,
  analytical and `LSMC` callable/TARN PRDCs, defaultable convertible bonds,
  contingent CDS, and cross-asset worst-of notes

**Risk, XVA, margin and strategy**

- Full-chain quote delta/gamma, 252-day full-revaluation historical VaR/ES,
  sample/EWMA/Ledoit–Wolf covariance, cyclic-Jacobi PCA, Euler component VaR,
  Kupiec/Christoffersen backtesting, and BCBS d457 `FRTB SBM`
- $T^*$-forward `ExposureCube` simulation with seasoned floating resets and MPOR
  margin lag, unilateral/bilateral `CVA`/`DVA`/`FVA`/`MVA`, Hull–White WWR CVA,
  BCBS 279 `SA-CCR`, and `CRIF`-based `ISDA SIMM`
- Carry/roll-down decomposition, Carr–Madan and Tikhonov SVD static replication,
  two-model dynamic hedge simulation, self-financing multi-path backtesting with
  Deflated Sharpe Ratio, electronic swap quoting, and `TradeEnvelope` / `CDM` /
  `FpML 5.x` interoperability

Beneath the practitioner front door, explicit engine submodules
(`tenorquant::{core, data, market, pricing, analytics, rates, fx, credit, equity, commodity, hybrids}`)
expose every low-level building block directly. Every numerical method and
market convention is verified against QuantLib 1.44 or an independent reference
implementation, natively and inside `wasm32-unknown-unknown`. TenorQuant
performs no network I/O, trade booking, or order management.

## Documentation

[Library guides](docs/guides/README.md) ·
[Rust API (`docs.rs`)](https://docs.rs/tenorquant) ·
[Python package](bindings/python/README.md) ·
[JavaScript package](bindings/wasm/README.md) ·
[API and binding reference](docs/reference/api.md) ·
[Data and schemas](docs/data.md) ·
[Methods](docs/methods/README.md) ·
[Performance](docs/performance.md) ·
[Architecture](docs/01-architecture.md) ·
[Module map](docs/02-module-map.md) ·
[Testing](docs/03-testing.md) ·
[Roadmap](docs/04-roadmap.md) ·
[References](docs/05-references.md) ·
[Schema migration](docs/reference/migration.md) ·
[Changelog](CHANGELOG.md) ·
[Interactive courses](https://sigmafield.app/learn?utm_source=github&utm_medium=oss_readme&utm_campaign=tenorquant_readme) ·
[Quantitative blog](https://sigmafield.app/blog?utm_source=github&utm_medium=oss_readme&utm_campaign=tenorquant_readme)

The programs in this README live in
[crates/tenorquant/examples](crates/tenorquant/examples) and are verified by the
test suite.

## Contributing and licence

Contributions are welcome. Please read [CONTRIBUTING.md](CONTRIBUTING.md) and
the [Code of Conduct](CODE_OF_CONDUCT.md) first. To report a security issue, see
[SECURITY.md](SECURITY.md).

Licensed under either of the [Apache Licence, Version 2.0](LICENSE-APACHE) or
the [MIT Licence](LICENSE-MIT), at your option. Unless you explicitly state
otherwise, any contribution intentionally submitted for inclusion in this
project, as defined in the Apache-2.0 licence, shall be dual licensed as above,
without any additional terms or conditions.

TenorQuant provides quantitative pricing and risk analysis tools only. It is not
investment advice.
