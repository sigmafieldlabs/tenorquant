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
[valuation](https://sigmafieldlabs.github.io/tenorquant/reports/valuation.html) ·
[risk](https://sigmafieldlabs.github.io/tenorquant/reports/risk.html) ·
[explain](https://sigmafieldlabs.github.io/tenorquant/reports/explain.html) ·
[hybrids](https://sigmafieldlabs.github.io/tenorquant/reports/hybrids.html)

## Multi-currency curve and credit calibration

Calibrate a multi-stage market from shorthand quotes and fixings. Stages are
solved in topological dependency order: domestic RFR curves first, then FX spot
and cross-currency basis curves, then ISDA standard CDS survival curves.

```rust
//! Multi-currency RFR, cross-currency basis, and ISDA credit calibration from
//! bundled quotes.

use tenorquant::prelude::*;

fn main() -> Result<()> {
    let quotes = datasets::g10_cross_currency_quotes()?;

    let market = Market::calibrate(&quotes)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y"])
        .rate_curve("EUR.ESTR.OIS", ["1Y", "2Y", "5Y"])
        .rate_curve("GBP.SONIA.OIS", ["1Y", "2Y", "5Y"])
        .fx_spot("EURUSD")
        .fx_spot("GBPUSD")
        .xcs_curve("GBP.SONIA.OIS", "USD.SOFR.OIS", ["1Y", "2Y", "5Y"])
        .cds_curve("ACME.SNRFOR.USD.XR14", ["1Y", "3Y", "5Y"], 0.01, 0.40)
        .build()?;

    let usd = Currency::new("USD")?;
    let df_5y = market.discount_factor(usd, Date::from_ymd(2031, 11, 20)?)?;
    assert!(df_5y > 0.80 && df_5y < 0.85);

    market.report().show();
    Ok(())
}
```

<a href="https://sigmafieldlabs.github.io/tenorquant/reports/calibration.html"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://sigmafieldlabs.github.io/tenorquant/images/calibration-dark.png">
  <img src="https://sigmafieldlabs.github.io/tenorquant/images/calibration-light.png" alt="The calibration report: solved stages, curve discount factors, FX spots, and residual diagnostics" width="760">
</picture></a>

Every front-door workflow produces a `Report`: `println!("{}", market.report())`
prints a deterministic 80-column desk blotter, `market.report().to_html()`
returns a self-contained HTML5 page with inline light/dark SVG charts, and
`market.report().show()` dispatches the page to any registered display handler.
Conventions default to cited, verified CCP and RFR working-group rules; entries
flagged provisional require explicit `.allow_provisional(true)` opt-in and emit
structured diagnostics.

<details>
<summary>Quote shorthands and persisted market specifications</summary>

`Quotes` accepts pairs in code, compact CSV tables, or content-hashed JSON
snapshots:

```csv
instrument,value
USD.SOFR.OIS:1Y,0.0425
USD.SOFR.OIS:2Y,0.0410
USD.SOFR.OIS:5Y,0.0395
FX.SPOT:EURUSD,1.0850
GBPUSD.XCS:5Y,-0.0012
CDS.ACME.SNRFOR.USD.XR14:5Y,0.0105
```

`Market::calibrate_from_json(&quotes, spec_json)` runs the same solver chain
from a versioned `"type"`-tagged `MarketSpec` JSON document. Every input row is
checked before solving; invalid inputs return a `ValidationReport` listing all
field paths at once rather than stopping at the first error. The
[data guide](docs/data.md) documents every shorthand and schema.

</details>

## Multi-currency books, chained Greeks and P&L explain

Assemble trades across currencies and asset classes into an ordered `Book`,
value them in a reporting currency, differentiate analytical quote delta and
second-order cross-gamma through the calibration chain, and attribute
end-of-day P&L between closes:

```rust
//! Multi-currency derivatives book valuation, chained quote delta/gamma, and
//! EOD P&L explain.

use tenorquant::prelude::*;

fn main() -> Result<()> {
    let quotes = datasets::g10_cross_currency_quotes()?;
    let next_quotes = datasets::g10_cross_currency_next_quotes()?;

    let market = datasets::calibrate_g10_market(&quotes)?;
    let next_market = datasets::calibrate_g10_market(&next_quotes)?;
    let trade_date = Date::from_ymd(2026, 11, 20)?;
    let usd = Currency::new("USD")?;
    let (usd_ois, gbp_ois) = ("USD.SOFR.OIS", "GBP.SONIA.OIS");

    let ois = Trade::ois("USD-OIS-5Y", usd_ois, "5Y")
        .trade_date(trade_date)
        .notional(10_000_000.0)
        .fixed_rate(0.0390)
        .pay_fixed(true)
        .desk("RATES")
        .build()?;
    let fx_fwd = Trade::fx_forward("EURUSD-FWD-6M", "EURUSD", "6M")
        .trade_date(trade_date)
        .base_notional(3_000_000.0)
        .fixed_forward(1.0920)
        .desk("FX")
        .build()?;
    let xcs = Trade::cross_currency_swap("GBP-XCS-2Y", gbp_ois, usd_ois, "2Y")
        .trade_date(trade_date)
        .base_notional(4_000_000.0)
        .initial_fx_rate(1.2620)
        .base_spread(-0.0009)
        .pay_base(false)
        .desk("FX")
        .build()?;
    let cds_id = "ACME.SNRFOR.USD.XR14";
    let cds = Trade::standard_cds("ACME-CDS-5Y", cds_id, "2031-12-20")
        .trade_date(trade_date)
        .notional(5_000_000.0)
        .coupon(0.01)
        .protection_buyer(true)
        .desk("CREDIT")
        .build()?;

    let book = Book::builder().trades([ois, fx_fwd, xcs, cds]).build()?;

    let valuation = book.valuation(&market, usd)?;
    let risk = book.risk(&market, usd, RiskOptions::new().with_gamma(true))?;
    let explain = book.explain(&market, &next_market, usd, true)?;

    valuation.show();
    risk.show();
    explain.show();
    Ok(())
}
```

<a href="https://sigmafieldlabs.github.io/tenorquant/reports/risk.html"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://sigmafieldlabs.github.io/tenorquant/images/risk-dark.png">
  <img src="https://sigmafieldlabs.github.io/tenorquant/images/risk-light.png" alt="The book risk report: total PV, quote delta ladder across currencies and stages, credit CS01, and jump-to-default" width="760">
</picture></a>

<a href="https://sigmafieldlabs.github.io/tenorquant/reports/explain.html"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://sigmafieldlabs.github.io/tenorquant/images/explain-dark.png">
  <img src="https://sigmafieldlabs.github.io/tenorquant/images/explain-light.png" alt="The P&L explain report: carry, first-order quote attribution, second-order cross-gamma, and unexplained residual" width="760">
</picture></a>

Currency conversion is evaluated inside the scalar-generic pricing graph, so FX
spot delta and mixed rate-by-FX cross-gamma appear automatically in `risk.delta`
and `risk.gamma`, alongside credit `total_cs01` and `total_jump_to_default`.
`Dual2` solver-chain Hessians are lifted lazily on the first gamma or
second-order explain request and cached on `Market`.

## Structured payoffs and cross-asset hybrids

Validate causal scripted payoffs with static no-lookahead checks, or price
versioned structured and hybrid templates — such as a callable `USD/JPY` Power
Reverse Dual Currency note under a two-currency Hull–White + FX model and an
American-convertible bond coupled to an ISDA survival curve — through the same
`Trade` and `Book` surface:

```rust
//! Causal structured payoffs, two-currency callable PRDCs, and defaultable
//! convertible bonds.

use tenorquant::data::{CreditTierId, DocClauseId, EntityId, IndexId};
use tenorquant::hybrids::ConvertibleCallPutEvent;
use tenorquant::prelude::*;
use tenorquant::pricing::{EngineSpec, ModelId, PricingSetup};

fn main() -> Result<()> {
    let payoff_json = validate_payoff_dsl_to_json(
        r#"
        payoff "QUANTO_NKY_CALL" currency USD collateral USD {
            event 2027-11-19 {
                let s = observe("QUANTO.NKY.USD", 2027-11-19);
                pay max(s - 38000.0, 0.0) * 10.0 USD on 2027-11-22;
            }
        }
        "#,
    )?;
    assert!(payoff_json.contains("QUANTO.NKY.USD"));

    let quotes = datasets::hybrid_cross_asset_quotes()?;
    let market = Market::calibrate(&quotes)
        .allow_provisional(true)
        .rate_curve("USD.SOFR.OIS", ["1Y", "2Y", "5Y"])
        .rate_curve("EUR.ESTR.OIS", ["1Y", "2Y", "5Y"])
        .rate_curve("JPY.TONA.OIS", ["1Y", "2Y", "5Y"])
        .fx_spot("EURUSD")
        .fx_spot("USDJPY")
        .equity_spot("AAPL")
        .cds_curve("ACME.SNRFOR.USD.XR14", ["1Y", "3Y", "5Y"], 0.01, 0.40)
        .build()?;

    let hyb_id = ModelId::new("HYB.USDJPY.2CHW")?;
    let setup = PricingSetup::new("desk-hybrids")
        .with_category(
            "prdc",
            hyb_id.clone(),
            EngineSpec::MonteCarlo {
                paths: 1_024,
                seed: 42,
                quasi_random: false,
                antithetic: true,
                brownian_bridge: false,
                lsmc_basis: None,
                smoothing_half_width: None,
            },
        )
        .with_category("convertible", hyb_id.clone(), EngineSpec::ClosedForm);

    let prdc_model = ModelTemplate::new(
        hyb_id,
        ModelTemplateSpec::TwoCurrencyRatesFx {
            pair: "USDJPY".into(),
            a_dom: 0.03,
            sigma_dom: 0.007,
            a_for: 0.05,
            sigma_for: 0.010,
            sigma_fx: 0.11,
            rho_df: 0.25,
            rho_dx: -0.30,
            rho_fx: -0.20,
        },
    );

    let prdc = Trade::structured(
        StructuredTemplate::new(
            "USDJPY-PRDC-3Y",
            "prdc",
            setup.clone(),
            StructuredTemplateSpec::CallablePrdc {
                pair: "USDJPY".into(),
                notional: 100_000_000.0,
                initial_fx: 150.0,
                foreign_gearing: 0.08,
                domestic_deduction: 0.04,
                coupon_cap: Some(0.10),
                coupon_dates: vec![
                    Date::from_ymd(2027, 11, 22)?,
                    Date::from_ymd(2028, 11, 20)?,
                    Date::from_ymd(2029, 11, 20)?,
                ],
                accruals: vec![1.0, 1.0, 1.0],
                callable_from_index: Some(1),
                tarn_cap: None,
            },
        ),
        vec![prdc_model],
    )?
    .build()?;

    let convertible = Trade::structured(
        StructuredTemplate::new(
            "AAPL-CB-2029",
            "convertible",
            setup,
            StructuredTemplateSpec::ConvertibleBond {
                underlying: IndexId::new("AAPL")?,
                currency: Currency::new("USD")?,
                issuer_credit: Some((
                    CreditKeyTemplateSpec {
                        entity: EntityId::new("ACME")?,
                        tier: CreditTierId::new("SNRFOR")?,
                        doc_clause: DocClauseId::new("XR14")?,
                        currency: Currency::new("USD")?,
                    },
                    0.40,
                )),
                credit_spread: 0.0,
                face_amount: 100.0,
                conversion_ratio: 0.44,
                maturity_date: Date::from_ymd(2029, 11, 20)?,
                coupon_schedule: vec![
                    (Date::from_ymd(2027, 11, 20)?, 2.5),
                    (Date::from_ymd(2028, 11, 20)?, 2.5),
                    (Date::from_ymd(2029, 11, 20)?, 2.5),
                ],
                call_put_events: vec![ConvertibleCallPutEvent {
                    time: 2.0,
                    clean_call_price: Some(112.0),
                    soft_call_trigger: None,
                    clean_put_price: Some(95.0),
                }],
                american_conversion: true,
                volatility: 0.28,
                dividend_yield: 0.005,
                lattice_steps: 80,
            },
        ),
        Vec::new(),
    )?
    .build()?;

    prdc.valuation(&market)?.show();
    convertible.risk(&market, RiskOptions::default())?.show();
    Ok(())
}
```

<a href="https://sigmafieldlabs.github.io/tenorquant/reports/hybrids.html"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://sigmafieldlabs.github.io/tenorquant/images/hybrids-dark.png">
  <img src="https://sigmafieldlabs.github.io/tenorquant/images/hybrids-light.png" alt="The convertible bond risk report: fair value and joint equity, rate, and ISDA credit quote sensitivities" width="760">
</picture></a>

Product definitions stay separated from numerical assignments (`PricingSetup`):
changing an engine from closed-form to Fourier (`COS` / Carr–Madan), 1D/2D ADI
PDE, trinomial tree, or scrambled-Sobol Longstaff–Schwartz Monte Carlo never
mutates the contractual trade payload.

## Wrong-Way-Risk CVA, ISDA SIMM and trade interop

Compute `CRIF`-based `ISDA SIMM` initial margin, Hull–White (2012)
hazard-exposure Wrong-Way-Risk `CVA`, and zero-booking trade imports from
`CDM`, `FpML 5.x`, or canonical `TradeEnvelope` JSON:

```rust
//! ISDA SIMM initial margin, Hull-White Wrong-Way-Risk CVA, and zero-booking
//! FpML/CDM interop.

use tenorquant::prelude::*;

fn main() -> Result<()> {
    let simm_usd = compute_simm_public_json(
        r#"{
            "schema_version": 1,
            "portfolio_id": "NETTING.SET.01",
            "calculation_currency": "USD",
            "records": [
                {
                    "trade_id": "IRS-USD-5Y",
                    "risk_type": "Risk_IRCurve",
                    "qualifier": "USD",
                    "bucket": "USD",
                    "label1": "5Y",
                    "label2": "OIS",
                    "amount_usd": 4500.0
                },
                {
                    "trade_id": "FX-EURUSD-6M",
                    "risk_type": "Risk_FX",
                    "qualifier": "EUR",
                    "bucket": "EUR",
                    "label1": "",
                    "label2": "",
                    "amount_usd": -12000.0
                }
            ]
        }"#,
    )?;
    assert!(simm_usd > 0.0);

    let wwr_json = compute_hull_white_wwr_cva_json(
        r#"{
            "times": [1.0, 2.0, 3.0],
            "exposures": [
                [1.25, 1.80, 2.10],
                [0.45, 0.70, 0.90],
                [2.10, 2.95, 3.40],
                [0.10, 0.15, 0.20]
            ],
            "discount_factors": [0.960789, 0.923116, 0.886920],
            "market_survival_probabilities": [0.980199, 0.960789, 0.941765],
            "lgd": 0.60,
            "wwr_slope_b": 0.35
        }"#,
    )?;
    assert!(wwr_json.contains("\"cva\""));

    let cdm_envelope = validate_trade_import_json(
        "cdm",
        r#"{
            "tradeId": "CDM-SOFR-5Y",
            "payout": {
                "payoutType": "interestRateSwap",
                "convention": "USD.SOFR.OIS",
                "tenor": "5Y",
                "notional": 10000000.0,
                "fixedRate": 0.04,
                "payFixed": true
            }
        }"#,
    )?;
    let imported = Trade::from_json(&cdm_envelope)?;
    assert_eq!(imported.id(), "CDM-SOFR-5Y");

    Ok(())
}
```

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
[Changelog](CHANGELOG.md)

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
