---
description: Price exchange-listed STIR and deliverable Treasury bond futures, quantify the daily-margining futures-vs-forward convexity adjustment, and identify the Cheapest-to-Deliver bond.
numbers: [0.2, 0.25, 1, 2, 3, 5, 6, 12.50, 25, 90, 94, 100, 360]
---

# Trade STIR and deliverable bond futures

Over-the-counter swaps and FRAs give desks exact date customization, but **exchange-listed interest-
rate futures** provide the deepest, fastest, centrally cleared liquidity on the screen. Flow swap
traders execute futures within milliseconds to hedge client DV01 before crossing tighter OTC
spreads, macro funds express central-bank and curve views through futures strips, and cash-bond
basis desks arbitrage deliverable sovereign bond baskets against listed futures.

Two distinct futures families anchor the listed rates complex:

1. **Short-Term Interest-Rate (`STIR`) futures** (`CME 3M SOFR` / `SR3`, `ICE 3M EURIBOR`, `ICE 3M
   SONIA`): cash-settled contracts referencing a 3-month money-market rate on quarterly `IMM` dates
   (the third Wednesday of March `H`, June `M`, September `U`, and December `Z`).
2. **Deliverable government bond futures** (`CME 10-Year T-Note` / `TY`, `Classic Long Bond` / `US`,
   `Eurex Euro-Bund` / `FGBL`, `ICE Long Gilt`): physically settled contracts where the short
   chooses which eligible sovereign bond from an exchange basket to deliver during the delivery
   month.

## `IMM` price quoting, tick value, and the STIR convexity adjustment

Exchange `STIR` futures quote on the **International Monetary Market (`IMM`) price index**
$P_{\text{fut}} \in (0, 100]$, defined as $100$ minus the annualized futures rate in percent:

$$P_{\text{fut}} = 100 - 100 \cdot R_{\text{fut}} \iff R_{\text{fut}} = \frac{100 - P_{\text{fut}}}{100}$$

Why `100 - R` rather than quoting the rate directly? So that **buying a STIR future has the same
directional P&L sign as buying a bond**:

- **Long STIR future (`long=True`):** Profits when interest rates **fall** ($P_{\text{fut}}$ rises,
  $\text{DV01} < 0$), matching a receive-fixed swap or deposit lender.
- **Short STIR future (`long=False`):** Profits when interest rates **rise** ($P_{\text{fut}}$
  falls, $\text{DV01} > 0$), matching a pay-fixed swap or FRA borrower.

On a standard `$1,000,000` 3-month STIR contract (`contract_notional=1_000_000.0`) over accrual
fraction $\alpha \approx \frac{90}{360} = 0.25$, one full IMM price point (`100 bps` = `0.01` rate
change) equals $\$1{,}000{,}000 \times 0.25 \times 0.01 = \$2{,}500$, giving the classic rule of
thumb: **`$25.00` per basis point per contract** (`$12.50` per `0.005` half-bp tick). Note that
when TenorQuant resolves actual calendar accrual dates $[T_1, T_2)$ under `ACT/360`, a 94-day
quarter carries slightly more basis-point value ($\frac{94}{90} \times \$25 \approx \$26.11\text{ / bp}$).

### Why `R_fut > F(0; T_1, T_2)`: the daily-margining convexity bias

A Day-1 trainee often assumes the fair futures rate $R_{\text{fut}}$ equals the curve's simple
forward rate $F(0; T_1, T_2)$. In reality, $R_{\text{fut}}$ systematically **exceeds**
$F(0; T_1, T_2)$ because of **daily variation margining**:

- Suppose you are **long** a STIR future (`100 - R`) and short an economically matched receiver FRA.
- When interest rates **fall**, your long STIR future pays positive cash variation margin
  *immediately today*, whereas the OTC FRA does not pay until $T_1$ — unfortunately, you must
  reinvest those early futures gains at the **newly lower** overnight rates!
