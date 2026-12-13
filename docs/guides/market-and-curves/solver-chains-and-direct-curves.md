---
description: Stage multi-asset market calibration across topological dependency layers, inspect solver residuals and Jacobian conditioning, and inject direct zero or hazard curves with analytical AAD.
numbers: [1, 4, 5, 11, 40, 60, 72, 84, 99, 100, 120, 140, 165, 1.08]
---

# Orchestrate solver chains and direct curves

On a multi-asset derivatives floor, market objects cannot all be calibrated at the same time — nor
can they be calibrated in isolation. You cannot strip a `EUR.EURIBOR.6M` forward curve without an
`EUR.ESTR` OIS discount curve to value the fixed leg; you cannot bootstrap a `EUR/USD` cross-currency
basis curve without both single-currency OIS curves and `EUR/USD` FX spot; and you cannot fit a SABR
swaption or FX smile without the underlying par swap or covered-interest-parity forward rate.

Conversely, sometimes you *do not want* to bootstrap from market instruments at all: during model
validation, vendor benchmarking, or regulatory stress testing, a desk quant needs to paste a pre-built
table of zero rates (`ZERO:`), discount factors (`DF:`), hazard rates (`HAZARD:`), or survival
probabilities (`SURV:`) directly into a cold-start `Market` — without losing analytical automatic-
differentiation (`AAD`) sensitivities!

## Topological dependency staging across `11` asset layers

Regardless of the order in which you list `MarketStageSpec` entries, TenorQuant validates every
parent dependency and compiles the calibration into a strictly acyclic **topological solver chain**
spanning up to `11` stages (see
[Calibration and solver chains](../../methods/calibration-and-solver-chains.md)):

$$\texttt{rates} \to \texttt{ibor\_rates} \to \texttt{fx} \to \texttt{credit\_xcs} \to \texttt{rates\_vol} \to \texttt{fx\_vol} \to \texttt{equity\_spot} \to \texttt{equity\_dividends} \to \texttt{equity\_vol} \to \texttt{commodity\_forwards} \to \texttt{inflation\_cpi}$$

Why can cyclic dependencies never occur in this graph?

- **Directed economic causality:** Every stage $s$ prices benchmark instruments whose observables
  depend exclusively on stage-$s$ parameters $\theta^{(s)}$ and already-frozen parent parameters
  $\theta^{(1)}, \dots, \theta^{(s-1)}$. For example, an ISDA standard CDS in `credit_xcs` discounts
  contingent and premium legs on the nominal `USD.SOFR` curve solved in `rates`, while nominal
  overnight swap rates never depend on corporate survival probabilities.
- **Block-triangular global Jacobian:** Ordering stages topologically makes the full cross-asset
  calibration Jacobian block-lower-triangular. Instead of inverting one giant dense matrix across
  hundreds of multi-asset quotes, TenorQuant solves small, well-conditioned blocks sequentially.

Every `MarketStageSpec` variant maps deterministically into one of these `11` solver stages:

| Stage order & name | `MarketStageSpec` `"type"` | Required parent stages | Primary shorthand quote family |
| :--- | :--- | :--- | :--- |
| `1.` `rates` | `rate_curve`, `direct_rate_curve` | None (root discount/RFR layer) | `<OIS_CONV>:<TENOR>`, `ZERO:`, `DF:` |
| `2.` `ibor_rates` | `ibor_curve` | Domestic `rates` discount curve | `<IBOR_CONV>:<TENOR>` |
| `3.` `fx` | `fx_spot` | Base & quote currency `rates` | `FX.SPOT:<PAIR>` |
| `4.` `credit_xcs` | `xcs_curve`, `cds_curve`, `direct_credit_curve` | Domestic/foreign `rates` (+ `fx` for XCS) | `<PAIR>.XCS:`, `CDS.<ID>:`, `HAZARD:`, `SURV:` |
| `5.` `rates_vol` | `swaption_atm_cube`, `caplet_surface` | Underlying currency `rates` | `SWAPTION:`, `CAP:`, `FLOOR:` |
| `6.` `fx_vol` | `fx_vol_surface`, `fx_strike_vol_surface` | Base & quote `rates` + `fx` | `FXOPT:<PAIR>:`, `FXSTRIKE:<PAIR>:` |
| `7.` `equity_spot` | `equity_spot` | Underlying currency `rates` | `EQ.SPOT:<INDEX>` |
| `8.` `equity_dividends` | `equity_dividend_curve` | Currency `rates` + `equity_spot` | `EQ.FWD:<INDEX>:<TENOR>` |
| `9.` `equity_vol` | `equity_ssvi_surface` | `rates` + `equity_spot` (+ `equity_dividends`) | `EQOPT:<CONTRACT>:<EXP>:<STRIKE>` |
| `10.` `commodity_forwards` | `commodity_forward_curve` | Settlement currency `rates` | `CM.FWD:<INDEX>:<MONTH>` |
| `11.` `inflation_cpi` | `cpi_curve` | Nominal currency `rates` | `ZCINF:<INDEX>:<TENOR>` |

