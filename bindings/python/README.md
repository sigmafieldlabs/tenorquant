<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/sigmafieldlabs/tenorquant/main/docs/assets/tenorquant-logo-dark.png">
  <img src="https://raw.githubusercontent.com/sigmafieldlabs/tenorquant/main/docs/assets/tenorquant-logo.png" alt="TenorQuant" width="420">
</picture>

[![PyPI](https://img.shields.io/pypi/v/tenorquant)](https://pypi.org/project/tenorquant/)
[![Python 3.10+](https://img.shields.io/badge/python-3.10%2B-blue)](https://pypi.org/project/tenorquant/)
[![CI](https://github.com/sigmafieldlabs/tenorquant/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/sigmafieldlabs/tenorquant/actions/workflows/ci.yml)
[![Licence](https://img.shields.io/badge/licence-MIT%20OR%20Apache--2.0-blue)](#contributing-and-licence)
[![Homepage](https://img.shields.io/badge/homepage-sigmafield.app-0b7a75)](https://sigmafield.app/libraries/tenorquant)

TenorQuant is a quantitative derivatives engine written in Rust, exposed here as
a typed `PyO3` package that releases the Python GIL across calibrations,
portfolio batches, PDEs, and Monte Carlo simulations. It calibrates
multi-currency curves, volatility surfaces and credit survival curves to
trading-desk conventions, prices linear and structured derivatives across rates,
FX, credit, equity, commodities and hybrids, differentiates risk through every
solver stage, attributes day-over-day P&L, and computes XVA and regulatory
margin.

```sh
pip install tenorquant            # zero required runtime dependencies
pip install "tenorquant[pandas]"  # with NumPy and pandas
```

When `numpy` is installed, dense sensitivity vectors and gamma matrices come
back as `numpy.ndarray`; without it, vectors use standard-library PEP 3118
`array('d')` buffers (`memoryview(x).format == 'd'`). `Quotes.from_pairs` also
accepts a `pandas.DataFrame` of `(instrument, value)` rows directly.

**Sample reports**, built by the programs below from the bundled datasets:
[calibration](https://sigmafieldlabs.github.io/tenorquant/reports/calibration.html) ·
[valuation](https://sigmafieldlabs.github.io/tenorquant/reports/valuation.html) ·
[risk](https://sigmafieldlabs.github.io/tenorquant/reports/risk.html) ·
[explain](https://sigmafieldlabs.github.io/tenorquant/reports/explain.html) ·
[hybrids](https://sigmafieldlabs.github.io/tenorquant/reports/hybrids.html)

## Multi-currency curve and credit calibration

Calibrate a multi-stage market from shorthand quotes. Stages run in topological
dependency order: domestic RFR curves first, then FX spot and cross-currency
basis curves, then ISDA standard CDS survival curves.

```python
import tenorquant as tq

quotes = tq.datasets.g10_cross_currency_quotes()

market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "2Y", "5Y"],
        },
        {
            "type": "rate_curve",
            "convention": "EUR.ESTR.OIS",
            "tenors": ["1Y", "2Y", "5Y"],
        },
        {
            "type": "rate_curve",
            "convention": "GBP.SONIA.OIS",
            "tenors": ["1Y", "2Y", "5Y"],
        },
        {"type": "fx_spot", "pair": "EURUSD"},
        {"type": "fx_spot", "pair": "GBPUSD"},
        {
            "type": "xcs_curve",
            "base_ois_convention": "GBP.SONIA.OIS",
            "quote_ois_convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "2Y", "5Y"],
        },
        {
            "type": "cds_curve",
            "credit_id": "ACME.SNRFOR.USD.XR14",
            "terms": ["1Y", "3Y", "5Y"],
            "running_coupon": 0.01,
            "recovery_rate": 0.40,
        },
    ],
)

dates = ["2027-11-20", "2028-11-20", "2031-11-20"]
dfs = market.discount_factors("USD", dates)
market.report().show()
```

<a href="https://sigmafieldlabs.github.io/tenorquant/reports/calibration.html"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://sigmafieldlabs.github.io/tenorquant/images/calibration-dark.png">
  <img src="https://sigmafieldlabs.github.io/tenorquant/images/calibration-light.png" alt="The calibration report: solved stages, curve discount factors, FX spots, and residual diagnostics" width="760">
</picture></a>

Every workflow returns a `Report` (directly or on `result.report`):
`print(result)` prints a deterministic 80-column plain-text desk blotter,
evaluating `result` or `result.report` in a Jupyter notebook renders a
self-contained light/dark HTML5 + inline SVG report via `_repr_html_()`, and
`tq.set_show_handler(fn)` routes `result.show()` inside Pyodide or custom web
apps.

<details>
<summary>Quotes from dictionaries, CSV tables and multi-issue validation</summary>

```python
quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:1Y": 0.0425,
        "USD.SOFR.OIS:2Y": 0.0410,
        "USD.SOFR.OIS:5Y": 0.0395,
    },
)
```

Every input row is validated before calibration begins. Invalid inputs raise
`tq.ValidationError` carrying all field issues at once in `err.issues` (each
with `{"path": ..., "message": ...}`). The
[data guide](https://github.com/sigmafieldlabs/tenorquant/blob/main/docs/data.md)
documents every shorthand and schema, and `tq.types` exposes generated frozen
dataclasses for every persisted schema.

</details>

## Multi-currency books, chained Greeks and P&L explain

Assemble trades across currencies and asset classes into an ordered `Book`,
value them in a reporting currency, differentiate analytical quote delta and
second-order cross-gamma through the solver chain, and attribute end-of-day P&L
between closes:

```python
import tenorquant as tq

quotes = tq.datasets.g10_cross_currency_quotes()
next_quotes = tq.datasets.g10_cross_currency_next_quotes()

market = tq.datasets.calibrate_g10_market(quotes)
next_market = tq.datasets.calibrate_g10_market(next_quotes)

book = tq.Book(
    [
        tq.Trade.ois(
            "USD-OIS-5Y",
            "USD.SOFR.OIS",
            "5Y",
            trade_date="2026-11-20",
            notional=10_000_000,
            fixed_rate=0.0390,
            pay_fixed=True,
            desk="RATES",
        ),
        tq.Trade.fx_forward(
            "EURUSD-FWD-6M",
            "EURUSD",
            "6M",
            trade_date="2026-11-20",
            base_notional=3_000_000,
            fixed_forward=1.0920,
            desk="FX",
        ),
        tq.Trade.rfr_xcs(
            "GBPUSD-XCS-2Y",
            "GBP.SONIA.OIS",
            "USD.SOFR.OIS",
            "2Y",
            trade_date="2026-11-20",
            base_notional=4_000_000,
            initial_fx_rate=1.2620,
            base_spread=-0.0009,
            pay_base=False,
            desk="FX",
        ),
        tq.Trade.cds(
            "ACME-CDS-5Y",
            "ACME.SNRFOR.USD.XR14",
            "2031-12-20",
            trade_date="2026-11-20",
            notional=5_000_000,
            coupon=0.01,
            protection_buyer=True,
            desk="CREDIT",
        ),
    ]
)

valuation = book.valuation(market, reporting_currency="USD")
risk = book.risk(market, reporting_currency="USD", gamma=True)
explain = book.explain(
    market, next_market, reporting_currency="USD", second_order=True
)

valuation.show()
risk.show()
explain.show()
```

<a href="https://sigmafieldlabs.github.io/tenorquant/reports/risk.html"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://sigmafieldlabs.github.io/tenorquant/images/risk-dark.png">
  <img src="https://sigmafieldlabs.github.io/tenorquant/images/risk-light.png" alt="The book risk report: total PV, quote delta ladder across currencies and stages, credit CS01, and jump-to-default" width="760">
</picture></a>

<a href="https://sigmafieldlabs.github.io/tenorquant/reports/explain.html"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://sigmafieldlabs.github.io/tenorquant/images/explain-dark.png">
  <img src="https://sigmafieldlabs.github.io/tenorquant/images/explain-light.png" alt="The P&L explain report: carry, first-order quote attribution, second-order cross-gamma, and unexplained residual" width="760">
</picture></a>

Currency conversion runs inside the scalar-generic Rust valuation graph, so FX
spot delta and mixed rate-by-FX cross-gamma appear automatically in `risk.delta`
and `risk.gamma`, alongside `risk.total_cs01` and `risk.total_jump_to_default`.

## Structured payoffs and cross-asset hybrids

Validate causal scripted payoffs with static no-lookahead checks, or price
structured and hybrid templates — such as a callable `USD/JPY` Power Reverse
Dual Currency note under a two-currency Hull–White + FX model and an
American-convertible bond coupled to an ISDA survival curve — through
`Trade.structured`:

```python
import tenorquant as tq

payoff_json = tq.validate_payoff_dsl(
    """
    payoff "QUANTO_NKY_CALL" currency USD collateral USD {
        event 2027-11-19 {
            let s = observe("QUANTO.NKY.USD", 2027-11-19);
            pay max(s - 38000.0, 0.0) * 10.0 USD on 2027-11-22;
        }
    }
    """
)

quotes = tq.datasets.hybrid_cross_asset_quotes()
market = tq.Market.calibrate(
    quotes,
    allow_provisional=True,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "2Y", "5Y"],
        },
        {
            "type": "rate_curve",
            "convention": "EUR.ESTR.OIS",
            "tenors": ["1Y", "2Y", "5Y"],
        },
        {
            "type": "rate_curve",
            "convention": "JPY.TONA.OIS",
            "tenors": ["1Y", "2Y", "5Y"],
        },
        {"type": "fx_spot", "pair": "EURUSD"},
        {"type": "fx_spot", "pair": "USDJPY"},
        {"type": "equity_spot", "index": "AAPL"},
        {
            "type": "cds_curve",
            "credit_id": "ACME.SNRFOR.USD.XR14",
            "terms": ["1Y", "3Y", "5Y"],
            "running_coupon": 0.01,
            "recovery_rate": 0.40,
        },
    ],
)

setup = {
    "schema_version": 1,
    "name": "desk-hybrids",
    "category_assignments": {
        "prdc": {
            "model_id": "HYB.USDJPY.2CHW",
            "engine": {
                "engine": "monte_carlo",
                "paths": 1024,
                "seed": 42,
                "quasi_random": False,
                "antithetic": True,
                "brownian_bridge": False,
            },
        },
    },
    "trade_overrides": {},
}

prdc_model = {
    "schema_version": 1,
    "id": "HYB.USDJPY.2CHW",
    "spec": {
        "type": "two_currency_rates_fx",
        "pair": "USDJPY",
        "a_dom": 0.03,
        "sigma_dom": 0.007,
        "a_for": 0.05,
        "sigma_for": 0.010,
        "sigma_fx": 0.11,
        "rho_df": 0.25,
        "rho_dx": -0.30,
        "rho_fx": -0.20,
    },
}

prdc = tq.Trade.structured(
    {
        "schema_version": 1,
        "trade_id": "USDJPY-PRDC-3Y",
        "product_category": "prdc",
        "setup": setup,
        "spec": {
            "type": "callable_prdc",
            "pair": "USDJPY",
            "notional": 100_000_000.0,
            "initial_fx": 150.0,
            "foreign_gearing": 0.08,
            "domestic_deduction": 0.04,
            "coupon_cap": 0.10,
            "coupon_dates": ["2027-11-22", "2028-11-20", "2029-11-20"],
            "accruals": [1.0, 1.0, 1.0],
            "callable_from_index": 1,
        },
    },
    models=[prdc_model],
)

prdc.valuation(market).show()
```

<a href="https://sigmafieldlabs.github.io/tenorquant/reports/hybrids.html"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://sigmafieldlabs.github.io/tenorquant/images/hybrids-dark.png">
  <img src="https://sigmafieldlabs.github.io/tenorquant/images/hybrids-light.png" alt="The convertible bond risk report: fair value and joint equity, rate, and ISDA credit quote sensitivities" width="760">
</picture></a>

## Wrong-Way-Risk CVA, ISDA SIMM and trade interop

Compute `CRIF`-based `ISDA SIMM` initial margin, Hull–White (2012)
hazard-exposure Wrong-Way-Risk `CVA`, and zero-booking trade imports from
`CDM`, `FpML 5.x`, or canonical `TradeEnvelope` JSON:

```python
import tenorquant as tq

simm_usd = tq.compute_simm(
    {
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
                "amount_usd": 4500.0,
            },
            {
                "trade_id": "FX-EURUSD-6M",
                "risk_type": "Risk_FX",
                "qualifier": "EUR",
                "bucket": "EUR",
                "label1": "",
                "label2": "",
                "amount_usd": -12000.0,
            },
        ],
    }
)

wwr = tq.compute_wwr_cva(
    {
        "times": [1.0, 2.0, 3.0],
        "exposures": [
            [1.25, 1.80, 2.10],
            [0.45, 0.70, 0.90],
            [2.10, 2.95, 3.40],
            [0.10, 0.15, 0.20],
        ],
        "discount_factors": [0.960789, 0.923116, 0.886920],
        "market_survival_probabilities": [0.980199, 0.960789, 0.941765],
        "lgd": 0.60,
        "wwr_slope_b": 0.35,
    }
)

envelope = tq.validate_trade_import(
    "cdm",
    {
        "tradeId": "CDM-SOFR-5Y",
        "payout": {
            "payoutType": "interestRateSwap",
            "convention": "USD.SOFR.OIS",
            "tenor": "5Y",
            "notional": 10_000_000.0,
            "fixedRate": 0.04,
            "payFixed": True,
        },
    },
)
trade = tq.Trade.from_json(envelope)
```

## What is included

- **Rates and inflation:** RFR/OIS (`SOFR`, `ESTR`, `SONIA`, `TONA`, `SARON`,
  `CORRA`, `AONIA`, `SORA`, `HONIA`, `FR007`, `KOFR`), IBOR swaps, deposits,
  FRAs, STIR/bond futures, bonds/FRNs/asset swaps/repos, Bachelier and
  arbitrage-free SABR cubes, caplets, CMS, `HullWhite1F` / `G2PlusPlus` /
  `Cheyette` / `FMM` / `JarrowYildirim`, Bermudans, range accruals, snowballs,
  TARNs, and CPI swaps/bonds/caps
- **FX and cross-currency:** deliverable/NDF forwards and swaps, principal and
  MTM cross-currency swaps, multi-currency `CSA` discounting, `ATM`/`25RR`/`25BF`
  smile surfaces, `GarmanKohlhagen` / `Dupire` / `Heston` / `LSV`, vanillas,
  digitals, barriers, touches, DCIs, accumulators, TARFs, pivots, and KIKOs
- **Credit:** regional ISDA 2014 CDS, par/upfront survival curves, risky bonds,
  bond–CDS basis, credit-event settlement, dated indices, CDS options, Gaussian
  copula base correlation, CLNs, $k$-th-to-default baskets, and index tranches
- **Equity, commodities and hybrids:** index and single-stock forwards/futures,
  TRS, dividend swaps, discrete-dividend American PDE/tree options, SSVI,
  variance/dispersion swaps, autocallables, commodity seasonal/basis curves, LME
  prompts, APOs, Kirk spread options, Schwartz/Gibson–Schwartz models,
  volatility-target strategy indices, quanto/composite options, callable PRDCs,
  and convertible bonds
- **Risk, XVA and margin:** chained `Dual` delta and `Dual2` cross-gamma,
  historical/parametric/PCA/EWMA VaR & ES, Kupiec/Christoffersen backtests,
  `FRTB SBM`, `CVA`/`DVA`/`FVA`/`MVA`, Hull–White WWR CVA, `SA-CCR`, and
  `ISDA SIMM`

Every report prints 80 columns wide as plain text and renders as one
self-contained HTML page in light and dark themes. Every numerical method is
tested against QuantLib 1.44 or an independent reference implementation; the
[methods pages](https://github.com/sigmafieldlabs/tenorquant/tree/main/docs/methods)
define each contract. Wheels are published for Linux, macOS, and Windows.

## Documentation

[API and binding reference](https://github.com/sigmafieldlabs/tenorquant/blob/main/docs/reference/api.md) ·
[Data and schemas](https://github.com/sigmafieldlabs/tenorquant/blob/main/docs/data.md) ·
[Methods](https://github.com/sigmafieldlabs/tenorquant/tree/main/docs/methods) ·
[Performance](https://github.com/sigmafieldlabs/tenorquant/blob/main/docs/performance.md) ·
[Schema migration](https://github.com/sigmafieldlabs/tenorquant/blob/main/docs/reference/migration.md) ·
[Changelog](https://github.com/sigmafieldlabs/tenorquant/blob/main/CHANGELOG.md) ·
[Source and issues](https://github.com/sigmafieldlabs/tenorquant)

## Contributing and licence

Contributions are welcome: see
[CONTRIBUTING.md](https://github.com/sigmafieldlabs/tenorquant/blob/main/CONTRIBUTING.md).
TenorQuant is licensed under
[MIT](https://github.com/sigmafieldlabs/tenorquant/blob/main/LICENSE-MIT) or
[Apache-2.0](https://github.com/sigmafieldlabs/tenorquant/blob/main/LICENSE-APACHE),
at your option. It provides quantitative pricing and risk analysis tools only
and is not investment advice.