- Conversely, when interest rates **rise**, your long STIR future suffers immediate variation-margin
  outflows that you must fund overnight at **newly higher** interest rates!

Because daily variation-margin cashflows work against the long futures holder in *both* directions,
buyers demand compensation in the form of a **lower futures price** (a **higher implied futures
rate**) than the forward rate. Under a flat normal short-rate volatility $\sigma_n$ ([Hull–White /
Ho–Lee dynamics](../../methods/rates-options.md)), the rate convexity adjustment over $[T_1, T_2)$
is approximately:

$$R_{\text{fut}} \approx F(0; T_1, T_2) + \frac{1}{2}\,\sigma_n^2 \, T_1 \, T_2 \implies P_{\text{fut}} = 100 - 100 \cdot F(0; T_1, T_2) - \text{CA}_{\text{px}}$$

where $\text{CA}_{\text{px}} = 100 \cdot \text{CA}_{\text{rate}}$ is expressed in IMM price points
(`0.0300` = `3.00 bps`). Notice the quadratic $T_1 T_2$ scaling: for a 3-month contract (`T_1 =
0.25`), `100 bps` annual normal vol ($\sigma_n = 0.01$) produces less than `0.2 bps` of adjustment,
whereas 2 years out (`T_1 = 2.0, T_2 = 2.25`, the "green" pack) it reaches
$\frac{1}{2}(0.0115)^2 (2.0)(2.25) \approx 3.0\text{ bps}$, and 5 years out ("gold" pack) it exceeds
`13 bps`!

Compare an unadjusted vs `+3.00 bp` convexity-adjusted `2Yx3M` `SOFR` STIR futures position across
`40` contracts:

[stir-future-and-convexity.py](../../examples/stir-and-bond-futures/stir-future-and-convexity.py)

Check the numbers on a napkin:

- **Fair IMM price drop:** Adding `convexity_adjustment=0.0300` lowers the fair IMM price by
  exactly `0.0300` points (`96.2782 -> 96.2482`), lifting the implied futures rate from `3.7218%` to
  `3.7518%`.
- **Position P&L impact:** Across `40` contracts over a 94-day `ACT/360` quarter
  ($40 \times \$1\text{M} \times \frac{94}{360} \approx \$1.0444\text{M}$ per percent), those `3.00
  bps` reduce the long futures mark-to-market PV by `-$3,133.33` (`+8163.66 -> +5030.32 USD`).

> [!WARNING]
> **Calibration pitfall:** Never feed raw back-month STIR futures prices (`100 - P_fut`) into a swap
> curve bootstrapper as if they were unadjusted forward rates! Omitting the `T_1 T_2` convexity bias
> overstates 3- to 5-year forward rates and creates arbitrage kinks where the STIR strip hands off
> to the 5-year OIS pillar.

## Deliverable bond futures, conversion factors, and the `CTD` bond

A deliverable Treasury or Bund future (`BondFuture`, typically `$100,000` or `EUR 100,000` face per
contract) permits the short seller to deliver *any* sovereign bond meeting the contract's remaining-
maturity window (for example, `6.5` to `10` years for CME 10-Year T-Note `TY`).

To place bonds with different coupons and maturities on an approximately level footing, the exchange
assigns each eligible bond $i$ a fixed **conversion factor** $\text{CF}_i$ — roughly the clean price
(per `$1` par) at which bond $i$ would trade if its yield to maturity on the first day of the
delivery month equaled the contract's **`6.00%` notional coupon** (`CF < 1` when bond coupon
$< 6\%$; `CF > 1` when bond coupon $> 6\%$). If the short delivers bond $i$ against futures settle
price $F_{\text{fut}}$, the long pays the **delivery invoice price** per `100` face:

$$\text{Invoice}_{i} = F_{\text{fut}} \cdot \text{CF}_{i} + \text{AI}_{i}(T_{\text{deliv}})$$

