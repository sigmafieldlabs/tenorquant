---
description: Price k-th-to-default credit baskets and synthetic index tranches with the One-Factor Gaussian Copula, and understand opposite correlation sensitivity across equity, mezzanine and senior slices.
numbers: [1, 3, 5]
---

# Gaussian-copula baskets and tranches

Single-name survival curves tell us the marginal probability $1 - Q_i(0, t)$ that each individual
company $i$ defaults by horizon $t$. They say **nothing** about whether defaults across a portfolio
of companies happen **independently one by one** or **cluster together in systemic recessions**!

Every multi-name structured credit product — **First-to-Default (`FtD`)** and **$k$-th-to-Default
(`NtD`) baskets**, **synthetic CDS index tranches (`CDX` `0–3%`, `3–7%`, `7–10%`)**, and **bespoke
`CSO` tranches** — is fundamentally a trade on **default correlation $\rho$**.

## The One-Factor Gaussian Copula (`Li` / `Andersen–Sidenius–Basu`)

In TenorQuant's `OneFactorGaussianCopula`, each obligor $i \in \{1, \dots, M\}$ is driven by a
standard normal latent asset variable $X_i$ decomposing into a **common macro factor $Z \sim \mathcal{N}(0, 1)$**
and an **idiosyncratic firm shock $\varepsilon_i \sim \mathcal{N}(0, 1)$**:

$$X_i = \sqrt{\rho}\,Z + \sqrt{1 - \rho}\,\varepsilon_i$$

Obligor $i$ defaults at or before time $t$ ($\tau_i \le t$) whenever $X_i$ falls below its marginal
calibrated survival threshold $c_i(t) = \Phi^{-1}\bigl(1 - Q_i(0, t)\bigr)$.

Here is the mathematical breakthrough that makes large-pool tranche pricing exact and fast:
**conditional on a realization of the macro economy $Z = z$**, all $M$ obligors are **mutually
independent**, each with conditional default probability:

$$p_i(t \mid z) = \Phi\!\left(\frac{\Phi^{-1}\bigl(1 - Q_i(0, t)\bigr) - \sqrt{\rho}\,z}{\sqrt{1 - \rho}}\right)$$

TenorQuant builds the exact conditional portfolio loss distribution recursively via **Andersen–
Sidenius–Basu loss-bucketing convolution** at each Gauss–Hermite quadrature node $z_q$, then
integrates over $Z$ while preserving smooth `Real` dual-number derivatives with respect to every
single constituent hazard curve!

## $k$-th-to-Default baskets: why correlation flips sign from `1st` to `3rd`

Consider a 3-name equal-weighted corporate basket (`NAME1`, `NAME2`, `NAME3` at `180–220 bp` hazard
rates, \$10,000,000 notional, `100 bp` running coupon):

- **1st-to-Default (`k = 1`, "long correlation" for protection seller / "short correlation" for
  buyer):** Triggers as soon as *any one* of the three companies defaults.
  - When $\rho \to 0$ (independent names), the buyer gets nearly the **sum** of all three default
    intensities ($\lambda_1 + \lambda_2 + \lambda_3$).
  - When $\rho \to 1$ (comonotonic names moving in lockstep), all three companies survive or fail
    together — so `1st-to-Default` shrinks down to just the **weakest single name**
    $\max(\lambda_1, \lambda_2, \lambda_3)$! **Higher correlation lowers `1st-to-Default` spreads!**
- **3rd-to-Default (`k = 3`, senior basket):** Only triggers if **all three** companies default!
  When $\rho \approx 0$, three simultaneous defaults are virtually impossible ($p^3 \approx 0$); as
  $\rho$ rises, joint systemic wipeouts become far more probable. **Higher correlation raises
  `3rd-to-Default` spreads!**

Verify that exact opposite correlation monotonicity across $\rho \in \{0.05, 0.40, 0.80\}$ below:

[nth-to-default-correlation.py](../../examples/gaussian-copula-baskets-and-tranches/nth-to-default-correlation.py)

Inspect the numbers across $\rho = 0.05 \to 0.80$:

- Buying `1st-to-Default` protection at `100 bps` running coupon drops in upfront value by more than
  half — from **`+1,012,742.79 USD`** ($\rho = 0.05$) down to **`+502,011.36 USD`** ($\rho = 0.80$).
