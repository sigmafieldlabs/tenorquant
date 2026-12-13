---
description: Understand physical vs financial commodity markets, futures month letter codes, contango vs backwardation via storage and convenience yield, 12-month gas seasonality, LME prompts, and futures tailing.
numbers: [1, 2, 3, 4, 12, 25, 30, 48, 100, 1000, 10000]
---

# Build seasonal and LME commodity curves

Interest-rate, FX, and equity derivatives reference financial claims that live weightlessly inside
custodian ledgers. **Commodities are physical matter**: pipeline-grade crude oil at Cushing,
Oklahoma (`WTI`), seaborne North Sea cargoes (`BRENT`), pressurized methane at Erath, Louisiana
(`HENRY_HUB`), refined motor fuels in New York Harbor (`RBOB`, `ULSD`), vault bullion (`GOLD`), and
warranted cathode stacks inside London Metal Exchange warehouses (`LME_COPPER`).

Because storing, insuring, and shipping molecules across time and geography is costly — and because
running out of physical feedstock halts refineries, airlines, and power grids — commodity forward
curves behave fundamentally differently from financial forward curves.

## Contract-month codes, exchange prompt rules, and `LME` dates

Exchange-listed commodity futures and OTC forwards identify delivery windows by a universal single-
letter **contract-month code** followed by the year (`H27` = March 2027, `Z27` = December 2027):

| Code | Month | Code | Month | Code | Month | Code | Month |
| :---: | --- | :---: | --- | :---: | --- | :---: | --- |
| `F` | January | `J` | April | `N` | July | `V` | October |
| `G` | February | `K` | May | `Q` | August | `X` | November |
| `H` | March | `M` | June | `U` | September | `Z` | December |

Crucially, a contract's **last trading / prompt termination date** rarely falls inside the named
delivery month itself — physical pipelines and shipping terminals must nominated schedules weeks
ahead of physical flow ([Commodity prompt rules](../../methods/equity-commodity-and-strategies.md)):

- **`NYMEX.CL.FUT` (`WTI` Light Sweet Crude, `1,000` bbl):** Terminates `3` NYSE business days prior
  to the `25th` calendar day of the **month preceding** the delivery month (or `4` NYSE business
  days prior if the `25th` is not a business day). Thus December `Z27` WTI expires in **late
  November 2027**!
- **`ICE.BRN.FUT` (`BRENT` Crude, `1,000` bbl):** Terminates on the last London business day of the
  **second month preceding** the delivery month (December `Z27` Brent expires at the end of October
  2027).
- **`NYMEX.NG.FUT` (`HENRY_HUB` Natural Gas, `10,000` MMBtu):** Terminates `3` NYSE business days
  prior to the `1st` calendar day of the delivery month.
- **`LME.CA.3M` (`LME` Grade A Copper, `25` metric tons):** Unlike monthly energy futures, the
  London Metal Exchange operates a **daily rolling prompt system**: every trading day quotes an
  exact `Cash` prompt (`T+2` LME business days, rolled if `US.SETTLEMENT` is closed) and a rolling
  `3M` prompt (today $+ 3$ calendar months with LME Saturday-to-Friday / joint `ModifiedFollowing`
  rules), alongside monthly **Third-Wednesday** prompts (`lme_third_wednesday`).

> [!WARNING]
> **Day-1 physical delivery & expiry trap:** Never confuse a commodity contract's *delivery month*
> (`Z27` = December 2027) with its *option/futures time to expiry*! When pricing a `Z27` WTI forward
> or option on `2026-11-20`, actual volatility and discounting accrue only until late November 2027
> (`~1.00` year), not December 31 (`~1.11` years). TenorQuant resolves each contract's exact rulebook
> termination date automatically from `ReferenceData`.

## Contango, backwardation, and convenience yield

For a financial asset without storage costs, cash-and-carry arbitrage locks the forward price to
$F(0, T) = S_0 e^{r T}$. For a physical commodity incurring continuous proportional storage and
insurance cost $u \ge 0$, buying spot inventory today and selling a forward for $T$ requires
$F(0, T) \le S_0 e^{(r + u)T}$ — otherwise an arbitrageur borrows cash at $r$, buys physical barrels,
rents tankage at $u$, and locks in a riskless profit.

When physical inventories are scarce, however, **reverse cash-and-carry fails**: a refinery cannot
"short-sell" physical crude that keeps its distillation tower running without risking a catastrophic
plant shutdown! Economists summarize the operational benefit of holding physical inventory on hand
by the **convenience yield** $y \ge 0$:

$$F(0, T) = S_0 \, e^{(r + u - y)\,T}$$

where:

- $S_0$ is the prompt spot commodity price,
- $r$ is the risk-free financing rate over $[0, T]$,
- $u$ is the annualized storage, tankage, and insurance cost rate, and
- $y$ is the annualized convenience yield earned by physical inventory holders (zero for pure
  investment assets, large during physical supply squeezes).

The balance between $(r + u)$ and $y$ produces two classic curve shapes:

1. **Contango ($F(0, T_2) > F(0, T_1) \iff r + u > y$):** Inventories are abundant (typical in
   `GOLD` where $u$ is small and $y \approx 0$, or during oil storage gluts). Deferred contracts
   trade at a premium to front months, creating **negative roll yield** for passive long-futures
   holders.
2. **Backwardation ($F(0, T_2) < F(0, T_1) \iff y > r + u$):** Prompt physical supply is tight
   relative to long-run marginal extraction cost. Front-month barrels command a scarcity premium
   over deferred contracts, creating **positive roll yield** when rolling long positions down the
   curve.

