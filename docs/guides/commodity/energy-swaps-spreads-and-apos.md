---
description: Price Calendar-Month Average energy swaps with automatic NYMEX intra-month prompt rolling, Turnbull-Wakeman unseasoned and mid-month seasoned APOs, and refinery crack spread options via Kirk and exact Gauss-Hermite quadrature.
numbers: [1, 2, 3, 5, 6, 14, 15, 17, 19, 21, 22, 25, 32, 42, 60, 70.80, 79.20, 100]
---

# Price energy swaps, spreads and APOs

A macro hedge fund taking a directional view on oil buys single-expiry futures. A **commercial
commodity hedger** — an oil producer pumping crude `24/7`, an airline Uplifting jet fuel at airports
every morning, or a coastal refinery cracking crude into gasoline all month — almost never wants
single-day expiry risk. If a pipeline outage or speculative squeeze spikes the futures contract on
its single termination day while prices are calm the rest of the month, a single-day futures hedge
mismatches the company's physical cashflows.

To match continuous physical flow, commercial energy markets center on **arithmetic monthly averages**
(`AveragePriceSwap` and `AveragePriceOption`) and **multi-commodity processing margins**
(`CommoditySpreadOption`).

## Calendar-Month Average (`CMA`) swaps and intra-month prompt rolling

A **Calendar-Month Average Price Swap** (`AveragePriceSwap`, universally called an **`APS`** or
**`WTI CMA` swap** on oil desks) exchanges a fixed strike $K$ against the unweighted arithmetic mean
of daily prompt futures settlements across all $N_{\text{obs}}$ pricing business days $t_1 < \dots <
t_{N_{\text{obs}}}$ of a calendar month, settling on $T_{\text{pay}} \ge t_{N_{\text{obs}}}$:

$$\text{PV}_{\text{APS}}(0) = Q \cdot P_{\text{ccy}}(0, T_{\text{pay}}) \cdot \left(\frac{1}{N_{\text{obs}}}\sum_{i=1}^{N_{\text{obs}}} \mathbb{E}_0\bigl[F_{\text{prompt}}(t_i)\bigr] - K\right)$$

for a fixed-price payer / floating-average receiver (`pay_fixed=True`), where $Q$ is total monthly
volume (e.g., `60,000` barrels = `2,000` bbl/day).

### Why a `WTI CMA` swap straddles *two* futures contracts

Recall from the previous chapter that `NYMEX.CL.FUT` expires **`3` business days before the `25th` of
the month preceding delivery** (around the `20th`–`22nd` of each calendar month). Consequently,
during any calendar averaging month — say **June 2027** (`21` NYSE business days):

1. On the first **`15` business days** (`June 1` through `June 22`, the termination day of `N27`),
   the prompt NYMEX contract is **July `N27`**.
2. On the remaining **`6` business days** (`June 23` through `June 30`), `N27` has expired, so the
   prompt NYMEX settlement automatically **rolls to August `Q27`**!

Therefore, the fair June `WTI CMA` strike is a `15/21` (`71.43%`) and `6/21` (`28.57%`) weighted
blend of `N27` and `Q27` — and hedging `60,000` barrels of June `CMA` requires splitting futures
hedges across **both** `N27` and `Q27`!

> [!WARNING]
> **The `CMA` roll trap:** Putting all `60` futures hedge contracts into `N27` on June 1 leaves you
> forced to roll `~17` contracts (`6/21 * 60`) from `N27` into `Q27` on expiration day — exposing
> the desk to severe `N27/Q27` "Cushing roll" volatility right as physical convergence peaks!

## Turnbull–Wakeman Average Price Options (`APO`s) and mid-month seasoning

An **Average Price Option** (`AveragePriceOption` / `APO`) is a cash-settled Asian call or put on
the monthly arithmetic average $\bar{A} = \frac{1}{N_{\text{obs}}}\sum_{i=1}^{N_{\text{obs}}} F_{\text{prompt}}(t_i)$:

$$\text{Payoff}_{\text{APO}}(T_{\text{pay}}) = Q \cdot \max\!\bigl(\pm(\bar{A} - K), \, 0\bigr)$$

