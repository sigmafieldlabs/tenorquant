---
description: Understand the annuity-measure convexity adjustment in Constant-Maturity Swaps and price CMS legs by Hagan static swaption replication with chained rate and vega sensitivities.
numbers: [1.56, 9.31, 120]
---

# CMS swaps and static replication

In a vanilla Overnight Indexed Swap or IBOR swap, a quarterly or annual floating coupon accrues the
short-term rate corresponding to *that exact coupon period* (`3M`, `6M`, or `1Y`). In a
**Constant-Maturity Swap (`CMS`)**, by contrast, every periodic coupon resets to a **long-dated par
swap rate** — for example, a 5-year swap where each annual coupon pays the prevailing **10-year
`USD.SOFR.OIS` par swap rate** $S_{T_i, 10\text{Y}}$.

Corporate treasurers, insurance companies, and structured-note desks trade CMS swaps and CMS spread
options whenever they want direct exposure to **long-end yield levels or yield-curve steepness
(`10Y - 2Y` CMS)** without rolling physical 10-year swaps every reset date.

## Why a CMS coupon is worth *more* than the forward swap rate

A classic Day-1 trainee pitfall is to assume that if a flat yield curve sits at $4.00\%$ everywhere,
then a swap receiving the 10-year CMS rate every year for 5 years should also trade at $4.00\%$.
**It does not — receiving CMS always earns a positive convexity pickup above the forward swap rate!**

Here is the exact financial and mathematical reason:

1. **The natural martingale measure of a 10-year swap rate $S_T$:** Recall that at fixing date $T$,
   entering a 10-year swap at rate $K$ pays a stream of cashflows over the *next 10 years*, worth
   $(S_T - K) \cdot A_{10\text{Y}}(T)$ where $A_{10\text{Y}}(T) = \sum_{j=1}^{10} \tau_j P(T, t_j)$ is
   the 10-year swap annuity. Consequently, $S_t$ is a martingale ($\mathbb{E}^{\mathbb{Q}^A}[S_T] = S_0$)
   under the **annuity measure $\mathbb{Q}^A$** associated with numeraire $A_{10\text{Y}}(t)$.
2. **The measure of a single CMS coupon:** A CMS leg does *not* pay $S_T$ spread out over 10 years —
   it pays the entire coupon $\alpha \, S_T$ on a **single payment date $T_p$** shortly after $T$!
   Valuing that single cashflow requires taking expectation under the **$T_p$-forward measure
   $\mathbb{Q}^{T_p}$** (numeraire $P(t, T_p)$):

   $$\text{PV}_{\text{CMSlet}} = \alpha \, P(0, T_p) \, \mathbb{E}^{\mathbb{Q}^{T_p}}[S_T] = \alpha \, P(0, T_p) \, \mathbb{E}^{\mathbb{Q}^A}\!\left[S_T \cdot \frac{P(T, T_p) / P(0, T_p)}{A_{10\text{Y}}(T) / A_{10\text{Y}}(0)}\right]$$

3. **Trader intuition for the positive covariance:**
   - When the 10-year swap rate $S_T$ **rises** sharply (say to $6\%$), the 10-year discount factors
     fall, shrinking the 10-year annuity $A_{10\text{Y}}(T)$ much faster than the short single-period
     discount factor $P(T, T_p)$. Thus the Radon–Nikodym ratio $P(T, T_p) / A_{10\text{Y}}(T)$ is
     *above* $1$ precisely when $S_T$ is high — so you collect your high CMS coupon immediately
     rather than having it heavily discounted across 10 years!
   - Conversely, when $S_T$ **falls** (say to $2\%$), $A_{10\text{Y}}(T)$ expands, making the ratio
     *below* $1$ when $S_T$ is low.

   In both directions, $\text{Cov}^{\mathbb{Q}^A}\!\bigl(S_T, \frac{P(T, T_p)}{A_{10\text{Y}}(T)}\bigr) > 0$,
   so $\mathbb{E}^{\mathbb{Q}^{T_p}}[S_T] = S_0 + \text{Convexity Adjustment} > S_0$, and that
   convexity adjustment grows roughly proportionally to **variance $\sigma_N^2 T$**!

## Hagan static swaption replication

Rather than relying on a single flat-vol approximation that misses smile skew, TenorQuant prices CMS
legs via **Hagan's static swaption replication formula**. Defining the normalized annuity-ratio
payoff function $g(S) = S / G(S)$ where $G(S) \approx A_{10\text{Y}}(T; S) / P(T, T_p)$ maps the
swap rate $S$ to the ratio of the 10-year swap annuity to the single payment discount factor, any
twice-differentiable function $g(S_T)$ can be decomposed around the forward swap rate $F = S_0$ into
a linear forward piece plus a continuous spectrum of **out-of-the-money receiver swaptions** ($K < F$)
and **out-of-the-money payer swaptions** ($K > F$):

$$\mathbb{E}^{\mathbb{Q}^{T_p}}[S_T] = G(F)\,g(F) + \int_{K_{\min}}^{F} g''(K)\,V_{\text{rec}}(K)\,\text{d}K + \int_{F}^{K_{\max}} g''(K)\,V_{\text{pay}}(K)\,\text{d}K$$

