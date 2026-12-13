---
description: Understand global USD funding scarcity, strip USD-CSA collateralized discount curves from cross-currency basis swaps, and compare constant-notional vs principal-resetting MTM XCS.
numbers: [2008]
---

# Cross-currency basis swaps

In Chapter 1 of this module (**FX spot, forwards and swaps**), textbook Covered Interest Parity
computed forward FX rates directly from domestic `OIS` curves. Yet if you look at a 5-year
interdealer `EUR/USD`, `GBP/USD`, or `USD/JPY` cross-currency screen today, you will immediately
spot a persistent **cross-currency basis spread** ($-10\text{ bps}$ to $-35\text{ bps}$) that never
disappears!

Why can two risk-free overnight floating legs (`EUR.ESTR.OIS` vs `USD.SOFR.OIS`) fail to swap flat
at zero spread?

- **Structural USD funding demand & balance-sheet costs:** Non-US insurers, pension funds, and
  corporates hold trillions of dollars of USD bonds and loans funded in local `EUR`, `JPY`, or
  `GBP`, creating chronic demand to borrow `USD` synthetically via FX swaps and cross-currency basis
  swaps. Post-2008 Basel III leverage ratios (`SLR`), liquidity coverage ratios (`LCR`), and G-SIB
  surcharges make bank balance sheets costly to intermediate that flow — so borrowers of `USD` must
  accept **less than flat local RFR (`ESTR + \alpha` with $\alpha < 0$)** on the non-USD leg!

## Mechanics of an RFR Cross-Currency Basis Swap (`XCS`)

Unlike a single-currency swap (which never exchanges principal), a standard **Cross-Currency Basis
Swap** exchanges full principal at **both ends** of the trade:

1. **Initial principal exchange ($T_0$):** Counterparty A delivers $N_{\text{EUR}}$ euros and
   receives $N_{\text{USD}} = N_{\text{EUR}} \cdot S_0$ US dollars at the initial FX spot rate $S_0$
   (no credit or FX mismatch on Day 1!).
2. **Periodic floating coupons + basis spread $\alpha$:** Every quarter, the non-USD leg pays
   compounded local RFR **plus the basis spread $\alpha$** (`EUR.ESTR + \alpha` or `GBP.SONIA + \alpha`)
   while the USD leg pays **flat compounded `USD.SOFR`**.
3. **Final principal re-exchange ($T_m$):** At maturity, the exact original principals $N_{\text{EUR}}$
   and $N_{\text{USD}}$ are returned at the *original* FX rate $S_0$.

> [!IMPORTANT]
> **How `XCS` strips the USD-CSA foreign discount curve (`EURUSD.XCS.DISC`):** Under an interdealer
> **USD-cash CSA**, *both* the USD cashflows and the EUR cashflows of the cross-currency swap are
> collateralized in USD cash earning `SOFR`. The USD leg (floating `SOFR` + final par repayment
> discounted at `SOFR`) therefore telescopes identically to $N_{\text{USD}} = N_{\text{EUR}} S_0$!
> Meanwhile, the EUR cashflows are forecast on `EUR.ESTR` ($P_{\text{EUR}}^{\text{OIS}}$) but must be
> **discounted on a distinct USD-collateralized EUR discount curve** $P_{\text{EUR}}^{\text{USD-CSA}}(0, T)$
> (`EURUSD.XCS.DISC`) so that the quoted basis swap prices to zero PV!

Because $\alpha < 0$ (`-26.00 bps` at 5Y below), the effective USD-collateralized EUR discount rate
is *lower* than domestic `EUR.ESTR` ($r_{\text{EUR}}^{\text{USD-CSA}} \approx r_{\text{ESTR}} + \alpha$),
making $P_{\text{EUR}}^{\text{USD-CSA}}(0, T) > P_{\text{EUR}}^{\text{OIS}}(0, T)$ and pushing the
**5-year basis-adjusted `EUR/USD` forward `+154.5 pips` higher** than naive domestic-OIS CIP:

$$F_{\text{USD-CSA}}(0, T) = S_0 \cdot \frac{P_{\text{EUR}}^{\text{USD-CSA}}(0, T)}{P_{\text{USD}}^{\text{SOFR}}(0, T)}$$

