---
description: Couple domestic and foreign Hull-White short rates with FX in Power Reverse Dual-Currency notes, and price callable/putable Convertible Bonds across equity, interest-rate, and CDS curves simultaneously.
numbers: [1, 2, 3, 4, 8, 10, 99, 90.92, 114.16, 68, 112, 95, 2.5]
---

# Joint models, PRDCs and convertibles

In a simple `1Y` Quanto or Composite option, treating interest rates as deterministic curves is
usually harmless because equity and FX volatilities (`10%–25%`) swamp short-horizon rate volatility
(`~0.8%`).

That shortcut breaks down completely on **long-dated cross-currency notes** and **credit-equity
capital-structure hybrids**, where option exercise boundaries depend simultaneously on two or three
asset classes over `3` to `30` years:

1. **Power Reverse Dual-Currency (`PRDC`) Notes (`StructuredTemplateSpec::CallablePrdc`):** Japanese
   yield-enhancement notes whose annual `JPY` coupons are leveraged (`8% / 4%`) options on `USD/JPY`
   forwards — priced under **`ModelTemplateSpec::TwoCurrencyRatesFx`** (two Hull–White short-rate
   processes coupled with correlated spot FX).
2. **Convertible Bonds (`StructuredTemplateSpec::ConvertibleBond`):** Corporate debt (`2.5%` coupon)
   carrying an American equity conversion option (`AAPL`), an issuer hard/soft call (`112%`), and an
   investor put (`95%`) — priced on a **Tsiveriotis–Fernandes credit-split lattice** coupled
   simultaneously to `USD.SOFR.OIS`, `EQ.SPOT:AAPL`, and `CDS.ACME`!

## Three-factor `2C-HW + FX` & Callable `PRDC`s

Why were `30Y` `USD/JPY` `PRDC` notes famous across Tokyo and London exotic desks? Because with `USD`
rates (`4.50%`) substantially above `JPY` rates (`0.80%–1.20%`), covered interest parity implies a
steeply declining `USD/JPY` forward curve ($F(0, T) = X_0 \, P_{\text{USD}}(0, T)/P_{\text{JPY}}(0, T) \ll X_0$).

A `PRDC` turns that forward carry into a high geared `JPY` coupon stream at each date $T_i$:

$$C_i = N_{\text{JPY}} \, \tau_i \, \min\!\left(\max\!\left(g_f \frac{X_{T_i}}{X_0} - g_d,\; 0\right),\; C_{\max}\right)$$

Notice what a `PRDC` coupon really is: a **strip of long `USD` calls / `JPY` puts** struck at
$K_{\text{FX}} = (g_d / g_f)\,X_0 = (0.04 / 0.08)\times 150 = 75.0$! To fund that rich coupon stream,
the investor grants the issuing bank either a **Bermudan call right (`callable_from_index`)** or a
**Target-Redemption (`TARN`) cumulative coupon cap (`tarn_cap`)**.

Why *must* `TwoCurrencyRatesFx` simulate stochastic domestic (`JPY`) and foreign (`USD`) Hull–White
short rates alongside `USD/JPY` spot FX?

$$
\begin{aligned}
\text{d}r_{d,t} &= \bigl(\theta_d(t) - a_d r_{d,t}\bigr)\,\text{d}t + \sigma_d\,\text{d}W_t^d \\
\text{d}r_{f,t} &= \bigl(\theta_f(t) - a_f r_{f,t}\bigr)\,\text{d}t + \sigma_f\,\text{d}W_t^f - \rho_{fx}\sigma_f\sigma_X\,\text{d}t \\
\frac{\text{d}X_t}{X_t} &= (r_{d,t} - r_{f,t})\,\text{d}t + \sigma_X\,\text{d}W_t^X
\end{aligned}
$$

Because **FX-rate correlation ($\rho_{dX} = -0.30, \rho_{fX} = -0.20$)** controls when the Bermudan
call is exercised! When the yen strengthens sharply ($X_t \downarrow$, `JPY` coupons collapse toward
`0%`), `JPY` rates drop and `USD–JPY` spreads compress — keeping the note *alive* (`extension risk`)
for decades; when `USD/JPY` rallies ($X_t \uparrow$, coupons jump above `4%`), the issuer calls the
note early! Compare non-callable, Bermudan-callable, and `9%` `TARN`-capped `100,000,000 JPY` `PRDC`
coupon streams:

[callable-prdc-usdjpy.py](../../examples/joint-models-prdcs-and-convertibles/callable-prdc-usdjpy.py)

Inspect the optionality hierarchy:

- **Non-callable `PRDC` coupon stream (`10,261,815.65 JPY`):** Over `3` annual periods at `X_0 = 150`,
  $8\%(X_t/150) - 4\%$ delivers `~10.26%` of notional in expected discounted coupons.
