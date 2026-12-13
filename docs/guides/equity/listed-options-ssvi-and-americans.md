---
description: Calibrate arbitrage-free Gatheral-Jacquier SSVI equity index volatility surfaces on Cboe SPX options, understand negative crash skew and AM/PM settlement conventions, and price discrete-dividend American single-stock options via Vellekoop-Nieuwenhuis trees and Crank-Nicolson PDEs.
numbers: [1, 2, 3, 4, 5.10, 7.4, 8.25, 16, 14900, 305.70, 494.30]
---

# Calibrate listed options, SSVI surfaces and Americans

Equity option markets split cleanly into two distinct worlds that every trainee must master on Day 1:

1. **Broad equity index options (`CBOE.SPX.OPT`, `EUREX.OESX.OPT`, `HKEX.HSI.OPT`):** Cash-settled,
   **European-exercise** contracts (`$100` multiplier per index point on `SPX`) where pension funds
   and macro managers systematically buy out-of-the-money (`OTM`) downside puts to insure equity
   portfolios against market crashes.
2. **Single-stock options (`OCC.AAPL.OPT`):** Physically settled (`100` shares per contract),
   **American-exercise** contracts where discrete quarterly cash dividends create sharp ex-dividend
   price drops and early-exercise boundaries right before ex-dividend dates.

> [!NOTE]
> **AM `SOQ` (`CBOE.SPX.OPT`) vs PM-close (`CBOE.SPXW.PM.OPT`) settlement:** Traditional third-Friday
> monthly `SPX` options (`H`, `M`, `U`, `Z` quarterly cycle) stop trading Thursday afternoon and
> settle to Friday morning's **Special Opening Quotation (`SOQ`)** computed from each S&P 500
> constituent's opening print — exposing overnight gap risk! Weekly/Friday `SPXW` options settle to
> the `16:00` ET official closing print (`single_print_close`), while `HKEX.HSI.OPT` settles to a
> `300`-second (`5`-minute) arithmetic average (`EAS`). TenorQuant binds these exact exchange rules
> from sourced reference conventions ([listed option conventions](../../methods/listed-options.md)).

## Negative crash skew and Gatheral–Jacquier `SSVI` surfaces

Since the October 1987 crash, equity index implied volatility has exhibited a steep **negative skew**
with respect to strike $K$: downside `90%`-moneyness crash puts trade many volatility points richer
than `105%`-moneyness upside calls. Two forces reinforce this skew:

- **Institutional hedging demand:** Real-money asset managers are structurally net buyers of index
  puts and net sellers of covered upside calls ("overwriting").
- **The leverage & volatility-feedback effect:** When equity prices fall, corporate debt-to-equity
  leverage rises and realised market volatility surges (`spot–vol correlation` $\rho < 0$).

Interpolating discrete listed strikes with naive cubic splines risks **butterfly arbitrage** (negative
implied risk-neutral density $\partial^2 C / \partial K^2 < 0$) or **calendar-spread arbitrage**
(total implied variance decreasing with maturity at fixed forward moneyness). **Gatheral and Jacquier
(2014)** parameterize total implied Black-76 variance $w(k, \theta_t) = \sigma_{\text{imp}}^2(K, t)\,t$
as a function of forward log-moneyness $k = \ln(K / F_t)$ and ATM total variance $\theta_t$
([SSVI surface methods](../../methods/volatility.md)):

$$w(k, \theta_t) = \frac{\theta_t}{2}\left(1 + \rho\,\varphi(\theta_t)\,k + \sqrt{\bigl(\varphi(\theta_t)\,k + \rho\bigr)^2 + 1 - \rho^2}\right)$$

where $\rho \in (-1, 1)$ controls negative skew slope and $\varphi(\theta_t) > 0$ controls smile
curvature, subject to explicit Gatheral–Jacquier static no-arbitrage constraints
($\theta_t \varphi(\theta_t)(1 + |\rho|) < 4$) and Roger Lee's asymptotic wing-slope bounds.

Run the script below to calibrate a three-expiry (`H27`, `M27`, `Z27`) `CBOE.SPX.OPT` `SSVI` surface,
query smooth interpolated volatilities across `M27` (`2027-06-18`), and value `10`-contract OTM puts
and calls with chained AAD smile sensitivities:

[spx-ssvi-surface-and-chain.py](../../examples/listed-options-ssvi-and-americans/spx-ssvi-surface-and-chain.py)

Inspect the economic impact of the `7.4`-vol-point skew (`22.80%` at `5500` vs `15.41%` at `6300`):