## Root-finding residuals, Jacobian conditioning and chained AAD

Within each stage $s$, let $r^{(s)}\bigl(\theta^{(s)}; \theta^{(<s)}, q\bigr) = 0$ denote the vector
of benchmark pricing residuals (model quote minus market quote $q$). TenorQuant drives
$\bigl\|r^{(s)}\bigr\|_\infty < 10^{-12}$ using damped Gauss–Newton / Levenberg–Marquardt updates
with analytical `Dual` Jacobians $J_\theta^{(s)} = \partial r^{(s)} / \partial \theta^{(s)}$:

$$\Delta\theta^{(s)}_k = -\Bigl(\bigl(J_\theta^{(s)}\bigr)^\top J_\theta^{(s)} + \lambda_k I\Bigr)^{-1} \bigl(J_\theta^{(s)}\bigr)^\top r^{(s)}_k$$

Once stage $s$ converges, the **Implicit Function Theorem** propagates exact parameter-to-quote
sensitivities forward through the chain without bumping a single quote:

$$\frac{\partial \theta^{(s)}}{\partial q} = -\bigl(J_\theta^{(s)}\bigr)^{-1} \left[ \frac{\partial r^{(s)}}{\partial q} + \sum_{r < s} \frac{\partial r^{(s)}}{\partial \theta^{(r)}} \, \frac{\partial \theta^{(r)}}{\partial q} \right]$$

> [!TIP]
> **Reading `Condition No.` in `market.report()`:** The condition number
> $\kappa\bigl(J_\theta^{(s)}\bigr) = \sigma_{\max} / \sigma_{\min}$ measures how strongly small
> quote perturbations amplify into curve node shifts. Well-spaced benchmark pillars (`1Y`, `2Y`,
> `5Y`, `10Y`) produce healthy single-digit or low-double-digit condition numbers (`1.0` to `20.0`).
> If you accidentally request two nearly overlapping tenors (such as `2027-12-15` and `2027-12-17`),
> $\kappa$ spikes violently — warning you before noisy bucketed `DV01` reaches the hedging blotter!

Submit seven multi-asset calibration requests in **deliberately scrambled order** (`cds_curve` and
`xcs_curve` before `rate_curve` and `fx_spot`) and inspect the 80-column calibration report:

[multi-stage-chain.py](../../examples/solver-chains-and-direct-curves/multi-stage-chain.py)

Inspect the `[Calibration Stages]` diagnostics table in the report:

- **Automatic topological sorting:** TenorQuant reorders the seven unordered requests into `5`
  ordered solver stages: `rates` (`6` variables across `USD.SOFR` and `EUR.ESTR`), `ibor_rates`
  (`3` `EUR.EURIBOR.6M` pillars), `fx` (`1` `EUR/USD` spot), `credit_xcs` (`6` variables across
  `EUR/USD XCS` and `ACME` survival), and `rates_vol` (`2` normal swaption volatility nodes).
- **Quadratic convergence and tight conditioning:** Nonlinear curve stages converge in `4` iterations
  with `< 0.01 bp` maximum residual and condition numbers between `4.6` and `8.6`, while direct spot
  and ATM swaption nodes converge in `1` step at condition number `1.0`.

## Cold-start direct curves (`ZERO:`, `DF:`, `HAZARD:`, `SURV:`) with full AAD

When validating a deal against an external risk system or spreadsheet, differences in swap schedule
conventions can obscure whether two pricing models agree on the payoff math itself. Injecting the
exact zero-rate curve and credit hazard curve eliminates curve-stripping differences completely:

- **`direct_rate_curve`:** Accepts `ZERO:<CURVE_ID>:<PILLAR>` (with `continuous`, `annual`,
  `semi_annual`, or `simple` compounding) or `DF:<CURVE_ID>:<PILLAR>` discount factors. When
  `is_discount_default=True` for `"USD"`, it automatically registers as the `USD` discount curve and
  routes `USD.SOFR` forward projections unless overridden.
- **`direct_credit_curve`:** Accepts `HAZARD:<CREDIT_ID>:<PILLAR>` average continuously compounded
  hazard rates $\bar{\lambda}(0, T)$ (where $Q(0, T) = e^{-\bar{\lambda}(0, T)\,\tau}$) or
  `SURV:<CREDIT_ID>:<PILLAR>` survival probabilities directly.

Crucially, because TenorQuant treats each direct pillar as an analytical `CalibrationInstrument<T>`
inside the `Dual` solver graph, `trade.risk(market)` still produces **exact analytical bucketed AAD
sensitivities** with respect to every pasted `ZERO:` and `HAZARD:` pillar!

Price a 5-year `USD.SOFR.OIS` swap and a 5-year `ACME` standard CDS off pasted `ZERO:USD.SCRATCH` and
`HAZARD:ACME.SNRFOR.USD.XR14` pillars, and benchmark analytical AAD against a `+1 bp` finite
difference:

[direct-zero-and-hazard.py](../../examples/solver-chains-and-direct-curves/direct-zero-and-hazard.py)

Verify both numbers with trader back-of-the-envelope checks:

- **Exact zero-rate AAD (`+4380.95` vs `+4379.87 USD/bp`):** Analytical `Dual` differentiation on
  `ZERO:USD.SCRATCH:5Y` matches the full-recalibration `+1 bp` finite difference to within `1.08 USD`
  on a $\$10{,}000{,}000$ swap (the tiny `1.08 USD` difference is pure second-order convexity over a
  finite $+1\text{ bp}$ step!).
- **Why is the long-protection CDS PV negative (`-15075.81 USD`) at a `165 bps` 5Y hazard rate?**
  Never confuse **hazard rate $\lambda$** with **CDS par spread $s$**! By the credit triangle
  (see [Credit derivatives](../../methods/credit.md)) with recovery $R = 40\%$ ($1 - R = 60\%$ loss
  given default):

  $$s_{\text{par}} \approx (1 - R)\,\lambda$$

  Our `1Y`, `3Y`, and `5Y` hazard rates of `120 bps`, `140 bps`, and `165 bps` translate to fair
  credit spreads of roughly `72 bps`, `84 bps`, and `99 bps` — all slightly *below* the standard
  `100 bps` (`0.0100`) running coupon! Paying `100 bps` for protection worth `< 99 bps` gives the
  protection buyer a small negative mark-to-market (`-15075.81 USD`), while a `+1 bp` jump in the
  `5Y` hazard rate lifts par spread by $\approx 0.60\text{ bp}$ on a $\sim \$4{,}000/\text{bp}$ risky
  annuity, yielding `+2398.54 USD/bp`!

## Try it live — Day-1 desk drills

1. **Trigger a missing-parent dependency check:** In `multi-stage-chain.py`, delete the
   `"EUR.ESTR.OIS"` `rate_curve` stage and click **Run**. Observe how TenorQuant catches both broken
   downstream links (`EUR.EURIBOR.6M.IRS` and `EURUSD.XCS`) before running a single solver iteration.
2. **Switch `ZERO:` to `DF:` discount factors:** In `direct-zero-and-hazard.py`, replace the four
   `ZERO:USD.SCRATCH:*` entries with `"DF:USD.SCRATCH:1Y": 0.9588`, `"2Y": 0.9212`, `"5Y": 0.8187`,
   `"10Y": 0.6603` and set `"input_kind": "discount_factor"` to verify direct discount-factor AAD.

Next, **Multi-curve, CSA and funding policies** puts multiple curves in the same currency to work —
explaining why pre-2008 mono-curve discounting collapsed, how foreign-currency CSAs alter swap values,
and how uncollateralized deals incur Treasury Funding Valuation Adjustments (`FVA`).
