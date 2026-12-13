---
description: Quantify multi-horizon carry, curve roll-down, and accelerating option time decay with Book.theta, and execute full-recalibration multi-asset macro stress scenarios across rates, FX, equities, and credit.
numbers: [1, 3.20, 4.35, 5, 6, 7, 10, 30, 50, 53, 75, 413, 2680, 2863, 6690, 12389, 79200]
---

# Run theta, scenarios and stress tests

Even if every screen quote in the market freezes completely still for a month, a derivatives book's
present value still changes every single morning. Fixed-income coupons accrue toward payment, five-
year bonds age down a steep yield curve toward four-year yields, and short-dated options bleed time
value toward expiry. Pairing **multi-horizon time-passage analytics (`Book.theta`)** with **full-
recalibration macro stress testing (`Book.scenarios`)** answers the two questions every desk head
asks before going home on Friday: *"What does our book earn or bleed if nothing happens?"* and *"What
happens to our capital if everything breaks at once?"*

## Carry, roll-down, and option time decay (`Book.theta`)

Textbook Black–Scholes defines instantaneous theta as a partial derivative $\partial V / \partial t$.
On a real multi-asset desk with discrete weekend/holiday calendars, day-count fractions, and term-
structure curves, practitioners measure **finite-horizon horizon theta** from valuation date $t_0$ to
target horizon date $t_1 > t_0$ ([theta and carry methods](../../methods/portfolio-and-pnl.md)):

$$\Theta(t_0 \to t_1) = V\bigl(t_1 \mid \mathcal{M}_{t_0 \to t_1}\bigr) - V(t_0 \mid \mathcal{M}_{t_0})$$

Two opposing economic engines govern $\Theta(t_0 \to t_1)$ across a multi-asset portfolio:

1. **Fixed-income carry & curve roll-down (linear in $\Delta t$):** As $t_0 \to t_1$, future
   cashflows step $\Delta t$ closer (`pull-to-par / discount accretion` $P(t_1, T) > P(t_0, T)$)
   and long-end cashflows roll down an upward-sloping yield curve (`3M = 3.20%` up to `5Y = 4.35%`)
   into lower-yield discount buckets, generating steady positive P&L roughly proportional to
   $(t_1 - t_0)$.
2. **Long-option volatility bleed (accelerating as $1 / \sqrt{\tau}$):** By the Black–Scholes PDE,
   paying for positive gamma ($\Gamma > 0$) costs daily time decay
   $\Theta_{\text{opt}} \approx -\frac{1}{2}\Gamma S^2 \sigma^2$. Near at-the-money, $\Gamma \propto
   1 / (S \sigma \sqrt{\tau})$ where $\tau = T - t$, so daily option bleed **accelerates** as expiry
   approaches:
   $$\frac{\partial V_{\text{ATM}}}{\partial t} \approx -\frac{S\,\sigma}{2\sqrt{2\pi(T - t)}}$$

> [!NOTE]
> **Seasoned fixing windows and cashflow dates when rolling $t_1$:** Rolling valuation forward past
> an overnight-indexed (`SOFR` / `ESTR`) swap's `T+2` effective start date transitions its first
> coupon into an *in-flight* compounding period that requires realised daily `FIXING:<INDEX>:<DATE>`
> entries in `Quotes`. Similarly, `Book.theta` evaluates pure pre-settlement aging prior to scheduled
> cashflow payment dates; crossing a coupon or upfront settlement date belongs to full end-of-day
> lifecycle P&L attribution (covered in Chapter `5`).

Run the script below on an upward-sloping `USD.SOFR.OIS` curve (`3.20%` at `3M` to `4.35%` at `5Y`)
to compare `1D`, `7D`, and `30D` horizon theta on a `$25,000,000` `4.50%` `5Y` fixed-rate bond, a
`25,000,000 EUR` `3M` ATM `EUR/USD` call option, and a combined "carry-funded tail-option" book:

[carry-and-rolldown-theta.py](../../examples/theta-scenarios-and-stress-testing/carry-and-rolldown-theta.py)

Look closely at the nonlinear divergence between `1D` and `30D`:

- **Day-1 illusion of near-zero net bleed (`-412.97 USD`):** Over `1` day, fixed-income carry
  (`+2,227.04 USD`) offsets `84%` of the `3M` call's time decay (`-2,640.01 USD`). Multiplying
  `-$413/day` naively by `30` days would predict `-$12,389` of monthly bleed.
- **30-day square-root theta acceleration (`-18,993.52 USD`):** Over `30` days, bond carry scales
  linearly (`+66,896.94 USD` $\approx 30 \times 2,227$), whereas the `3M` option loses a third of
  its remaining life (`94 -> 64` days), accelerating daily bleed from `-$2,640/day` (`1D`) to
  `-$2,680/day` (`7D`) and `-$2,863/day` (`30D`, an extra `-$6,690` beyond `-$79,200` linear
  extrapolation) — making actual `30D` net bleed **`53%` worse** than `30 x 1D`!

