---
description: Understand the post-2008 multi-curve revolution, price IBOR swaps under OIS bi-curve vs mono-curve discounting, route foreign-currency CSA collateral via cross-currency basis, and compute Treasury FVA.
numbers: [1, 3, 6, 24, 35, 80, 300, 846.72, 2311.76]
---

# Route multi-curve, CSA and funding policies

Before August 2007, textbooks and bank swap systems treated "the yield curve" in each currency as a
single object: a desk stripped one `LIBOR` or `EURIBOR` curve, used it to project future floating
coupons, and used that exact same curve to discount every cashflow back to today.

During the 2007–2008 global financial crisis, that **mono-curve** assumption collapsed overnight:

1. **IBOR–OIS credit and liquidity spread blowout:** Unsecured 3-month and 6-month interbank lending
   rates (`LIBOR` / `EURIBOR`) jumped more than `300 bps` above overnight risk-free rates (`OIS`),
   reflecting commercial-bank default and term-funding risk.
2. **CSA collateral earns the overnight rate:** Interdealer and cleared OTC derivatives post daily
   cash variation margin under an ISDA Credit Support Annex (`CSA`) remunerated at the overnight RFR
   (`SOFR`, `ESTR`, `SONIA`, `TONA`) — *not* at 6-month `EURIBOR`. By no-arbitrage collateral
   replication, cashflows must be discounted at the collateral remuneration rate!
3. **Tenor basis segmentation:** Swaps exchanging 3-month `EURIBOR` against 6-month `EURIBOR` began
   trading at a persistent positive spread (`3s6s` basis), proving that each IBOR tenor (`1M`, `3M`,
   `6M`, `12M`) requires its own distinct forward projection curve.

TenorQuant separates **forecast routing** (which curve projects each floating index) from **discount
routing** (which collateral or Treasury funding curve discounts each cashflow currency) cleanly at
both the `Market` calibration level and the individual `Trade` policy level:

| `ValuationPolicySpec` field | Mode / setting | Curve routing & valuation effect |
| :--- | :--- | :--- |
| `curve_framework: "default"` | Standard `Market` routing | Projects on calibrated index curve; discounts on domestic OIS curve |
| `curve_framework: "mono_curve"` | Pre-2008 single-curve mode | Forces both projection and discounting onto one named curve (`discount_curve_id`) |
| `curve_framework: "bi_curve"` | Explicit forecast + OIS pair | Pairs an explicit `forecast_curve_id` with an explicit `discount_curve_id` |
| `curve_framework: "multi_curve_csa"` | Cross-currency cash CSA | Discounts cashflows under foreign `collateral_currency` via XCS / CIP parity |
| `curve_framework: "custom_curves"` | Multi-index basis override | Overrides `discount_curve_id`, `forecast_curve_id`, and `second_forecast_curve_id` |
| `funding_mode: "collateralized"` | Clean CSA discounting | Zero Treasury funding spread adjustment (`FVA = 0`) |
| `funding_mode: "explicit_fva"` | Flow desk + XVA desk split | Keeps `pv` on clean OIS/CSA curve and computes `FVA = PV_clean - PV_funded` |
| `funding_mode: "discount_on_funding"` | All-in Treasury funded PV | Shifts discount curve by `+funding_spread` (or `funding_curve_id`), returning `PV_funded` |

## Bi-curve IBOR valuation versus legacy mono-curve discounting

Consider a fixed-versus-6M-EURIBOR payer swap (`EUR.EURIBOR.6M.IRS`) collateralized in `EUR` cash
earning `EUR.ESTR`. Under post-2008 **bi-curve pricing**, two distinct curves enter the present value:

- **Forecast curve $P^{\text{6M}}(0, T)$:** Projects simple semi-annual 6M EURIBOR forward rates
  $F^{\text{6M}}(0; T_{j-1}, T_j) = \delta_j^{-1}\bigl(P^{\text{6M}}(0, T_{j-1}) / P^{\text{6M}}(0, T_j) - 1\bigr)$
  (note that $P^{\text{6M}}$ is a *pseudo-discount* projection curve, not a tradable zero-coupon bond
  price!).
