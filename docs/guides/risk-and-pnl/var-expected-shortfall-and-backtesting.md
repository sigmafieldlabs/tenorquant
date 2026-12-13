---
description: Contrast Historical and Gaussian Parametric Value-at-Risk against coherent Expected Shortfall, decompose portfolio VaR additively with Euler Component VaR and PCA, and validate models via Kupiec POF and Christoffersen backtests.
numbers: [1, 2, 3, 4, 10, 100, 69.9]
---

# VaR, Expected Shortfall and backtesting

Sensitivities (`DV01`, `CS01`, `Vega`, `Gamma`) tell a desk head *where* a book is exposed, while
deterministic scenarios test *named* macro shocks. Yet risk committees, prime brokers, and banking
regulators still ask a single probabilistic question at the end of every trading day:

> *"Given the historical volatility and correlation of our active risk factors, how much could this
> multi-currency derivatives book lose over a `1`-day (or `10`-day) horizon in the worst `1%` of
> trading sessions?"*

TenorQuant answers that question from first principles with **Value-at-Risk (`VaR`)**, **Expected
Shortfall (`ES` / `CVaR`)**, **Euler Component `VaR`**, **Principal Component Analysis (`PCA`)**, and
**Kupiec / Christoffersen statistical backtests**.

## Why Basel moved from `99%` `VaR` to Expected Shortfall (`ES`)

Let $L = -\Delta V$ denote the portfolio's `1`-day loss random variable. At confidence level
$\alpha \in (0, 1)$ (`95%` or `99%`):

$$\text{VaR}_\alpha(L) = \inf\bigl\{\ell \in \mathbb{R} : \mathbb{P}(L \le \ell) \ge \alpha\bigr\}, \qquad \text{ES}_\alpha(L) = \mathbb{E}\!\left[L \;\middle|\; L \ge \text{VaR}_\alpha(L)\right]$$

Notice two critical flaws of standalone `VaR` that every Day-1 risk analyst learns:

1. **`VaR` is blind to tail severity:** `99%` `VaR` tells you the *threshold* where the worst `1%`
   of days begins, **not** how catastrophic losses become *beyond* that threshold!
2. **Gaussian Parametric `VaR` understates fat crash tails:** Under a normal distribution
   $\Delta V \sim \mathcal{N}(\mu, \sigma_P^2)$, $\text{VaR}_\alpha = -\mu + \sigma_P \Phi^{-1}(\alpha)$
   and $\text{ES}_\alpha = -\mu + \sigma_P \frac{\phi(\Phi^{-1}(\alpha))}{1 - \alpha}$. Whenever
   real market returns exhibit jump clusters (`4` severe crash days out of `60`), empirical
   **Historical `VaR` and `ES`** jump far above thin-tailed Gaussian estimates!

Compare `95%` and `99%` empirical Historical `VaR`/`ES` against `99%` Gaussian Parametric `VaR`/`ES`
on a fat-tailed `60`-day P&L sample (`Book.historical_var` and `Book.parametric_var`):

[historical-vs-parametric-var.py](../../examples/var-expected-shortfall-and-backtesting/historical-vs-parametric-var.py)

Inspect the fat-tail gap:

- **Gaussian tail blindness (`16,090.87` vs `23,900.00 USD`):** Fitting sample mean and variance to a
  Gaussian curve estimates `99%` `VaR` at only **`16,090.87 USD`** (`ES 18,976.62 USD`), missing the
  empirical crash-cluster losses (`23,900.00 USD`) by nearly `\$7,800`!
- **`95%` `VaR` vs `95%` `ES` (`20,300.00` vs `22,100.00 USD`):** At `95%` confidence (`worst 3`
  days out of `60`), `ES` averages across the entire tail beyond `20,300.00 USD`, lifting the risk
  measure to **`22,100.00 USD`** — and unlike `VaR`, `ES` is **sub-additive** ($\text{ES}(A + B) \le
  \text{ES}(A) + \text{ES}(B)$), guaranteeing that diversification never increases regulatory risk!

## Euler Component `VaR`, `EWMA`, Curve `PCA` & Kupiec Backtesting

When a chief risk officer sees a **`\$67,020`** daily portfolio `VaR`, their immediate follow-up is:
*"Which exact trade or quote factor is consuming that `VaR` budget, and which positions are hedging it?"*

