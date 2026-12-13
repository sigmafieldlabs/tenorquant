---
description: Understand why rates options quote in Normal (Bachelier, bp/yr) and Shifted-Black volatility, convert between quoting conventions at the money, and map Hagan's SABR parameters to desk level, backbone, skew and butterfly risk.
numbers: [6.6, 18.0, 252, 0.3989, 105.3]
---

# Black-76, Bachelier and SABR smiles

Walk onto an equity or FX options desk and every volatility quote on the broker screen is a
**percentage lognormal volatility** such as `18.0%` per annum. Walk ten metres across the floor to
the G10 interest-rate volatility desk and traders speak an entirely different dialect: **normal
volatility in basis points per year (`bp/yr`)** — quoting a `1Yx5Y` `USD` `SOFR` swaption straddle
at `105.6 bp` rather than a percentage of the underlying rate.

Understanding why rates desks quote basis-point normal volatility, how it translates to lognormal
**Black-76** and **Shifted-Black** quotes, and how **Hagan's SABR stochastic-volatility model**
shapes off-strike payer and receiver prices is the Day-1 prerequisite for trading swaptions, caps,
floors, and Constant-Maturity Swaps.

## Desk context: why interest rates broke pure Black-76

In Fisher Black's (1976) forward option model, the forward swap or forward rate $F_t$ follows
geometric Brownian motion under the payment or annuity forward measure:

$$\text{d}F_t = \sigma_B \, F_t \, \text{d}W_t$$

Because instantaneous basis-point volatility $\sigma_B F_t$ scales proportionally with the rate
level $F_t$, pure Black-76 enforces an absorbing barrier at zero: $F_t$ stays strictly positive,
and the log-moneyness ratio $\ln(F_0 / K)$ is undefined whenever $F_0 \le 0$ or $K \le 0$.

That assumption failed spectacularly in modern fixed-income markets:

- First in `JPY` swaps during the late 1990s near-zero rate regime,
- Then across `CHF`, `EUR`, `DKK`, and `SEK` from 2014 to 2022 when central banks pushed policy and
  10-year swap rates well below zero, and
- Across `USD` and `GBP` floor and receiver-swaption strikes pricing deep rate-cut tail protection.

Interdealer brokers and clearing houses converged on two volatility quoting standards that remain
well-defined across positive, zero, and negative interest rates:

1. **Bachelier (Normal) volatility ($\sigma_N$, quoted in `bp/yr`):** Models arithmetic Brownian
   motion directly in rate units:

   $$\text{d}F_t = \sigma_N \, \text{d}W_t$$

   A normal volatility of `105.6 bp` ($\sigma_N = 0.01056$) has an immediate physical meaning on the
   desk: dividing by $\sqrt{252}$ trading days gives a daily standard deviation of roughly `6.6`
   basis points per business day! Whether the forward swap rate sits at $+4.00\%$, $0.00\%$, or
   $-0.50\%$, Bachelier option prices and put–call parity remain smooth and arbitrage-free.
2. **Shifted-Black (`ShiftedBlack76`, quoted in `%` with explicit displacement $s > 0$):** Shifts
   both the forward rate and the strike upward by a fixed displacement $s$ (commonly `+2.00%` or
   `+3.00%`) so that $F_t + s > 0$:

   $$\text{d}(F_t + s) = \sigma_{\text{SB}} \, (F_t + s) \, \text{d}W_t$$

   Shifted-Black preserves familiar Black-76 formulas down to rates as negative as $-s$, while
   producing an intermediate "backbone" between pure normal and pure lognormal dynamics.

## Quoting conventions and the ATM conversion rule of thumb

Equating the instantaneous basis-point diffusion $\text{d}F_t$ across the three models at today's
forward rate $F_0$ yields the desk's fastest mental conversion rule at the money ($K = F_0$):

$$\sigma_N \approx \sigma_B \cdot F_0 \qquad \text{and with displacement } s: \qquad \sigma_N \approx \sigma_{\text{SB}} \cdot (F_0 + s)$$

Likewise, plugging $K = F_0$ into the Bachelier call/put formula gives the Day-1 **ATM normal
option rule** (for discount factor or annuity numeraire $D$ and expiry $T$ in years):

$$C_{\text{ATM}} = P_{\text{ATM}} = D \cdot \frac{\sigma_N \sqrt{T}}{\sqrt{2\pi}} \approx 0.3989 \, D \, \sigma_N \sqrt{T}$$

Double that figure ($2 / \sqrt{2\pi} \approx 0.7979$) and you have the upfront premium of an **ATM
straddle** (`long payer + long receiver`) in your head before your pricing screen even refreshes.

> [!WARNING]
> **Quoting unit vs backbone hedge ratio:** Converting $\sigma_N \approx \sigma_B F_0$ at a single
> snapshot does **not** mean a Black-76 surface and a Bachelier surface give the same rate delta!
> Holding $\sigma_B$ constant as $F_0$ rallies from $4.00\%$ to $3.00\%$ implicitly assumes normal
> volatility drops by a quarter ($\sigma_N = \sigma_B F_0$), whereas holding $\sigma_N$ constant
> assumes basis-point volatility stays unchanged as rates fall. Choosing a backbone exponent $\beta$
> directly alters your delta hedge ratio.

