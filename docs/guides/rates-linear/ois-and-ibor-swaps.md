---
description: Price compounded overnight indexed swaps, bi-curve Euribor swaps, float-vs-float basis swaps and zero-coupon swaps — and construct a DV01-neutral 2s10s curve steepener.
numbers: [2008]
---

# OIS, IBOR, basis and zero-coupon swaps

Interest-rate swaps are the deepest and most liquid OTC derivatives market in the world. Corporate
treasurers use them to lock in fixed borrowing costs, asset managers use them to match long-dated
pension liabilities, and macro trading desks use them to express views on central-bank policy paths
and yield-curve slope without tying up balance-sheet cash.

Across global linear swap desks, four swap structures form the daily toolkit:

1. **Overnight Indexed Swaps (`OIS`):** Fixed rate versus daily compounded risk-free overnight rates
   (`USD.SOFR.OIS`, `EUR.ESTR.OIS`, `GBP.SONIA.OIS`, `JPY.TONA.OIS`). Post-LIBOR cessation, `OIS` is
   both the primary directional benchmark in `USD`, `GBP`, `CHF`, and `JPY` and the universal
   CSA collateral discounting curve across G10 currencies.
2. **Fixed-vs-IBOR Interest-Rate Swaps (`IborSwap`):** Fixed rate versus a credit- and term-sensitive
   interbank benchmark such as 6-month `EURIBOR` (`EUR.EURIBOR.6M.IRS`), valued in a post-2008
   **bi-curve framework** where `EURIBOR` forwards are projected off the `EUR.EURIBOR.6M` curve and
   cashflows are discounted on `EUR.ESTR` OIS.
3. **Float-vs-Float Basis Swaps (`IborSwap` with `second_convention`):** Exchanging one floating
   index (such as `6M EURIBOR`) against another floating index (`ESTR` OIS plus a basis spread $s$)
   in the same currency, isolating bank term-funding and liquidity risk from outright rate levels.
4. **Zero-Coupon Swaps (`ZeroCouponSwap`):** A single bullet exchange at maturity $T$ where the
   fixed leg pays compounded interest $N\bigl[(1 + K)^{\alpha(0,T)} - 1\bigr]$ against compounded
   floating cashflows — widely used by project-finance borrowers and inflation/pension hedgers who
   want zero intermediate cash drain.

## Swap valuation, par swap rates, and the annuity factor

Consider a standard fixed-for-floating swap with notional $N$, fixed payment dates
$T_1 < T_2 < \dots < T_m$, fixed accrual fractions $\alpha_j$, and collateral discount factors
$P_d(0, T_j)$. Defining the **swap annuity (PV01 per unit notional)**:

$$A(0) = \sum_{j=1}^{m} \alpha_j P_d(0, T_j)$$

the present value of the fixed leg at coupon $K$ is simply $\text{PV}_{\text{fixed}}(K) = N \cdot K \cdot A(0)$.

- **Single-curve `OIS` telescoping identity:** When the floating leg accrues the same overnight rate
  used to discount collateralized cashflows ($P_f \equiv P_d$), each floating period's expected
  compounded payoff telescopes cleanly:

  $$\text{PV}_{\text{float}}^{\text{OIS}} = N \sum_{i=1}^{n} \left(\frac{P_d(0, t_{i-1})}{P_d(0, t_i)} - 1\right) P_d(0, t_i) = N\bigl(P_d(0, T_0) - P_d(0, T_n)\bigr)$$

- **Bi-curve `IBOR` projection:** When the floating leg resets off a distinct forward curve $P_f$
  (such as `EUR.EURIBOR.6M` with forward rates
  $F_i = \frac{1}{\tau_i}\bigl(\frac{P_f(0, t_{i-1})}{P_f(0, t_i)} - 1\bigr)$) while collateralized
  cashflows discount on $P_d$ (`EUR.ESTR`), the floating leg no longer telescopes on $P_d$ alone:

  $$\text{PV}_{\text{float}}^{\text{IBOR}} = N \sum_{i=1}^{n} \tau_i \, F_i \, P_d(0, t_i)$$

In both cases, setting $\text{PV}_{\text{payer}}(K) = \text{PV}_{\text{float}} - N \cdot K \cdot A(0) = 0$
yields the universal **par swap rate**:

$$S_{\text{par}} = \frac{\text{PV}_{\text{float}} / N}{A(0)}$$

And for a **Zero-Coupon Swap (`ZCS`)** with maturity year-fraction $\Upsilon = \alpha(T_0, T_m)$ on
its compounding day count (`ACT/365F`), the single maturity payment is discounted by $P_d(0, T_m)$,
giving the annually compounded par ZCS rate:

$$K_{\text{ZCS}} = \left(\frac{\text{PV}_{\text{float}}}{N \cdot P_d(0, T_m)} + 1\right)^{1 / \Upsilon} - 1$$

> [!NOTE]
> **Basis swap quoting convention:** On European swap screens, a `6M EURIBOR` vs `ESTR` basis swap
> quotes the spread added to the **OIS (`ESTR`) leg** against flat `6M EURIBOR` (or equivalently,
> when `EURIBOR` is leg 1 and `ESTR` is leg 2 in TenorQuant's `ibor_swap` payload, the par spread on
> leg 1 is negative because `6M EURIBOR` trades *above* `ESTR`!). Always check `pay_first` and which
> index is leg 1 (`convention`) versus leg 2 (`second_convention`).

## Pricing EUR OIS, Bi-Curve 6M-Euribor, Basis, and Zero-Coupon swaps

