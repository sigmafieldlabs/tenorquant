---
description: Simulate forward-measure Expected Positive and Negative Exposure cubes, value bilateral CVA, DVA, and asymmetric FVA across maturity-mismatched netting sets, and price Hull-White Wrong-Way-Risk CVA.
numbers: [1, 2, 5, 10, 13.5, 45.5, 78.1]
---

# XVA and Wrong-Way-Risk CVA

Before `2008`, most front-office derivatives desks priced uncollateralized corporate swaps off a
single risk-free curve and treated counterparty credit as an afterthought managed by static credit
lines. Today, every major dealer runs a centralized **`XVA` Desk** that prices, hedges, and charges
the economic cost of **counterparty default (`CVA` / `DVA`)** and **uncollateralized treasury
funding (`FCA` / `FBA` = `FVA`)** at the ISDA netting-set level.

## Exposure profiles (`EE`, `Disc EPE`, `Disc ENE`) & Bilateral `XVA`

Why must `XVA` always be simulated on a **netting set (`Book`)** rather than trade by trade? Because
under an ISDA Master Agreement, positive and negative trade values offset upon default:

$$E^+(t) = \max\!\Bigl(\sum_{j \in \text{NS}} V_j(t) - C(t),\; 0\Bigr), \qquad E^-(t) = \max\!\Bigl(C(t) - \sum_{j \in \text{NS}} V_j(t),\; 0\Bigr)$$

Under a simulated risk-neutral numeraire $N(t)$ (`HullWhite1F` Sobol + Brownian-bridge paths),
**Discounted Expected Positive Exposure** $\text{DiscEPE}(t) = \mathbb{E}[E^+(t)/N(t)]$ and
**Discounted Expected Negative Exposure** $\text{DiscENE}(t) = \mathbb{E}[E^-(t)/N(t)]$ feed the
three core `XVA` valuation integrals:

$$
\begin{aligned}
\text{BCVA} &= (1 - R_C)\int_0^T \text{DiscEPE}(t)\,Q_B(0, t)\,\bigl(-\text{d}Q_C(0, t)\bigr) \\
\text{BDVA} &= (1 - R_B)\int_0^T \text{DiscENE}(t)\,Q_C(0, t)\,\bigl(-\text{d}Q_B(0, t)\bigr) \\
\text{FVA} &= \underbrace{\int_0^T s_{\text{borrow}}\,\text{DiscEPE}(t)\,Q_C(0, t)Q_B(0, t)\,\text{d}t}_{\text{FCA (Funding Cost)}} - \underbrace{\int_0^T s_{\text{lend}}\,\text{DiscENE}(t)\,Q_C(0, t)Q_B(0, t)\,\text{d}t}_{\text{FBA (Funding Benefit)}}
\end{aligned}
$$

Look at what happens on a classic **maturity-mismatched corporate netting set** holding a `\$10M`
long `5Y` fixed cashflow leg offset by a `\$10M` short `2Y` fixed leg (`cpty_hazard_rate = 180 bp`,
`own_hazard_rate = 85 bp`, `65 bp` borrowing / `30 bp` lending spread):

[netting-set-xva-profile.py](../../examples/xva-and-wrong-way-risk-cva/netting-set-xva-profile.py)

Trace the exact netting-set dynamics in that report:

- **Maturity-cliff jump in `EE(t)` (`$96,897` -> `$10,236,113`):** Through `2028-11-20`, the `2Y`
  short leg offsets the `5Y` long leg, holding `EE(t)` down to `$96,897–$137,657`. The instant the
  `2Y` offset matures, unhedged positive exposure jumps to **`$10,236,113`** (`2029-05-20` onward)
  and `Disc ENE` drops to `—` (`$0`)!
- **Unilateral vs Bilateral `CVA` (`$163,228` vs `$159,040`):** Conditioning counterparty default on
  the dealer's own survival $Q_B(0, t)$ (`85 bp` hazard) reduces `CVA` to `$159,040`, while low
  early-horizon `Disc ENE` produces `$591.23` of `DVA` benefit.