## Full-recalibration macro stress testing (`Book.scenarios`)

Second-order Taylor expansions from Chapter `2` excel at intraday risk attribution and `1`–`2` sigma
moves. Under a **`5`- to `10`-sigma systemic crisis** — such as `2008` Lehman, `2020` COVID lockdown,
or a sudden inflation/rate-shock regime — local Greeks are no longer sufficient
([stress-scenario methods](../../methods/market-risk.md)):

- Deep-OTM `SPX` crash puts (`K = 5500`) surge across strikes into high-gamma territory while implied
  volatility jumps `+6` vol points simultaneously (`spot x vol x volga` higher-order terms!).
- Credit survival curves (`ACME.SNRFOR.USD.XR14`) re-bootstrap nonlinearly as spreads widen `+75 bps`
  while risk-free `SOFR` discount rates rally `-50 bps`.

`book.scenarios(market, scenarios, reporting_currency="USD")` (`run_book_scenarios_report` in Rust)
applies `"additive"` or `"relative"` shocks — supporting both exact shorthand keys
(`"FX.SPOT:EURUSD"`) and prefix wildcards (`"USD.SOFR.OIS:*"`, `"EQOPT:CBOE.SPX.OPT:*"`,
`"CDS.ACME.SNRFOR.USD.XR14:*"`) — **re-solves every stage of the calibration `SolverChain` from
scratch**, verifies solver convergence (`Status: Converged`), and revalues every position exactly.

> [!WARNING]
> **Shocking equity spot without shocking equity forwards creates artificial dividend jumps!** On a
> forward-calibrated equity market (`EQ.SPOT:SPX` + `EQ.FWD:SPX:*`), applying `-600` points to
> `"EQ.SPOT:SPX"` while leaving `"EQ.FWD:SPX:*"` unshocked would imply an impossible `-10%` overnight
> collapse in implied dividend yield and keep `SPX` options pinned near the old forward! Always pair
> `"EQ.SPOT:SPX"` with `"EQ.FWD:SPX:*"` in additive index crash scenarios (or switch to a
> `"relative"` `-0.10` shock across both!).

Stress-test a four-desk multi-asset `Book` (`$20M` `10Y` `USD` receiver OIS, `€15M` `1Y` `EUR/USD`
call, `15` contracts `SPX` `M27` `5500` crash put, and `$15M` `5Y` `ACME` short-protection CDS) across
four institutional macro regimes:

[macro-stress-scenarios.py](../../examples/theta-scenarios-and-stress-testing/macro-stress-scenarios.py)

Interpret all four full-revaluation regime outcomes against base PV `$888,133`:

- **`Rates +100bp Parallel` (`-1,572,045 USD`):** Dominated by the `$20M` `10Y` fixed-rate receiver
  swap losing duration value as `USD` `SOFR` jumps `+100 bps` across the curve (cushioned slightly by
  positive receiver convexity and higher `EUR/USD` forward carry).
- **`2s10s Bear Steepener` (`-966,059 USD`):** Even with `2Y` rates rallying `-25 bps`, the `+60 bp`
  long-end `10Y` sell-off hits the `10Y` receiver directly — proving that parallel DV01 hedges at `2Y`
  would fail completely without key-rate bucket limits!
- **`Risk-Off Tail Hedge Test` (`+792,827 USD`):** Although `+75 bps` credit widening hurts the short-
  protection `ACME` CDS (`~ -$450k`), the `15` `SPX` `5500` crash puts explode higher under the joint
  `-600`-pt `SPX` drop + `+6`-vol-pt `SSVI` surge (`~ +$440k`) while `-50 bps` flight-to-quality
  `SOFR` rally adds `~ +$820k` on the `10Y` receiver — validating the cross-asset tail hedge!
- **`USD Rally (-5% EURUSD)` (`-385,088 USD`):** Relative `-5%` drop in `EUR/USD` (`1.0850 -> 1.0308`)
  pushes the `1.0900` `EUR/USD` call deep out-of-the-money.

## Try it live — Day-1 desk drills

1. **Compare `1D` option bleed one week before expiry:** In `carry-and-rolldown-theta.py`, shorten
   `opt_leg` expiry from `"2027-02-22"` to `"2026-12-28"` (`38` days out) and watch `30D` option
   decay surge as the final week of $1/\sqrt{\tau}$ gamma bleed kicks in!
2. **Test a `2022`-style inflationary correlation breakdown ("rates UP + stocks DOWN"):** In
   `macro-stress-scenarios.py`, flip `"USD.SOFR.OIS:*"` inside `"Risk-Off Tail Hedge Test"` from
   `-0.0050` (flight-to-quality rally) to `+0.0075` (`+75 bp` inflation sell-off) and see how bond-
   equity correlation regime flips the tail scenario from `+$792.8k` gain into a severe loss!
