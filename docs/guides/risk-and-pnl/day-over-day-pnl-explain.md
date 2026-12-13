---
description: Reconcile overnight multi-currency book P&L into carry and roll-down, realized fixings, first-order quote deltas, and second-order Dual2 gamma/cross-gamma, and generate unified EOD desk tearsheets.
numbers: [1, 2, 66.5, 0.7]
---

# Day-over-day P&L explain

Every evening after market close, product controllers and desk quants run the single most important
diagnostic check on an investment-bank derivatives floor: **End-of-Day (`EOD`) P&L Attribution
(`P&L Explain`)**.

Why is `P&L Explain` the ultimate truth test of a pricing and risk engine?

Because **actual `P&L`** ($\Delta V_{\text{actual}} = V(T_1, q_1) - V(T_0, q_0)$) comes from full
recalibration and full trade revaluation on today's closing snapshot, whereas **predicted `P&L`**
comes from *yesterday's* ex-ante Greeks ($\Delta, \Gamma$) multiplied by today's observed quote
moves $\Delta q = q_1 - q_0$! If your Greeks omitted a cross-stage Jacobian link, detached an `AAD`
variable, or missed afixing reset, the **unexplained `P&L` residual** spikes — immediately alerting
risk management before the desk trades another day with broken hedges!

## The second-order multi-stage Taylor attribution identity

Between yesterday's close $(T_0, q_0)$ and today's close $(T_1, q_1)$, `Book.explain` decomposes
total reporting-currency `P&L` into four transparent buckets:

$$\Delta V_{\text{actual}} = \underbrace{\bigl[V(T_1, q_0; \mathcal{F}_1) - V(T_0, q_0; \mathcal{F}_0)\bigr]}_{\text{Carry, Roll-Down \& Realized Fixings}} + \underbrace{\sum_{i} \frac{\partial V}{\partial q_i}\,\Delta q_i}_{\text{1st-Order Delta / Vega / CS01}} + \underbrace{\frac{1}{2}\sum_{i,j} \frac{\partial^2 V}{\partial q_i \partial q_j}\,\Delta q_i\,\Delta q_j}_{\text{2nd-Order Gamma \& Cross-Gamma}} + \varepsilon_{\text{unexplained}}$$

Look carefully at the order of operations:

1. **Time aging & realized fixings (`Carry & roll`):** First, roll the valuation clock from $T_0$ to
   $T_1$ while holding market quotes frozen at $q_0$ and applying any newly published overnight RFR,
   CPI, FX, or commodity fixings ($\mathcal{F}_1$).
2. **First-order quote moves (`second_order = False`):** Multiply chained `AAD` quote sensitivities
   $\partial V / \partial q_i$ (`USD / +1 bp`) by each quote's observed basis-point move $\Delta q_i$.
3. **Second-order convexity & cross-gamma (`second_order = True`):** Add the full `Dual2` quadratic
   form $\tfrac{1}{2}\Delta q^\top \Gamma \Delta q$, capturing option gamma, bond/swap duration
   convexity, vanna ($\Delta S \cdot \Delta \sigma$), and multi-currency FX-translation cross-terms!

Run both first-order and second-order `P&L Explain` across TenorQuant's full cross-asset
`desk_book()` from `desk_quotes()` ($T_0$) to `desk_next_quotes()` ($T_1$):

[first-vs-second-order-explain.py](../../examples/day-over-day-pnl-explain/first-vs-second-order-explain.py)

Look at how clean that reconciliation is across rates, FX, equity options, and credit:

- **Headline `P&L` & Carry (`+567,899.23 USD` total, `-27,052.56 USD` carry & roll):** Across `4`
  applied overnight fixings and `44` moving market quotes, `FX.SPOT:EURUSD` (`+$124,383`),
  `USD.SOFR.OIS:5Y` (`+$123,955`), `USD.SOFR.OIS:10Y` (`−$110,717` curve twist!), `EQ.FWD:SPX:6M`
  (`+$95,551`), and `CDS.ACME...:5Y` (`+$78,166`) drive **`+$590,934`** of risk-explained `P&L`.
- **`66.5%` unexplained residual compression via `Dual2` Gamma:** With first-order deltas alone
  (`second_order = False`), non-linear option curvature and large curve moves leave
  **`+12,000.81 USD`** unexplained. Turning on `second_order = True` drops the unexplained residual
  by two-thirds down to **`+4,018.09 USD`** — just **`0.7%` of total `P&L`** (well inside the strict
  `< 2%–5%` institutional product-control sign-off threshold!).

## One-call unified EOD desk tearsheet (`Book.report`)

In daily production, risk managers and desk heads want **positions, native vs reporting-currency PV,
desk subtotals, `DV01` / `Vega` / `CS01`, diagonal `Gamma`, `99%` `1`-day `VaR`, and day-over-day
`P&L` attribution** compiled into a single auditable tearsheet (`80`-column plain text for logs/CLI
plus self-contained light/dark HTML5 + inline SVG via `.show()` / `.to_html()`).

Pass both `mkt0` and `next_market = mkt1` into `book.report(...)` on the 5-trade G10 multi-desk book:

[eod-book-tearsheet-report.py](../../examples/day-over-day-pnl-explain/eod-book-tearsheet-report.py)

Every section of an institutional EOD flash report appears in one deterministic call:

- **Executive KPI strip:** Net PV (`$48,051`), Day-over-day `P&L` (`+$72,469`), `Rates DV01`
  (`+$2,464/bp`), `Credit CS01` (`+$1,318/bp`), and `Value at risk, 99%, 1d` (`$77,517`).
- **Desk concentration table:** Aggregates trade counts, Gross PV, Net PV, and Gross Share across
  `RATES` (`57.9%`), `CREDIT` (`23.3%`), and `FX` (`18.8%`).
- **Joint Quote Sensitivities, Convexity & 1st-Order `P&L` table** followed by the **trade-by-trade
  multi-currency Positions Blotter** (`€4,896` native `EUR-OIS-2Y` translated automatically to
  `$5,312 USD` alongside `+$3,173` overnight MTM change!).

## Try it live — Day-1 desk drills

1. **Change reporting currency to `EUR` or `GBP`:** In `eod-book-tearsheet-report.py`, switch
   `reporting_currency="USD"` to `"EUR"` and observe how cross-currency FX translation P&L between
   $T_0$ and $T_1$ is automatically incorporated into every position's MTM change!
2. **Single-day snapshot mode:** Call `book.report(mkt0)` without `next_market` whenever you want an
   intraday pre-trade valuation, risk, convexity, and `VaR` blotter without overnight attribution.

See [Portfolio and P&L](../../methods/portfolio-and-pnl.md) for waterfall vs parallel Taylor
attribution orders and FX-translation cross-gamma formulas. Next, **XVA, margin and strategies**
moves from desk market risk into counterparty `CVA`/`DVA`/`FVA`, Wrong-Way Risk, regulatory `SA-CCR` /
`ISDA SIMM` / `FRTB` capital, and `QIS` systematic replication.
