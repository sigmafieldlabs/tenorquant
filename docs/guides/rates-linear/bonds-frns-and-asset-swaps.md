---
description: Understand clean vs dirty bond pricing, ACT/ACT ICMA coupon accrual, why floating-rate notes carry near-zero rate duration, and how Par-Par differs from Market-Value bond asset swaps.
numbers: [1, 2, 3.50, 5, 80, 100, 181, 182, 184, 360]
---

# Value bonds, FRNs and bond asset swaps

Cash government and corporate bonds form the physical collateral backbone of global fixed income.
Sovereign debt management offices issue fixed-rate benchmarks and Floating-Rate Notes (`FRN`s) to
fund fiscal budgets, bank treasuries hold them in High-Quality Liquid Asset (`HQLA`) portfolios, and
relative-value desks package cash bonds with interest-rate swaps into **Bond Asset Swaps (`ASW`s)**
to isolate sovereign or credit spread cheapness from outright interest-rate duration.

## Clean vs dirty (invoice) price and `ACT/ACT ICMA` accrual

When you buy a seasoned coupon bond between coupon dates $T_{k-1} \le t_{\text{settle}} < T_k$, you
acquire the right to receive the **entire** upcoming coupon on $T_k$ — even though the seller held
the bond for the first portion of the period $[T_{k-1}, t_{\text{settle}})$. To compensate the
seller fairly, the actual cash wired at settlement is the **dirty (or invoice) price** per `100`
face:

$$P_{\text{dirty}} = P_{\text{clean}} + \text{AI}(t_{\text{settle}})$$

where:

- $P_{\text{dirty}}$ is the discounted present value (per `100` face as of $t_{\text{settle}}$) of
  all remaining bond coupons and principal redemption,
- $\text{AI}(t_{\text{settle}}) = 100 \cdot c \cdot \alpha(T_{k-1}, t_{\text{settle}})$ is the
  **accrued interest** earned from the last coupon date $T_{k-1}$ up to $t_{\text{settle}}$ at annual
  coupon rate $c$, and
- $P_{\text{clean}}$ is the **clean (screen) price** quoted by dealers and electronic venues.

Why do screens quote $P_{\text{clean}}$ rather than $P_{\text{dirty}}$? Because $\text{AI}$ climbs
linearly every calendar day and drops back to zero on every coupon date; plotting $P_{\text{dirty}}$
creates an artificial sawtooth wave even when market yields are completely unchanged.

### `ACT/ACT ICMA` vs `30/360` coupon accrual

Two [day-count conventions](../../methods/time-and-schedules.md) dominate cash-bond markets:

- **`ACT/ACT ICMA` (`act_act_icma` — US Treasuries, German Bunds, UK Gilts, French OATs):** Measures
  elapsed actual days relative to the **actual length of the current reference coupon period** times
  the annual coupon frequency $f$:

  $$\alpha_{\text{ICMA}}(T_{k-1}, t_{\text{settle}}) = \frac{\text{days}(T_{k-1}, t_{\text{settle}})}{f \cdot \text{days}(T_{k-1}, T_k)}$$

  Notice the elegance of `ACT/ACT ICMA`: when $t_{\text{settle}} = T_k$, the numerator equals
  $\text{days}(T_{k-1}, T_k)$, so **every full regular semi-annual period ($f = 2$) pays exactly
  $\alpha = \frac{1}{2}$** (`100 * c / 2`), whether that half-year contains `181`, `182`, or `184`
  calendar days!
- **`30/360` (`thirty360_bond_basis` / `thirty_e360` — US corporate notes, US agencies, Eurobonds):**
  Treats every month as `30` days and every year as `360` days so regular semi-annual corporate
  coupons also pay a uniform `c / 2` without needing a reference schedule.

> [!NOTE]
> **Reporting currency PV vs per-`100` bond quotes:** Throughout TenorQuant, `TradeValuation.pv`
> reports the full currency present value of all remaining cashflows on face notional $N$ (i.e.,
> $N \cdot \frac{P_{\text{dirty}}}{100}$ when $t_{\text{settle}} = t_0$), so fixed-rate bonds, swaps,
> futures, and options aggregate seamlessly inside a multi-asset `Book`.

## Floating-Rate Notes (`FRN`s): quoted margin vs discount margin