## Valuation mathematics and Hagan's SABR model

For displaced forward $f = F_0 + s > 0$, displaced strike $k = K + s > 0$, numeraire discount factor
$D > 0$, expiry $T > 0$, and shifted-Black volatility $\sigma_{\text{SB}}$, TenorQuant evaluates:

$$C_{\text{SB}} = D\bigl[f\,\Phi(d_1) - k\,\Phi(d_2)\bigr], \qquad d_{1,2} = \frac{\ln(f/k) \pm \tfrac{1}{2}\sigma_{\text{SB}}^2 T}{\sigma_{\text{SB}}\sqrt{T}}$$

For Bachelier normal volatility $\sigma_N$ and signed forward/strike $F_0, K \in \mathbb{R}$ with
$\omega = +1$ (payer / call on rate) or $\omega = -1$ (receiver / put on rate):

$$V_{\text{N}} = D\left[\omega(F_0 - K)\,\Phi(d) + \sigma_N\sqrt{T}\,\phi(d)\right], \qquad d = \frac{\omega(F_0 - K)}{\sigma_N\sqrt{T}}$$

where $\Phi$ and $\phi$ denote the standard normal CDF and PDF; see
[Volatility methods](../../methods/volatility.md) for full implied-volatility Newton–Brent inversion
and implicit `Dual` / `Dual2` differentiation rules.

Single-number flat volatility cannot price off-strike options because market implied volatility
varies across strike $K$, forming a **volatility smile and skew**. Hagan, Kumar, Lesniewski, and
Woodward (2002) introduced the **SABR** (*Stochastic Alpha, Beta, Rho*) model, in which both the
displaced forward rate $f_t = F_t + s$ and its stochastic volatility state $\hat{\alpha}_t$ diffuse
jointly:

$$\text{d}f_t = \hat{\alpha}_t \, f_t^{\beta} \, \text{d}W_t^{(1)}, \qquad \text{d}\hat{\alpha}_t = \nu \, \hat{\alpha}_t \, \text{d}W_t^{(2)}, \qquad \text{d}\bigl\langle W^{(1)}, W^{(2)}\bigr\rangle_t = \rho\,\text{d}t$$

with initial volatility state $\hat{\alpha}_0 = \alpha > 0$. Each of the four SABR parameters maps
cleanly to an observable trading-desk risk factor:

| Parameter | Domain | Desk name | Economic role on the smile |
| --- | --- | --- | --- |
| $\alpha$ | $\alpha > 0$ | **ATM vol level** | Scales overall smile height; near ATM, $\sigma_N(F_0, F_0) \approx \alpha\,(F_0 + s)^{\beta}$ |
| $\beta$ | $\beta \in [0, 1]$ | **Backbone CEV exponent** | Controls how ATM normal vol tracks rate moves ($\beta = 0$ normal, $\beta = 0.5$ CIR/square-root, $\beta = 1$ lognormal) |
| $\rho$ | $\rho \in (-1, 1)$ | **Rate–vol correlation (Skew)** | Tilts the **risk reversal** ($\sigma_{\text{high }K} - \sigma_{\text{low }K}$): $\rho < 0$ lifts low-strike receiver vols; $\rho > 0$ lifts high-strike payer vols |
| $\nu$ | $\nu \ge 0$ | **Vol-of-vol (Butterfly)** | Controls **smile curvature** — bowing both OTM payer and receiver wings above ATM |

### Wing arbitrage and the Fokker–Planck PDE density check

Hagan's closed-form implied-volatility formulas (`shifted_sabr_volatility` and
`sabr_normal_volatility`) are singular-perturbation expansions in $\nu^2 T$. By Breeden and
Litzenberger (1978), the risk-neutral terminal probability density $p(K)$ equals the second strike
derivative of undiscounted call prices:

$$p(K) = \frac{1}{D}\frac{\partial^2 C(K)}{\partial K^2} \ge 0$$

At low strikes, long expiries, or high vol-of-vol $\nu$, Hagan's asymptotic expansion can dip too
steeply in curvature and imply $\partial^2 C / \partial K^2 < 0$ — a **butterfly arbitrage** (a
negative-cost butterfly spread with non-negative payoff!). TenorQuant therefore pairs Hagan's
analytic smile with `ArbitrageFreeSabr` (see
[Models, shared engines, payoffs, and reverse-mode AD](../../methods/models-engines-and-payoffs.md)),
a 1D finite-volume Fokker–Planck PDE solver in conservation form that guarantees non-negative
interior probability density across every strike grid.

## Inspecting a SABR, Shifted-Black and Bachelier smile report

Run `analyze_sabr_smile_report` on a `1.00Y` rate option on \$10,000,000 notional around a `3.90%`
forward rate with displacement `+2.00%`, CEV backbone `beta = 0.50`, negative rate–vol correlation
`rho = -0.35`, and vol-of-vol `nu = 0.40`:

[sabr-smile-report.py](../../examples/black-bachelier-and-sabr/sabr-smile-report.py)

Check the printed metrics and strike ladder with two classic back-of-the-envelope trader checks:

1. **Shifted-Black to Normal ATM conversion:** At `3.90%` ATM with `+2.00%` shift, the displaced
   forward is $f = 3.90\% + 2.00\% = 5.90\%$. Multiplying ATM shifted-Black vol `17.85%` by $5.90\%$
   gives `105.3` bp — right on top of the exact `105.6 bp` ATM normal vol (the remaining fraction of
   a basis point comes from the $\mathcal{O}(T)$ SABR time-correction term).
2. **ATM Bachelier dollar premium:** Applying $0.3989 \times D \times \sigma_N \sqrt{T} \times N$
   with $D = 0.9600$, $\sigma_N = 0.01056$, $T = 1.0$, and $N = \$10{,}000{,}000$ gives
   $0.3989 \times 0.96 \times 105{,}600 \approx \$40{,}437$ — matching the printed `3.90%` Bachelier
   call value (`$40,437`) to the dollar!
3. **Downward receiver skew & PDE density check:** Negative correlation (`rho = -0.35`) lifts the
   `-100 bp` low-strike (`2.90%`) normal vol to `114.4 bp` while pulling the `+100 bp` high-strike
   (`4.90%`) normal vol down to `100.9 bp`, producing `-13.5 bp` of wing-to-wing skew. Meanwhile,
   the finite-volume Fokker–Planck PDE fit (`105.2 bp`) confirms that this `1.00Y` smile remains
   well-behaved and closely aligned with an arbitrage-free density.

> [!TIP]
> **Why `rho < 0` is common in G10 rates:** When a macroeconomic shock hits, central banks typically
> slash policy rates rapidly toward zero, causing implied basis-point volatility to spike as yields
> fall (negative correlation) or remain capped near the effective lower bound — driving strong
> demand for low-strike receiver swaptions and floors. During inflation spikes, `rho` can flip
> positive as corporates scramble for high-strike payer protection!

## Isolating $\rho$ (skew) versus $\nu$ (butterfly curvature)

To build muscle memory for calibration, sweep correlation (`rho = -0.35` vs `+0.20`) against
vol-of-vol (`nu = 0.20` vs `0.55`) across the `-100 bp` OTM receiver strike (`2.90%`), ATM
(`3.90%`), and `+100 bp` OTM payer strike (`4.90%`), measuring both **risk-reversal skew**
($\sigma_{4.90\%} - \sigma_{2.90\%}$) and **25-delta-style butterfly curvature**
($\tfrac{1}{2}(\sigma_{2.90\%} + \sigma_{4.90\%}) - \sigma_{3.90\%}$):

[sabr-parameter-roles.py](../../examples/black-bachelier-and-sabr/sabr-parameter-roles.py)

Notice how orthogonal the two parameters behave on the screen:

- **$\rho$ controls the sign and tilt of `Skew`:** At `nu = 0.20`, flipping `rho` from `-0.35` to
  `+0.20` reverses the wing-to-wing slope from `-6.9 bp` (low-strike receiver wing richer at
  `108.7 bp`) to `+3.9 bp` (high-strike payer wing richer at `107.3 bp`) while leaving the butterfly
  curvature completely unchanged at `+0.55 bp`!
- **$\nu$ controls the `Bfly` curvature (and amplifies skew):** Raising `nu` from `0.20` to `0.55`
  multiplies butterfly curvature more than sevenfold — from `+0.55 bp` up to `+3.90 bp` (under
  negative skew) and `+4.40 bp` (under positive skew) — bowing both wings dramatically above ATM
  because high vol-of-vol fattens both tails of the terminal rate distribution.

## Try it live — Day-1 desk drills

1. **Stress long-expiry wing arbitrage:** In `sabr-smile-report.py`, lengthen `"expiry"` from `1.0`
   to `5.0`, push `"nu"` up to `0.75`, and extend `"strikes"` down to `0.0090`. Watch the gap
   between Hagan's asymptotic wing vol and the finite-volume `"Arbitrage-free PDE fit"` widen as
   Hagan's perturbation expansion strains in the extreme low-strike tail.
2. **Test a pure normal SABR backbone (`beta = 0.0`):** In `sabr-parameter-roles.py`, set
   `"beta": 0.0` and `"alpha": 0.0105` (`105 bp/yr`). Verify that when `rho = 0.0`, the normal
   volatility smile becomes perfectly symmetric around `3.90%` (`Skew = +0.0 bp`) while `Bfly` stays
   strictly positive whenever `nu > 0`.

Next, **Swaptions and swaption cubes** puts Bachelier volatility into production on a multi-stage
calibrated `Market`, pricing European payer and receiver swaptions across physical and cash
settlement measures and extracting chained-AAD curve `DV01` alongside bucketed normal-vol `vega`.