- **Bermudan issuer call value (`239,259.84 JPY`):** Allowing the issuer to call from Year `2` onward
  (`callable_from_index = 1`) trims expected coupon PV to **`10,022,555.81 JPY`**, quantifying the
  exact embedded Bermudan call option sold by the investor.
- **`9%` `TARN` cap (`8,235,905.16 JPY`):** Capping cumulative lifetime coupons at `9%` (`0.09`)
  automatically knocks the structure out after two strong `USD/JPY` fixings, lowering PV by over `200 bps`!

## Convertible Bonds & Tsiveriotis–Fernandes triple-asset risk

A **Convertible Bond (`ConvertibleBond`)** is the ultimate single-cusip cross-asset instrument. On a
`\$10,000,000` face issue (`44,000` conversion shares on `AAPL` at `\$225`, `2.5%` annual coupon,
Year-`2` hard call at `112%` and investor put at `95%`), how do we discount the payoff?

- If the stock rallies to `\$350`, the holder **converts into equity** — equity shares carry **zero
  issuer default loss**, so equity-settled nodes must be discounted at the **risk-free `SOFR` rate** $r$!
- If the stock crashes to `\$100`, the bond stays **unconverted fixed-income cash** — exposed to
  issuer default hazard $h(t)$ (`ACME` CDS with recovery $R = 40\%$), so cash-settled nodes must
  incorporate **risky survival & default recovery**!

The **Tsiveriotis–Fernandes (`TF`) lattice** tracks both the total convertible value $V_{i,j}$ and
the conversion probability / cash-only split backward through every node, enforcing American
conversion, issuer call (`min` above `112%`, forcing conversion if parity exceeds call price!), and
investor put (`max` at `95%`):

$$V_{i,j} = \max\!\Bigl(\text{Conv}_{i,j},\; \min\bigl(V_{i,j}^{\text{cont}},\, \max(\text{Call}_i, \text{Conv}_{i,j})\bigr),\; \text{Put}_i\Bigr)$$

Compare conversion parity, the risky straight-bond floor, and the full convertible price — then run
`.risk(market)` to watch all three asset classes light up in one `AAD` pass:

[convertible-bond-triple-risk.py](../../examples/joint-models-prdcs-and-convertibles/convertible-bond-triple-risk.py)

Look at why convertible-arbitrage hedge funds love that output:

- **Asymmetric convexity (`11,415,500.45 USD` = `114.16%` of par):** Even though stock conversion
  parity is **`9,900,000.00 USD` (`99%`)** and the risky straight-bond floor is **`9,091,618.78 USD`
  (`90.92%`)**, combining the `95%` Year-`2` put floor with `28%`-vol American `AAPL` upside lifts
  fair value `+15.16` points above parity!
- **Unified Rates + Equity + Credit `AAD` ladder:**
  - **Equity delta (`EQ.SPOT:AAPL = +$3.00` per `+0.0001`, i.e., `+$30,000` per `+\$1` share move):**
    On `44,000` conversion shares, that equals a **`~68%` equity hedge ratio**!
  - **Credit `CS01` (`CDS.ACME...:3Y = −$1,474/bp`):** Because `~32%` of lattice paths remain
    unconverted debt, widening `ACME` CDS hurts the cash bond floor — automatically damped relative
    to a pure straight bond!
  - **Rates `DV01` (`USD.SOFR.OIS:2Y = −$564`, `5Y = −$720`):** Captures both coupon discounting and
    risk-neutral equity forward drift $r - q$ inside a single tape evaluation!

## Try it live — Day-1 desk drills

1. **Deep-in-the-money conversion collapse of `CS01`:** In `convertible-bond-triple-risk.py`, raise
   `conversion_ratio` from `44_000.0` to `80_000.0` (`parity = \$18M`, deep in the money above the
   `\$11.2M` call!) and watch `CDS.ACME...:3Y` credit sensitivity collapse toward zero as the bond
   behaves like pure equity!
2. **Asset + Stochastic Rates (`AssetStochasticRates`):** Swap `two_currency_rates_fx` for
   `ModelTemplateSpec::AssetStochasticRates` when pricing long-dated `5Y–10Y` equity or commodity
   options where positive equity-rate correlation $\rho_{Sr}$ alters terminal forward variance.

See [Hybrids and wrong-way risk](../../methods/hybrids-and-wrong-way-risk.md) for three-factor
Gaussian FX/short-rate Cholesky stepping and Tsiveriotis–Fernandes lattice updates. Next, **Payoff DSL
and scripted trades** opens the compiler so you can author bespoke path-dependent exotics without
touching Rust engine source.
