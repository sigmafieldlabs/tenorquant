---
description: Install TenorQuant in Python, JavaScript or Rust, verify deterministic multi-currency calibration, and configure notebooks and browser workers.
---

# Install TenorQuant

TenorQuant is a single quantitative derivatives engine written in Rust, distributed as native
packages for Python, JavaScript/TypeScript (compiled to WebAssembly), and Rust. Every calculation —
calendar arithmetic, multi-stage curve and volatility calibration, exotic and scripted payoff
valuation, automatic-differentiation Greeks, day-over-day P&L explain, XVA, and regulatory initial
margin — executes in the same deterministic Rust core with zero duplicated financial math across
languages.

If you are joining a trading desk, risk team, or treasury group, you do not need a local Rust
toolchain to use TenorQuant from Python or JavaScript: pre-built wheels and WebAssembly bundles
ship for Linux, macOS, Windows, and browser runtimes.

## Install the package

These workbook guides accompany **TenorQuant 0.2.0**. Install the package for your environment:

| Language | Registry | Install command |
| --- | --- | --- |
| Python 3.10+ | PyPI | `pip install tenorquant==0.2.0` |
| JavaScript & TypeScript | npm | `npm install tenorquant@0.2.0` |
| Rust 1.88+ | crates.io | `cargo add tenorquant@0.2.0` |

In Python, TenorQuant has **zero mandatory runtime dependencies** — numeric sensitivity vectors and
discount-factor arrays return standard PEP 3118 `array('d')` buffers out of the box so the package
runs cleanly inside zero-dependency sandboxes and browser Pyodide environments. When `numpy` or
`pandas` is installed, TenorQuant automatically returns `numpy.ndarray` (`float64`) buffers and
accepts `DataFrame` quote tables:

```sh
pip install "tenorquant[pandas]==0.2.0"
```

In JavaScript, the `tenorquant` package includes full TypeScript declarations (`index.d.ts`,
`types.d.ts`, and `client.d.ts`), auto-initialises synchronously in Node.js 22+, and ships a
ready-made Web Worker client (`tenorquant/client.js`) for off-main-thread browser execution.

## Verify the engine with a live calibration check

On a derivatives desk, the most important sanity check after installing a pricing library is not
merely importing a module — it is verifying that market data hashes deterministically, curves
calibrate to zero benchmark residual, and basic no-arbitrage identities hold to machine precision.

Run the verification program below. It loads the bundled G10 cross-currency market snapshot as of
`2026-11-20`, calibrates `USD`, `EUR`, and `GBP` risk-free rate curves alongside spot FX, cross-
currency basis, and an ISDA credit survival curve, and verifies covered interest rate parity:

$$F(0, T) = S_0 \cdot \frac{P_{\text{base}}(0, T)}{P_{\text{quote}}(0, T)}$$

[verify.py](../../examples/install/verify.py)

Every line printed above agrees across Python, JavaScript, and Rust:

- **Content-addressed provenance (`quotes` & SHA-256 prefix):** TenorQuant hashes canonical market
  snapshots (`quotes.hash()`) so two analysts on different operating systems can confirm in one
  glance that they are pricing against identical close quotes and historical fixings.
- **Discount factor $P_{\text{USD}}(0, \text{5Y})$:** A value below $1.0$ reflects positive
  interest rates — the present value today of receiving one dollar on `2031-11-20`.
- **Covered interest parity check:** Because `EUR` interest rates in the sample snapshot are lower
  than `USD` interest rates ($P_{\text{EUR}} > P_{\text{USD}}$), the 1-year `EUR/USD` outright
  forward trades at a premium above spot (`forward > spot`), preventing riskless round-trip
  borrowing arbitrage.

> [!TIP]
> You can edit any Python or JavaScript example directly on this page and click **Run**. Try
> changing the query date from `2027-11-22` to `2031-11-20` in the editor above to see the 5-year
> `EUR/USD` forward and discount factors update live in your browser.

## Initialise in browsers and Jupyter notebooks

**Node.js** initialises the WebAssembly binary synchronously on `import`, so the JavaScript code
shown in every guide runs without boilerplate in Node scripts and tests. In a **browser bundle**
(Vite, Next.js, Webpack, or plain ES modules), call the default `init()` export once before using
the engine:

```js
import init, { datasets } from "tenorquant";

await init();
const quotes = datasets.usdRatesQuotes();
console.log(quotes.asOfDate(), quotes.len());
```

In **JupyterLab and VS Code notebooks**, every `Report` and valuation/risk outcome implements
`_repr_html_()`, rendering interactive light/dark HTML5 tearsheets with inline SVG curves,
volatility smiles, and tornado Greek ladders automatically when left as the final expression of a
cell.

## Try it live — Day-1 desk drills

1. **Inspect zero rates alongside discount factors:** Replace `discount_factor("USD", "2031-11-20")`
   (`discountFactor` in JavaScript) with `zero_rate("USD", "2031-11-20")` (`zeroRate` in
   JavaScript) and verify that $P(0, T) = \exp(-r \cdot T)$ under `ACT/365F` continuous
   compounding.
2. **Flip currency-pair orientation:** Query `fx_spot("GBPUSD")` and `discount_factor("GBP",
   "2027-11-22")`. Because `GBP` rates in this snapshot sit slightly above `USD` rates, confirm
   whether `GBP/USD` trades at a forward discount (`forward < spot`) or premium.

Continue to **How TenorQuant works** to learn the five core objects that power every pricing,
calibration, hedging, and risk workflow in this workbook.
