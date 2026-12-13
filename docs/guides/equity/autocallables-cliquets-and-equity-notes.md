---
description: Price Step-Down Phoenix Snowball autocallables under Heston Monte Carlo with barrier smoothing, value memory-coupon optionality, and quantify correlation skew on Worst-Of participation notes.
numbers: [100, 75, 65, 4.5, 9, 125]
---

# Autocallables, cliquets and equity notes

Walk onto any equity-derivatives structuring desk in London, Hong Kong, Tokyo, or New York and ask
which product dominates exotic vega, skew, dividend, and correlation supply: the answer is the
**Autocallable (`Phoenix` / `Snowball`) Note** (`StructuredTemplateSpec::EquityAutocallable`) and its
multi-asset sibling, the **Worst-Of Basket Note** (`TradePayloadSpec::CrossAssetWorstOf`).

Yield-seeking private-wealth and institutional investors buy autocallables to harvest `8%–12%`
annualized conditional coupons when equity markets drift sideways or higher — funding that coupon by
selling the issuing bank an **out-of-the-money downside knock-in (`KI`) put** plus **upside early-
redemption (`autocall`) callability**.

## Anatomy of a Step-Down Phoenix Autocallable

On discrete observation dates $t_1 < t_2 < \dots < t_m$ (`semi-annual` over `2Y`, reference level
$S_0 = 5900$), a **Step-Down Phoenix Note** evaluates three barrier layers in order:

1. **Autocall early redemption (`autocall_barrier_ratios` = `[1.00, 0.98, 0.95, 0.92]`):** If
   $S_{t_i} / S_0 \ge B_{\text{call}, i}$, the note terminates early, returning `100%` principal
   $N$ plus the period's coupon (and any unpaid memory coupons). Stepping the barrier *down* from
   `100%` to `92%` increases the probability of early call in mildly flat markets.
2. **Phoenix conditional & Snowball memory coupons (`coupon_barrier_ratio = 0.75`):** While alive, if
   $S_{t_i} / S_0 \ge 0.75$, the note pays periodic coupon $c = 4.50\%$ (`9.0%` p.a.). When
   `memory_coupon = True` (**Snowball**), any coupon missed while $S_{t_k} < 0.75 S_0$ is stored in
   an unpaid register and paid out in full the next time $S_{t_i}$ recovers above `75%`!
3. **European / maturity Knock-In (`KI`) put (`put_knock_in_ratio = 0.65`):** If the note was never
   autocalled and $S_{t_m} / S_0 < 0.65$ at maturity, principal protection knocks *in* to a short
   `100%`-strike put, redeeming only $N \cdot (S_{t_m} / S_0)$ (`< 65%` of principal!).

$$\text{Redemption}(t_m) = \begin{cases} N & \text{if } S_{t_m} / S_0 \ge B_{\text{KI}} \\ N \cdot \dfrac{S_{t_m}}{K_{\text{put}} S_0} & \text{if } S_{t_m} / S_0 < B_{\text{KI}} \end{cases}$$

### Why digital barriers require pathwise smoothing for `AAD`

Digital indicators $\mathbf{1}_{\{S_{t_i} \ge B\}}$ have zero derivative everywhere except an
infinite Dirac delta spike at $S_{t_i} = B$! Differentiating raw step functions path-by-path under
Monte Carlo produces zero or noisy Greeks. TenorQuant applies a continuous **fuzzy sigmoid / linear
transition ramp** of half-width `smoothing_width_ratio = 0.01` (`±1%` around each barrier), making
every Monte Carlo path continuously differentiable through `Dual` / `Dual2` tape nodes!

Price a `\$10,000,000` 2-year `SPX` Step-Down Phoenix note with and without Snowball memory coupons
under `SPX.HESTON` Sobol + Brownian-bridge Monte Carlo, and inspect its quote `AAD` risk:

[stepdown-phoenix-autocallable.py](../../examples/autocallables-cliquets-and-equity-notes/stepdown-phoenix-autocallable.py)

Examine the desk takeaways:

- **Snowball memory optionality (`+24,856.83 USD`):** Turning `memory_coupon` from `False`
  (`10,092,969.93 USD`) to `True` (`10,117,826.76 USD`) adds **`+24.9` bps of upfront note value** —
  the discounted expectation of paths that dip below `75%` mid-life (`4425` on `SPX`) and rebound
  back above `75%` on a later observation!