- Meanwhile, buying `3rd-to-Default` protection rises by over `+\$205,000` — from `-430,812.44 USD`
  up to `-225,834.98 USD` as joint tail-default probability increases!

## Synthetic CDS Index Tranches `[K_1, K_2]` and constituent delta

A **CDS Index Tranche** with attachment point $K_1$ and detachment point $K_2$ (`0 <= K_1 < K_2 <= 1`)
absorbs portfolio fractional cumulative loss $L_t = \sum_{i=1}^M w_i (1 - R_i)\,\mathbf{1}_{\{\tau_i \le t\}}$
strictly inside the slice $[K_1, K_2]$:

$$L_t^{[K_1, K_2]} = \frac{\min(L_t, K_2) - \min(L_t, K_1)}{K_2 - K_1} \in [0, 1]$$

- **Equity Tranche (`[0%, 15%]`, `500 bps` running coupon):** Takes the very first portfolio losses
  (behaving like `1st-to-Default`: protection PV *falls* when correlation $\rho$ increases!).
- **Mezzanine Tranche (`[15%, 30%]`, `100 bps` running coupon):** Buffered by `15%` subordination;
  often exhibits mild or non-monotonic ("hump-shaped") correlation vega.
- **Senior Tranche (`[30%, 60%]`, `100 bps` running coupon):** Only hit in systemic tail crashes
  (protection PV *rises* sharply when correlation $\rho$ increases!).

> [!NOTE]
> **Compound vs Base Correlation:** Because a single flat Gaussian correlation $\rho$ cannot fit
> market quotes across all tranches simultaneously ("correlation skew"), market desks invert
> detachable base tranches $[0, K_2]$ into an upward-sloping **Base Correlation curve**
> $\rho_{\text{base}}(K_2)$ (`analyze_base_correlation_report`) and value mezzanine $[K_1, K_2]$
> slices as the difference of two `[0, K_2]` and `[0, K_1]` base tranches!

Price Equity `[0–15%]`, Mezzanine `[15–30%]`, and Senior `[30–60%]` tranches on a 5-name bespoke
pool and inspect analytical AAD constituent deltas through the Gaussian copula:

[tranche-and-base-correlation.py](../../examples/gaussian-copula-baskets-and-tranches/tranche-and-base-correlation.py)

Look at two subtle institutional insights in that output:

1. **Equity vs Senior correlation polarity:** Raising $\rho$ from `0.15` to `0.55` slashes Equity
   `[0–15%]` protection value from `+1,451,821.87` to `+648,042.05 USD`, while boosting Senior
   `[30–60%]` protection value from `-374,182.49` up to `-160,450.20 USD`.
2. **Constituent dispersion ordering (`NAME1` `+$1,038` > `NAME5` `+$924`):** Why does the *tightest*
   name in the pool (`NAME1` at `200 bp` hazard) have a **larger** marginal delta on the Mezzanine
   `[15–30%]` tranche than the *widest* name (`NAME5` at `280 bp` hazard)? Because `NAME5` already
   has a higher baseline chance of being one of the early defaults absorbed inside the `[0–15%]`
   equity subordination buffer, whereas a spread widening on clean `NAME1` is more likely to be the
   *marginal* second/third default that pushes cumulative loss into the `[15–30%]` mezzanine slice!

## Try it live — Day-1 desk drills

1. **Check sum-of-tranches conservation:** In `tranche-and-base-correlation.py`, price `[0.0, 0.15]`,
   `[0.15, 0.30]`, `[0.30, 0.60]`, and `[0.60, 1.00]` all at `running_coupon = 0.0100` (weighted by
   tranche width $K_2 - K_1$), and verify that their sum is **100% independent of correlation $\rho$**
   and equals the full portfolio index CDS!
2. **Test a Mezzanine correlation hump:** Sweep `rho` across `[0.05, 0.25, 0.50, 0.85]` on
   `MEZZ-15-30` to watch its correlation sensitivity change sign across low vs high correlation
   regimes!

See [XVA, margin and structured credit](../../methods/xva-margin-and-structured-credit.md) for the
Andersen–Sidenius–Basu recursion and base-correlation no-arbitrage monotonicity checks. Module 7
(**Equities and structured notes**) now turns to equity forwards, dividend curves, SSVI option
surfaces, variance/dispersion swaps, and step-down Phoenix autocallables.