## Multiplicative 12-month seasonality in natural gas and power

Crude oil ships globally by supertanker, smoothing regional weather shocks across hemispheres.
Pipeline natural gas (`HENRY_HUB`) and electricity, by contrast, face severe storage and transport
bottlenecks alongside sharp winter-heating and summer-cooling demand peaks. Plotting a multi-year
`HENRY_HUB` strip reveals an oscillating **winter-peak / shoulder-trough wave** superimposed on the
smooth long-run marginal gas trend:

$$F(0, T_m) = \bar{F}_{\text{trend}}(0, T_m) \cdot s_{\text{month}(m)}, \qquad \frac{1}{12}\sum_{k=1}^{12} s_k = 1$$

When you calibrate a `"commodity_forward_curve"` stage (`"CM.FWD:<INDEX>:<MONTH>"`) with a 12-month
`seasonality` array, TenorQuant normalizes $s_1, \dots, s_{12}$ to unit mean, deseasonalizes the
observed pillar quotes $F_i / s_{\text{month}(i)}$, interpolates the underlying smooth trend curve,
and reapplies $s_{\text{month}(m)}$ at any target contract month!

Calibrate a backwardated `WTI` crude curve alongside a seasonal vs unseasonal `HENRY_HUB` natural
gas curve across `H27`, `M27`, `U27`, and `Z27`, then inspect off-pillar spring (`J27` April) and
pre-winter (`X27` November) forwards:

[backwardation-vs-seasonality.py](../../examples/commodity-curves-seasonality-and-lme/backwardation-vs-seasonality.py)

Inspect what the calibrated curves reveal:

- **Crude backwardation (`+$4.00/bbl` `H27 - Z27`):** `WTI` steps down monotonically from `$74.20`
  (`H27`) through off-pillar May `K27` (`$73.15`) to `$70.20` (`Z27`), pricing tight prompt Cushing
  inventories ($y > r + u$).
- **Why unseasonal gas interpolation misprices shoulder months by `30 cents`:** Between late-winter
  March `H27` (`$3.45`) and June `M27` (`$2.95`), naive unseasonal interpolation prices April `J27`
  at `3.2596 USD/MMBtu`. Accounting for the spring shoulder trough (`s_Apr = 0.88`) pulls `J27` down
  to `2.9565 USD/MMBtu` — an immediate `0.3031 USD/MMBtu` (`~10%`) valuation difference!

## `OTC` commodity forwards vs listed futures (and "tailing the hedge")

TenorQuant prices both bilateral **OTC commodity forwards** (settled in a single lump sum at prompt
maturity $T$) and **exchange-listed commodity futures** (`contract_id="NYMEX.CL.FUT"`, settled via
daily variation margin) through `"type": "commodity_forward"`:

$$\text{PV}_{\text{OTC fwd}}(0) = Q \cdot \bigl(F(0, T) - K\bigr) \cdot P_{\text{ccy}}(0, T), \qquad \text{MTM}_{\text{future}}(0) = N_{\text{contracts}} \cdot L \cdot \bigl(F(0, T) - K\bigr)$$

where $Q$ is physical volume (barrels), $L$ is the exchange lot size (`1,000` bbl for `NYMEX.CL.FUT`),
and $P_{\text{ccy}}(0, T)$ is the settlement-currency discount factor.

Compare a `50,000`-barrel OTC `WTI Z27` forward struck at `$68.50/bbl` against `50` contracts of
listed `NYMEX.CL.FUT` (`50 * 1,000 = 50,000` bbl) at the same `$68.50/bbl` trade price:

[commodity-forward-and-future.py](../../examples/commodity-curves-seasonality-and-lme/commodity-forward-and-future.py)

> [!TIP]
> **Why `50,000` OTC barrels are hedged with `48` futures contracts ("tailing the hedge"):** At fair
> `Z27 = 70.20 USD/bbl` (`+$1.70/bbl` above `$68.50`), `50` listed NYMEX futures contracts accrue the
> full undiscounted `+85,000.00 USD` variation margin today, whereas the OTC forward's `+$85,000`
> lump sum payable in late November 2027 discounts at `~4.10%` SOFR ($P(0, T) \approx 0.9602$) to
> `+81,612.87 USD`. Look at `CM.FWD:WTI:Z27` in the risk table (`+$4.80` per `+0.0001` quote move =
> `+$48,007` per `+$1.00/bbl`): hedging `50,000` OTC barrels 1 year out requires **tailing** the
> futures hedge to $50 \times P(0, T) \approx 48$ `NYMEX.CL.FUT` contracts! Also note the `-7.73
> USD/bp` `USD.SOFR.OIS:1Y` discounting risk on the OTC receivable.

## Try it live — Day-1 desk drills

1. **Flip `WTI` from backwardation into storage contango:** In `backwardation-vs-seasonality.py`,
   set `H27=68.00`, `M27=69.20`, `U27=70.35`, and `Z27=71.50` (`H27 - Z27 = -3.50 USD/bbl`) to
   simulate an oversupplied Cushing tank-top contango market.
2. **Verify exact tailed futures neutralization:** In `commodity-forward-and-future.py`, wrap
   `otc_fwd` (`long=True`, `50,000` bbl) and `nymex_fut` (`long=False`, `quantity=48.01` contracts)
   into `tq.Book.from_trades([otc_fwd, nymex_fut])` and check `book.risk(market)` — `CM.FWD:WTI:Z27`
   delta cancels to zero while `50.0` un-tailed contracts would over-hedge by `~2,000` barrels!
