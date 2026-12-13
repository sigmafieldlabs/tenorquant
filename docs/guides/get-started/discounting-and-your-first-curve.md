---
description: Understand discount factors, zero rates, forward rates and curve interpolation, and bootstrap your first USD SOFR OIS yield curve from market swap quotes.
numbers: [1, 100]
---

# Discounting and your first curve

Every derivative price is the expected present value of future cashflows. Before any option model,
credit copula, or Monte Carlo simulation can run, the desk needs a **discount curve** $P(0, T)$:
the value today ($t = 0$) of receiving one unit of risk-free cash on date $T$.

## Discount factors, zero rates and forward rates

Three equivalent representations appear constantly on a rates desk:

1. **Discount factor $P(0, T) \in (0, 1]$ (in positive-rate markets):** The price today of a
   zero-coupon bond paying $1$ at $T$, anchored at $P(0, 0) = 1$. Present value is linear in
   discount factors:

   $$\text{PV} = \sum_{i=1}^{n} c_i \, P(0, T_i)$$

2. **Continuously compounded zero rate $z(0, T)$:** Defined for year fraction $\tau = \alpha(0, T)$
   by:

   $$P(0, T) = e^{-z(0, T)\,\tau} \iff z(0, T) = -\frac{\ln P(0, T)}{\tau}$$

3. **Simple money-market forward rate $F(0; T_1, T_2)$:** The fair interest rate locked in today
   over a future accrual period $[T_1, T_2)$ with day-count fraction $\delta = \alpha(T_1, T_2)$.
   By a classic no-arbitrage replication argument (buy $P(0, T_1)$ units of the $T_2$ bond and sell
   one unit of the $T_1$ bond):

   $$1 + \delta \, F(0; T_1, T_2) = \frac{P(0, T_1)}{P(0, T_2)} \implies F(0; T_1, T_2) = \frac{1}{\delta}\left(\frac{P(0, T_1)}{P(0, T_2)} - 1\right)$$

## Bootstrapping a `USD.SOFR.OIS` curve from market quotes

In liquid G10 markets, zero-coupon bonds do not trade across every maturity out to 30 or 50 years.
Instead, brokers quote **par Overnight Indexed Swap (`OIS`) rates** — the fixed coupon rate $K_m$
at which a new swap of maturity $T_m$ (`3M`, `6M`, `1Y`, `2Y`, `5Y`, `10Y`) has zero net present
value today:

$$\underbrace{P(0, T_{\text{eff}}) - P(0, T_m)}_{\text{PV of compounded floating RFR leg}} - \underbrace{K_m \sum_{j=1}^{m} \alpha_j \, P(0, T_j)}_{\text{PV of fixed coupon leg}} = 0$$

TenorQuant solves this nonlinear system simultaneously across all benchmark tenors using damped
Gauss–Newton / Levenberg–Marquardt optimisation over analytical `Dual` Jacobians, driving every
benchmark swap residual below $10^{-12}$.

Run the program below to calibrate a six-pillar `USD.SOFR.OIS` curve from scratch, display its
calibration report and SVG zero-rate chart, and verify that repricing the 5-year benchmark OIS
recovers the exact input quote (`3.8800%`):

[bootstrap-sofr.py](../../examples/discounting-and-your-first-curve/bootstrap-sofr.py)

Inspect the output and tearsheet chart:

- **Inverted-to-upward curve shape:** Short-end SOFR quotes (`4.30%` at `3M`, `4.18%` at `6M`) sit
  above the belly (`3.88%` at `5Y`), pricing expected central-bank rate cuts over the first two
  years before term premium lifts the `10Y` pillar back to `4.02%`.
- **Exact benchmark repricing:** Evaluating an un-struck 5-year OIS on the calibrated `Market`
  returns `par = 3.8800%` — confirming to sub-hundredth-of-a-basis-point accuracy that the curve
  reprices its calibration instruments.

## Why curve interpolation matters (`LogLinear` vs `MonotoneConvex`)

Calibration pins down discount factors only at the benchmark pillar dates (`3M`, `6M`, `1Y`, `2Y`,
`5Y`, `10Y`). Off-pillar coupons and forward-starting trades depend on **how the curve interpolates
between pillars**:

- **`LogLinear` on discount factors (piecewise-flat instantaneous forwards):** Fast, positive
  discount factors, and strictly local bucketed sensitivities — moving the `5Y` quote affects only
  periods neighbouring `5Y`. However, instantaneous forward rates jump discontinuously at every
  pillar node.
- **`MonotoneConvex` (Hagan–West four-zone spline):** Constructs smooth, continuous forward curves
  that preserve positivity and prevent artificial锯tooth oscillations when a single quote pillar is
  bumped, at the cost of slight sensitivity coupling into adjacent buckets.

Compare both interpolation methods on an off-pillar forward rate (`3Y` into `4Y`, i.e., `2029-11-20`
to `2030-11-20`, sitting squarely between the `2Y` and `5Y` pillars):

[interpolation-compare.py](../../examples/discounting-and-your-first-curve/interpolation-compare.py)

> [!TIP]
> Flow swap desks often prefer `LogLinear` when hedging pillar-by-pillar because `DV01` stays
> tightly localized to the two bracketing benchmark tenors. Relative-value and forward-swap desks
> prefer `MonotoneConvex` because 1-month forward strips do not exhibit artificial kinks across
> pillar dates.

## Try it live — Day-1 desk drills

1. **Steepen the curve:** In `bootstrap-sofr.py`, raise `"USD.SOFR.OIS:10Y"` from `0.0402` to
   `0.0450` and click **Run**. Watch the `5Y -> 10Y` forward rate jump higher than `4.50%` (why?
   Because the 10-year zero rate is the average of the first 5 years at $\sim 3.88\%$ and the
   second 5 years — so the `5Y5Y` forward must exceed `5.10%` to pull the 10-year average up to
   `4.50%`!).
2. **Test a flat curve identity:** Set all six `USD.SOFR.OIS` quotes to `0.0400` and observe why the
   continuous `ACT/365F` zero rate prints slightly higher than `4.00%` (remember `ACT/360` annual
   compounding vs `ACT/365F` continuous compounding from the previous chapter!).

Next, **Your first trade and book** puts your calibrated curves to work pricing off-market swaps,
converting foreign-currency trades, and aggregating a multi-desk trading book.