A **Floating-Rate Note** (`Frn`) pays periodic coupons linked to a short-term reference index plus a
fixed contractual **quoted margin** (`qm`), together with `100%` par redemption at maturity:

$$C_j = N \cdot \bigl(R_j + \text{qm}\bigr)\,\tau_j$$

where $R_j$ is either a daily compounded overnight RFR (`SOFR`, `SONIA`, `ESTR`) or a term IBOR
fixing (`3M EURIBOR`).

Trainees frequently confuse an FRN's **quoted margin (`qm`)** with its **discount margin (`dm`)**:

- **Quoted margin (`qm`):** Fixed in the bond indenture at issuance for the life of the note.
- **Discount margin (`dm`):** The market-implied spread over forward reference rates required by
  investors *today* to match the FRN's observed secondary-market dirty price:

  $$P_{\text{dirty}} = \sum_{j=1}^{m} \frac{100 \cdot \bigl(F_j + \text{qm}\bigr)\,\tau_j}{\prod_{i=1}^{j}\bigl(1 + (F_i + \text{dm})\,\tau_i\bigr)} + \frac{100}{\prod_{i=1}^{m}\bigl(1 + (F_i + \text{dm})\,\tau_i\bigr)}$$

Look closely at what happens when $\text{dm} = \text{qm}$ (for instance, a risk-free floater with
$\text{qm} = \text{dm} = 0$ on a single OIS curve): the numerator and denominator telescopes
term-by-term, forcing **$P_{\text{dirty}} = 100$ on every single coupon reset date regardless of
whether interest rates are `1%` or `8%`!** Consequently:

- An FRN has **almost zero interest-rate duration (`DV01`)** — limited solely to the remaining stub
  of the current coupon period and the discounting of any non-zero fixed margin `qm - dm`.
- Yet an FRN carries full **spread duration (`DM01`)** to changes in the issuer's credit/funding
  discount margin `dm`!

Compare a seasoned 5-year `4.25%` fixed-rate Treasury bond (`5` days into a `181`-day `ACT/ACT ICMA`
coupon period) against a 5-year quarterly `SOFR + 35 bp` FRN on `$10,000,000` face:

[fixed-bond-and-frn.py](../../examples/bonds-frns-and-asset-swaps/fixed-bond-and-frn.py)

Verify the numbers by hand:

- **`ACT/ACT ICMA` accrued check:** Five days after the `2026-11-15` coupon date inside a `181`-day
  half-year (`2026-11-15` to `2027-05-15`), accrued interest per `100` face is
  $100 \times 0.0425 \times \frac{5}{2 \times 181} = 0.0587$, separating `Dirty 101.2878` from
  `Clean 101.2291`.
- **Duration collapse (`80x` smaller `DV01`):** The 5-year fixed bond loses `-4488.82 USD/bp` when
  SOFR rises (`USD.SOFR.OIS:5Y = -$4,454`), whereas the 5-year `SOFR + 35 bp` FRN
  (`PV = 10,156,277.19 USD`, par plus `~4.46 yr * 35 bps = +$156k` margin value) carries only
  `-57.05 USD/bp` of rate sensitivity!

## Bond Asset Swaps: Par-Par vs Market-Value (Proceeds)

Suppose a 5-year `3.50%` bond trades in the cash market at a discount clean price of `96.50`
(yielding more than the `3.95%` 5-year `SOFR` OIS curve). An asset-swap investor wants to capture
that bond cheapness **without** taking `-$4,400/bp` of 5-year interest-rate risk. Buying the cash
bond and entering a **Bond Asset Swap** (`BondAssetSwap`) — paying the bond's fixed coupons to a swap
dealer in exchange for floating `SOFR + s` — strips out the interest-rate duration and leaves a
synthetic floating-rate coupon `SOFR + s`.

When $P_{\text{dirty}} \neq 100$, the market trades two distinct structural conventions:

### 1. Par-Par Asset Swap (`market_value_mode=False`)

In a **Par-Par ASW**, the investor always invests **`100.00` par** (`$10,000,000`) upfront for the
combined bond + swap package:

- In the cash bond market, the investor pays $\frac{P_{\text{dirty}}}{100}\,N$ (`$9,650,000` when
  $P_{\text{clean}} = 96.50$ and $\text{AI} = 0$) to purchase `$10,000,000` face of the bond.
