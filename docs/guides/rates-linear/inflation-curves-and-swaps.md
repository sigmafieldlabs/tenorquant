---
description: Understand CPI observation lags, flat vs daily linear TIPS indexation, seasonality, forward CPI curve calibration from zero-coupon inflation swaps, YoY swaps, linkers, and deflation floors.
numbers: [1, 2, 3, 5, 8, 12, 12.3, 15, 20, 100, 100.69, 2005]
---

# Build inflation curves, swaps and linkers

Nominal bonds and swaps promise fixed currency amounts whose real purchasing power erodes whenever
consumer prices rise. **Inflation-linked markets** allow pension funds, insurers, infrastructure
operators, and sovereign treasuries to transfer consumer-price risk directly — anchoring real yields
across `USD` (`TIPS`), `EUR` (`OATi`, `OAT€i`, `Bund€i`), `GBP` (`Index-Linked Gilts`), and `JPY`
(`JGBi`).

At first glance, an inflation curve looks like a foreign-currency discount curve where "real units"
play the role of the foreign currency. Three institutional realities make inflation engineering
uniquely rich on a trading desk: **monthly publication lags**, **flat vs daily indexation rules**,
and **intra-year CPI seasonality**.

## Reference `CPI` indices, observation lags, and daily interpolation

Unlike overnight `SOFR` or `ESTR`, which publish at a fixed morning cutoff every business day,
consumer price indices are compiled once a month from nationwide retail price surveys:

| Market | Benchmark Index ID | Statistical Agency | Standard Swap Lag | Linker Indexation |
| --- | --- | --- | --- | --- |
| United States | `US.CPI.U` | BLS (CPI-U NSA) | `3` months | Daily linear (`TIPS`) |
| Eurozone | `EU.HICP.EX.TOBACCO` | Eurostat (HICP ex-Tob.) | `3` months | Daily linear (`OAT€i`) |
| United Kingdom | `UK.RPI` | ONS (Retail Prices Index) | `2` months | Reference month (`RPI` swap) / `3M` daily (modern Linkers) |

Because statistical agencies require several weeks after month-end to publish a month's non-
seasonally-adjusted (`NSA`) index level, every inflation derivative specifies an **observation lag**
$L$ (`observation_lag_months`, typically `3` in `USD`/`EUR` and `2` in `GBP`) together with an
[indexation rule](../../methods/inflation.md):

1. **Whole reference-month observation (`ReferenceMonth` — interdealer `ZCIIS` & `UK.RPI` swaps):**
   A cashflow in calendar month $M$ references the single published CPI figure for lagged month
   $M - L$:

   $$I_{\text{ref}}(t) = I_{M - L}$$

   For example, under a 3-month lag, a swap maturing in November 2031 references the **August 2031**
   CPI fixing regardless of which day in November the swap matures.
2. **Daily linear interpolation (`TIPS` / `OATi` cash-bond convention):** Because sovereign bonds
   settle and accrue real interest on every calendar day $t$ of a month containing $D_t$ days,
   Treasury regulations assign $I_{M - 3}$ to day `1` of the month and linearly interpolate toward
   $I_{M - 2}$:

   $$I_{\text{daily}}(t) = I_{M - 3} + \frac{\operatorname{day}(t) - 1}{D_t}\,\bigl(I_{M - 2} - I_{M - 3}\bigr)$$

### Intra-year `CPI` seasonality

Because inflation contracts reference **non-seasonally-adjusted** indices (`US.CPI.U` NSA, `HICP`
ex-Tobacco NSA), monthly CPI increments follow a repeatable annual wave: spring/summer gasoline and
travel price surges lift CPI from March through July, while post-holiday retail discounting depresses
autumn/winter readings. When bootstrapping a monthly forward `CpiCurve` from annual benchmark quotes
(`1Y`, `2Y`, `5Y`, `10Y`), passing an optional 12-month multiplicative `seasonality` vector overlays
empirical monthly seasonal factors onto smooth underlying trend inflation without disturbing exact
annual benchmark repricing.

> [!NOTE]
> **Topological solver staging:** Because Zero-Coupon Inflation Swap (`ZCIIS`) residuals discount
> terminal payoffs on the nominal curve $P_{\text{nom}}(0, T)$ (and `par_rate` solves depend purely
> on base vs forward CPI), TenorQuant automatically sequences `"type": "cpi_curve"` (`inflation_cpi`
> stage) after the domestic nominal `rate_curve`, propagating [exact two-stage analytical Jacobians](../../methods/calibration-and-solver-chains.md)
> from both nominal `OIS` and `ZCINF` quotes into every inflation trade!