where $V_{\text{rec}}(K)$ and $V_{\text{pay}}(K)$ are market-priced European swaptions normalized by
$A_{10\text{Y}}(0)$. Because $g''(K) > 0$ everywhere, **receiving a CMS leg is economically equivalent
to holding a forward swap plus a static strip of OTM payer and receiver swaptions** — immediately
explaining why a CMS receiver is **long swaption volatility (positive vega)**!

> [!TIP]
> **Smile matters for CMS:** Because static replication integrates OTM payer swaptions all the way
> out to $K_{\max}$ (`upper_strike`), positive payer skew (high implied vols at high strikes) directly
> boosts the CMS convexity adjustment!

## Pricing a 5Y swap on 10Y `SOFR` CMS and reading its chained AAD vega

Calibrate a 15-year `USD.SOFR.OIS` curve alongside a `1Yx10Y`, `2Yx10Y`, `5Yx10Y` normal swaption
volatility surface, solve the fair fixed rate of a 5-year swap receiving 10-year `SOFR` CMS, and
inspect its full analytical quote sensitivity ladder:

[cms-convexity-and-par.py](../../examples/cms-swaps-and-static-replication/cms-convexity-and-par.py)

Look at what TenorQuant's chained AAD reveals on `CMS-5Y-10Y-REC` (`pay_cms=False`, receiving 10Y CMS
and paying `3.92%` fixed):

1. **Par CMS pickup (`4.1219%` vs `3.9200%` 5Y OIS = `+20.19 bp`):** Part of the `+20.19 bp` pickup
   reflects the upward slope of the forward curve between 5Y (`3.92%`) and 15Y (`4.10%`), and the
   remainder is pure CMS convexity from `85–90 bp` normal swaption volatility.
2. **Forward-tail curve delta (`+$2,838` at 10Y and `+$2,783` at 15Y):** Even though the CMS swap
   terminates in **5 years**, its cashflows reset off **10-year** swap rates observed up to year 5
   (which reference cashflows out to year 15!). Chained AAD automatically attributes delta out to the
   `10Y` and `15Y` OIS pillars while showing negative delta on `1Y`–`5Y` pillars (`−$115`, `−$457`,
   `−$575`).
3. **Analytical swaption vega (`+$64.07`, `+$247`, `+$303`):** Because `CMS-5Y-10Y-REC` receives the
   convex CMS coupons, a $+1\text{ bp}$ rise in `1Yx10Y`, `2Yx10Y`, or `5Yx10Y` swaption normal
   volatility increases the value of the replicating OTM swaption strip and generates positive P&L!

## Isolating pure $\sigma_N^2$ convexity and wing replication bounds

To isolate pure CMS convexity away from yield-curve slope, put the market on a **strictly flat
`4.00%` `SOFR` curve** so every forward swap rate equals `4.0000%`, then compare `45 bp` vs `110 bp`
normal swaption volatility and test the effect of truncating Hagan's integration wings
(`CmsReplicationConfig`):

[cms-replication-bounds.py](../../examples/cms-swaps-and-static-replication/cms-replication-bounds.py)

Check the quadratic volatility scaling and wing-cutoff behavior:

- At `45 bp/yr` normal vol on a flat `4.00%` curve, the 5Y-into-10Y CMS par rate is `4.0156%`
  (`+1.56 bp` pure convexity).
- Raising vol by $2.44\times$ to `110 bp/yr` (a $\sim 6\times$ increase in variance $\sigma_N^2$!)
  scales the pure convexity pickup by nearly $6\times$ to **`+9.31 bp`** (`4.0931%`)!
- Truncating `CmsReplicationConfig` from TenorQuant's default `[-2%, 20%]` (`120` composite Simpson
  subintervals per wing) down to a tight `[2%, 6%]` corridor clips `-1.20 bp` (`4.0812%`) of deep-OTM
  payer/receiver tail value — matching market convention where CMS caps/floors or broker quotes specify
  explicit replication strike cutoffs.

## Try it live — Day-1 desk drills

1. **Flip to a CMS payer (`pay_cms=True`):** In `cms-convexity-and-par.py`, change `pay_cms` to
   `True` on `CMS-5Y-10Y-REC` and verify that every `SWAPTION:...` vega bucket flips negative (a CMS
   payer is *short* convexity and must buy OTM swaptions to hedge!).
2. **Test a `2Y` vs `30Y` CMS index:** Change `cms_swap_tenor` from `"10Y"` to `"2Y"` (after adding a
   `2Y` swaption column) and observe how a shorter underlying swap annuity $A_{2\text{Y}}(T)$
   dramatically shrinks the CMS convexity adjustment.

See [Rates options](../../methods/rates-options.md) for the exact Hagan annuity-mapping derivatives
$g''(K)$ and composite Simpson quadrature bounds. Next, **Short-rate models and rates exotics** moves
from single-reset static replication to multi-date dynamic yield-curve models (`HullWhite1F`, `G2++`,
and `Cheyette`).
