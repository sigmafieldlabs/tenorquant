---
description: Construct causal Volatility-Target QIS indices and principal-protected Strategy-Linked Notes, replicate convex payoffs with static Carr-Madan OTM strips, and simulate discrete delta-hedging slippage and vol misspecification.
numbers: [1, 2, 100, 115, 1.53]
---

# QIS, vol-target and replication

Over the past decade, one of the fastest-growing businesses across institutional equity, FX, and
multi-asset trading floors has been **Quantitative Investment Strategies (`QIS`)** — rules-based,
transparent excess-return indices engineered either as standalone systematic overlays or as the
underlying engine inside capital-protected structured notes.

Alongside `QIS` index construction, exotic and flow desks rely on two foundational **replication
engines** inside `tenorquant::analytics`:

1. **Causal Volatility-Target `QIS` Indices & `StrategyLinkedNote`s:** Dynamically scaling exposure
   $w_t$ to maintain constant target volatility (`15%`), stabilizing option pricing!
2. **Carr–Madan Static Option-Strip Replication (`replicate_static_carr_madan`):** Spanning *any*
   twice-differentiable terminal payoff $g(S_T)$ with a buy-and-hold strip of `OTM` puts and calls.
3. **Two-Model Discrete Dynamic Delta Hedging (`simulate_dynamic_hedge`):** Quantifying discrete
   rebalancing tracking error, bid-ask transaction-cost drag, and realized-vs-implied volatility P&L
   leakage before quoting an exotic spread!

## Causal Volatility-Target `QIS` & `StrategyLinkedNote`s

Why do insurance companies and pension funds buy `100%` principal-protected call notes linked to a
**`15%` Volatility-Target Index** rather than the raw `S&P 500`?

Because on a raw equity index, implied volatility can surge from `14%` to `35%+` in a crisis, making
a `3`-year ATM call option expensive (so the bank can only offer `~75%–85%` upside participation
inside a `100%` par note). By dynamically scaling daily index exposure $w_t$ inversely to trailing
`20`-day realized volatility $\hat{\sigma}_{t - \Delta}$ (with a **strict `1`-day causal execution lag**
so today's close weight only trades tomorrow's return!):

$$w_t = \min\!\left(\frac{\sigma_{\text{target}}}{\hat{\sigma}_{t-1}},\; L_{\max}\right), \qquad \frac{I_{t+1} - I_t}{I_t} = w_t\,\frac{E_{t+1} - E_t}{E_t} - f_{\text{fee}}\,\Delta t$$

realized index volatility stays pinned near $\sigma_{\text{target}} = 15\%$! That predictable
volatility ceiling lowers the embedded Black–76 call cost, allowing structurers to offer **`115%+`
geared participation** on top of a `100%` capital floor (`StructuredTemplateSpec::StrategyLinkedNote`)!

Simulate a `126`-session `15%` Vol-Target `QIS` index through a mid-summer `30%`-vol stress spike
and value a `\$10,000,000` `3Y` `100%`-floored, `115%`-participation `StrategyLinkedNote`:

[vol-target-qis-and-note.py](../../examples/qis-vol-target-and-replication/vol-target-qis-and-note.py)

Look at the causal regime response:

- **Automatic de-risking in the August vol spike (`103.1%` -> `55.1%` exposure):** In calm `14.5%`
  realized-vol markets (`2026-07-10`), the index runs slightly geared (`103.1%`, capped at `1.50x`).
  When realized vol jumps to **`27.2%`** (`2026-08-14`), causal vol-targeting automatically cuts
  market exposure nearly in half to **`55.1%`** ($15\% / 27.2\%$), before re-levering to `111.5%`
  once volatility subsides in September!
- **`100%`-protected `115%`-geared note (`9,844,230.19 USD`):** Discounting the `100%` `3Y` principal
  floor on `USD.SOFR.OIS` leaves enough zero-coupon bond discount budget to fund `115%` upside call
  participation on the `15%`-vol `QIS` index at `98.44%` of par (`~156 bps` structuring margin!).

## Static Carr–Madan Strips vs Discrete Dynamic Delta Hedging

When a trader sells a non-linear claim, how should they hedge it — **statically** with a strip of
vanilla options, or **dynamically** by rebalancing spot delta every week?