- **Asymmetric wing pricing:** Relative to the `M27` forward `5,994.30`, the `5500` put sits
  `494.30` pts (`8.25%`) OTM while the `6300` call sits only `305.70` pts (`5.10%`) OTM. Yet `10`
  contracts (`$100` multiplier) of the much-further-OTM `5500` put cost **`191,362.60 USD`**,
  exceeding the closer-to-the-money `6300` call (**`154,434.18 USD`**) by nearly `$37,000`!
- **Localized `SSVI` vega on the AAD ladder:** Bumping `EQOPT:CBOE.SPX.OPT:M27:5500` by `+1 bp`
  (`+0.01%` vol) moves PV by `+$149` — i.e., **`+$14,900` vega per `+1.0` vol point** across `10`
  `SPX` contracts, with zero leakage into `H27` or `Z27`.

## American single-stock options with discrete cash dividends

Unlike European index options, a single-stock option (`"type": "american_stock_option"`) permits the
holder to exercise at any time $\tau \in [0, T]$ for immediate intrinsic payoff $(S_\tau - K)^+$ or
$(K - S_\tau)^+$. When the stock pays discrete cash dividends $D_i$ on ex-dividend dates $t_i$, the
stock price jumps downward across the ex-dividend open by $S_{t_i^+} = S_{t_i^-} - D_i$:

- **Deep-ITM American Puts:** Exercising early delivers strike cash $K$ immediately, earning risk-
  free interest $r K\,\mathrm{d}t$. However, waiting until *just after* an imminent ex-dividend drop
  captures $+D_i$ of intrinsic put gain — so optimal put exercise balances interest $r K$ against
  upcoming discrete dividends!
- **ITM American Calls:** On a non-dividend-paying stock with $r \ge 0$, early call exercise is
  **never** optimal because exercising sacrifices downside insurance $(K - S_T)^+$ and forfeits
  interest on $K$. With discrete cash dividends, early call exercise can **only ever be optimal at
  the instant $t_i^-$ immediately preceding an ex-dividend drop**, when capturing $D_i$ exceeds
  foregone strike interest $K(1 - e^{-r(T - t_i)})$ plus remaining time value!

> [!WARNING]
> **Why naive escrowed-dividend trees fail on American calls:** Subtracting all future dividend PVs
> from spot at $t = 0$ (the "escrowed dividend approximation") understates stock volatility prior to
> ex-dividend dates and mislocates the pre-dividend call exercise boundary. TenorQuant implements
> both the **Vellekoop–Nieuwenhuis (2006) discrete-dividend trinomial tree** (`use_tree=True`,
> applying exact jump-continuity interpolation $V(S, t_i^-) = \max(\text{intrinsic}, V(S - D_i, t_i^+))$
> across every ex-date) and a **1D Crank–Nicolson / Rannacher PDE solver** (`use_tree=False`) with
> linear complementarity early-exercise projection ([American option methods](../../methods/equity-commodity-and-strategies.md)).

Compare Vellekoop–Nieuwenhuis trinomial tree (`200` steps) against 1D Crank–Nicolson PDE
(`220 x 160` grid) on `10` contracts (`1,000` shares) of `AAPL` (`spot = 225.00`, four `$2.50`
quarterly cash dividends):

[american-stock-tree-vs-pde.py](../../examples/listed-options-ssvi-and-americans/american-stock-tree-vs-pde.py)

Check the cross-engine precision across `1,000` shares:

- **Deep-ITM `260` American Put:** Tree (`47,829.06 USD`, or `$47.829/sh`) and 1D PDE (`47,823.31 USD`,
  or `$47.823/sh`) agree within **`+5.75 USD`** (`$0.0058/sh` — half a cent per share!).
- **ITM `200` American Call across `4` ex-dividend jumps:** Tree (`37,581.65 USD`) and 1D PDE
  (`37,581.93 USD`) agree within **`-0.28 USD`** (`$0.0003/sh` — three-hundredths of a cent per
  share!).

## Try it live — Day-1 desk drills

1. **Watch chained `SSVI` AAD distribute interior-strike vega:** In `spx-ssvi-surface-and-chain.py`,
   change `strike=5500.0` on `put_5500` to an off-pillar strike `strike=5700.0` and re-run to watch
   calibrated AAD split vega smoothly across all three `M27` smile quotes (`5500`, `5900`, `6300`).
2. **Trigger early call exercise before a special dividend:** In `american-stock-tree-vs-pde.py`,
   raise the November ex-dividend (`"2027-11-12"`, one week before `"2027-11-19"` expiry!) from
   `2.50` to `12.00` (`$12/sh` special cash dividend) and observe both the tree and PDE capture
   immediate pre-ex-date call exercise value.