where $\text{AI}_{i}(T_{\text{deliv}})$ is bond $i$'s [accrued coupon](../../methods/time-and-schedules.md)
on the delivery date.

### Gross basis, converted clean price, and `CTD` duration

Because $\text{CF}_i$ assumes a flat `6.00%` yield curve, conversion factors do **not** make all
basket bonds equally attractive at real-world yields. Basis traders track two core quantities for
each basket bond $i$:

$$\text{Basis}_{\text{gross}, i} = P_{\text{clean}, i} - F_{\text{fut}} \cdot \text{CF}_{i}, \qquad P_{\text{conv}, i} = \frac{P_{\text{clean}, i}}{\text{CF}_{i}}$$

Rational shorts deliver whichever basket bond is **Cheapest-to-Deliver (`CTD`)** — minimizing net
basis (gross basis minus carry to delivery), or closely equivalently minimizing the converted clean
price $P_{\text{conv}, i} = P_{\text{clean}, i} / \text{CF}_{i}$ (and maximizing the **implied repo
rate**).

> [!TIP]
> **Trader rule for CTD regimes around the `6%` notional coupon:** When market yields sit **below
> `6%`** (as in a `~4%` yield environment), high-duration bonds rally *more* above their `6%`
> conversion-factor price than low-duration bonds, making **low-coupon, shorter-maturity** basket
> bonds Cheapest-to-Deliver. When market yields rise **above `6%`**, the regime flips toward
> **high-coupon, longer-maturity** bonds!

Compare two deliverable bonds in a 50-contract (`$5,000,000` face) 10-Year Treasury Note futures
position struck at `110.2500`, confirm why the `7Y 3.75%` bond is `CTD` over the `10Y 4.50%` bond,
and inspect the `CTD`-driven [analytical quote-risk ladder](../../methods/calibration-and-solver-chains.md):

[bond-future-ctd-delivery.py](../../examples/stir-and-bond-futures/bond-future-ctd-delivery.py)

Verify both economic takeaways from the tearsheet:

- **Why the short delivers the `7Y 3.75%` bond:** Converting clean prices by their exchange factors
  yields `112.6173` for the `7Y 3.75%` note (`CF = 0.8732`) versus `115.3691` for the `10Y 4.50%`
  note (`CF = 0.8965`). Delivering the `10Y` bond would hand the long an extra `2.7518` futures
  points (`+$137,592` across `50` contracts!), so the futures price tracks the `7Y` `CTD`.
- **`CTD` division-by-`CF` DV01 rule:** Because $F_{\text{fut}} \approx P_{\text{clean, CTD}} / \text{CF}_{\text{CTD}}$,
  the futures DV01 equals the cash `CTD` bond's DV01 **divided by `0.8732`**. With the `7Y` maturity
  (`2033-11-15`) sitting between the `5Y` and `10Y` swap pillars, its `-$3,406/bp` total parallel
  DV01 splits cleanly across `USD.SOFR.OIS:5Y` (`-$1,462/bp`) and `USD.SOFR.OIS:10Y` (`-$1,944/bp`).

## Try it live — Day-1 desk drills

1. **Flip long STIR to short STIR hedge:** In `stir-future-and-convexity.py`, set `"long": False` on
   `adj_stir` and confirm that PV negates to `-5030.32 USD` — note that a short STIR hedger *gains*
   from the positive convexity adjustment when locking in `96.2000`!
2. **Test a `CTD` switch in a high-rate regime:** In `bond-future-ctd-delivery.py`, replace
   `tq.datasets.usd_rates_quotes()` with `Quotes.from_pairs("2026-11-20", ...)` setting all four
   `USD.SOFR.OIS` pillars to `0.0750` (`7.50%`, above the `6.00%` notional coupon). Watch the
   converted clean price ordering flip so the longer `10Y` bond becomes cheaper to deliver!
