---
description: Understand short-rate dynamics under 1-factor Hull–White, 2-factor Gaussian G2++ and Cheyette HJM models — and price Bermudan swaptions, callable bonds, corridor range accruals and TARNs.
numbers: [1, 2, 120, 1024]
---

# Short-rate models and rates exotics

A single-expiry volatility formula — Black-76, Bachelier, or SABR — only tells us the terminal
distribution of *one* forward swap rate or caplet rate at *one* expiry date $T_e$. The moment an
interest-rate derivative depends on **how the entire yield curve evolves across multiple future
dates**, static single-rate formulas break down:

- **Bermudan swaptions & callable bonds:** At each annual call date $T_1, T_2, \dots, T_k$, the
  holder compares the immediate exercise value of the remaining multi-year swap against the
  **continuation value** of waiting for a later call date. Computing that continuation conditional
  expectation $\mathbb{E}_t\bigl[\frac{N_t}{N_{t+\Delta t}} V(t+\Delta t)\bigr]$ requires a
  coherent stochastic process for the discount curve $P(t, T)$.
- **Corridor range accruals & Snowballs:** Coupon accrual depends on the joint distribution of short-
  or medium-term rates across dozens of observation dates inside every coupon period.
- **Target Redemption Notes (`TARN`s):** Early knock-out occurs dynamically as soon as cumulative
  paid coupons reach a target cap, coupling every future cashflow to the entire realized rate path.

## Three workhorse short-rate / HJM models on a rates exotics desk

All no-arbitrage term-structure models in TenorQuant fit the initial calibrated discount curve
$P(0, T)$ **by construction** (exact zero-coupon bond reproduction at $t = 0$) while offering a
clean hierarchy of factor richness and skew control:

### 1. One-Factor Hull–White (`HullWhite1F`)

Under the risk-neutral money-market measure $\mathbb{Q}$, the instantaneous short rate $r_t$ follows
an Ornstein–Uhlenbeck process with time-dependent drift $\theta(t)$:

$$\text{d}r_t = \bigl(\theta(t) - a \, r_t\bigr)\,\text{d}t + \sigma \, \text{d}W_t$$

- **Exact curve fit:** $\theta(t) = \frac{\partial f(0, t)}{\partial t} + a f(0, t) + \frac{\sigma^2}{2a}(1 - e^{-2at})$
  is determined analytically from the initial calibrated OIS curve $P(0, T)$.
- **Affine bond reconstruction:** At any future node $(t, r_t)$, every zero-coupon bond price
  $P(t, T) = A(t, T)\exp\bigl(-B(t, T)\,r_t\bigr)$ with $B(t, T) = \frac{1 - e^{-a(T-t)}}{a}$ is
  known in closed form! That makes 1D recombining trinomial trees and Crank–Nicolson PDEs effortless
  and microsecond-fast.
- **Trader role of mean reversion $a$:** Mean reversion controls how rapidly short-rate shocks decay
  along the curve — and therefore controls **forward volatility vs spot volatility**. Higher $a$
  damps long-dated bond volatility relative to front-end rate volatility, directly lowering the
  multi-date switch value of a Bermudan swaption relative to its co-terminal European swaptions!

### 2. Two-Factor Gaussian (`G2++`)

In a 1-factor model, all points on the yield curve move with $100\%$ instantaneous local
correlation — an unrealistic assumption for curve-steepener notes, CMS spread callables, or multi-
tenor range accruals. Brigo & Mercurio's additive two-factor Gaussian model (`G2PlusPlus`) decomposes
the short rate into an initial deterministic shift $\varphi(t)$ plus two correlated mean-reverting
factors:

$$r_t = x_t + y_t + \varphi(t), \qquad \text{d}x_t = -a x_t\,\text{d}t + \sigma\,\text{d}W_t^{(1)}, \qquad \text{d}y_t = -b y_t\,\text{d}t + \eta\,\text{d}W_t^{(2)}$$

with $\text{d}\langle W^{(1)}, W^{(2)}\rangle_t = \rho\,\text{d}t$. Setting a slow factor ($a = 0.05$,
level) negatively correlated ($\rho = -0.65$) with a fast factor ($b = 0.35$, slope/twist) allows the
short end and long end of the yield curve to twist realistically while preserving closed-form affine
bond formulas $P(t, T; x_t, y_t)$!

### 3. Cheyette Markovian HJM (`Cheyette`)

When an exotic structure is sensitive to **short-rate skew** (for example, deep OTM inverse-floater
floors or leveraged snowballs), `Cheyette` extends 1F HJM with a linear local-volatility skew
$\sigma(t, x_t) = \sigma_0 + b_{\text{skew}} x_t$ tracked via a 2D Markovian state $(x_t, y_t)$
where $y_t = \int_0^t e^{-2a(t-s)}\sigma(s, x_s)^2\,\text{d}s$.

> [!IMPORTANT]
> **Explicit `PricingSetup` governance (zero silent model fallbacks):** In TenorQuant, structured
> products never pick an arbitrary hidden model or step count behind your back. Every
> `StructuredTemplate` carries an explicit `PricingSetup` mapping its `product_category` (or
> `trade_id` override) to a named `(model_id, EngineSpec)` pair (`trinomial_tree`, `pde1_d`,
> `pde2_d`, `cos`, `carr_madan`, or `monte_carlo`).

## Bermudan swaptions, switch optionality, and callable bonds on a `HullWhite1F` tree

