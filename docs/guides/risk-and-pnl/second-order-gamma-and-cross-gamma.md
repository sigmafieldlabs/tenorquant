---
description: Compute exact analytical quote Gamma, Vanna, Volga, and cross-asset Hessians via Dual2 hyper-dual chained AAD, and explain large multi-factor market moves with second-order Taylor quadratic expansions.
numbers: [1, 1.104, 2, 2.76, 25, 50, 96, 300, 14700, 21156]
---

# Measure second-order gamma and cross-gamma

First-order quote delta $\Delta_i = \partial V / \partial q_i$ approximates a portfolio's value
surface by a flat tangent hyperplane at today's market snapshot. Over a quiet `1 bp` market drift,
that tangent plane is virtually exact. Over an FOMC rate surprise (`+50 bps` across `USD.SOFR.OIS`)
paired with a `300`-pip (`+0.0300`, or `+2.76%`) `EUR/USD` spot jump, the portfolio's deltas shift
substantially *during* the move — creating **convexity P&L** that linear delta misses completely.

## `Dual2` hyper-dual Hessians through chained calibration

Computing an $M \times M$ full quote Hessian $\Gamma_{ij} = \mathrm{d}^2 V / (\mathrm{d}q_i\,\mathrm{d}q_j)$
by finite-difference bump-and-recalibrate requires $O(M^2)$ full market calibrations (over `1,500`
solver runs for a `55`-quote market!) and suffers severe $1 / h^2$ second-difference round-off noise.

When you pass `gamma=True` (`{ gamma: true }` in JavaScript, `RiskOptions::new().with_gamma(true)` in
Rust), TenorQuant lifts valuation and calibration residuals onto second-order **`Dual2` hyper-dual
scalars** ([second-order Hessian chaining](../../methods/market-risk.md)) and applies the second-order
Implicit Function Theorem to $G(\theta(q), q) \equiv 0$:

$$\frac{\mathrm{d}^2 V}{\mathrm{d}q^2} = \left(\frac{\mathrm{d}\theta}{\mathrm{d}q}\right)^{\!\top} \frac{\partial^2 V}{\partial \theta^2} \left(\frac{\mathrm{d}\theta}{\mathrm{d}q}\right) + \sum_{m=1}^{M} \frac{\partial V}{\partial \theta_m}\,\frac{\mathrm{d}^2 \theta_m}{\mathrm{d}q^2}$$

> [!WARNING]
> **Never drop the calibration curvature term ($\sum_m \frac{\partial V}{\partial \theta_m}\frac{\mathrm{d}^2\theta_m}{\mathrm{d}q^2}$):**
> Even a "linear" fixed-for-floating swap is nonlinear in par swap rates because discount factors
> $P(0, T) \approx e^{-r T}$ curve upward as rates change, and `SABR` parameters $(\alpha, \rho, \nu)$
> map nonlinearly from screen `ATM` / `25RR` / `25BF` quotes. Differentiating the trade Hessian
> $\partial^2 V / \partial \theta^2$ while treating $\theta(q)$ as locally linear omits the second
> term above and misstates both swap convexity and smile vanna/volga
> ([solver-chain second derivatives](../../methods/calibration-and-solver-chains.md))!

## Diagonal convexity vs off-diagonal cross-gamma (Vanna & rate–FX coupling)

Every entry of TenorQuant's quote gamma matrix `risk.gamma` is reported in basis-point-squared units
(`PV / (+1 bp)^2`, where `+1 bp = +0.0001` raw quote units):

- **Diagonal entries ($\Gamma_{ii}$):** Measure single-quote curvature — option spot gamma
  (`FX.SPOT:EURUSD`), volatility convexity / **volga** (`FXOPT:EURUSD:1Y:ATM`), and fixed-income
  duration convexity (`USD.SOFR.OIS:10Y`). Notice that a **fixed-rate receiver swap** (long bond
  duration) enjoys **positive** rate gamma: as yields rise, its negative DV01 shrinks in magnitude;
  as yields fall, its duration expands!
- **Off-diagonal entries ($\Gamma_{ij}, i \ne j$):** Measure how **quote $i$'s delta changes when
  quote $j$ moves**:
  - **Vanna ($\partial^2 V / \partial S\,\partial \sigma_{\text{ATM}}$):** For an OTM call
    (`K = 1.1300` above the `~1.104` `1Y` forward), higher implied volatility pushes the call closer
    to `50`-delta, **increasing** its `FX.SPOT:EURUSD` delta ($\Gamma_{S, \sigma} > 0$).
  - **Rate–FX cross-gamma ($\partial^2 V / \partial S\,\partial r_{\text{USD}}$):** Higher `USD`
    `SOFR` rates lift the `1Y` `EUR/USD` forward $F = S_0 P_{\text{EUR}} / P_{\text{USD}}$, pulling
    the `1.1300` call further into the money and raising its spot FX delta!