- On the swap settlement date, the investor pays the remaining **upfront par adjustment**
  $\frac{100 - P_{\text{dirty}}}{100}\,N$ (`$350,000`, i.e., `3.50` points) to the swap dealer.
- Thereafter, the investor passes the bond's exact fixed coupons to the swap dealer and receives
  `SOFR + s_{\text{par-par}}` on **full `100%` par notional $N$**, with no principal exchange at
  maturity (the bond's `100` redemption repays the investor's `100` initial outlay).

Setting the net package cost equal to `100` par solves the **par-par asset-swap spread**:

$$s_{\text{par-par}} = \frac{\text{PV}_{\text{bond}} - \frac{P_{\text{dirty}}}{100}\,N \cdot P(0, T_{\text{settle}})}{A_{\text{float}}(0, N)}$$

### 2. Market-Value / Proceeds Asset Swap (`market_value_mode=True`)

In a **Market-Value (Proceeds) ASW**, **zero upfront cash** changes hands on the swap at inception.
Instead, the floating swap leg's notional is scaled to the actual cash proceeds spent on the bond,
$N_{\text{float}} = N \cdot \frac{P_{\text{dirty}}}{100}$ (`$9,650,000`), and at maturity the
investor exchanges the bond's `100` redemption for $P_{\text{dirty}}$ (`$10,000,000` paid vs
`$9,650,000` received on the swap). Because the dollar bond cheapness in the numerator is unchanged
while the floating annuity denominator scales by $\frac{P_{\text{dirty}}}{100}$, the two fair
spreads satisfy an exact proportionality identity:

$$s_{\text{MV}} = \frac{\text{PV}_{\text{bond}} - \frac{P_{\text{dirty}}}{100}\,N \cdot P(0, T_{\text{settle}})}{A_{\text{float}}\!\left(0, \, N \cdot \frac{P_{\text{dirty}}}{100}\right)} = s_{\text{par-par}} \cdot \frac{100}{P_{\text{dirty}}}$$

> [!WARNING]
> **Why credit and distressed desks prefer Market-Value ASWs:** On a deep-discount bond trading at
> `70.00`, a Par-Par ASW forces the investor to wire `30.00` points of uncollateralized cash upfront
> to the swap dealer — effectively extending a `30`-point loan! Furthermore, if the bond Issuer
> defaults tomorrow, the Par-Par swap still has a `100`-notional off-market MTM claim, whereas a
> Market-Value ASW sizes floating exposure strictly to the `70.00` market capital at risk.

Run the comparison below on a 5-year `3.50%` discount bond trading at `96.50` clean, verify the
exact `100 / 96.50` spread ratio, and inspect the [chained quote risk](../../methods/calibration-and-solver-chains.md)
of an off-market `+25.0 bp` Par-Par ASW:

[par-vs-market-value-asw.py](../../examples/bonds-frns-and-asset-swaps/par-vs-market-value-asw.py)

Inspect both key outputs:

- **Exact `100 / P_dirty` gearing:** At `96.50` on a coupon date ($\text{AI} = 0$), the Par-Par ASW
  clears at `+30.53 bps` over `SOFR` on `$10.00M` notional, whereas the Market-Value ASW clears at
  `+31.64 bps` on `$9.65M` proceeds notional — a ratio of `1.0363`, matching `100 / 96.50 = 1.0363`!
- **Duration hedge verification:** In `ASW-PAR-25BP`, holding `bond_clean_price` fixed at `96.50`
  shows the asset-swap derivative overlay carrying `+$4,393/bp` at `USD.SOFR.OIS:5Y` — equal and
  opposite to the underlying cash bond's `~-$4,400/bp` rate duration!

## Try it live — Day-1 desk drills

1. **Flip discount bond to premium bond:** In `par-vs-market-value-asw.py`, change
   `"coupon_rate"` to `0.0475` and `"bond_clean_price"` to `102.00`. Confirm that both ASW spreads
   remain positive while `s_mv / s_par` drops below `1.0` to `100 / 102.00 = 0.9804`!
2. **Test a zero-margin par FRN:** In `fixed-bond-and-frn.py`, set `"quoted_margin": 0.0` on `frn`
   and verify that its dirty price collapses onto `100.00` par (`$10,000,000`) on issue/reset date.
