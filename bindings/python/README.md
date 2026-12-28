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
[book](https://sigmafieldlabs.github.io/tenorquant/reports/book.html) ·
[risk](https://sigmafieldlabs.github.io/tenorquant/reports/risk.html) ·
[explain](https://sigmafieldlabs.github.io/tenorquant/reports/explain.html) ·
[hybrids](https://sigmafieldlabs.github.io/tenorquant/reports/hybrids.html)

**Interactive courses and practitioner essays**, with runnable browser code
backed by TenorQuant:
[SigmaField Learn — Derivatives, Curves & Volatility](https://sigmafield.app/learn?utm_source=pypi&utm_medium=oss_readme&utm_campaign=tenorquant_readme) ·
[Library guides](https://sigmafield.app/libraries/tenorquant?utm_source=pypi&utm_medium=oss_readme&utm_campaign=tenorquant_readme) ·
[Engineering & Quant Blog](https://sigmafield.app/blog?utm_source=pypi&utm_medium=oss_readme&utm_campaign=tenorquant_readme)

## Curves, option chains and volatility surfaces

Calibrate a multi-stage market from shorthand quotes, option chains, and
fixings. Stages run in topological dependency order: domestic RFR curves first,
then FX spot, cross-currency collateral, and ISDA standard CDS survival curves,
followed by `EUR/USD` SABR and `SPX` SSVI implied-volatility surfaces.

```python
import tenorquant as tq

quotes = tq.Quotes.from_csv("2026-11-20", tq.datasets.file("quotes.csv"))

market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["3M", "6M", "1Y", "2Y", "5Y", "10Y"],
        },
        {
            "type": "rate_curve",
            "convention": "EUR.ESTR.OIS",
            "tenors": ["3M", "6M", "1Y", "2Y", "5Y", "10Y"],
        },
        {
            "type": "rate_curve",
            "convention": "GBP.SONIA.OIS",
            "tenors": ["1Y", "2Y", "5Y", "10Y"],
        },
        {
            "type": "rate_curve",
            "convention": "JPY.TONA.OIS",
            "tenors": ["1Y", "2Y", "5Y", "10Y"],
        },
        {"type": "fx_spot", "pair": "EURUSD"},
        {"type": "fx_spot", "pair": "GBPUSD"},
        {"type": "fx_spot", "pair": "USDJPY"},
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
        {
            "type": "fx_vol_surface",
            "pair": "EURUSD",
            "expiries": ["3M", "6M", "1Y"],
        },
        {"type": "equity_spot", "index": "SPX"},
        {
            "type": "equity_dividend_curve",
            "index": "SPX",
            "tenors": ["3M", "6M", "1Y"],
        },
        {
            "type": "equity_ssvi_surface",
            "contract_id": "CBOE.SPX.OPT",
            "expiries": ["H27", "M27", "Z27"],
            "strikes": [5500.0, 5900.0, 6300.0],
        },
    ],
)

market.report().show()
```

<a href="https://sigmafieldlabs.github.io/tenorquant/reports/calibration.html"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://sigmafieldlabs.github.io/tenorquant/images/calibration-dark.png">
  <img src="https://sigmafieldlabs.github.io/tenorquant/images/calibration-light.png" alt="The calibration report: multi-currency RFR zero curves, SPX SSVI option-chain smiles, EUR/USD SABR smiles, and stage convergence" width="760">
</picture></a>

Every workflow returns a `Report` (directly or on `result.report`):
`print(report)` prints a deterministic 80-column desk blotter, evaluating a
`Report` in Jupyter renders a self-contained light/dark HTML5 + inline SVG
tearsheet via `_repr_html_()`, and `tq.set_show_handler(fn)` routes `.show()`
inside Pyodide or custom web apps. Invalid inputs raise `tq.ValidationError`
carrying all field issues at once in `err.issues`.

## Multi-desk books, Greeks and P&L explain

Load a 20-trade multi-currency derivatives book from CSV — spanning Rates OIS
and swaptions, FX forwards and SABR options, cross-currency basis swaps, listed
`SPX` index options, and ISDA standard CDS — and report valuation, desk
exposure, chained quote Greeks, 99% Value-at-Risk, and day-over-day P&L
attribution:

```python
import tenorquant as tq

market = tq.datasets.calibrate_desk_market(tq.datasets.desk_quotes())
next_market = tq.datasets.calibrate_desk_market(tq.datasets.desk_next_quotes())

book = tq.Book.from_csv(tq.datasets.file("trades.csv"))
report = book.report(market, next_market, reporting_currency="USD")
report.show()
```

<a href="https://sigmafieldlabs.github.io/tenorquant/reports/book.html"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://sigmafieldlabs.github.io/tenorquant/images/book-dark.png">
  <img src="https://sigmafieldlabs.github.io/tenorquant/images/book-light.png" alt="The multi-desk book report: net present value, day-over-day P&L, DV01, vega, CS01, VaR, desk exposure, P&L waterfall, and top quote sensitivities" width="760">
</picture></a>

Behind the unified tearsheet, `book.valuation(market, reporting_currency="USD")`,
`book.risk(market, reporting_currency="USD", gamma=True)`, and
`book.explain(market, next_market, reporting_currency="USD", second_order=True)`
return typed outcomes (`risk.delta`, `risk.gamma`, `risk.total_cs01`,
`explain.total_pnl`, `explain.unexplained`). `tq.Trade.structured(...)`,
`tq.validate_payoff_dsl(...)`, `tq.compute_simm(...)`,
`tq.compute_wwr_cva(...)`, and `tq.validate_trade_import(...)` extend the same
surface to scripted payoffs, cross-asset hybrids (see the
[hybrids report](https://sigmafieldlabs.github.io/tenorquant/reports/hybrids.html)),
`ISDA SIMM`, Wrong-Way-Risk `CVA`, and `CDM` / `FpML 5.x` trade imports.

<details>
<summary>The trades.csv blotter format</summary>

```csv
id,type,instrument,term,notional,strike_or_rate,side,desk
USD-OIS-5Y,ois,USD.SOFR.OIS,5Y,25000000,0.0365,pay,Rates
USD-SWPT-1Yx5Y,swaption,USD.SOFR.OIS,1Yx5Y,15000000,0.0385,payer,Rates
EURUSD-CALL-6M,fx_option,EURUSD,6M,15000000,1.0850,call,FX & Basis
SPX-M27-5900C,index_option,CBOE.SPX.OPT,M27,22,5900.0,call,Equity Vol
ACME-CDS-5Y,cds,ACME.SNRFOR.USD.XR14,5Y,25000000,0.0100,buy,Credit
```

</details>

## What is included

- **Rates and inflation:** RFR/OIS (`SOFR`, `ESTR`, `SONIA`, `TONA`, `SARON`,
  `CORRA`, `AONIA`, `SORA`, `HONIA`, `FR007`, `KOFR`), IBOR swaps, bonds, STIR
  and bond futures, `ArbitrageFreeSabr`, swaption cubes, caps/floors, CMS,
  `HullWhite1F`, `G2PlusPlus`, `CheyetteModel`, `ForwardMarketModel`, Bermudans,
  callable bonds, range accruals, snowballs, TARNs, and CPI inflation products
- **FX and cross-currency:** deliverable/NDF forwards and swaps, MTM
  cross-currency swaps, multi-currency `CSA` discounting, `ATM`/`25RR`/`25BF`
  smile surfaces, `GarmanKohlhagenModel`, `DupireLocalVol`, `HestonModel`,
  `LocalStochasticVol`, barriers, touches, DCIs, accumulators, and TARFs
- **Credit:** regional ISDA 2014 CDS conventions, par/upfront survival curves,
  standard IMM CDS, risky bonds, credit indices, CDS options, one-factor
  Gaussian copula, base correlation, CLNs, $k$-th-to-default baskets, and
  synthetic index tranches
- **Equity, commodities and hybrids:** listed index and single-stock forwards,
  futures, discrete-dividend American options, SSVI surfaces, variance and
  dispersion swaps, autocallables, commodity seasonal/basis curves, APOs, spread
  options, `TwoCurrencyRatesFxModel` callable PRDCs, defaultable convertible
  bonds, quanto/composite trades, and cross-asset worst-ofs
- **Risk, XVA and margin:** chained analytical quote delta/gamma, historical and
  parametric VaR/ES, `FRTB SBM`, $T^*$-forward `ExposureCube` (`CVA`, `DVA`,
  `FVA`, `MVA`), Hull–White WWR CVA, BCBS 279 `SA-CCR`, `ISDA SIMM`, and
  `TradeEnvelope` / `CDM` / `FpML 5.x` interop

## Documentation

[Repository](https://github.com/sigmafieldlabs/tenorquant) ·
[API and binding reference](https://github.com/sigmafieldlabs/tenorquant/blob/main/docs/reference/api.md) ·
[Data and schemas](https://github.com/sigmafieldlabs/tenorquant/blob/main/docs/data.md) ·
[Methods](https://github.com/sigmafieldlabs/tenorquant/blob/main/docs/methods/README.md) ·
[Changelog](https://github.com/sigmafieldlabs/tenorquant/blob/main/CHANGELOG.md)

## Contributing and licence

Licensed under either of the
[Apache Licence, Version 2.0](https://github.com/sigmafieldlabs/tenorquant/blob/main/LICENSE-APACHE)
or the
[MIT Licence](https://github.com/sigmafieldlabs/tenorquant/blob/main/LICENSE-MIT),
at your option. TenorQuant provides quantitative pricing and risk analysis tools
only. It is not investment advice.