## Zero-Coupon (`ZCIIS`) vs Year-on-Year (`YoYIIS`) inflation swaps

### Zero-Coupon Inflation-Indexed Swaps (`ZcInflationSwap`)

The `ZCIIS` is the fundamental curve-building instrument of inflation markets (`"ZCINF:<INDEX>:<TENOR>"`).
No cash changes hands until maturity $T$ (year fraction $y$ from start). At $T$, the fixed-rate
payer (`pay_fixed=True` — often called the **inflation buyer** or **breakeven receiver**) pays
compounded fixed growth against cumulative realized CPI growth over base index $I_0$:

$$\text{PV}_{\text{ZCIIS}}(0) = N \cdot P_{\text{nom}}(0, T) \cdot \left[\left(\frac{I_T}{I_0} - 1\right) - \bigl((1 + K)^y - 1\bigr)\right]$$

Setting $\text{PV}_{\text{ZCIIS}}(0) = 0$ cancels $P_{\text{nom}}(0, T)$ and $-1$, pinning down the
forward CPI level $I_T$ directly from the market **par breakeven inflation rate** $K_{\text{par}}$:

$$I_T = I_0 \cdot \bigl(1 + K_{\text{par}}\bigr)^y \iff K_{\text{par}} = \left(\frac{I_T}{I_0}\right)^{1/y} - 1$$

### Year-on-Year Inflation-Indexed Swaps (`YoyInflationSwap`)

Corporates and utilities whose revenues reset annually prefer **Year-on-Year Inflation Swaps**, which
exchange annual floating CPI growth $\frac{I_{T_j}}{I_{T_{j-1}}} - 1$ against a flat fixed rate
$K_{\text{YoY}}$ on each annual payment date $T_j$:

$$\text{PV}_{\text{YoYIIS}}(0) = N \sum_{j=1}^{n} \alpha_j \, P_{\text{nom}}(0, T_j) \left[\left(\frac{I_{T_j}}{I_{T_{j-1}}} - 1\right) - K_{\text{YoY}}\right]$$

Notice why $K_{\text{YoY, par}}$ generally differs from the $n$-year bullet `ZCIIS` rate $K_{\text{ZC, par}}$:
annual `YoY` coupons weight earlier years more heavily through larger front-end discount factors
$P_{\text{nom}}(0, T_1) > P_{\text{nom}}(0, T_n)$ (and in full stochastic real-rate models such as
Jarrow–Yildirim, delayed observation/discounting correlation adds a small YoY convexity adjustment).

Calibrate a joint `USD.SOFR.OIS` + `US.CPI.U` market from `1Y`–`10Y` quotes, inspect the 5-year
lagged forward CPI index, compare `5Y ZCIIS` against `5Y YoYIIS`, and display the two-stage quote
risk report:

[cpi-curve-and-zciis-yoyiis.py](../../examples/inflation-curves-and-swaps/cpi-curve-and-zciis-yoyiis.py)

Check every output figure against desk intuition:

- **Forward CPI check:** Starting from `base_cpi = 315.0` at `2.3500%` annual breakeven inflation,
  5 years of compounding lifts August 2031 CPI toward $315.0 \times (1.0235)^5 \approx 353.8$
  (`354.2899` at `2031-08-20`).
- **Off-market `ZCIIS` PV and `IE01`:** Receiving `2.3500%` par inflation against `2.1500%` fixed
  (`+20 bps` ITM) on `$20M` generates terminal gain $\$20\text{M} \times (1.0235^5 - 1.0215^5) \approx +\$219{,}400$,
  which discounts at `3.95%` 5-year `SOFR` ($P(0, 5\text{Y}) \approx 0.820$) to `+179792.29 USD`,
  with `ZCINF:US.CPI.U:5Y` inflation delta (`IE01`) of `+$9,025/bp`.
- **Why an inflation swap has nominal `SOFR` delta (`-$90.78/bp`):** Because `ZCIIS-5Y-215` has a
  positive `+$179,792` mark-to-market PV paid in 5 years, a `+1 bp` rise in `USD.SOFR.OIS:5Y`
  discounts that future profit more heavily ($\approx -5 \times 0.0001 \times \$179{,}792 \approx -\$90$)!
- **`YoYIIS` vs `ZCIIS` slope effect:** Because front-end inflation (`1Y = 2.60%`, `2Y = 2.45%`) sits
  above `5Y` (`2.35%`), discount-factor-weighted annual `YoYIIS` clears `+0.78 bps` higher at
  `2.3578%`.