- **Short rate duration across expected call life:** Notice `USD.SOFR.OIS:6M` (`−$325/bp`) carries
  stronger discount sensitivity than `1Y` (`−$203/bp`) or `2Y` (`−$187/bp`) because most Heston paths
  starting at `S_0 = 5900` autocall on the first or second semi-annual observation (`100%` and `98%`
  step-down barriers!), shortening the note's effective duration well below `2` years!

## Worst-Of basket notes & correlation sensitivity (`CrossAssetWorstOf`)

Why can a private bank offer `125%` upside participation *with* `100%` principal protection — or
double-digit Phoenix coupons — simply by referencing the **laggard (`min`) of two or three assets**
(`SPX` + `AAPL`) instead of `SPX` alone?

Define the worst-performing asset ratio at maturity:

$$W_T = \min_{k \in \{1,\dots,d\}} \frac{S_{k, T}}{S_{k, 0}}, \qquad \text{Payoff}(T) = N \Bigl(F_{\text{floor}} + \alpha \max(W_T - K, 0)\Bigr)$$

Think about how pairwise correlation $\rho$ controls the expected minimum $\mathbb{E}[W_T]$:

- **High correlation ($\rho \to 1$):** Both assets move together like a single index, so the minimum
  is nearly as high as each individual asset.
- **Low correlation ($\rho \to 0$):** Even in a bull market, idiosyncratic dispersion makes it far
  more likely that *at least one* stock lags behind! Therefore $\mathbb{E}[\min(R_1, R_2)]$ **falls
  sharply as correlation drops** — meaning an investor buying a Worst-Of call/autocall note is
  **structurally long correlation ($\partial V / \partial \rho > 0$)**, while the issuing dealer
  hedging the note is **short correlation**!

Sweep pairwise correlation $\rho \in \{0.10, 0.50, 0.85\}$ on a `\$10,000,000` 2-year `100%`-floored,
`125%`-upside Worst-Of (`SPX`, `AAPL`) note:

[worstof-participation-note.py](../../examples/autocallables-cliquets-and-equity-notes/worstof-participation-note.py)

Look at the massive `748 bps` correlation swing:

- At **`rho = 0.85`**, `SPX` (`18%` vol) and `AAPL` (`28%` vol) move closely in lockstep, pricing
  the `100%`-floored `125%` call note at **`10,654,873.31 USD`** (`106.55%` of par).
- Dropping correlation to **`rho = 0.10`** slashes the Worst-Of upside option value by
  **`-\$748,065.59` (`-7.48%` of notional!)** down to **`9,906,807.72 USD`** (`99.07%` of par) —
  which is precisely how lowering correlation allows structurers to fund `100%` capital protection
  plus `125%` geared participation inside a `100%` par issue price!

> [!NOTE]
> TenorQuant also provides `TradePayloadSpec::EquityCliquet` (ratchet / Napoleon sum-of-capped-
> periodic-returns notes sensitive to **forward-skew dynamics**) and `EquityNote` / `EquityAccumulator`
> templates on the exact same `Trade` front door.

## Try it live — Day-1 desk drills

1. **Crash-zone vega & delta flip on an Autocallable:** In `stepdown-phoenix-autocallable.py`, keep
   `initial_spot: 5900.0` on the seasoned note while dropping market `EQ.SPOT:SPX` in `quotes` to
   `3950.0` (`66.9%` of initial spot — right above the `65%` `KI` put barrier!). Re-run `.risk(market)`
   and observe the dramatic surge in equity spot delta as the note hovers on the `65%` cliff!
2. **Solve the par correlation:** In `worstof-participation-note.py`, test `rho = 0.25` to find the
   exact implied correlation where the `100%`-protected `125%`-participation Worst-Of note prices at
   `10,000,000 USD` (`100%` par)!

See [Equities, commodities and strategies](../../methods/equity-commodity-and-strategies.md) and
[Models, engines and payoffs](../../methods/models-engines-and-payoffs.md) for barrier smoothing and
multi-asset Cholesky Monte Carlo. Next, **Commodities and energy** moves into seasonal forward
curves, convenience yields, Asian `APO` strips, and dynamic-programming gas `Swing` contracts.