Verify that exact discount-factor and forward-FX wedge below:

[xcs-basis-curve-and-cip.py](../../examples/cross-currency-basis-swaps/xcs-basis-curve-and-cip.py)

Inspect the four numbers printed above:

- At 5 years, a `-26.00 bps` `EUR/USD` basis lifts the 5Y EUR discount factor from `0.891135`
  (`EUR-CSA`) to `0.902836` (`USD-CSA`), shifting the 5-year `EUR/USD` forward from `1.1764` to
  `1.1918` (`+154.5 pips`) and repricing the 5Y `EUR/USD` RFR XCS par spread back to `-26.00 bps`!

## Constant-Notional vs Mark-to-Market (`MTM`) Principal-Resetting `XCS`

What happens *after* Day 1 if `GBP/USD` rallies from an initial exchange rate of `1.2200` up to
`1.2665` (`+465 pips`) on a £10,000,000 5-year swap?

- **Constant-Notional `CrossCurrencySwap`:** Because the USD leg notional remains frozen at
  $\$12{,}200{,}000$ (`10M * 1.2200`) while £10,000,000 is now worth $\$12{,}665{,}000$, the swap
  accumulates a massive **`+\$470,628` mark-to-market swing** (creating heavy bilateral counterparty
  credit exposure or variation-margin drain!). Notice corporate bond issuers *want* constant-notional
  `XCS` because their fixed-principal foreign bond debt does not reset.
- **Mark-to-Market (`MTM`) Resetting `MtmCrossCurrencySwap`:** On every quarterly coupon reset date
  $T_i$, the USD leg notional **resets to current FX spot** ($N_{\text{USD}}(T_i) = N_{\text{GBP}} \cdot S_{T_i}$),
  and the FX principal change $N_{\text{GBP}}(S_{T_i} - S_{T_{i-1}})$ is settled in cash right away!
  Because principal is continually re-anchored to current FX spot, **interdealer banks overwhelmingly
  trade MTM resetting `XCS`** to keep mark-to-market credit exposure close to par!

Compare a seasoned £10,000,000 Constant-Notional `XCS` (`initial_fx_rate = 1.2200`) against an MTM
Principal-Resetting `XCS` on `2026-11-23` (`GBP/USD = 1.2665`):

[constant-vs-mtm-xcs.py](../../examples/cross-currency-basis-swaps/constant-vs-mtm-xcs.py)

Look at the balance-sheet difference:

- **Seasoned Constant-Notional XCS (`+470,628.36 USD`):** Carries nearly half a million dollars of
  accumulated FX principal MTM alongside `-5,700 USD/bp` sensitivity to `GBPUSD.XCS:5Y` and
  `+1,001 USD/pip` FX spot delta.
- **Principal-Resetting MTM XCS (`+5,685.97 USD`):** Only carries the tiny intra-period FX move since
  the most recent reset date (`+$5,686`), slashing accumulated MTM exposure by roughly **$99\%$** while
  delivering the exact same `GBPUSD.XCS` basis duration!

## Try it live — Day-1 desk drills

1. **Test a global USD funding crunch:** In `xcs-basis-curve-and-cip.py`, widen `EURUSD.XCS:5Y` from
   `-0.0026` (`-26 bps`) to `-0.0075` (`-75 bps`, similar to March 2020 COVID funding stress) and
   observe how far 5Y `EUR/USD` basis-adjusted forwards jump above naive OIS CIP!
2. **Hedge a corporate bond issuance:** In `constant-vs-mtm-xcs.py`, flip `pay_base=True` to model a
   US corporate that issued £10M of Sterling bonds and swapped the proceeds back into USD floating
   debt.

See [FX and cross-currency](../../methods/fx-and-cross-currency.md) for the exact MTM notional-reset
cashflow recursions and `INTERDEALER.RFR.XCS.2D` payment-lag conventions. Next, **FX smiles,
vanillas and digitals** moves from linear FX funding to FX option smiles (`ATM`, `25RR`, `25BF`).
