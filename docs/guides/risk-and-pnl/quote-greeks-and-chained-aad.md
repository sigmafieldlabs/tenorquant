---
description: Understand why derivatives desks hedge market-quote sensitivities rather than internal zero-rate knots, derive implicit-function-theorem chained calibration AAD across multi-stage solver graphs, and aggregate multi-currency Book Greeks, CS01, and Jump-to-Default.
numbers: [1, 2, 3, 4, 12, 27.1, 55, 110, 8004]
---

# Compute quote Greeks via chained AAD

Ask a new quant student for the interest-rate risk of a swap and they will often differentiate the
pricing formula with respect to continuously compounded zero rates $z(T_k)$ or discount-factor knots
$P(0, T_k)$. Walk onto an actual bank trading desk with a table of "zero-rate sensitivities" and the
head trader will immediately send you back: **you cannot call an interdealer broker and buy `1 bp` of
a monotone-convex spline knot**.

Trading desks hedge with **liquid market instruments** — par `SOFR` and `ESTR` OIS swaps, `EUR/USD`
cross-currency basis swaps, `SABR` `ATM` / `25-delta` risk-reversals and butterflies, and `5Y` ISDA
par CDS spreads. Production risk management therefore requires **quote-coordinate sensitivities**
$\partial V / \partial q_k$ (conventionally scaled to `PV / +1 bp`, i.e., a `+0.0001` additive shift
in quote $q_k$ while holding every other screen quote fixed).

## Why bump-and-recalibrate bottlenecks multi-asset desks

Suppose a multi-asset `Market` calibrates $M$ market quotes ($M = 55$ in TenorQuant's bundled desk
snapshot, and thousands on a global macro desk). Computing central finite-difference quote deltas via
naive "bump-and-reprice" requires $2M$ full multi-stage calibrations ($110$ solver runs for `55`
quotes!) plus $2M$ full portfolio revaluations:

$$\Delta_k^{\text{FD}} \approx \frac{V\bigl(\theta(q + h e_k)\bigr) - V\bigl(\theta(q - h e_k)\bigr)}{2h} \times 10^{-4}$$

Even worse, choosing step size $h$ creates a numerical tug-of-war: if $h$ is too large (`10 bps`),
nonlinear smile and curve convexity contaminate first-order delta; if $h$ is too small (`1e-9`),
catastrophic floating-point cancellation and finite solver tolerances corrupt the finite difference.

## Implicit-function-theorem (`IFT`) chained calibration AAD

TenorQuant eliminates bump-and-recalibrate by differentiating **analytically through the entire
multi-stage calibration DAG** ([chained solver-Jacobian methods](../../methods/calibration-and-solver-chains.md)).

Suppose calibrated internal curve and surface parameters $\theta \in \mathbb{R}^M$ solve the root-
finding calibration residual system $G(\theta, q) = 0$, where $G_i(\theta, q) =
\text{ModelQuote}_i(\theta) - q_i = 0$. By the **Implicit Function Theorem**, differentiating
$G(\theta(q), q) \equiv 0$ totally with respect to $q$ yields:

$$\underbrace{\frac{\partial G}{\partial \theta}}_{J_\theta} \frac{\mathrm{d}\theta}{\mathrm{d}q} + \underbrace{\frac{\partial G}{\partial q}}_{J_q} = 0 \quad \Longrightarrow \quad \frac{\mathrm{d}\theta}{\mathrm{d}q} = -J_\theta^{-1} J_q$$

Applying the chain rule to any trade or portfolio present value $V(\theta)$ gives exact analytical
quote sensitivities ([quote-coordinate risk methods](../../methods/market-risk.md)):

$$\frac{\mathrm{d}V}{\mathrm{d}q} = \frac{\partial V}{\partial \theta}\,\frac{\mathrm{d}\theta}{\mathrm{d}q} = -\frac{\partial V}{\partial \theta}\,J_\theta^{-1} J_q$$

### Block-triangular topological stage propagation

Because `Market.calibrate` organizes curves and surfaces into a directed acyclic graph (`DAG`) of
topological stages — Stage `1`: domestic `USD.SOFR.OIS` and `EUR.ESTR.OIS` -> Stage `2`:
`FX.SPOT:EURUSD` -> Stage `3`: `EURUSD.XCS` basis curve -> Stage `4`: `SABR` / `SSVI` volatility
surfaces — the global Jacobian $J_\theta$ is **block lower-triangular**!

> [!NOTE]
> **Cross-stage leakage is real hedgeable risk:** When `USD.SOFR.OIS:2Y` moves by `+1 bp`, it does
> not merely shift the `USD` discount curve in Stage `1` — it alters the par condition of the `2Y`
> `EUR/USD` cross-currency basis swap in Stage `3`, shifting the `USD`-collateralized `EUR` discount
> curve even though `EURUSD.XCS:2Y` did not move on screen! Block back-substitution propagates this
> exact cross-stage sensitivity backward from Stage `4` to Stage `1` in a **single** `Dual` evaluation
> pass without ever re-running Newton/Broyden root-finding.

Run the script below on an off-pillar **`3Y` `EUR/USD` RFR Cross-Currency Swap** (`25,000,000 EUR`
notional) sitting between the `2Y` and `5Y` calibration pillars, comparing a single `.risk(market)`
chained-AAD call against `12` full central-finite-difference market recalibrations (`+/- 0.5 bp`):