A classic desk sanity check for any Bermudan swaption (`4NC1`: a 4-year final maturity exercisable
annually starting at year 1 into the remaining co-terminal swap) is the **co-terminal European lower
bound**: because the Bermudan holder can always choose to ignore years 2 and 3 and only exercise on
date 1, the Bermudan PV *must* strictly exceed every individual co-terminal European swaption PV!
The positive excess $\text{PV}_{\text{Berm}} - \max_i \text{PV}_{\text{Euro}, i}$ is the trade's
**multi-date switch optionality**.

Similarly, an issuer-callable fixed-rate bond (`CallableBond`) equals a straight non-callable bullet
bond *minus* a Bermudan receiver swaption owned by the issuer:

$$\text{PV}_{\text{Callable Bond}} = \text{PV}_{\text{Straight Bond}} - \text{PV}_{\text{Issuer Call Option}}$$

Price both a `1Yx3Y` European swaption, its co-terminal `4NC1` Bermudan swaption, and a `4.40%`
par-callable bond on a 120-step `HullWhite1F` trinomial tree — and propagate analytical AAD quote
sensitivities right through backward induction on the tree:

[bermudan-and-callable-bond.py](../../examples/short-rate-models-and-rates-exotics/bermudan-and-callable-bond.py)

Examine the desk relationships in the output above:

1. **Positive switch optionality (`+19,017.95 USD`):** On \$10,000,000 notional struck at `3.95%`,
   the single-date `1Yx3Y` co-terminal European payer swaption is worth `83,832.20 USD`, while adding
   annual exercise opportunities at years 2 and 3 raises the `4NC1` Bermudan value to
   `102,850.15 USD` — an extra `+19,017.95 USD` of pure switch optionality.
2. **Embedded issuer call discount (`9,948,019.04 USD`):** Even though the callable bond pays an
   above-market `4.40%` coupon (above the $\sim 4.0\%$ `SOFR` curve, so a straight bullet bond would
   trade well above \$10,000,000 par!), the issuer's annual right to call the bond back at `100%` par
   whenever rates fall caps the bond's upside and pulls its fair value to `9,948,019.04 USD`
   ($99.48\%$ of par).
3. **Bucketed AAD delta through backward induction:** Look at `BERM-4NC1`'s risk report:
   `USD.SOFR.OIS:5Y` carries `+$1,622/bp` while `USD.SOFR.OIS:1Y` carries `−$412/bp`. Why negative
   at `1Y` and positive at `5Y`? Because the underlying forward swap starts at year 1 and matures at
   year 4: a higher `5Y` rate raises the forward swap rate (making a payer swaption *more* valuable),
   whereas a higher `1Y` rate *lowers* the `1Y->4Y` forward rate!

## Path-dependent Corridor Range Accruals and `TARN`s under `G2++` Monte Carlo

When payoff state cannot recombine on a 1D lattice — such as a **Corridor Range Accrual** counting
the fraction of fixing dates where a 6-month rate stays inside $[3.00\%, 5.25\%]$, or an inverse-
floater **Target Redemption Note (`TARN`)** paying $\max(9.00\% - 1.5 \times R_i, 0)$ until
cumulative coupons hit an \$800,000 cap and knock out at par — desks switch `PricingSetup` to a
2-factor `G2PlusPlus` Sobol + Brownian-bridge Monte Carlo engine with Savine–Andreasen boundary
smoothing (`smoothing_half_width: 0.001`) for smooth pathwise sensitivities:

[range-accrual-and-tarn.py](../../examples/short-rate-models-and-rates-exotics/range-accrual-and-tarn.py)

Interpret both structured-note valuations:

- **Corridor Range Accrual (`544,461.56 USD`):** With forward 6-month `SOFR` sitting comfortably
  inside the `[3.00%, 5.25%]` corridor, most simulated paths accrue close to the full `5.80%`
  maximum coupon ($\approx \$580{,}000$ undiscounted), discounted back 1 year to `544,461.56 USD`
  after accounting for tail paths that breach the corridor boundaries.
- **Inverse-Floater `TARN` (`9,557,941.19 USD`):** Investors receive an attractive leveraged inverse
  coupon when rates stay low or fall, plus `100%` principal repayment (`include_principal_redemption:
  true`). However, in low-rate rallies where the inverse coupon becomes richest, the \$800,000
  cumulative target cap triggers early redemption — meaning the investor sells away the best upside
  tail scenarios, pricing the note at `9,557,941.19 USD` ($95.58\%$ of face).

## Try it live — Day-1 desk drills

1. **Test mean-reversion sensitivity on Bermudan switch value:** In `bermudan-and-callable-bond.py`,
   increase `mean_reversion` from `0.04` to `0.15` while keeping `volatility` fixed, and watch how
   faster mean reversion compresses forward-rate dispersion and shrinks `switch_val`.
2. **Tighten the `TARN` target cap:** In `range-accrual-and-tarn.py`, lower `target_coupon_amount`
   from `800_000.0` to `400_000.0`. Notice how earlier knock-out in high-coupon scenarios brings the
   par principal redemption forward in time!

See [Models, engines and payoffs](../../methods/models-engines-and-payoffs.md) and
[Rates options](../../methods/rates-options.md) for full trinomial branching, `G2++` affine bond
coefficients, and Savine–Andreasen pathwise AD smoothing proofs. Module 5 (**FX and cross-currency**)
now takes us across currency borders into FX forwards, swaps, NDFs, cross-currency basis, SABR
smiles, and structured FX forwards (`TARF`s and `KIKO`s).
