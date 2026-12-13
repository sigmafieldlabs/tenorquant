---
description: Explore TenorQuant's mathematical methodology specifications, model-free no-arbitrage parity invariants, solver conditioning diagnostics, and cross-platform IEEE-754 verification discipline.
numbers: [1, 8, 14, 15, 17, 18, 19, 55, 396.14, 754, 2027]
---

# Audit methods and numerical validation

Every chapter in this workbook introduced trading-desk intuition alongside executable code. Behind
every builder and calibration stage sits an explicit **mathematical contract** in `docs/methods/`
defining exact equations, day-count and holiday-calendar conventions, boundary assumptions, numerical
algorithms, scope guards, and independent validation tolerances.

Start at the [Methods and numerical contracts index](../../methods/README.md), which organizes
TenorQuant's `14` domain specification documents (`15` Markdown files total):

| Domain area | Methodology specifications |
| --- | --- |
| Dates, curves & calibration | [Time and schedules](../../methods/time-and-schedules.md) · [Calibration and solver chains](../../methods/calibration-and-solver-chains.md) |
| Rates, inflation & rates vol | [Inflation](../../methods/inflation.md) · [Volatility (`SABR` & `SSVI`)](../../methods/volatility.md) · [Rates options and `CMS` replication](../../methods/rates-options.md) |
| FX, credit & listed options | [FX and cross-currency products](../../methods/fx-and-cross-currency.md) · [Credit](../../methods/credit.md) · [Listed equity-index options](../../methods/listed-options.md) |
| Equities, commodities & hybrids | [Single-stock equity, commodities, and strategies](../../methods/equity-commodity-and-strategies.md) · [Cross-asset hybrids and `WWR` `CVA`](../../methods/hybrids-and-wrong-way-risk.md) |
| Stochastic models, DSL & AD | [Models, shared engines, payoffs, and reverse-mode `AD`](../../methods/models-engines-and-payoffs.md) |
| Portfolio risk, P&L & capital | [Portfolio and P&L explain](../../methods/portfolio-and-pnl.md) · [Market risk](../../methods/market-risk.md) · [`XVA`, margin, and structured credit](../../methods/xva-margin-and-structured-credit.md) |

## Five pillars of independent numerical verification

A quantitative library cannot validate itself merely by regression-testing today's output against
yesterday's output ("golden-snapshot tautology"). Every module in TenorQuant is gated by independent
evidence ([testing and verification policy](../../03-testing.md)):

1. **Calibration round-trip identities:** Every benchmark instrument used to bootstrap or fit a
   `Market` stage must reprice to zero net present value (or reproduce its input screen quote) within
   the solver's documented residual tolerance (`< 0.01 bp`).
2. **Model-free no-arbitrage identities:** Regardless of whether volatility comes from flat Black-76,
   `SABR`, `SSVI`, Heston, or Merton jumps, European call and put prices at strike $K$ and expiry $T$
   must satisfy exact discounted **put–call parity**:
   $$C(K, T) - P(K, T) = M \cdot P_{\text{ccy}}(0, T_{\text{pay}}) \cdot \bigl(F(0, T) - K\bigr)$$
   and bilateral swap/CDS positions must satisfy exact zero-sum buyer/seller antisymmetry
   ($\text{PV}_{\text{buyer}} + \text{PV}_{\text{seller}} \equiv 0$).
3. **Cross-engine convergence:** Stochastic models with closed-form characteristic functions (Black–
   Scholes, Heston, Merton) are cross-checked across Fourier (`COS` and `Carr–Madan`), finite-
   difference `PDE`, trinomial lattice, and `Pcg64` / scrambled-`Sobol` Monte Carlo engines.
4. **Implicit-function-theorem `AAD` vs central finite differences:** Analytical `Dual` quote deltas
   and `Dual2` cross-gammas are verified against full multi-stage bump-and-recalibrate finite
   differences across off-pillar and cross-stage instruments.
