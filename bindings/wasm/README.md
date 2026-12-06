<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/sigmafieldlabs/tenorquant/main/docs/assets/tenorquant-logo-dark.png">
  <img src="https://raw.githubusercontent.com/sigmafieldlabs/tenorquant/main/docs/assets/tenorquant-logo.png" alt="TenorQuant" width="420">
</picture>

[![npm](https://img.shields.io/npm/v/tenorquant)](https://www.npmjs.com/package/tenorquant)
[![CI](https://github.com/sigmafieldlabs/tenorquant/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/sigmafieldlabs/tenorquant/actions/workflows/ci.yml)
[![Licence](https://img.shields.io/badge/licence-MIT%20OR%20Apache--2.0-blue)](#contributing-and-licence)
[![Homepage](https://img.shields.io/badge/homepage-sigmafield.app-0b7a75)](https://sigmafield.app/libraries/tenorquant)

TenorQuant is a quantitative derivatives engine written in Rust, compiled here
to WebAssembly for browsers, Web Workers and Node.js, with full TypeScript
declarations included. It calibrates multi-currency curves, volatility surfaces
and credit survival curves to trading-desk conventions, prices linear and
structured derivatives across rates, FX, credit, equity, commodities and
hybrids, differentiates risk through every solver stage, attributes day-over-day
P&L, and computes XVA and regulatory margin.

```sh
npm install tenorquant
```

In Node.js the WebAssembly module initializes synchronously on import; in a
browser, import the default export too and call `await init()` once before using
the engine, or run everything off the main thread with `tenorquant/client.js`.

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

```js
import { Market, datasets } from "tenorquant";

const quotes = datasets.g10CrossCurrencyQuotes();

const market = Market.calibrate(quotes, {
  stages: [
    {
      type: "rate_curve",
      convention: "USD.SOFR.OIS",
      tenors: ["1Y", "2Y", "5Y"],
    },
    {
      type: "rate_curve",
      convention: "EUR.ESTR.OIS",
      tenors: ["1Y", "2Y", "5Y"],
    },
    {
      type: "rate_curve",
      convention: "GBP.SONIA.OIS",
      tenors: ["1Y", "2Y", "5Y"],
    },
    { type: "fx_spot", pair: "EURUSD" },
    { type: "fx_spot", pair: "GBPUSD" },
    {
      type: "xcs_curve",
      base_ois_convention: "GBP.SONIA.OIS",
      quote_ois_convention: "USD.SOFR.OIS",
      tenors: ["1Y", "2Y", "5Y"],
    },
    {
      type: "cds_curve",
      credit_id: "ACME.SNRFOR.USD.XR14",
      terms: ["1Y", "3Y", "5Y"],
      running_coupon: 0.01,
      recovery_rate: 0.4,
    },
  ],
});

const dates = "2027-11-20,2028-11-20,2031-11-20";
const dfs = market.discountFactorsBatch("USD", dates);
market.report().show();
```

<a href="https://sigmafieldlabs.github.io/tenorquant/reports/calibration.html"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://sigmafieldlabs.github.io/tenorquant/images/calibration-dark.png">
  <img src="https://sigmafieldlabs.github.io/tenorquant/images/calibration-light.png" alt="The calibration report: solved stages, curve discount factors, FX spots, and residual diagnostics" width="760">
</picture></a>

Batch curve queries and sensitivities cross the WebAssembly boundary directly as
`Float64Array` views (`dfs instanceof Float64Array`). Every report prints 80
columns wide via `` `${report}` `` / `report.toText()`, renders a self-contained
light/dark HTML5 + inline SVG page via `report.toHtml()`, and opens via
`report.show()` (in the default browser on Node.js, or inside a container
element `report.show(container)` in the DOM). WASM handles implement
`[Symbol.dispose]` (`using market = ...`) in addition to `.free()`.

## Multi-currency books, chained Greeks and P&L explain

Assemble trades across currencies and asset classes into an ordered `Book`,
value them in a reporting currency, differentiate analytical quote delta and
second-order cross-gamma (`Float64Array`) through the calibration chain, and
attribute end-of-day P&L between closes:

```js
import { Book, Trade, datasets } from "tenorquant";

const quotes = datasets.g10CrossCurrencyQuotes();
const nextQuotes = datasets.g10CrossCurrencyNextQuotes();

const market = datasets.calibrateG10Market(quotes);
const nextMarket = datasets.calibrateG10Market(nextQuotes);

const book = Book.fromTrades([
  Trade.ois("USD-OIS-5Y", "USD.SOFR.OIS", "5Y", {
    tradeDate: "2026-11-20",
    notional: 10_000_000,
    fixedRate: 0.039,
    payFixed: true,
    desk: "RATES",
  }),
  Trade.fxForward("EURUSD-FWD-6M", "EURUSD", "6M", {
    tradeDate: "2026-11-20",
    baseNotional: 3_000_000,
    fixedForward: 1.092,
    desk: "FX",
  }),
  Trade.rfrXcs("GBPUSD-XCS-2Y", "GBP.SONIA.OIS", "USD.SOFR.OIS", "2Y", {
    tradeDate: "2026-11-20",
    baseNotional: 4_000_000,
    initialFxRate: 1.262,
    baseSpread: -0.0009,
    payBase: false,
    desk: "FX",
  }),
  Trade.cds("ACME-CDS-5Y", "ACME.SNRFOR.USD.XR14", "2031-12-20", {
    tradeDate: "2026-11-20",
    notional: 5_000_000,
    coupon: 0.01,
    protectionBuyer: true,
    desk: "CREDIT",
  }),
]);

const valuation = book.valuation(market, "USD");
const risk = book.risk(market, { reportingCurrency: "USD", gamma: true });
const explain = book.explain(market, nextMarket, {
  reportingCurrency: "USD",
  secondOrder: true,
});

valuation.show();
risk.show();
explain.show();
```

<a href="https://sigmafieldlabs.github.io/tenorquant/reports/risk.html"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://sigmafieldlabs.github.io/tenorquant/images/risk-dark.png">
  <img src="https://sigmafieldlabs.github.io/tenorquant/images/risk-light.png" alt="The book risk report: total PV, quote delta ladder across currencies and stages, credit CS01, and jump-to-default" width="760">
</picture></a>

<a href="https://sigmafieldlabs.github.io/tenorquant/reports/explain.html"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://sigmafieldlabs.github.io/tenorquant/images/explain-dark.png">
  <img src="https://sigmafieldlabs.github.io/tenorquant/images/explain-light.png" alt="The P&L explain report: carry, first-order quote attribution, second-order cross-gamma, and unexplained residual" width="760">
</picture></a>

`risk.delta` (`length === N`) and `risk.gamma` (`length === N * N`, row-major
over `risk.quoteKeys`) are `Float64Array` buffers ready for charting or matrix
operations without JSON number-array overhead.

## Structured payoffs and cross-asset hybrids

Validate causal scripted payoffs with static no-lookahead checks, or price
structured and hybrid templates — such as a callable `USD/JPY` Power Reverse
Dual Currency note under a two-currency Hull–White + FX model — through
`Trade.structured`:

```js
import { Market, Trade, datasets, validatePayoffDsl } from "tenorquant";

const payoff = validatePayoffDsl(`
  payoff "QUANTO_NKY_CALL" currency USD collateral USD {
    event 2027-11-19 {
      let s = observe("QUANTO.NKY.USD", 2027-11-19);
      pay max(s - 38000.0, 0.0) * 10.0 USD on 2027-11-22;
    }
  }
`);

const quotes = datasets.hybridCrossAssetQuotes();
const market = Market.calibrate(quotes, {
  allowProvisional: true,
  stages: [
    {
      type: "rate_curve",
      convention: "USD.SOFR.OIS",
      tenors: ["1Y", "2Y", "5Y"],
    },
    {
      type: "rate_curve",
      convention: "EUR.ESTR.OIS",
      tenors: ["1Y", "2Y", "5Y"],
    },
    {
      type: "rate_curve",
      convention: "JPY.TONA.OIS",
      tenors: ["1Y", "2Y", "5Y"],
    },
    { type: "fx_spot", pair: "EURUSD" },
    { type: "fx_spot", pair: "USDJPY" },
    { type: "equity_spot", index: "AAPL" },
    {
      type: "cds_curve",
      credit_id: "ACME.SNRFOR.USD.XR14",
      terms: ["1Y", "3Y", "5Y"],
      running_coupon: 0.01,
      recovery_rate: 0.4,
    },
  ],
});

const prdc = Trade.structured(
  {
    schema_version: 1,
    trade_id: "USDJPY-PRDC-3Y",
    product_category: "prdc",
    setup: {
      schema_version: 1,
      name: "desk-hybrids",
      category_assignments: {
        prdc: {
          model_id: "HYB.USDJPY.2CHW",
          engine: {
            engine: "monte_carlo",
            paths: 1024,
            seed: 42,
            quasi_random: false,
            antithetic: true,
            brownian_bridge: false,
          },
        },
      },
      trade_overrides: {},
    },
    spec: {
      type: "callable_prdc",
      pair: "USDJPY",
      notional: 100_000_000,
      initial_fx: 150.0,
      foreign_gearing: 0.08,
      domestic_deduction: 0.04,
      coupon_cap: 0.1,
      coupon_dates: ["2027-11-22", "2028-11-20", "2029-11-20"],
      accruals: [1.0, 1.0, 1.0],
      callable_from_index: 1,
    },
  },
  [
    {
      schema_version: 1,
      id: "HYB.USDJPY.2CHW",
      spec: {
        type: "two_currency_rates_fx",
        pair: "USDJPY",
        a_dom: 0.03,
        sigma_dom: 0.007,
        a_for: 0.05,
        sigma_for: 0.01,
        sigma_fx: 0.11,
        rho_df: 0.25,
        rho_dx: -0.3,
        rho_fx: -0.2,
      },
    },
  ],
);

prdc.valuation(market).show();
```

<a href="https://sigmafieldlabs.github.io/tenorquant/reports/hybrids.html"><picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://sigmafieldlabs.github.io/tenorquant/images/hybrids-dark.png">
  <img src="https://sigmafieldlabs.github.io/tenorquant/images/hybrids-light.png" alt="The convertible bond risk report: fair value and joint equity, rate, and ISDA credit quote sensitivities" width="760">
</picture></a>

## Wrong-Way-Risk CVA, ISDA SIMM and trade interop

Compute `CRIF`-based `ISDA SIMM` initial margin, Hull–White (2012)
hazard-exposure Wrong-Way-Risk `CVA`, and zero-booking trade imports from
`CDM`, `FpML 5.x`, or canonical `TradeEnvelope` JSON:

```js
import {
  Trade,
  computeSimm,
  computeWwrCva,
  validateTradeImport,
} from "tenorquant";

const simmUsd = computeSimm({
  schema_version: 1,
  portfolio_id: "NETTING.SET.01",
  calculation_currency: "USD",
  records: [
    {
      trade_id: "IRS-USD-5Y",
      risk_type: "Risk_IRCurve",
      qualifier: "USD",
      bucket: "USD",
      label1: "5Y",
      label2: "OIS",
      amount_usd: 4500,
    },
    {
      trade_id: "FX-EURUSD-6M",
      risk_type: "Risk_FX",
      qualifier: "EUR",
      bucket: "EUR",
      label1: "",
      label2: "",
      amount_usd: -12000,
    },
  ],
});

const wwr = computeWwrCva({
  times: [1.0, 2.0, 3.0],
  exposures: [
    [1.25, 1.8, 2.1],
    [0.45, 0.7, 0.9],
    [2.1, 2.95, 3.4],
    [0.1, 0.15, 0.2],
  ],
  discount_factors: [0.960789, 0.923116, 0.88692],
  market_survival_probabilities: [0.980199, 0.960789, 0.941765],
  lgd: 0.6,
  wwr_slope_b: 0.35,
});

const envelope = validateTradeImport("cdm", {
  tradeId: "CDM-SOFR-5Y",
  payout: {
    payoutType: "interestRateSwap",
    convention: "USD.SOFR.OIS",
    tenor: "5Y",
    notional: 10_000_000,
    fixedRate: 0.04,
    payFixed: true,
  },
});
const trade = Trade.fromJson(envelope);
```

## Off the main thread

`tenorquant/client.js` runs all calibrations, Monte Carlo simulations, and
portfolio Greeks inside `tenorquant/worker.js` (Web Worker in browsers,
`node:worker_threads` in Node.js), transferring `delta` and `gamma` buffers as
`Float64Array` and propagating structured multi-issue `ValidationError`s across
the worker boundary:

```ts
import { TenorQuantWorkerClient, ValidationError } from "tenorquant/client.js";
import type { BookEnvelope, MarketSpec } from "tenorquant/types";

const client = await TenorQuantWorkerClient.create(
  new URL("tenorquant/worker.js", import.meta.url),
);

const marketSpec: MarketSpec = {
  schema_version: 1,
  allow_provisional: false,
  stages: [
    {
      type: "rate_curve",
      convention: "USD.SOFR.OIS",
      tenors: ["1Y", "2Y", "5Y"],
    },
  ],
};

const book: BookEnvelope = {
  schema_version: 1,
  trades: [
    {
      schema_version: 1,
      trade_id: "WORKER-OIS-5Y",
      quantity: 1,
      metadata: {},
      payload: {
        type: "ois",
        convention: "USD.SOFR.OIS",
        tenor: "5Y",
        notional: 10_000_000,
        fixed_rate: 0.04,
        pay_fixed: true,
      },
    },
  ],
};

try {
  const risk = await client.calibrateAndRiskBook({
    quotes: {
      asOf: "2026-11-20",
      pairs: {
        "USD.SOFR.OIS:1Y": 0.0425,
        "USD.SOFR.OIS:2Y": 0.041,
        "USD.SOFR.OIS:5Y": 0.0395,
      },
    },
    marketSpec,
    book,
    reportingCurrency: "USD",
    gamma: true,
  });
  // risk.delta and risk.gamma are Float64Array; risk.reportHtml has the page
} catch (err) {
  if (err instanceof ValidationError) {
    console.error(err.issues); // [{ path, message }, ...]
  }
} finally {
  await client.terminate();
}
```

When writing your own worker directly against `tenorquant`, install a custom
display callback with `setShowHandler` so `.show()` forwards HTML back to the
main thread:

```ts
import init, { datasets, setShowHandler } from "tenorquant";

await init();
setShowHandler((html) => postMessage({ reportHtml: html }));
const quotes = datasets.g10CrossCurrencyQuotes();
datasets.calibrateG10Market(quotes).report().show();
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

Generated TypeScript interfaces and `"type"`-tagged unions for all 25 persisted
schemas are exported from `tenorquant/types`.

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