## Inflation-linked bonds (`TIPS`) and deflation floors

An **Inflation-Linked Bond** (`InflationLinkedBond`, such as a US `TIPS`) carries a fixed contractual
**real coupon rate** $c_{\text{real}}$ applied to principal indexed by $\frac{I_{T_j}}{I_0}$,
paying nominal cash coupons $C_j = N \cdot c_{\text{real}} \cdot \alpha_j \cdot \frac{I_{T_j}}{I_0}$.

To protect bondholders against sustained cumulative deflation ($I_{T_n} < I_0$), US `TIPS` and Euro
linkers embed a **`100%` original-principal deflation floor** (`deflation_floor=True`) on **final
principal redemption only** (coupons remain unfloored):

$$V_{\text{redemption}}(T_n) = N \cdot \max\!\left(\frac{I_{T_n}}{I_0}, \, 1\right) = N \cdot \frac{I_{T_n}}{I_0} + N \cdot \max\!\left(1 - \frac{I_{T_n}}{I_0}, \, 0\right)$$

Decomposing $V_{\text{redemption}}$ that way reveals an essential desk equivalence: **a `TIPS` bond
equals an unfloored real bond plus a long `0.00%`-strike Zero-Coupon Inflation Floor
(`InflationCapFloor` with `strike=0.0, is_cap=False, is_yoy=False`)!**

> [!TIP]
> **The Fisher real-yield napkin check:** Before running a pricer, subtract the 5-year `ZCIIS`
> breakeven (`2.35%`) from the 5-year nominal `OIS` rate (`3.95%`) to estimate the 5-year **real
> yield**: $r_{\text{real}} \approx r_{\text{nom}} - \pi_{\text{BE}} \approx 1.60\%$. Any newly
> issued 5-year `TIPS` with a `1.75%` real coupon (`+15 bps` rich to the `1.60%` real yield) must
> price roughly `15 bps * 4.6 yr ~ +0.69` points above `100` par (`~$10,069,000` on `$10M` face)!

Run the script below to verify the Fisher real-yield price of a newly issued `1.75%` 5-year `TIPS`,
measure the deterministic principal-floor rescue on a seasoned high-base `TIPS` (`base_cpi=365.0`),
and contrast a 5-year `0%` cumulative ZC deflation floor against a 5-year `3%` annual `YoY`
inflation cap:

[tips-linker-and-deflation-floor.py](../../examples/inflation-curves-and-swaps/tips-linker-and-deflation-floor.py)

Examine all three results:

- **Fisher check confirmed:** `TIPS-175-NEW` values at `10,069,283.03 USD` (`100.69` per `100` real
  face), matching our `1.75%` real coupon minus `~1.60%` real yield napkin estimate!
- **Principal floor rescue (`+251,842.02 USD`):** When `base_cpi = 365.0` exceeds projected maturity
  CPI (`~353.8`), an unfloored linker suffers a `-3.06%` principal writedown (`~$306k` at maturity,
  worth `+$251,842.02` discounted back to today) that `deflation_floor=True` completely restores.
- **Why a new `0%` cumulative ZC floor costs `19.74 USD` while a `3%` YoY cap costs `323,398.24 USD`:**
  At `1.50%` annualized CPI volatility, cumulative 5-year inflation must overcome a `+12.3%`
  compounded drift cushion (`5 * 2.35%`) to breach `0%` at maturity, leaving the ZC floor deep
  out-of-the-money — whereas each annual `YoY` caplet strike (`3.00%`) sits less than half a
  standard deviation above forward annual inflation (`2.35%`–`2.60%`)!

## Try it live — Day-1 desk drills

1. **Add monthly CPI seasonality:** In `cpi-curve-and-zciis-yoyiis.py`, add
   `"seasonality": [0.996, 0.998, 1.001, 1.003, 1.004, 1.005, 1.003, 1.001, 0.999, 0.998, 0.996, 0.996]`
   to the `"cpi_curve"` stage dict. Verify that the `5Y ZCIIS` benchmark still reprices `2.3500%`
   while off-anniversary monthly `market.cpi_value("US.CPI.U", ...)` queries reflect the seasonal
   summer peak!
2. **Stress deflation-floor vega:** In `tips-linker-and-deflation-floor.py`, raise
   `"cpi_volatility"` on `zc_floor` from `0.0150` to `0.0350` (`3.50%` macro-crisis CPI vol) and
   watch the `0%` ZC deflation floor value jump by orders of magnitude as left-tail deflation
   probability becomes material.