Run the script below on a `25,000,000 EUR` `1Y` `1.1300` `EUR/USD` call option paired with a
`$25,000,000` `10Y` `USD.SOFR.OIS` par receiver swap:

[option-and-swap-convexity.py](../../examples/second-order-gamma-and-cross-gamma/option-and-swap-convexity.py)

Check the back-of-the-envelope magnitudes on both diagonal and off-diagonal terms:

- **Positive convexity on both legs:** `USD.SOFR.OIS:10Y` carries **`+11.7601 USD/bp^2`** (over a
  `+50 bp` sell-off, $\frac{1}{2} \times 11.7601 \times 50^2 \approx +\$14,700$ of favorable receiver
  convexity cushion!), while `FX.SPOT:EURUSD` carries **`+1.3219 USD/bp^2`** of long-call FX gamma.
- **Large positive Vanna & rate–FX cross-gamma:** `FX.SPOT:EURUSD x FXOPT:EURUSD:1Y:ATM` (`+0.2977
  USD/bp^2`) and `FX.SPOT:EURUSD x USD.SOFR.OIS:1Y` (`+1.4104 USD/bp^2`) confirm that a simultaneous
  `USD` rate hike and `EUR/USD` spot rally compound each other's delta!

## Second-order Taylor P&L prediction under large joint shocks

For any vector of quote shifts $\delta q = \Delta q \times 10^4$ (expressed in basis points of `1e-4`),
the second-order multivariate Taylor expansion around the base market is
([Taylor P&L attribution](../../methods/portfolio-and-pnl.md)):

$$\Delta V(\delta q) \approx \underbrace{\sum_{i=1}^{M} \Delta_i\,\delta q_i}_{\text{1st-order Delta}} + \underbrace{\frac{1}{2}\sum_{i=1}^{M} \Gamma_{ii}\,\delta q_i^2}_{\text{Diagonal Gamma}} + \underbrace{\sum_{1 \le i < j \le M} \Gamma_{ij}\,\delta q_i\,\delta q_j}_{\text{Off-diagonal Cross-Gamma}}$$

> [!TIP]
> **Don't forget the factor of `2` on symmetric off-diagonal pairs!** Because $\Gamma_{ij} = \Gamma_{ji}$,
> summing $\frac{1}{2}\sum_{i=1}^M \sum_{j=1}^M \Gamma_{ij}\,\delta q_i\,\delta q_j$ automatically
> counts both $(i, j)$ and $(j, i)$, contributing $\Gamma_{ij}\,\delta q_i\,\delta q_j$ per distinct
> pair. Under a `+50 bp` `USD` rate move ($\delta q_r = 50$) and `+300 bp` `EUR/USD` jump
> ($\delta q_S = 300$), the single pair `FX.SPOT:EURUSD x USD.SOFR.OIS:1Y` (`+1.4104`) adds
> $1.4104 \times 300 \times 50 \approx +\$21,156$ of cross-gamma P&L!

Test that exact joint shock (`+50 bps` parallel `USD.SOFR.OIS` + `+0.0300` on `FX.SPOT:EURUSD`)
against full market recalibration and revaluation:

[taylor-quadratic-prediction.py](../../examples/second-order-gamma-and-cross-gamma/taylor-quadratic-prediction.py)

Look at the progressive collapse in unexplained P&L residual:

- **1st-order Delta only (`-664,720.30 USD` vs `-560,599.10 USD` exact):** Linear delta overstates
  the portfolio loss by **`+104,121.20 USD`** because it ignores positive option and swap convexity.
- **Adding Diagonal Gamma only (`-588,907.77 USD`):** Captures single-factor spot and rate curvature,
  cutting the error from `+$104.1k` to **`+28,308.67 USD`**, but still misses the rate–FX interaction.
- **Full `Dual2` Cross-Gamma matrix (`-556,402.57 USD`):** Incorporates off-diagonal cross-gammas,
  shrinking the residual error `25x` down to **`-4,196.53 USD`** (`96%` of the entire nonlinear P&L,
  with only third-order cubic skewness/speed remaining!).

## Try it live — Day-1 desk drills

1. **Flip long convexity to short convexity:** In `option-and-swap-convexity.py`, change
   `pay_fixed=False` to `pay_fixed=True` on `USD-OIS-10Y` (or set `quantity=-1.0` on
   `EURUSD-CALL-1Y`) and observe diagonal gamma turn negative.
2. **Test Vanna under a spot + volatility spike:** In `taylor-quadratic-prediction.py`, add
   `shocked["FXOPT:EURUSD:1Y:ATM"] += 0.0200` (`+200 bps` = `+2` vol pts) alongside the `+300 bp` FX
   spot move and watch `FX.SPOT x FXOPT:ATM` Vanna drive tens of thousands of dollars of cross-gamma
   gain that diagonal gamma alone misses!