[chained-aad-vs-bump-reprice.py](../../examples/quote-greeks-and-chained-aad/chained-aad-vs-bump-reprice.py)

Inspect two critical desk takeaways from the printed table:

- **Sub-hundredth-of-a-cent (`0.0000 USD`) exactness across stages:** Every single checked pillar —
  both direct Stage-`3` basis quotes (`EURUSD.XCS:2Y = +3,562.25 USD`, `EURUSD.XCS:5Y = +4,442.01
  USD`, summing to `~$8,004/bp` on `$27.1M` USD-equivalent `3Y` notional) and indirect Stage-`1`
  cross-stage rate quotes (`USD.SOFR.OIS:2Y = +42.65 USD`, `EUR.ESTR.OIS:5Y = +14.91 USD`) — matches
  central finite-difference recalibration to **`0.0000 USD`**.
- **Off-pillar interpolation bucket splitting:** Because the `3Y` swap matures between the `2Y` and
  `5Y` calibrated pillars, chained AAD automatically splits basis DV01 across `EURUSD.XCS:2Y` (`44%`)
  and `EURUSD.XCS:5Y` (`56%`) in the exact hedge ratios needed to immunize curve interpolation!

## Multi-currency `Book` aggregation, `CS01`, and Jump-to-Default (`JTD`)

At the `Book` level (`book.risk(market, reporting_currency="USD")`), TenorQuant evaluates FX
translation *inside* the `Dual`-generic portfolio sum:

$$V_{\text{book}}^{\text{USD}}(\theta) = \sum_{p=1}^{P} V_p^{\text{ccy}_p}(\theta) \cdot X_{\text{ccy}_p \to \text{USD}}(\theta)$$

so a single chained-AAD pass aggregates sensitivities across rates, FX spot, `SABR`/`SSVI` smile
pillars, and credit survival curves — while also computing two dedicated credit risk metrics required
on every credit & multi-asset blotter:

1. **Aggregate `total_cs01` (`USD / +1 bp`):** Parallel `+1 bp` credit-spread sensitivity across all
   credit-risky positions converted to reporting currency.
2. **Aggregate `total_jump_to_default` (`JTD`):** Instantaneous P&L if reference credit issuers
   suffer an immediate sudden default (`tau = 0`) at assumed recovery $R$ before credit spreads have
   time to widen smoothly (e.g., `(1 - R) * N - PV_clean` for a protection buyer!).

> [!WARNING]
> **Why `CS01` alone cannot hedge default risk:** A `5Y` CDS protection buyer with `+$3,952/bp` `CS01`
> cannot hedge an overnight corporate fraud or bankruptcy filing with small spread deltas — upon
> sudden default at `R = 40%`, a `$15,000,000` protection contract jumps straight toward `$9,000,000`
> recovery payoff! Always monitor `total_jump_to_default` alongside `total_cs01`.

Aggregate chained quote risk across a `USD` `5Y` OIS swap, a `1Y` `EURUSD` call option on a calibrated
`SABR` smile (`ATM`, `25RR`, `25BF`), and a `5Y` `ACME` CDS protection trade on the `55`-quote bundled
desk market:

[multi-currency-book-risk.py](../../examples/quote-greeks-and-chained-aad/multi-currency-book-risk.py)

Verify each multi-asset risk figure:

- **Sparse active buckets (`15 / 55`):** Out of `55` calibrated desk quotes across G10 rates, FX,
  equities, and credit, chained AAD isolates the exact `15` quotes in the causal upstream subgraph of
  our three trades (`+8,995.92 USD/bp` on `USD.SOFR.OIS:5Y`, `+909.36 USD/bp` on `FX.SPOT:EURUSD`,
  `+6,699.98 USD/bp` on `CDS.ACME.SNRFOR.USD.XR14:5Y`).
- **Smile-coordinate FX vega:** Because `EURUSD-CALL-1Y` (`K = 1.0900`) sits slightly out-of-the-
  money relative to spot `1.0850` (but slightly in-the-money relative to the `~1.104` `1Y` forward!),
  its volatility risk projects directly onto `FXOPT:EURUSD:1Y:ATM` (`+619.18 USD/bp` = `+$61,918` per
  `+1` vol pt) and `25RR` (`-89.74 USD/bp`).
- **`CS01` vs `JTD`:** `ACME-CDS-5Y` contributes `+3,951.62 USD/bp` parallel hazard `CS01` and
  **`+8,946,329.30 USD`** instantaneous Jump-to-Default gain (`$15M * (1 - 0.40) = $9.00M` protection
  payout minus current `+53.7k` CDS mark-to-market!).

## Try it live — Day-1 desk drills

1. **Test finite-difference step-size breakdown:** In `chained-aad-vs-bump-reprice.py`, change
   `h = 0.5e-4` (`0.5 bp`) to a coarse `h = 25.0e-4` (`25 bps`) or tiny `h = 1.0e-11` and observe
   finite-difference error grow while analytical `AAD` stays exact and step-size-free!
2. **Inspect FX translation delta in `EUR` reporting:** In `multi-currency-book-risk.py`, change
   `reporting_currency="USD"` to `reporting_currency="EUR"` on `book.risk(...)` and watch
   `FX.SPOT:EURUSD` absorb the `USD -> EUR` mark-to-market translation sensitivity of the `USD` swap
   and `USD` CDS!
