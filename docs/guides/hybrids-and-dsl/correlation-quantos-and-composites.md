---
description: Derive the Girsanov quanto drift adjustment, contrast currency-protected Quanto options against FX-exposed Composite options, and price Quanto CDS under default-contingent FX jumps.
numbers: [1, 2, 18, 10, 23.83, 20, 15, 80, 115, 34]
---

# Correlation, quantos and composites

Suppose a US portfolio manager expects European equities (`EURO STOXX 50`, `SX5E = 4900`) to rally,
but has **zero conviction on `EUR/USD` (`1.0800`)** — or does not want a weakening euro to wipe out
stock gains when converting `EUR` profits back into `USD`.

Cross-asset desks structure two distinct currency-translated equity options for that exact mandate,
plus a credit-FX cousin that defines sovereign and emerging-market basis trading:

1. **Quanto Option (`StructuredTemplateSpec::QuantoOption`):** Payoff is measured in foreign index
   points (`SX5E - 4900`), multiplied by a **contractually fixed exchange rate** $Q_0$ (`\$100`
   `USD` per index point, eliminating spot FX exposure!).
2. **Composite (`Comp`) Option (`StructuredTemplateSpec::CompositeOption`):** The foreign asset is
   translated at the **prevailing terminal spot FX rate** $X_T$ and compared against a **domestic
   `USD` strike** $K_{\text{USD}} = \$5,292$ (`4900 * 1.08`).
3. **Quanto CDS (`TradePayloadSpec::QuantoCds`):** Credit default protection on a `USD`-benchmark
   issuer (`ACME.SNRFOR.USD.XR14`), paid and settled in **`EUR` (`10,000,000 EUR`)** — exposing the
   dealer to **default-contingent FX devaluation (`fx_jump_on_default`)**!

## Why correlation shifts drift in a Quanto, not volatility!

Here is the classic quant interview trap: *"Does `EUR/USD` volatility $\sigma_X$ increase the
effective volatility of a `USD`-quanto `SX5E` call?"*

**No!** The payoff at expiry $T$ is $Q_0 \max(S_T - K_{\text{EUR}}, 0)$, which depends *only* on
$S_T$ (`\sigma_S = 18%`). Why, then, do `EUR/USD` volatility $\sigma_X$ and equity-FX correlation
$\rho_{SX}$ change the price at all?

Because a dealer hedging the `USD`-settled payoff in `EUR`-denominated `SX5E` futures must
continuously rebalance their `EUR` cash hedge as `SX5E` and `EUR/USD` co-move! Changing measure from
the foreign (`EUR`) risk-neutral measure $\mathbb{Q}^{\text{EUR}}$ to the domestic (`USD`) risk-
neutral measure $\mathbb{Q}^{\text{USD}}$ via **Girsanov's theorem** shifts the drift of $S_t$ by
the **quanto covariance adjustment** $-\rho_{SX}\,\sigma_S\,\sigma_X$:

$$\frac{\text{d}S_t}{S_t} = \bigl(r_{\text{EUR}} - q - \rho_{SX}\sigma_S\sigma_X\bigr)\,\text{d}t + \sigma_S\,\text{d}W_t^{S,\text{USD}}$$

- When **`SX5E` and `EUR/USD` are positively correlated ($\rho_{SX} = +0.40 > 0$)**, `SX5E` rallies
  coincide with a stronger `EUR`. Since the quanto holder locked in a fixed `USD` multiplier instead
  of receiving appreciated euros, they forfeit that FX windfall — creating a **negative forward drift**
  $-\rho_{SX}\sigma_S\sigma_X$ that *lowers* the quanto call price!
- Conversely, in a **Composite Option** paying $\max(S_T X_T - K_{\text{USD}}, 0)$, the domestic
  asset $U_t = S_t X_t$ genuinely carries **joint asset-plus-FX volatility**:
  $$\sigma_{\text{comp}} = \sqrt{\sigma_S^2 + \sigma_X^2 + 2\,\rho_{SX}\,\sigma_S\,\sigma_X}$$
  At $\sigma_S = 18\%$, $\sigma_X = 10\%$, and $\rho_{SX} = +0.40$, $\sigma_{\text{comp}}$ jumps to
  **`23.83%`**!

Verify both effects across $\rho_{SX} \in \{-0.40, 0.00, +0.40\}$ and inspect the composite call's
multi-curve `AAD` quote deltas:

[quanto-vs-composite-sx5e.py](../../examples/correlation-quantos-and-composites/quanto-vs-composite-sx5e.py)

Trace every figure in the output:

- **Quanto drift monotonic decrease with $\rho_{SX}$:** Raising $\rho_{SX}$ from `-0.40` to `+0.40`
  *reduces* the `USD`-quanto `SX5E` call from **`36,330.67 USD`** (`+0.72%` drift boost) through
  **`34,451.02 USD`** (`\rho = 0`) down to **`32,638.84 USD`** (`-0.72%` drift drag)!
- **Composite volatility surge (`53,808.62 USD`):** At the exact same `+0.40` correlation, the
  composite call costs **`53,808.62 USD`** (`65%` more than the quanto!) because positive correlation
  inflates $\sigma_{\text{comp}}$ to `23.83%` *and* `USD` rates (`4.50%`) exceed `EUR` rates (`2.80%`),
  boosting the `EUR/USD` forward! Notice `FX.SPOT:EURUSD` carries **`+$27.72/bp`** delta on the
  composite call (whereas a pure quanto call has zero direct spot-FX delta!).

## Quanto CDS & default-contingent FX jumps (`QuantoCds`)

In sovereign and corporate credit markets (`Italy`, `Japan`, `Brazil`, or global multinationals),
standard CDS liquidity concentrates in `USD`, while local balance sheets often want protection paid
in **`EUR` or `JPY`** (`QuantoCds`).

Why does `EUR`-denominated CDS protection on a `USD`-quoted credit often trade **`20–35%` cheaper**
than `USD` CDS? Because in a systemic default event $\tau$, the settlement currency can jump
discontinuously by a relative fraction $\gamma_{\text{FX}} \in (-1, 1)$ (`fx_jump_on_default`):

$$X_{\tau^+} = X_{\tau^-}\,(1 + \gamma_{\text{FX}}) \implies S_{\text{quanto}}^{\text{par}} \approx (1 + \gamma_{\text{FX}})\,S_{\text{USD}}^{\text{par}}$$

If `EUR` depreciates by `20%` (`fx_jump_on_default = -0.20`) at the moment of crisis default,
`10,000,000 EUR` of protection payoff buys `20%` fewer `USD` at recovery settlement! Sweep
$\gamma_{\text{FX}} \in \{-0.20, 0.00, +0.15\}$ on a 5-year `EUR` Quanto CDS referencing `ACME`:

[quanto-cds-fx-jump.py](../../examples/correlation-quantos-and-composites/quanto-cds-fx-jump.py)

Look at the par-spread scaling:

- With **zero FX jump (`+0.00`)**, par `EUR` CDS spread matches the `USD`-bootstrapped hazard curve
  at **`169.88 bp`** (`+309,585.66 EUR` upfront over the `100 bp` running coupon).
- Under a **`-20%` crisis devaluation (`-0.20`)**, expected protection recovery scales by `80%`,
  cutting the fair `EUR` Quanto CDS spread by **`~34 bp` down to `135.91 bp`** (`+161,270.19 EUR`)!
- Conversely, if default triggers a **`+15%` safe-haven jump (`+0.15`)** into the settlement currency,
  protection scales to `115%`, lifting par spread to **`195.37 bp`** (`+418,162.74 EUR`).

## Try it live — Day-1 desk drills

1. **Confirm zero spot-FX delta on the Quanto Call:** In `quanto-vs-composite-sx5e.py`, change
   `composite.risk(market)` to `make_quanto(0.40).risk(market)` and verify that `FX.SPOT:EURUSD`
   delta is identically `—` (`0.00`), while `EUR.ESTR.OIS:1Y` (`EUR` forward drift!) and
   `USD.SOFR.OIS:1Y` (`USD` discounting!) are both active!
2. **Quanto forward (`QuantoForward`):** Swap `"type": "quanto_option"` for a linear `"quanto_forward"`
   payload (`Trade.from_payload`) to isolate the pure $\exp(-\rho_{SX}\sigma_S\sigma_X T)$ convexity
   multiplier without option time value.

See [Hybrids and wrong-way risk](../../methods/hybrids-and-wrong-way-risk.md) for Girsanov quanto measure changes and default-jump intensity
coupling. Next, **Joint models, PRDCs and convertibles** couples stochastic domestic/foreign short
rates with FX (`CallablePrdc`) and equity-rates-credit lattices (`ConvertibleBond`).
