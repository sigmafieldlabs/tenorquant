---
description: Master FX pair quoting conventions, T+2/T+1 spot settlement, Covered Interest Parity forward points, outright FX forwards, and FX swaps used for short-term treasury funding rolls.
numbers: [1, 2, 100, 10000]
---

# FX spot, forwards and swaps

Foreign exchange is the largest financial market globally, connecting domestic interest-rate curves
across currency borders. Before pricing a cross-currency swap or an exotic `TARF`, every Day-1 FX
trainee must internalize two market conventions that trip up newcomers:

1. **`BASE/QUOTE` (`FOR/DOM`) ordering:** An FX quote `BASE/QUOTE` (`EUR/USD = 1.0850` or
   `USD/JPY = 149.40`) is **always the price of 1 unit of `BASE` currency expressed in `QUOTE`
   currency**:
   - `EUR/USD = 1.0850` means $1\text{ EUR} = 1.0850\text{ USD}$ (`EUR` is base, `USD` is quote).
   - `USD/JPY = 149.40` means $1\text{ USD} = 149.40\text{ JPY}$ (`USD` is base, `JPY` is quote).
   - Standard interdealer hierarchy places `EUR > GBP > AUD > NZD > USD > CAD > CHF > JPY`.
2. **Spot lag (`T+2` vs `T+1`) and `US.SETTLEMENT` rules:** Most G10 pairs (`EUR/USD`, `GBP/USD`,
   `USD/JPY`) settle **spot at `T+2`** joint business days, whereas `USD/CAD` (and `USD/TRY`,
   `USD/PHP`) settles **`T+1`**. Under interdealer FX rules, intermediate lag days are counted on
   each currency's local banking calendar, while the final value date must also be a valid
   `US.SETTLEMENT` wire day so USD clearing (`Fedwire` / `CLS`) is open.

## Covered Interest Parity (`CIP`) and forward points

Why does 1-year `EUR/USD` trade *above* spot (`1.1045` vs `1.0850`) while 1-year `USD/JPY` trades
*below* spot (`144.18` vs `149.40`)? **Not** because the market is forecasting Euro appreciation or
Dollar depreciation — rather, because of **no-arbitrage Covered Interest Parity (`CIP`)**!

Compare two riskless ways of turning $1$ unit of `BASE` currency today (spot date $T_s$) into
`QUOTE` currency at forward delivery date $T$:

- **Path A (Convert at spot, invest in `QUOTE`):** Convert $1\text{ BASE}$ into $S_0\text{ QUOTE}$
  at spot and lend in `QUOTE` until $T$, growing to $S_0 / P_{\text{quote}}(T_s, T)$.
- **Path B (Invest in `BASE`, lock in forward rate $F$):** Lend $1\text{ BASE}$ until $T$, growing
  to $1 / P_{\text{base}}(T_s, T)$ units of `BASE`, and sell forward at $F(0, T)$ to receive
  $F(0, T) / P_{\text{base}}(T_s, T)$ units of `QUOTE`.

Absence of arbitrage forces both terminal `QUOTE` amounts to match identically:

$$F(0, T) = S_0 \cdot \frac{P_{\text{base}}(0, T)}{P_{\text{quote}}(0, T)} \approx S_0 \, e^{(r_{\text{quote}} - r_{\text{base}}) T}$$

> [!TIP]
> **Instant trader sign rule for forward points ($F - S_0$):** The currency with the **higher
> interest rate always trades at a forward discount** (to compensate holders of the lower-yielding
> currency!). Because `USD` `SOFR` ($\sim 4.2\%$) exceeds `EUR` `ESTR` ($\sim 2.4\%$), `EUR` (`BASE`)
> trades at a **forward premium** (`+194.6 pips`, where $1\text{ pip} = 10^{-4}$ on `EUR/USD`).
> Conversely, because `USD` (`BASE`) yields far more than `JPY` `TONA` ($\sim 0.6\%$), `USD/JPY`
> trades at a steep **forward discount** (`-522.0 sen`, where $1\text{ sen} = 10^{-2}$ on `USD/JPY`).

Verify `CIP` parity, forward points, and the present value of an off-market €10,000,000 1-year
`EUR/USD` outright forward:

[cip-forwards-and-points.py](../../examples/fx-spot-forwards-and-swaps/cip-forwards-and-points.py)

Check the numbers printed above:

- Buying €10,000,000 1-year forward at yesterday's spot level `1.0850` when the fair 1-year forward
  is `1.1046` locks in $+196\text{ pips}$ ($\approx +\$196{,}000$ undiscounted at 1Y), which
  discounts back at 1-year `USD` `SOFR` to **`+187,611.45 USD`**.

## Outright FX Forwards vs Treasury FX Swaps (`fx_swap`)

In interbank trading, **FX Swaps** account for vastly greater daily volume than outright forwards.
An **FX Swap** (`"type": "fx_swap"`) combines two opposite principal exchanges on the same base
notional $N_{\text{base}}$:

1. **Near leg ($T_{\text{near}}$):** Buy (or sell) $N_{\text{base}}$ at $K_{\text{near}}$, and
2. **Far leg ($T_{\text{far}}$):** Simultaneously sell (or buy) $N_{\text{base}}$ back at
   $K_{\text{far}} = K_{\text{near}} + \text{Swap Points}$.

Why do bank treasuries and asset managers roll trillions of dollars in FX swaps every day? Because
the opposite near and far `BASE` notionals **cancel almost all directional FX spot risk**, leaving a
pure **short-term interest-rate differential (`forward-points`) trade**! Compare the `FX.SPOT:EURUSD`
delta of a €10,000,000 6-month outright forward against a `3Mx6M` forward-starting FX swap:

[fx-swap-funding-roll.py](../../examples/fx-spot-forwards-and-swaps/fx-swap-funding-roll.py)

Look at the dramatic contrast in the risk report above:

- **Outright 6M Forward (`+987.51 USD/bp` spot delta):** A $+1\text{ pip}$ ($0.0001$) rise in
  `EUR/USD` spot shifts the €10,000,000 6M forward PV by nearly `\$1,000` (`+987.51 USD`).
- **`3Mx6M` FX Swap (`+5.82 USD/bp` residual spot delta!):** Roughly **$99.4\%$ of the FX spot delta
  cancels out** between the near leg and far leg! Instead, look at the rate buckets: `EUR.ESTR.OIS:3M`
  (`−$274/bp`) vs `EUR.ESTR.OIS:6M` (`+$532/bp`), paired with equal-and-opposite `USD.SOFR.OIS:3M`
  (`+$272/bp`) vs `USD.SOFR.OIS:6M` (`−$527/bp`). An FX swap is economically a **collateralized
  cross-currency money-market loan over $[T_{\text{near}}, T_{\text{far}}]$**!

## Try it live — Day-1 desk drills

1. **Zero out the FX swap's initial PV:** In `fx-swap-funding-roll.py`, solve for the exact
   `far_rate` given `near_rate = 1.0900` so that the `3Mx6M` swap opens at `0.00 USD` PV!
2. **Test a `USD/JPY` carry shock:** In `cip-forwards-and-points.py`, see how widening the `USD`–`JPY`
   rate spread by $+100\text{ bps}$ moves 1-year `USD/JPY` forward points deeper negative by roughly
   $-150\text{ sen}$.

See [FX and cross-currency](../../methods/fx-and-cross-currency.md) for joint-calendar spot lag
algorithms and multi-currency FX forward routing. Next, **NDFs and EM routing** covers restricted
emerging-market currencies that cannot deliver physical cash offshore.
