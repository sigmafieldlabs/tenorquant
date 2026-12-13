---
description: Price European payer and receiver swaptions on an expiry-by-tail normal-volatility cube, understand Physical vs Collateralized Cash vs Par-Yield settlement measures, and read joint chained-AAD rate DV01 and bucketed vega.
numbers: [0.3989, 4.35, 24.6, 38%, 38.38, 4415.99, 1643, 4350, 149200]
---

# Swaptions and swaption cubes

European **swaptions** (options to enter an interest-rate swap on a future expiry date) are the
backbone of global fixed-income volatility markets. On any trading day, mortgage servicers buy
receiver swaptions to hedge homeowner refinancing waves when yields drop, pension and insurance ALM
desks buy long-dated receivers (`5Yx30Y`, `10Yx30Y`) to lock in liability reinvestment floors,
corporate treasurers buy payer swaptions (`1Yx5Y`, `2Yx10Y`) ahead of bond issuance, and macro
funds trade straddles and curve-volatility switches across the **expiry-by-tail swaption grid**.

## Desk context: payer vs receiver and the `Expiry x Tail` grid

Every European swaption is identified by two tenors written `Expiry x Tail` (for example `1Yx5Y` or
`2Yx10Y`) plus an exercise right and fixed strike rate $K$:

- **Option expiry ($T_{\text{exp}}$, e.g. `1Y` or `2Y`):** The single future decision date on which
  the option holder chooses whether to enter the swap (typically spot-starting two business days
  after $T_{\text{exp}}$).
- **Underlying swap tail ($\tau$, e.g. `5Y` or `10Y`):** The length of the forward-starting swap
  entered upon exercise. A `1Yx5Y` swaption therefore references rates spanning **Year 1 to Year 6**
  on today's yield curve (`2Yx10Y` spans **Year 2 to Year 12**).
- **Payer swaption (`payer=True`, call on swap rate):** Grants the right to **pay fixed rate $K$**
  and receive floating `RFR` on the underlying swap. A payer swaption profits when forward swap
  rates **rise** above $K$ ($\text{DV01} > 0$).
- **Receiver swaption (`payer=False`, put on swap rate):** Grants the right to **receive fixed rate
  $K$** and pay floating `RFR`. Like a call option on bond prices, a receiver swaption profits when
  forward swap rates **fall** below $K$ ($\text{DV01} < 0$).

> [!NOTE]
> **Why forward-starting swaptions carry negative front-end delta:** Because a `1Yx5Y` swap starts
> at `1Y` and ends at `6Y`, its forward swap rate increases when the `5Y`/`10Y` curve pillars rise
> **or** when the `1Y` front-end pillar falls! A long `1Yx5Y` payer swaption therefore exhibits
> **negative `DV01` at the `1Y` pillar** and **positive `DV01` across the `5Y` and `10Y` pillars**.

## Annuity numeraire pricing and ISDA settlement conventions

Let $T_{\text{eff}}$ and $T_m$ denote the effective start and final maturity of the forward-starting
swap, with fixed-leg accrual year fractions $\alpha_j$, payment dates $p_j$, and notional $N$. On a
single collateralized `OIS` curve $P(t, T)$, the forward par swap rate at time $t \le T_{\text{exp}}$
is:

$$S(t) = \frac{P(t, T_{\text{eff}}) - P(t, T_m)}{\sum_{j=1}^{m} \alpha_j \, P(t, p_j)}$$

Define the **discounted swap annuity (PV01 numeraire)**:

$$A(t) = N \sum_{j=1}^{m} \alpha_j \, P(t, p_j)$$

Because $A(t)$ is a strictly positive portfolio of zero-coupon bonds, we can use $A(t)$ as the
pricing numeraire (**forward swap annuity measure** $\mathbb{Q}^{A}$). Since $S(t)\,A(t) = N\bigl(P(t, T_{\text{eff}}) - P(t, T_m)\bigr)$
is also a tradable difference of zero-coupon bonds, their ratio $S(t)$ is a **martingale under
$\mathbb{Q}^{A}$** ($\mathbb{E}^{\mathbb{Q}^A}[S(T_{\text{exp}})] = S(0)$)! Under normal Bachelier
dynamics $\text{d}S_t = \sigma_N\,\text{d}W_t^{A}$, the physical-settlement payoff
$A(T_{\text{exp}})\max\bigl(\omega(S(T_{\text{exp}}) - K), 0\bigr)$ prices cleanly at $t = 0$ as:

$$V_0 = A(0)\left[\omega\bigl(S(0) - K\bigr)\,\Phi(d) + \sigma_N\sqrt{T_{\text{exp}}}\,\phi(d)\right], \qquad d = \frac{\omega\bigl(S(0) - K\bigr)}{\sigma_N\sqrt{T_{\text{exp}}}}$$

with $\omega = +1$ for a payer and $\omega = -1$ for a receiver. By put–call parity,
$V_{\text{payer}}(K) - V_{\text{receiver}}(K) = A(0)\bigl(S(0) - K\bigr)$, which equals the exact
present value of the underlying forward-starting payer swap.

### `Physical` vs `CollateralizedCashPrice` vs `ParYieldCurve` (`SwaptionSettlement`)

Not every exercised swaption creates a multi-year swap on the clearing house blotter; many European
swaptions settle in **a single cash lump sum** at $t_{\text{settle}}$ (typically $T_{\text{exp}} + 2$
business days). TenorQuant implements all three ISDA 2006 / 2021 settlement conventions (see
[Rates options and CMS replication](../../methods/rates-options.md)):

1. **`Physical`:** Counterparties enter (or CCP-clear) the forward-starting swap. The numeraire is
   the exact collateral-curve annuity $A(0) = N\sum_{j=1}^m \alpha_j P(0, p_j)$.
2. **`CollateralizedCashPrice { settlement_lag_days }` (ISDA 2021 standard):** On exercise, the cash
   payout equals the present value of the underlying swap discounted on the agreed **collateral OIS
   curve** to $t_{\text{settle}}$. Multiplying by $P(0, t_{\text{settle}})$ recovers the exact same
   today-discounted annuity $A(0)$ as `Physical` settlement!
3. **`ParYieldCurve { settlement_lag_days }` (Legacy ISDA 2006 cash settlement):** Historically used
   in `EUR` and `GBP` IBOR swaptions before the 2018 ICE/ISDA benchmark reform, this formula
   approximated the cash annuity at exercise using a flat bond-yield formula discounted at the
   **fixing swap rate $S$ itself** (with fixed-leg frequency $f$):

   $$A_{\text{ParYield}}(S) = N \, P(0, t_{\text{settle}}) \sum_{j=1}^{m} \alpha_j \left(1 + \frac{S}{f}\right)^{-f\,\tau(T_{\text{eff}},\, p_j)}$$

> [!WARNING]
> **Why `EUR` and `GBP` markets abandoned `ParYieldCurve` in 2018:** First, once post-2008 `IBOR`
> curves diverged above `OIS` collateral curves, discounting the cash payoff at $S_{\text{IBOR}}$
> systematically underpaid relative to an OIS-discounted physical swap. Second, because
> $A_{\text{ParYield}}(S)$ depends explicitly on the random rate $S$, $\partial A_{\text{ParYield}}/\partial S < 0$
> introduces a spurious **annuity-slope delta and convexity distortion** — which blew up severely
> when `EUR` swap rates approached zero and negative territory! TenorQuant evaluates
> $A_{\text{ParYield}}(S)$ generically in `Dual` and `Dual2`, capturing its exact annuity-slope
> delta and convexity automatically when valuing legacy trades.

## Calibrating a `SwaptionAtmCube` and reading chained-AAD Greeks

In TenorQuant, `swaption_atm_cube` (`"SWAPTION:USD.SOFR.OIS:1Yx5Y"`, etc.) runs in topological
Stage 2 (`rates_vol`) immediately after Stage 1 (`rates`) finishes solving the `USD.SOFR.OIS` curve.
The calibrated `SwaptionCube` interpolates **linearly in swap tenor $\tau$** and **linearly in total
variance $w(T, \tau) = \sigma^2(T, \tau)\,T$ along option expiry $T$** so calendar variance remains
monotone between pillars.

Calibrate a five-pillar `USD.SOFR.OIS` curve out to `15Y` alongside a `2 x 2` normal-vol ATM
swaption cube (`1Y`, `2Y` expiries into `5Y`, `10Y` tails), price ATM, OTM, and off-pillar
swaptions, and display the analytical quote-sensitivity report:

[swaption-cube-and-pricing.py](../../examples/swaptions-and-swaption-cubes/swaption-cube-and-pricing.py)

Walk through the printed figures like a swaption trader checking a live ticket:

- **Forward par rate & napkin ATM check:** Because the `1Y` SOFR rate (`4.18%`) sits above `5Y`
  (`3.88%`), rolling past the first year lowers the `1Yx5Y` forward par rate to `3.8537%`. Using a
  discounted 5-year annuity ratio $A(0)/N \approx 4.35$ and `1Yx5Y` normal vol `86 bp` (`0.0086`),
  our Day-1 rule $0.3989 \times 4.35 \times 0.0086 \times \$10{,}000{,}000 \approx \$149{,}200$
  lands within two tenths of a percent of the exact `$149514.45` PV — and ATM payer equals ATM
  receiver (`$149514.45`) to the cent!
- **Off-pillar variance interpolation (`18Mx7Y`):** Querying `18M` into `7Y` blends total variance
  between `1Y` and `2Y` and interpolates linearly between the `5Y` and `10Y` tails, yielding
  `86.40 bp` implied normal vol and `$242667.16` PV.
- **Joint chained-AAD `DV01` and `Vega` in one pass:** Look at `[Quote Delta (PV / +1 bp)]` for the
  `4.10%` OTM `1Yx5Y` payer (`24.6` bp out of the money):
  - Front-end `USD.SOFR.OIS:1Y` delta is `−$375` while `5Y` (`+$1,342`) and `10Y` (`+$685`) bracket
    the 6-year swap termination date, summing to roughly `+$1,643` per `+1 bp` parallel shift (about
    38% option delta on a `~$4,350 / bp` forward swap).
  - Simultaneously, `SWAPTION:USD.SOFR.OIS:1Yx5Y` reports `+$1,669` of normal-vol **vega** per
    `+1 bp` vol move, while the other three cube pillars show zero leakage.

## Comparing `Physical`, `CollateralizedCashPrice` and `ParYieldCurve`

Now compare all three `SwaptionSettlement` modes on an in-the-money `2Yx10Y` payer swaption
(\$25,000,000 notional struck at `3.80%`, spanning Year 2 to Year 12):

[physical-vs-cash-settlement.py](../../examples/swaptions-and-swaption-cubes/physical-vs-cash-settlement.py)

Inspect the three rows side by side:

1. **Exact ISDA 2021 parity:** `Physical` and `Collateralized cash (T+2)` match identically across
   present value (`$1134658.62`), net SOFR rate `DV01` (`+$10071.09 / bp`), and `2Yx10Y` normal-vol
   `Vega` (`+$10536.80 / bp`), confirming why post-reform collateralized cash swaptions can be
   risk-managed interchangeably with physically cleared swaptions.
2. **Legacy `ParYieldCurve` valuation & delta wedge:** Discounting the 10-year cash annuity at the
   flat forward swap rate reduces PV by `$4415.99` (to `$1130242.63`) and shaves `$38.38 / bp` off
   rate `DV01` (`+$10032.71 / bp`) because a rising swap rate shrinks $A_{\text{ParYield}}(S)$ at
   the same time it increases intrinsic value $(S - K)^+$.

## Try it live — Day-1 desk drills

1. **Verify payer–receiver–swap parity:** In `swaption-cube-and-pricing.py`, price a `1Yx5Y`
   **receiver** swaption at the same `strike=0.0410` (`payer=False`) and check that
   `pv_payer - pv_receiver` equals $(3.8537\% - 4.1000\%) \times A(0)$ (negative because a `4.10%`
   payer strike is out of the money!).
2. **Switch the cube to `Black76` lognormal quotes:** Replace `0.0086..0.0085` in
   `swaption-cube-and-pricing.py` with lognormal quotes around `0.2230` (`22.30%`) and set
   `"model": {"type": "black76"}` (`VolatilityModel::Black76` in Rust) to compare lognormal vs
   normal `DV01` backbone shifts on `SWPT-1Yx5Y-410-P`.

Next, **Caps, floors and in-arrears RFR caplets** moves from single-expiry swaptions to multi-period
option strips — bootstrapping optionlet surfaces from term cap quotes and deriving why daily
compounded `SOFR` caplets continue accruing volatility *inside* each coupon period.
