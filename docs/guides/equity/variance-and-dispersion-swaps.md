---
description: Replicate OTC variance swaps with a static 1/K^2 Carr-Madan option strip, apply the Jensen convexity correction for volatility swaps, and value seasoned variance and index dispersion packages.
numbers: [1, 2, 8, 50, 100, 2.865, 0.472, 2.01, 25]
---

# Variance and dispersion swaps

A vanilla ATM straddle gives an equity trader exposure to volatility — *today*. Tomorrow, if the
`S&P 500` drops `5%`, spot moves away from the straddle's strike, dollar gamma and vega decay, and
the trader is left holding path-dependent spot risk rather than pure realized volatility.

Institutional volatility desks solve that strike-dependency problem with **OTC Variance Swaps**
(`TradePayloadSpec::VarianceSwap`) and **Index Dispersion Swaps** (`TradePayloadSpec::DispersionSwap`),
delivering pure, constant-dollar exposure to realized return variance across the entire life of the
contract.

## Variance notional vs vega notional

At maturity $T$ (`total_days = 252`), a variance swap pays the difference between annualized
realized log-return variance $\hat{\sigma}_{\text{real}}^2$ and the fixed variance strike
$K_{\text{var}}^2$:

$$\text{Payoff}_{\text{var}}(T) = N_{\text{var}}\,\bigl(\hat{\sigma}_{\text{real}}^2 - K_{\text{var}}^2\bigr), \qquad \hat{\sigma}_{\text{real}}^2 = \frac{252}{M}\sum_{j=1}^{M}\left(\ln\frac{S_{t_j}}{S_{t_{j-1}}}\right)^2$$

Wait — why do traders quote **vega notional** $N_{\text{vega}}$ (`\$100,000` per `+1%` vol point)
over the phone instead of variance notional $N_{\text{var}}$? Because squared percentages are
unintuitive for risk limits! Differentiating $\sigma^2 - K_{\text{var}}^2$ at $\sigma = K_{\text{var}}$
shows $\Delta(\sigma^2) \approx 2 K_{\text{var}} \Delta\sigma$, so TenorQuant converts vega notional
into variance notional automatically via:

$$N_{\text{var}} = \frac{N_{\text{vega}}}{0.02 \, K_{\text{var}}}$$

At `strike_vol = 0.1950` (`19.50%`) and `vega_notional = 100,000`, a `+1%` move in realized vol from
`19.50%` to `20.50%` pays approximately `\$100,000` (`+\$102,564` with positive variance convexity!).

## Carr–Madan $1/K^2$ static replication & volatility-swap convexity

How can a desk hedge path-dependent realized variance *without* knowing the true stochastic-vol
process? By the celebrated **Carr–Madan / Demeterfi–Derman–Kamal–Zou (`DDKZ`) identity**, decomposing
$-\ln(F_T / F_0)$ around the forward price $F_0$ yields an exact **static strip of out-of-the-money
(`OTM`) puts and calls weighted by $1/K^2$**:

$$K_{\text{var}}^2 = \frac{2}{T \, P(0, T)} \left( \int_0^{F_0} \frac{\text{Put}(K)}{K^2}\,\text{d}K + \int_{F_0}^{\infty} \frac{\text{Call}(K)}{K^2}\,\text{d}K \right)$$

Notice two huge consequences that every Day-1 equity-vol trader must internalize:

1. **$K_{\text{var}} > \sigma_{\text{ATM}}$ under put skew:** Because the integrand divides by
   $K^2$, low-strike `OTM` crash puts ($K \ll F_0$) receive disproportionately large weights *and*
   carry steeper implied volatilities! On an equity index with negative skew, fair variance-swap vol
   always sits **`2–4` vol points above ATM implied vol**.
2. **Volatility swaps (`is_volatility_swap = True`) trade *below* variance swaps:** A volatility
   swap pays linear volatility $N_{\text{vega}}(\hat{\sigma}_{\text{real}} - K_{\text{vol}})$. Since
   $\sigma = \sqrt{\sigma^2}$ is a strictly concave square-root function, **Jensen's inequality**
   guarantees $\mathbb{E}[\hat{\sigma}] < \sqrt{\mathbb{E}[\hat{\sigma}^2]}$, approximated by the
   vol-of-vol convexity adjustment (`vol_of_vol` $\nu$):

$$K_{\text{vol}} \approx K_{\text{var}} - \frac{\nu^2 \, T}{8 \, K_{\text{var}}}$$

Calibrate a 5-strike `SPX Z27` `SSVI` surface, price both a `19.50%`-strike variance swap and a
matching volatility swap (`vol_of_vol = 0.35`), and inspect the chained `AAD` vega profile across
listed strikes:

[carr-madan-variance-vs-vol.py](../../examples/variance-and-dispersion-swaps/carr-madan-variance-vs-vol.py)

Inspect every number in that output:

- **Put-skew convexity wedge (`21.510%` vs `18.645%` ATM):** Even though `Z27` `K = 5900` ATM
  implied vol is `18.645%`, integrating $Q_{\text{OTM}}(K)/K^2$ across the `SSVI` put wing lifts fair
  `K_var` by **`+2.865` vol points to `21.510%`** (`+\$2,023.00` MTM gain vs the `19.50%` strike, roughly
  `+2.01` vol points $\times$ `\$100k`/vol-pt discounted!).
- **Jensen vol-swap discount (`21.038%` vs `21.510%`):** With `35%` vol-of-vol, the concave
  square-root payoff pulls fair `K_vol` down by **`-0.472` vol points** (`PV +\$1,472.34`).
- **$1/K^2$ wing vega in `Trade Risk`:** Look at `EQOPT:CBOE.SPX.OPT:Z27:5000` (`+$13.56/bp`, i.e.,
  `+\$1,356` per vol point!) vs `Z27:5900` (`−$5.41/bp` due to `SSVI` spline coupling) and `Z27:6800`
  (`+$9.00/bp`): the `5000` downside put carries `50%` more vega sensitivity than the `6800` upside call!

## Mid-life seasoned variance & index dispersion swaps

Two post-trade and multi-asset workflows build directly on `VarianceSwap`:

- **Seasoned variance swaps (`elapsed_days > 0`):** Halfway through the trade (`126` of `252` days),
  total expected variance blends locked-in historical variance $\hat{\sigma}_{\text{past}}^2$ with
  remaining `SSVI` forward variance:
  $$\mathbb{E}_t[\hat{\sigma}_{\text{full}}^2] = \frac{n_{\text{elapsed}}}{N_{\text{total}}}\,\hat{\sigma}_{\text{past}}^2 + \frac{N_{\text{total}} - n_{\text{elapsed}}}{N_{\text{total}}}\,K_{\text{var, rem}}^2$$
- **Index dispersion swaps (`DispersionSwap`):** Because index variance equals weighted single-stock
  variance plus cross-stock covariance ($\sigma_{\text{idx}}^2 \approx \sum_i w_i^2 \sigma_i^2 + \bar{\rho}\sum_{i \neq j} w_i w_j \sigma_i \sigma_j$), going **long constituent single-stock variance**
  (`AAPL`, `MSFT`, `NVDA`) and **short `SPX` index variance** is a pure **short implied correlation
  ($\bar{\rho}$)** trade!

Value a mid-life seasoned `SPX` variance swap that realized `25%` vol (`0.0625` variance) over its
first `126` days alongside a 3-stock `SPX` dispersion package:

[seasoned-var-and-dispersion.py](../../examples/variance-and-dispersion-swaps/seasoned-var-and-dispersion.py)

Check the numbers:

- **Seasoned lock-in (`+4,015.49 USD`):** Realizing `25.0%` vol (`0.0625` variance) over the first
  half of the year nearly doubles the swap's positive MTM from `+\$2,023.00` to `+\$4,015.49`, while cutting
  remaining forward vega exposure in half (`50%` seasoned).
- **Implied correlation (`21.5%`):** When `SPX` implied variance (`21.51%`) drops below the
  constituents' `20.50%` index strike leg while constituent forward vols sit slightly below their
  strikes, `DispersionSwap` reports both package MTM (`-2,071.64 USD`) and **market-implied pair
  correlation (`21.5%`)** in `par_rate_or_spread`.

## Try it live — Day-1 desk drills

1. **Flatten the skew:** Set all five `EQOPT:CBOE.SPX.OPT:Z27:*` quotes to `0.1860` in
   `carr-madan-variance-vs-vol.py` and verify that `Fair Variance Swap Strike (K_var)` collapses
   straight down onto `18.600%` ATM implied vol!
2. **Correlation spike stress:** In `seasoned-var-and-dispersion.py`, raise `Z27` `SPX` option quotes
   by `+0.05` (`+5` vol points, simulating a macro correlation spike toward `70%+`) while holding
   single-stock vols fixed, and watch the long-dispersion package lose money as implied correlation jumps!

See [Equities, commodities and strategies](../../methods/equity-commodity-and-strategies.md) for composite Simpson `SSVI`
log-moneyness quadrature. Next, **Autocallables, cliquets and equity notes** wraps barrier-contingent
memory coupons and worst-of baskets into retail and private-bank structured notes.
