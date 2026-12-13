---
description: Hedge joint commodity and currency exposure for non-USD energy consumers and producers using multi-currency EUR/USD Books, composite versus quanto mechanics, and cross-asset commodity-FX structured notes.
numbers: [1, 2, 6, 30, 61, 84, 636, 690, 700, 13600]
---

# Hedge cross-commodity and FX exposure

Global benchmark commodities — `WTI` and `BRENT` crude, `RBOB` gasoline, `COMEX` gold, and `LME`
copper — are almost universally priced and settled in **`USD`**. Yet most of the world's airlines,
utilities, manufacturers, and mining companies earn operating revenue or pay local wages and taxes in
**`EUR`**, **`GBP`**, **`JPY`**, **`AUD`**, or **`CAD`**.

Consider two classic corporate clients on a cross-asset commodity & FX desk:

- **A European airline (`EUR` revenue, `USD` fuel cost):** Sells passenger tickets in `EUR` across
  Frankfurt, Paris, and Madrid while uplifting jet fuel indexed to `USD`-denominated `ICE BRENT`.
  The airline's true domestic cost per barrel is the **composite price**
  $S_t^{\text{EUR}} = S_t^{\text{USD}} / X_t$, where $X_t = \text{EURUSD}_t$ (`USD` per `1 EUR`). If
  Brent spikes *or* the euro weakens (`X_t` drops), fuel expense in `EUR` surges!
- **An Australian or Canadian resource producer (`USD` commodity revenue, local-currency `OPEX`):**
  Sells `USD` gold or crude while paying mine labor in `AUD` or `CAD`. Because "commodity currencies"
  tend to appreciate whenever dollar commodity prices rally, natural FX co-movement partially dampens
  local-currency revenue swings — making **commodity–FX correlation $\rho$** a first-order determinant
  of optimal hedge ratios.

## Composite exposure vs quanto settlement mechanics

Let $F_t$ denote a `USD`-denominated commodity futures contract with volatility $\sigma_F$, and let
$Y_t = \text{USDEUR}_t = 1 / X_t$ (`EUR` per `1 USD`) denote the domestic `EUR` value of one US
dollar with FX volatility $\sigma_X$ and instantaneous log-return correlation
$\rho_{F,Y} = \operatorname{Corr}(\mathrm{d}\ln F_t, \mathrm{d}\ln Y_t)$. Corporate and institutional
hedges handle the currency dimension in three distinct ways ([quanto and composite methods](../../methods/hybrids-and-wrong-way-risk.md)):

1. **Separate `USD` commodity hedge + `EURUSD` FX forward overlay (`Book` hedging):** The airline
   locks in a `USD/bbl` swap or `APO` cap on `BRENT` and pairs it with a `EURUSD` FX forward buying
   the projected `USD` fuel outlay against `EUR`.
2. **Composite commodity option (`EUR/bbl` strike):** Pays $\max(F_T Y_T - K_{\text{EUR}}, 0)$ in
   `EUR` directly on the translated local-currency barrel price, carrying effective composite
   volatility:
   $$\sigma_{\text{comp}} = \sqrt{\sigma_F^2 + \sigma_X^2 + 2\rho_{F,Y}\sigma_F\sigma_X}$$
3. **Quanto commodity payoff (fixed `EUR` conversion multiplier):** Pays a fixed `EUR` notional per
   percentage or dollar move in `USD` commodity price $F_T$ without converting at $Y_T$. Under the
   domestic `EUR` risk-neutral measure $\mathbb{Q}^{\text{EUR}}$, Girsanov's measure change from
   $\mathbb{Q}^{\text{USD}}$ to $\mathbb{Q}^{\text{EUR}}$ shifts the commodity futures drift by the
   **quanto covariance adjustment**:
   $$\mu_{\text{quanto}} = -\rho_{F,Y}\,\sigma_F\,\sigma_X \quad \Longrightarrow \quad \mathbb{E}^{\mathbb{Q}^{\text{EUR}}}[F_T] = F_0 \, e^{-\rho_{F,Y}\sigma_F\sigma_X T}$$