- **Asymmetric `FVA` (`+$95,371`):** Funding `$9M+` of uncollateralized positive MTM in Years `3–5`
  at `+65 bps` treasury borrowing spread adds `$95,719` of `FCA` (`Net Bilateral XVA = +$253,820`).
- **Wrong-Way-Risk surcharge (`$185,306` vs `$163,228`):** Linking counterparty hazard to positive
  exposure (`b = 1.0e-7`) lifts `CVA` by **`+13.5%` (`+$22,078`)**!

## Hull–White (2012) Hazard-Exposure Wrong-Way Risk (`compute_wwr_cva`)

Standard `CVA` assumes **independence** between portfolio exposure $E^+(t)$ and counterparty default
intensity $\lambda_C(t)$. In reality, **Wrong-Way Risk (`WWR`, $b > 0$)** strikes when your exposure
to a counterparty surges at the exact same moment their credit deteriorates (e.g., buying credit
protection from a correlated financial, or receiving hard-currency `USD` from an emerging-market
sovereign whose local currency crashes!). Conversely, **Right-Way Risk (`RWR`, $b < 0$)** occurs
when high exposure coincides with stronger counterparty solvency (e.g., an oil producer hedging high
crude prices by selling swaps!).

In the **Hull–White (2012) `WWR` model**, pathwise hazard intensity is driven directly by simulated
exposure:

$$\lambda_m(t) = \exp\!\bigl(a(t) + b \, E_m^+(t)\bigr)$$

where the deterministic function $a(t_k)$ is **solved sequentially at every time step** so that the
path-averaged model survival probability matches the liquid CDS-bootstrapped survival curve
**identically**:

$$\frac{1}{M}\sum_{m=1}^{M} \exp\!\left(-\int_0^{t_k} \lambda_m(u)\,\text{d}u\right) = Q_{\text{mkt}}(0, t_k)$$

Sweep $b \in \{-0.30, 0.00, +0.35, +0.70\}$ across a 4-path, 3-year exposure cube and verify both
the `CVA` multiplier and exact `94.00%` 3-year survival preservation:

[hull-white-wwr-cva-sweep.py](../../examples/xva-and-wrong-way-risk-cva/hull-white-wwr-cva-sweep.py)

Check every line of that sweep:

- **Exact CDS calibration invariant (`3Y Surv 94.00%` everywhere):** Across all four correlation
  regimes, `a(t)` re-anchors average survival to **`94.00%`** (`Q_mkt(0, 3Y) = 0.94`), so the model
  never misprices plain-vanilla CDS!
- **`WWR` vs `RWR` `CVA` dispersion (`0.0355M` to `0.0990M USD`):** Relative to **`0.0556M USD`**
  Independent `CVA` ($b = 0$), Right-Way Risk ($b = -0.30$) discounts `CVA` to **`0.0355M USD`**,
  while Moderate ($b = +0.35$) and Severe ($b = +0.70$) Wrong-Way Risk inflate `CVA` by **`+45.5%`
  (`0.0809M`)** and **`+78.1%` (`0.0990M USD`)** by concentrating defaults onto the highest-exposure
  simulation paths!

## Try it live — Day-1 desk drills

1. **Match maturities to crush `FCA` & `CVA`:** In `netting-set-xva-profile.py`, extend
   `OFFSET-LEG-2Y`'s `maturity_date` from `"2028-11-20"` to `"2031-11-20"` and watch `Years 3–5`
   `EE(t)`, `Bilateral CVA`, and `FCA` collapse by over `90%`!
2. **Test extreme `WWR` saturation:** Push `b_slope` to `+2.0` in `hull-white-wwr-cva-sweep.py` to
   see `CVA` approach the worst-path maximum-exposure default upper bound while `3Y Surv` still
   holds `94.00%`!

See [XVA, margin and structured credit](../../methods/xva-margin-and-structured-credit.md) and
[Hybrids and wrong-way risk](../../methods/hybrids-and-wrong-way-risk.md) for Newton-solved `a(t)`
hazard calibration and `MPOR` collateralized exposure stepping. Next, **SA-CCR, ISDA SIMM and FRTB**
translates live `AAD` sensitivities into regulatory counterparty `EAD`, initial margin, and market-
risk capital.