Let us calibrate a joint Euro bi-curve market (`EUR.ESTR.OIS` + `EUR.EURIBOR.6M.IRS`) on €20,000,000
notional and price all four swap structures side by side, then inspect the analytical AAD risk
ladder of the in-the-money `6M EURIBOR` swap:

[ois-vs-euribor-and-zcs.py](../../examples/ois-and-ibor-swaps/ois-vs-euribor-and-zcs.py)

Walk through the four desk numbers printed above:

1. **Exact benchmark par recovery:** The 5Y `EUR.ESTR.OIS` par rate recovers the input quote
   `2.3000%` (and the 5Y `EUR.EURIBOR.6M.IRS` par rate recovers `2.5400%`) to four decimal places.
   Because both payer swaps are struck $10\text{ bps}$ below par (`2.20%` and `2.44%`), each carries
   roughly $+€93\text{k}\text{–}€95\text{k}$ of positive mark-to-market PV.
2. **Euribor/€STR basis (`-20.28 bps`):** Notice why the 5Y float-vs-float basis spread is
   `-20.28 bps` rather than simply $2.30\% - 2.54\% = -24.00\text{ bps}$! `EUR.ESTR.OIS` quotes on
   an `ACT/360` fixed/float convention, whereas `EUR.EURIBOR.6M.IRS` quotes its fixed leg on annual
   `30E/360` against semi-annual `ACT/360` Euribor — that $\sim 3.7\text{ bp}$ day-count wedge is a
   classic trainee interview trap that TenorQuant's convention catalogue handles automatically.
3. **Bi-curve discounting delta (`−€18.32` on `EUR.ESTR.OIS:5Y`):** Look closely at the risk table
   for `EURIBOR6M-5Y`: its primary forecast sensitivity sits on `EUR.EURIBOR.6M.IRS:5Y` (`+€9,328/bp`),
   *plus* it exhibits small negative sensitivities to `EUR.ESTR.OIS` (`−€18.32` at 5Y). Why? Because
   the swap is `+€93,275.67` in the money: if `ESTR` collateral discount rates rise while `EURIBOR`
   swap quotes stay fixed, discounting that positive cashflow stream at a higher OIS rate slightly
   reduces its present value!

## Structuring a DV01-neutral `2s10s` curve steepener

Macro rates traders rarely trade a single swap in isolation when expressing a view on central-bank
cuts versus long-end fiscal supply. Instead, they trade **curve slope** — for example, a
**`2s10s` bull/bear steepener**:

- **Receive fixed on `2Y` OIS** ($\text{DV01}_{2\text{Y}} < 0$: gains when front-end rates fall), and
- **Pay fixed on `10Y` OIS** ($\text{DV01}_{10\text{Y}} > 0$: gains when long-end yields rise).

Because a 10-year swap has roughly $4.3\times$ the duration (`DV01` per dollar notional) of a 2-year
swap, matching notionals 1-for-1 would leave the trader massively net payer! To isolate pure slope
exposure ($\text{Net Parallel DV01} = 0$), the desk weights the 2-year notional by the exact ratio
of analytical quote sensitivities:

$$N_{2\text{Y}} = N_{10\text{Y}} \cdot \frac{\left|\text{DV01}_{10\text{Y}}(1)\right|}{\left|\text{DV01}_{2\text{Y}}(1)\right|}$$

Build and verify a DV01-neutral `USD.SOFR.OIS` `2s10s` steepener `Book` below:

[dv01-neutral-steepener.py](../../examples/ois-and-ibor-swaps/dv01-neutral-steepener.py)

Inspect the `Book` tearsheet above:

- Pairing `42,945,036 USD` of 2-year receiver OIS against `10,000,000 USD` of 10-year payer OIS
  produces a `USD.SOFR.OIS:2Y` bucket delta of `−$8,191/bp` and an equal-and-opposite
  `USD.SOFR.OIS:10Y` bucket delta of `+$8,191/bp`, driving **Net parallel DV01 to `+0.00 USD/bp`**!
- If the entire `SOFR` curve shifts up or down in parallel by $+10\text{ bps}$, first-order P&L is
  zero. If the `2s10s` curve steepens by $+10\text{ bps}$ (10Y up $+5\text{ bps}$, 2Y down
  $-5\text{ bps}$), the trade earns $\approx 10 \times \$8{,}191 = +\$81{,}910$.
- Also notice the **second-order diagonal gamma** column (`+$1.62` at 2Y vs `−$4.68` at 10Y):
  because a 10Y payer swap has negative rate convexity of larger magnitude than a DV01-matched 2Y
  receiver swap's positive convexity, a `2s10s` steepener carries slightly negative net parallel
  convexity under large rate shocks!

## Try it live — Day-1 desk drills

1. **Turn the steepener into a `2s5s10s` butterfly:** Add a 5-year receiver leg (`REC-SOFR-5Y`) and
   choose notionals on `2Y` (pay), `5Y` (receive $2\times$ DV01), and `10Y` (pay) so that both
   parallel shift *and* linear slope cancel out, isolating pure belly curvature!
2. **Test carry and roll-down on an inverted curve:** Notice in `usd_rates_quotes()` that 1Y
   (`4.25%`) > 2Y (`4.10%`) > 5Y (`3.95%`). Check whether a 2Y receiver swap struck at `4.10%` earns
   positive or negative initial carry against `4.30%` overnight `SOFR` fixings!

See [Calibration and solver chains](../../methods/calibration-and-solver-chains.md) and
[Portfolio and P&L](../../methods/portfolio-and-pnl.md) for full multi-curve Jacobian and `Book`
aggregation details. Next, **STIR and bond futures** moves from OTC swaps to exchange-traded rates
futures, convexity adjustments, and Cheapest-to-Deliver bond baskets.