> [!WARNING]
> **The #1 Day-1 quanto sign-flip trap (`EURUSD` vs `USDEUR`):** Standard FX screens quote
> $X_t = \text{EURUSD}_t$ (`USD` per `1 EUR`), whereas the Girsanov measure-change formula uses
> $Y_t = \text{USDEUR}_t = 1 / X_t$ (`EUR` per `1 USD`, i.e., domestic currency per unit of the
> asset's native currency!). Because $\mathrm{d}\ln Y_t = -\mathrm{d}\ln X_t$,
> $\rho(F, \text{USDEUR}) = -\rho(F, \text{EURUSD})$. In a weak-dollar reflation regime where `WTI`
> and `EURUSD` rally together ($\rho(F, \text{EURUSD}) = +0.35$), `quanto_corr`
> $\rho(F, \text{USDEUR}) = -0.35$, producing a **positive** `+84 bps/yr`
> ($-(-0.35)(0.30)(0.08) = +0.0084$) `EUR`-measure quanto drift on `WTI`!

## Multi-currency corporate `Book`: fuel hedges, FX forwards, and translation delta

When a European corporate treasury aggregates `USD`-settled commodity swaps/options alongside `EUR`
FX and interest-rate hedges inside a `EUR`-reported `Book`
([multi-currency portfolio aggregation](../../methods/portfolio-and-pnl.md)), any `USD`-native trade
with present value $V_{\text{USD}}$ contributes $V_{\text{EUR}} = V_{\text{USD}} / X_0$ to
consolidated `EUR` equity. Differentiating with respect to `FX.SPOT:EURUSD` ($X_0$) via chained AAD
automatically captures **both** explicit FX forward delta and **FX mark-to-market translation delta**
on in-the-money `USD` commodity hedges:

$$\frac{\partial V_{\text{EUR}}^{\text{total}}}{\partial X_0} = \frac{\partial V_{\text{EUR}}^{\text{FX-fwd}}}{\partial X_0} - \frac{V_{\text{USD}}^{\text{comm}}}{X_0^2}$$

Run the script below to build a four-trade peak-summer European airline `Book` reported in `EUR` —
combining a `100,000`-bbl June 2027 `ICE BRENT` `APS`, a `100,000`-bbl July 2027 `BRENT` `$78.00`
`APO` cap, a short-`EUR`/long-`USD` `7,000,000 EUR` FX forward (`quantity=-1.0`), and a `2Y`
`EUR.ESTR.OIS` debt hedge:

[euro-airline-fuel-fx-book.py](../../examples/cross-commodity-and-fx-hedging/euro-airline-fuel-fx-book.py)

Inspect three desk lessons directly on the printed `EUR` tearsheet:

- **Why `ICE BRENT` calendar-month averages do not split across two futures pillars:** Unlike NYMEX
  `WTI` (which expires mid-month around the `20th`–`22nd`), `ICE BRENT` expires on the **last
  business day two months prior to delivery** — so August `Q27` expires on `June 30` and stays the
  sole prompt contract across all of June (`CM.FWD:BRENT:Q27 = +€8.98/bp`), while September `U27`
  carries all of July (`CM.FWD:BRENT:U27 = +€4.38/bp`).
- **Exact `FX.SPOT:EURUSD` hedge + translation delta (`-€696 / +1 bp`):** Why is net `EURUSD` delta
  `-€696` per `+0.0001` move? First, the short `7,000,000 EUR` forward (`quantity=-1.0`, buying `USD`
  to cover summer fuel invoices) loses `~$690` (`-€636`) when `EURUSD` rises `+1 bp` — meaning it
  **gains `+€636/bp`** if the euro weakens! Second, the two `USD` Brent hedges sit at `+$719,633`
  (`€663,257`) positive mark-to-market; translating those `USD` gains at a `+0.0001` higher `EURUSD`
  adds `-€663,257 * (0.0001 / 1.0850) = -€61/bp` of automatic FX translation delta (`-€636 - €61 ≈
  -€696/bp`).
- **Cross-curve funding sensitivities:** Because an `EURUSD` forward prices off interest-rate
  differentials (`EUR.ESTR` vs `USD.SOFR`), the tearsheet simultaneously reports `EUR.ESTR.OIS`
  (`+€273`, `+€156`, `+€1,959`) and `USD.SOFR.OIS` (`-€295`, `-€174`) quote deltas in `EUR`.

## Cross-asset commodity–FX structured notes (`CrossAssetWorstOf`)

Institutional investors expressing macro reflation views (e.g., weak `USD` lifting both `EURUSD` and
dollar crude oil) often buy principal-protected **cross-asset worst-of notes**
(`"type": "cross_asset_worst_of"`), paying floor $f_{\text{red}}$ plus geared participation $g$ on
the worst performer across heterogeneous commodity (`"CM:WTI:Z27"`) and FX (`"FX:EURUSD"`) legs:

$$\text{Payoff}_T = N \cdot \left(f_{\text{red}} + g \cdot \max\!\Bigl(\min\!\bigl(\tfrac{F_T}{F_{\text{init}}}, \tfrac{X_T}{X_{\text{init}}}\bigr) - k, \, 0\Bigr)\right)$$

> [!TIP]
> **Worst-of calls are *long* correlation ($\partial V / \partial \rho > 0$):** Contrast this with
> refinery crack spread options from Chapter 2! In a worst-of call, negative correlation
> ($\rho < 0$) means whenever oil rallies, `EURUSD` tends to lag — dragging down
> $\min(R_{\text{WTI}}, R_{\text{EURUSD}})$. Positive correlation ($\rho > 0$) aligns rallies across
> both legs and lifts worst-of call value!

Compare negative (`-0.35`) versus positive (`+0.35`) `WTI`–`EURUSD` correlation and isolate the
`EUR`-quanto drift adjustment on a `10,000,000 EUR` `100%`-protected note:

[cross-asset-commodity-fx.py](../../examples/cross-commodity-and-fx-hedging/cross-asset-commodity-fx.py)

Verify all three cross-asset risk outputs:

- **Correlation regime impact (`+200,820.82 EUR`):** Moving from supply-shock / safe-haven-USD
  correlation (`rho = -0.35`, `9,934,734.53 EUR`) to weak-dollar reflation correlation
  (`rho = +0.35`, `10,135,555.35 EUR`) lifts the `150%`-geared worst-of option by **`+2.01%` of
  notional**.
- **Quanto drift lift (`+8,110.85 EUR`):** Applying `quanto_corr = -0.35` (`rho(WTI, USDEUR)`) adds
  `+84 bps/yr` risk-neutral drift to the `EUR`-quanto `WTI` leg, raising note value to
  **`10,143,666.20 EUR`**.
- **Six-bucket cross-asset AAD ladder:** A single `.risk(market)` call differentiates through scrambled
  Sobol quasi-Monte Carlo and smoothed soft-minimum payoffs to expose simultaneous `EUR` sensitivities
  to `CM.FWD:WTI:Z27` (`+€1.36/bp`, or `+€13,600` per `+$1/bbl`), `FX.SPOT:EURUSD` (`+€396/bp`),
  `EUR.ESTR.OIS` (`-€23.73` and `-€1,414`), and `USD.SOFR.OIS` (`+€7.03` and `+€414`, driven by
  higher `USD` rates lifting `EURUSD` forward carry $r_{\text{USD}} - r_{\text{EUR}}$).

## Try it live — Day-1 desk drills

1. **Neutralize residual `EURUSD` delta in the airline `Book`:** In `euro-airline-fuel-fx-book.py`,
   increase `base_notional` on `EURUSD-FX-HEDGE` from `7_000_000.0` to `7_660_000.0` so the FX
   forward additionally hedges the `€663,257` unrealized `USD` fuel-hedge gain, or switch
   `reporting_currency="USD"` on `book.report(...)` to watch translation delta flip onto the `EUR`
   OIS swap!
2. **Test the Day-1 quanto sign-flip bug:** In `cross-asset-commodity-fx.py`, change `-0.35` to
   `+0.35` in `build_note("WORSTOF-POS-QUANTO", 0.35, -0.35)` and verify that mis-orienting `EURUSD`
   versus `USDEUR` reverses the `+8,110.85 EUR` quanto gain into an `-8,120.13 EUR` markdown (`€16.2k`
   booking error on a `€10M` note!).