Because a sum of correlated lognormal prices is not itself lognormal, **Turnbull–Wakeman (1991)**
computes the exact first moment $M_1 = \mathbb{E}[\bar{A}_{\text{rem}}]$ and second moment
$M_2 = \mathbb{E}[\bar{A}_{\text{rem}}^2]$ of remaining future fixings under the forward curve and
volatility $\sigma$, matching an effective lognormal volatility
$\sigma_{\text{TW}} = \sqrt{\frac{1}{T}\ln(M_2 / M_1^2)}$ inside Black-76 ([APO methods](../../methods/equity-commodity-and-strategies.md)).
Averaging across daily observations dampens price spikes, making an `APO` substantially cheaper for
corporate hedgers than a strip of daily vanilla options.

### Mid-month seasoning (`past_fixing_count` and `past_running_sum`)

Once an averaging month is underway, suppose $k$ daily fixings have already published with cumulative
sum $S_{\text{past}} = \sum_{i=1}^{k} F_{\text{realised}}(t_i)$, leaving $m$ future business days
($N_{\text{obs}} = k + m$). Rewriting the terminal payoff isolates the remaining $m$-day average
$\bar{A}_{\text{rem}} = \frac{1}{m}\sum_{j=1}^{m} F_{\text{prompt}}(t_{k+j})$:

$$\max\!\left(\frac{S_{\text{past}} + m\,\bar{A}_{\text{rem}}}{k + m} - K, \, 0\right) = \frac{m}{k + m}\,\max\!\bigl(\bar{A}_{\text{rem}} - K_{\text{eff}}, \, 0\bigr), \qquad K_{\text{eff}} = \frac{(k + m)\,K - S_{\text{past}}}{m}$$

Look at how $K_{\text{eff}}$ behaves as the month progresses:

- **Notional decay ($\frac{m}{k + m}$):** Every day a fixing sets, `1 / (k + m)` of the option's
  exposure locks in deterministically, causing vega and gamma to decay smoothly toward zero.
- **Strike leverage:** If the first $k = 14$ days of a `19`-day month fix above `$75.00` at `$76.50`
  average (`S_past = 1071.0`), the remaining $m = 5$ days only need to beat
  $K_{\text{eff}} = \frac{19 \times 75 - 1071}{5} = 70.80\text{ USD/bbl}$! Conversely, if the first
  `14` days averaged `$73.50` (`S_past = 1029.0`), the final `5` days must clear `$79.20/bbl`!

Run the script below to value a `60,000`-barrel June 2027 `WTI CMA` swap (inspecting its split
`N27`/`Q27` risk ladder), an unseasoned December `APO`, and two mid-month seasoned November `APO`s:

[aps-and-seasoned-apo.py](../../examples/energy-swaps-spreads-and-apos/aps-and-seasoned-apo.py)

Check the exact arithmetic behind the printed outputs:

- **Exact `15/21` vs `6/21` `CMA` blend:** With `N27 = 72.20` and `Q27 = 71.70`,
  $\frac{15 \times 72.20 + 6 \times 71.70}{21} = 72.0571$. In the risk report, `CM.FWD:WTI:N27`
  (`+$4.17`) and `CM.FWD:WTI:Q27` (`+$1.67`) stand in the exact `15 : 6 = 2.50` day-count ratio
  (tailed by `USD` discounting)!
- **Seasoned `APO` path dependence:** With only `5` of `19` November fixings remaining, a high
  month-to-date path (`$76.50` average) leaves the `$75.00` call worth `57,150.51 USD`, whereas a
  low month-to-date path (`$73.50` average) leaves the same contract worth just `1,033.50 USD`.

## Crack, location, and calendar spread options: Kirk vs Gauss–Hermite

Physical energy infrastructure is a **real option on a price spread** $S_{\text{spread}}(T) =
F_1(T) - F_2(T)$:

- **Refinery crack spread (`RBOB - WTI`, `ULSD - BRENT`):** A refinery operates at full capacity
  when refined gasoline/diesel exceeds crude cost plus variable processing strike $K$, and curtails
  runs when margins compress below $K$.
- **Location / pipeline spread (`BRENT - WTI`):** A pipeline shipper or VLCC charterer exercises
  transport capacity only when destination price minus origin price exceeds freight tariff $K$.