- **Static Carr–Madan expansion (`"mode": "static_replication"`):** Any smooth payoff $g(S_T)$
  expanded around forward $F_0$ decomposes **exactly** into cash, forwards, and `OTM` puts ($K < F_0$)
  plus `OTM` calls ($K \ge F_0$) weighted by second derivative $g''(K)\,\Delta K$:
  $$g(S_T) = g(F_0) + g'(F_0)(S_T - F_0) + \int_0^{F_0} g''(K)(K - S_T)^+\,\text{d}K + \int_{F_0}^\infty g''(K)(S_T - K)^+\,\text{d}K$$
  For the variance log-contract $g(S_T) = -2\bigl[\ln(S_T/F_0) - (S_T - F_0)/F_0\bigr]$,
  $g''(K) = 2/K^2$!
- **Two-Model Discrete Delta Hedging (`"mode": "dynamic_hedge"`):** Suppose a dealer sells a `1Y` ATM
  call priced and delta-hedged at **`hedger_vol = 20%`** (`9.9251` initial premium), rebalances
  weekly (`52` steps) paying **`5.0 bp` proportional half-spread**, while true market spot actually
  realizes **`world_vol = 24%`**! By the **El Karoui–Jeanblanc–Shreve fundamental hedging P&L
  theorem**, selling an option at $\sigma_{\text{imp}}$ while hedging in a $\sigma_{\text{real}}$
  world leaks continuous gamma P&L plus transaction costs:
  $$\mathbb{E}\bigl[\text{P\&L}_{\text{hedge}}\bigr] \approx \mathbb{E}\!\left[\int_0^T \frac{1}{2}\,\text{e}^{r(T-t)}\,\Gamma_t^{\text{imp}} S_t^2 \bigl(\sigma_{\text{imp}}^2 - \sigma_{\text{real}}^2\bigr)\,\text{d}t\right] - \mathbb{E}[\text{TC}]$$

Run both the `9`-strike static log-contract strip and the `512`-path discrete delta-hedging
simulation side by side:

[static-strip-and-dynamic-hedge.py](../../examples/qis-vol-target-and-replication/static-strip-and-dynamic-hedge.py)

Every single number tells an unforgettable risk-management story:

- **Static `8`-option strip accuracy (`Max interior error 0.00445`):** Just `8` discrete `OTM` puts
  and calls spanning `70` to `130` replicate the curved log-contract across `75` to `125` with zero
  rebalancing turnover!
- **Exact anatomy of `−1.7221` dynamic-hedging loss:**
  - Selling a `20%`-vol call collects **`9.9251`**, whereas true `24%` realized vol makes the fair
    option worth `~11.45` (`−1.53` expected negative gamma bleed from underpricing realized vol by
    `4` vol points!).
  - Rebalancing `368.55` of cumulative spot turnover across `52` weeks at `5.0 bp` half-spread burns
    another **`0.1843`** in bid-ask slippage (`−1.538 − 0.1843 = −1.7221` mean P&L!), with discrete
    weekly rebalancing dispersing the `5th` percentile tail down to **`−4.4291`**!

## Try it live — Day-1 desk drills

1. **Verify unbiased hedging when $\sigma_{\text{hedger}} = \sigma_{\text{world}}$ and `0` spread:**
   In `static-strip-and-dynamic-hedge.py`, set `"world_vol": 0.20`, `"hedger_vol": 0.20`, and
   `"half_spread_bps": 0.0` — watch `Mean Terminal Hedging P&L` collapse onto `0.00`, and double
   `"rebalance_steps"` from `52` to `252` to watch `Hedging Tracking Error (Std Dev)` shrink by $\sqrt{5}$!
2. **Leland transaction-cost volatility markup:** Raise `"hedger_vol"` from `0.20` to `0.255` so the
   upfront volatility margin covers both `24%` realized vol and the `0.1843` bid-ask turnover drag!

See [Equities, commodities and strategies](../../methods/equity-commodity-and-strategies.md) for
`QIS` no-trade bands, futures roll schedules, and discrete hedging P&L variance. Next, **Reports,
workers and production** covers dual `text`/`HTML5` rendering, Web Workers, and production pipelines.