- **OIS discount curve $P_{\text{EUR},\,\text{EUR}}(0, T)$:** Discounts both fixed and projected
  floating cashflows at `EUR.ESTR`:

$$\text{PV}_{\text{bi-curve}} = \sum_{j=1}^{n_{\text{flt}}} N \, \delta_j \, F^{\text{6M}}(0; T_{j-1}, T_j) \, P_{\text{EUR},\,\text{EUR}}(0, T_j) - K \sum_{i=1}^{n_{\text{fix}}} N \, \alpha_i \, P_{\text{EUR},\,\text{EUR}}(0, T_i^{\text{fix}})$$

> [!WARNING]
> **Why par swaps hide discounting errors (until they season!):** At inception ($K = S_{\text{par}}$),
> a newly struck swap has $\text{PV} = 0$, so changing the discount curve barely moves its initial
> value. Once rates move and the swap goes **in-the-money** ($\text{PV} \gg 0$) or **out-of-the-money**
> ($\text{PV} \ll 0$), discounting that net cashflow asset or liability at `2.60%` EURIBOR instead of
> `2.25%` `€STR` misstates mark-to-market PV by thousands of euros — and misses the trade's hidden
> `EUR.ESTR.OIS` discounting basis risk!

Calibrate a bi-curve Euro market (`EUR.ESTR.OIS` + `EUR.EURIBOR.6M.IRS`), verify that the `2.60%`
benchmark 5-year IRS prices to `0.00 EUR`, and compare bi-curve versus `mono_curve` valuation on an
in-the-money `2.20%` payer swap:

[mono-vs-bicurve-euribor.py](../../examples/multi-curve-csa-and-funding-policies/mono-vs-bicurve-euribor.py)

Inspect two crucial lessons in the output:

- **Bi-curve vs mono-curve PV gap (`+187129.26` vs `+186282.54 EUR`):** Because our `2.20%` payer
  swap is `+40 bps` in-the-money, discounting its positive future cashflows on `EUR.ESTR` (`2.25%` at
  `5Y`) rather than the higher `EUR.EURIBOR.6M` curve (`2.60%`, `+35 bps` higher) makes the asset
  worth `846.72 EUR` more today.
- **Hidden OIS discounting delta (`−€3.67`, `−€14.56`, `−€36.81`):** Even though the contract never
  mentions `€STR`, `Trade Risk` exposes `−€55.04 / bp` of parallel `EUR.ESTR.OIS` delta alongside
  `+€4,678 / bp` of `EUR.EURIBOR.6M.IRS:5Y` projection delta. If `€STR` rises `+1 bp` while `6M`
  EURIBOR swap rates stay unchanged, our positive MTM is discounted harder!

## Multi-curve foreign-CSA discounting and Treasury funding (`FVA`)

Global banks frequently trade a `USD` swap with a European pension fund or insurer under a **Euro
cash CSA** (`collateral_currency="EUR"`), or with an uncollateralized corporate borrower where **no
CSA** exists at all.

1. **Foreign-CSA discounting (`MultiCurveCsa`):** Under a `EUR` cash CSA, variation margin on a `USD`
   derivative is posted in `EUR` earning `€STR`, while FX cash-vs-collateral funding trades across the
   `EUR/USD` cross-currency basis (`EURUSD.XCS`). By covered-interest and cross-currency basis parity
   (see [FX and cross-currency derivatives](../../methods/fx-and-cross-currency.md)), the discount
   factor $P_{\text{USD},\,\text{EUR}}(0, T)$ for a `USD` cashflow collateralized in `EUR` is:

   $$\text{PV}_{\text{CSA}} = \sum_{i=1}^{n} \mathbb{E}^{\mathbb{Q}_{\text{fwd}}}\![c_i] \, P_{\text{USD},\,\text{EUR}}(0, T_i), \qquad P_{\text{USD},\,\text{EUR}}(0, T) = \frac{P_{\text{USD},\,\text{USD}}(0, T)\,P_{\text{EUR},\,\text{EUR}}(0, T)}{P_{\text{EUR},\,\text{USD}}(0, T)}$$

   where $P_{\text{EUR},\,\text{USD}}(0, T)$ is the `EUR`-under-`USD`-CSA collateral curve calibrated
   from `EURUSD.XCS` basis swaps.