- **Storage calendar spread (`M27 - Z27`):** Tank storage monetizes time spreads across contract
  months.

Under correlated Black-76 dynamics with leg volatilities $(\sigma_1, \sigma_2)$ and log-return
correlation $\rho \in [-1, 1]$, instantaneous spread variance is approximately:

$$\operatorname{Var}\bigl(\mathrm{d}(F_1 - F_2)\bigr) \approx \bigl(F_1^2 \sigma_1^2 + F_2^2 \sigma_2^2 - 2\rho \, F_1 F_2 \, \sigma_1 \sigma_2\bigr)\,\mathrm{d}t$$

> [!TIP]
> **Spread options are short correlation ($\partial V / \partial \rho < 0$):** When $\rho \to +1$,
> crude and gasoline move in lockstep so their spread barely fluctuates (small option value). When a
> refinery fire or hurricane breaks co-movement ($\rho$ drops), spread volatility surges and crack-
> spread option value explodes upward!

TenorQuant offers two pricing engines on `"type": "commodity_spread_option"`:

1. **Kirk's (1995) analytical approximation (`use_exact_quadrature=False`):** Approximates $F_2(T) + K$
   as a single shifted lognormal variable with effective volatility
   $\sigma_K = \sqrt{\sigma_1^2 - 2\rho \sigma_1 \sigma_2 \frac{F_2}{F_2 + K} + \sigma_2^2 \left(\frac{F_2}{F_2 + K}\right)^2}$.
   Closed-form and sub-microsecond, accurate when $K \ge 0$ is small relative to $F_2$, but requires
   $F_2 + K > 0$ and loses precision for negative strikes $K < 0$.
2. **Exact conditioned 32-node Gauss–Hermite quadrature (`use_exact_quadrature=True`):** Conditions
   on $\ln F_2(T)$, evaluates the inner conditional Black-76 expectation analytically, and integrates
   the outer 1D normal density across `32` Gauss–Hermite nodes — exact to machine precision for
   **any positive, zero, or negative strike $K$** while propagating full [analytical AAD deltas](../../methods/calibration-and-solver-chains.md)!

Compare Kirk against exact Gauss–Hermite quadrature on a `100,000`-barrel ATM `M27 RBOB - WTI`
gasoline crack spread call (`strike = 18.00 USD/bbl`) at normal refinery correlation (`rho = 0.88`)
versus disrupted correlation (`rho = 0.40`):

[crack-spread-kirk-vs-quadrature.py](../../examples/energy-swaps-spreads-and-apos/crack-spread-kirk-vs-quadrature.py)

Inspect all three desk takeaways:

- **Kirk vs exact quadrature accuracy:** At `K = 18.00` (`~25%` of `WTI` price), Kirk agrees with
  exact 32-node Gauss–Hermite within `$183` on `$433,818` (`0.04%`, under `0.2 cents/bbl`) at
  `rho = 0.88`, and within `$30` (`0.004%`) at `rho = 0.40`!
- **Correlation sensitivity ("cega"):** Dropping $\rho$ from `0.88` to `0.40` nearly **doubles** the
  ATM crack option from `433,817.87 USD` (`$4.34/bbl`) to `827,848.34 USD` (`$8.28/bbl`).
- **Opposite-sign two-leg deltas:** `CRACK-QUAD-88` carries `+$5.15` (`+51,500` discounted bbl) on
  `CM.FWD:RBOB:M27` and `-$4.72` (`-47,200` discounted bbl) on `CM.FWD:WTI:M27` — long refined
  product, short crude feedstock!

## Try it live — Day-1 desk drills

1. **Test a negative-strike location spread (`WTI` over `BRENT`):** In
   `crack-spread-kirk-vs-quadrature.py`, set `"strike": -5.00` with `"use_exact_quadrature": True`
   to verify smooth valuation across negative spread strikes where naive lognormal ratios struggle.
2. **Lock in a guaranteed in-the-money `APO`:** In `aps-and-seasoned-apo.py`, raise
   `"past_running_sum"` on `apo_seas_hi` to `1435.0` (already exceeding $19 \times 75.00 = 1425.0$
   before the final `5` days even fix!) and verify that $K_{\text{eff}} < 0$ turns the call into a
   pure `100%`-delta discounted linear forward!