5. **Cross-platform `IEEE-754` determinism:** Fixed-seed `Pcg64` and `64`-D scrambled `Sobol`
   sequences, `BTreeMap` canonical quote ordering, and thread-count-independent reductions ensure
   identical ordered results across native Rust, Python (`PyO3`), and WebAssembly (`wasm32`).

> [!TIP]
> **Statutory holiday calendars matter for no-arbitrage parity!** In June `2027`, June `19`
> (Juneteenth) falls on a Saturday, so `US.NYSE` observes the federal market holiday on **Friday,
> June `18`, `2027`** — the third Friday of June! Per Cboe rulebook (`third_friday` with preceding
> business-day roll), `M27` `CBOE.SPX.OPT` expires on **Thursday, June `17`, `2027` (`2027-06-17`)**.
> Pairing `M27` calls and puts against a forward maturing `"2027-06-18"` introduces a `$396.14`
> one-day carry mismatch on `1,000` `SPX` units, whereas matching `"2027-06-17"` satisfies put–call
> parity to `0.0000 USD` (`< 10^-10 USD`)!

Run the script below on the `55`-quote multi-asset desk market to verify par-swap calibration, `1Y`
`EUR/USD` `SABR` put–call parity, `M27` `SPX` `SSVI` put–call parity, and `5Y` `ACME` ISDA CDS
buyer/seller symmetry simultaneously:

[no-arbitrage-parity-identities.py](../../examples/methods-and-validation/no-arbitrage-parity-identities.py)

Every single residual prints **`0.0000 USD`** across `$10,000,000` notional rates, FX, equity-index,
and credit trades.

## Auditing solver stages, residuals, and Jacobian conditioning

Before trusting Greeks from a newly ingested market feed, risk managers inspect **calibration health**
via `market.report()`. Because chained `AAD` multiplies sensitivities by $-J_\theta^{-1} J_q$, an
ill-conditioned stage Jacobian $J_\theta$ (huge condition number $\kappa(J_\theta) =
\sigma_{\max} / \sigma_{\min}$ caused by duplicate tenors or redundant quotes) amplifies market noise
into unstable hedge ratios!

Inspect the `8`-stage topological calibration diagnostics on TenorQuant's `55`-quote desk market:

[calibration-roundtrip-residuals.py](../../examples/methods-and-validation/calibration-roundtrip-residuals.py)

Read three production health checks directly off `[Calibration Stages]`:

- **Topological convergence in `1`–`8` iterations:** Linear/direct stages (`fx`, `rates_vol`,
  `equity_spot`) resolve in `1` step, bootstrap curves (`rates`, `credit_xcs`, `equity_dividends`)
  converge in `4` Newton iterations, and nonlinear `SABR` (`fx_vol`, `7` iters) and `SSVI`
  (`equity_vol`, `8` iters) surfaces converge cleanly.
- **Uniform `< 0.01 bp` max residual:** Every one of the `55` market instruments reprices within
  one-hundredth of a basis point.
- **Well-conditioned stage Jacobians (`Condition No. 1.0` to `34.3`):** Low singular-value condition
  numbers guarantee smooth, non-oscillatory `Dual` quote deltas and `Dual2` cross-gammas.

## Try it live — Day-1 desk drills

1. **Observe the Juneteenth holiday carry mismatch:** In `no-arbitrage-parity-identities.py`, change
   `"expiry_or_tenor": "2027-06-17"` on `eq_f` to `"2027-06-18"` and re-run to watch `eq_pcp_err`
   jump from `0.0000 USD` to `396.1437 USD` (`1` day of `SOFR` minus dividend carry on `$5.9M`
   notional!).
2. **Verify put–call parity deep in the smile wings:** In `no-arbitrage-parity-identities.py`, move
   `EUR/USD` strike `1.0950` out to `1.1600` (`25-delta` call wing) and `SPX` strike `5900.0` down
   to `5200.0` (`crash` put wing) to confirm `0.0000 USD` put–call parity across extreme `SABR` and
   `SSVI` skew!