Because portfolio volatility $\sigma_P(w) = \sqrt{w^\top \Sigma w}$ (where $w_i = \partial V / \partial q_i$
is TenorQuant's chained `AAD` quote delta vector and $\Sigma$ is the sample or RiskMetrics
**`EWMA` $\lambda = 0.94$** factor covariance matrix) is **homogeneous of degree `1`**, **Euler's
theorem** decomposes total Parametric `VaR` into **exact additive Component `VaR` contributions**:

$$\text{VaR}_\alpha = \sum_{i=1}^{k} \text{CVaR}_i, \qquad \text{CVaR}_i = w_i \frac{\partial \text{VaR}_\alpha}{\partial w_i} = -w_i \mu_i + \Phi^{-1}(\alpha)\,\frac{w_i\,(\Sigma w)_i}{\sqrt{w^\top \Sigma w}}$$

At the same time, TenorQuant eigendecomposes $\Sigma = Q \Lambda Q^\top$ via **Principal Component
Analysis (`PCA`)** (separating `PC1` parallel level shifts from `PC2` slope/twist and `PC3` butterfly
curvature) and validates `VaR` accuracy over $N = 252$ days using:

- **Kupiec Proportion-of-Failures (`POF`) test:** Likelihood-ratio statistic $\text{LR}_{\text{POF}}$
  testing whether observed `VaR` breaches $x$ match the theoretical exception rate $p = 1 - \alpha$
  (`~2.5` breaches per `252` days at `99%`, Basel **Green Zone** $= 0\text{–}4$ exceptions!).
- **Christoffersen conditional-coverage (`\text{LR}_{\text{cc}}`) test:** Jointly tests exception
  frequency *and* serial independence (detecting clustered volatility breaches!).

Run the complete `252`-day market-risk workflow on `sample_book()` across G10 rates, FX, basis, and
credit (`analyze_book_var_report`):

[euler-component-var-and-pca.py](../../examples/var-expected-shortfall-and-backtesting/euler-component-var-and-pca.py)

Read that risk tearsheet like a senior market-risk manager:

- **Tight Historical / Sample / `EWMA` agreement (`$63,350` / `$67,020` / `$67,283`):** Across `252`
  factor-correlated trading sessions (`5.5 bp` daily vol), empirical `99%` `VaR`, Sample Covariance
  `VaR`, and `EWMA` ($\lambda = 0.94$) `VaR` agree within `6%`, with **`1 / 252` Kupiec exceptions**
  sitting squarely inside the Basel Green Zone!
- **Additive Euler attribution (`78.4% + 35.0% − 8.9% − 7.4% + ... = 100.0%`):**
  - `USD.SOFR.OIS:5Y` (`+$4,498/bp`) drives **`$52,560` (`78.4%`)** of total `VaR`, and `CDS.ACME:5Y`
    (`+$2,233/bp`) adds **`$23,456` (`35.0%`)** — over `113%` combined!
  - Meanwhile, `EUR.ESTR.OIS:2Y` (`−$1,063/bp`) and `GBPUSD.XCS:2Y` (`−$965/bp`) have **negative
    Component `VaR` (`−$5,983` and `−$4,982`)** — proving mathematically that cutting those positions
    would *increase* total book `VaR`!
- **`PCA` factor structure:** The top three principal components (`PC1 = 52.9%`, `PC2 = 8.8%`,
  `PC3 = 8.2%`) explain **`69.9%`** of multi-curve daily quote variance.

## Try it live — Day-1 desk drills

1. **Test Basel `97.5%` FRTB Expected Shortfall confidence:** In `euler-component-var-and-pca.py`,
   change `"confidence": 0.99` to `"confidence": 0.975` (the Basel III `FRTB` standard confidence
   level for Expected Shortfall!) and observe how `Kupiec VaR exceptions` rises toward `~6 / 252`.
2. **Faster volatility decay (`EWMA` $\lambda = 0.85$):** Lower `"ewma_lambda"` from `0.94` to `0.85`
   to overweight recent market swings relative to the equal-weighted `252`-day sample covariance.

See [Market risk](../../methods/market-risk.md) for `EWMA` recursions, Jacobi `PCA` eigensolvers, and
Kupiec/Christoffersen likelihood-ratio derivations. Next, **Day-over-day P&L explain** closes the
daily trading loop by reconciling every dollar of overnight MTM change into carry, fixings, first-
order deltas, and second-order cross-gamma.