2. **Uncollateralized Treasury funding (`ExplicitFva` vs `DiscountOnFunding`):** When a deal has no
   CSA and sits in-the-money ($\text{PV}_{\text{clean}} > 0$), the bank pays variation margin on its
   cleared interdealer hedge in cash while receiving zero collateral from the corporate client. Bank
   Treasury must borrow that cash at OIS plus the bank's unsecured funding spread $s_f$ (see
   [XVA, margin and structured credit](../../methods/xva-margin-and-structured-credit.md)):

   $$P_{\text{funded}}(0, T) = P_{\text{OIS}}(0, T)\,e^{-s_f\,\tau(0, T)}, \qquad \text{FVA} = \text{PV}_{\text{clean}} - \text{PV}_{\text{funded}}$$

   TenorQuant supports both desk accounting conventions via `funding_mode`:
   - `"explicit_fva"`: Values the trade at clean OIS PV for the flow trading desk while reporting
     $\text{FVA} = \text{PV}_{\text{clean}} - \text{PV}_{\text{funded}}$ explicitly for the central
     XVA desk.
   - `"discount_on_funding"`: Discounts cashflows directly on $P_{\text{funded}}(0, T)$, returning
     $\text{PV}_{\text{funded}}$.

Compare `USD` CSA, `EUR` CSA, and `+80 bps` Treasury funding on an in-the-money 5-year
$\$20{,}000{,}000$ `USD.SOFR.OIS` payer swap (`3.60%` fixed vs `4.05%` par):

[foreign-csa-and-fva.py](../../examples/multi-curve-csa-and-funding-policies/foreign-csa-and-fva.py)

Check every line of output with trader intuition:

- **Foreign-CSA basis haircut (`+404483.38` $\to$ `+402171.62 USD`):** Because `EURUSD.XCS:5Y` trades
  at `-24 bps` (`EUR` cash + `-24 bps` vs flat `USD SOFR`), collateralizing a `USD` asset in `EUR`
  raises the effective `USD` discount rate by roughly `+24 bps`, trimming PV by `2311.76 USD` and
  creating `+65.21 USD/bp` of analytical AAD sensitivity to `EURUSD.XCS:5Y`!
- **Uncollateralized `+80 bps` FVA charge (`+8395.92 USD`):** Funding a `+$404.5k` uncollateralized
  asset at `SOFR + 80 bps` over an average cashflow duration of $\sim 2.6$ years costs roughly
  $\$404{,}500 \times 0.0080 \times 2.6 \approx \$8{,}414$, matching the exact `Explicit FVA` of
  `+8395.92 USD` (`+404483.38 − +396087.46`).

> [!TIP]
> **Cheapest-to-Deliver (`CTD`) collateral intuition:** Notice how switching a positive-MTM `USD`
> derivative from `USD` collateral to `EUR` collateral changed its value by more than `2311.76 USD`!
> Under multi-currency CSAs that allow the collateral poster to choose whether to post `USD`, `EUR`,
> or `JPY` cash each day, the poster always posts whichever currency implies the highest effective
> discount rate — an optionality priced by XVA and collateral desks.

## Try it live — Day-1 desk drills

1. **Flip the swap out-of-the-money:** In `foreign-csa-and-fva.py`, raise `fixed_rate` from `0.0360`
   to `0.0450` (`pay_fixed=True`) so clean PV becomes negative (`~ -404k USD`). Watch `Explicit FVA`
   flip sign into a **Funding Benefit (`FVA < 0`)** under symmetric funding — and think about why
   prudent XVA desks often apply asymmetric borrowing vs lending spreads!
2. **Invert the cross-currency basis:** Change the four `EURUSD.XCS:*` quotes from negative (`-0.0018`
   to `-0.0026`) to `+0.0020` and confirm that `EUR CSA PV` rises *above* `USD CSA clean PV`.

Finally, **Save, load and trade interop** shows how to persist deals and books across JSON envelopes
and CSV blotters, and how to ingest external ISDA Common Domain Model (`CDM`) and `FpML` 5.x trades.
