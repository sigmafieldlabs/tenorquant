---
description: Calibrate 3-pillar SABR FX volatility surfaces from Delta-Neutral Straddle, 25-Delta Risk-Reversal and Butterfly quotes, and see why FX digital options are priced with call spreads.
numbers: [1, 2, 25, 2010]
---

# FX smiles, vanillas and digitals

Unlike equity or futures options — which trade on centralized exchanges at fixed dollar strikes —
interbank OTC FX options quote implied volatility across **standardized Garman–Kohlhagen delta
pillars** (`Reiswich & Wystup, 2010`):

1. **At-The-Money Delta-Neutral Straddle (`ATM` / `DNS`):** The strike $K_{\text{ATM}}$ where a call
   and a put have equal-and-opposite delta ($\Delta_{\text{call}} + \Delta_{\text{put}} = 0$), so a
   straddle requires zero initial spot hedge!
2. **25-Delta Risk Reversal (`25RR`):** Measures **smile skew** (directional asymmetry between
   upside calls and downside puts):

   $$\sigma_{\text{25RR}} = \sigma(K_{25\Delta\text{ Call}}) - \sigma(K_{25\Delta\text{ Put}})$$

   When `EUR/USD` `6M 25RR = -0.80%` (`-80 vol bps`), downside `EUR` puts (`USD` calls) trade
   `0.80%` richer in implied volatility than upside `EUR` calls!
3. **25-Delta Butterfly (`25BF`):** Measures **smile curvature / fat tails** (vol-of-vol excess over
   `ATM`):

   $$\sigma_{\text{25BF}} = \frac{\sigma(K_{25\Delta\text{ Call}}) + \sigma(K_{25\Delta\text{ Put}})}{2} - \sigma_{\text{ATM}}$$

> [!NOTE]
> **Spot vs Forward Delta & Premium-Adjusted Delta:** FX option quoting conventions vary subtly by
> pair and tenor! For `EUR/USD` and `GBP/USD` (where premium is paid in `USD`, the quote currency),
> interdealer screens use unadjusted **spot delta** out to `1Y` and **forward delta** beyond `1Y`.
> For `USD/JPY`, `USD/CHF`, and `USD/CAD` (where premium is paid in `USD`, the *base* currency!),
> a spot move also changes the `QUOTE`-currency value of the option premium itself — so screens use
> **premium-adjusted delta** (`FX.USDJPY.OPT` in TenorQuant's verified `fx.json` catalogue!).

## Garman–Kohlhagen vanilla FX options and smile-bucketed vega

Under Garman–Kohlhagen, the base currency acts like an asset paying a continuous "foreign interest
rate yield" $r_f$:

$$V_{\text{Call}}(S_0, K, T) = P_{\text{dom}}(0, T_d)\,\bigl[F(0, T_d)\,N(d_1) - K\,N(d_2)\bigr], \qquad d_{1,2} = \frac{\ln(F / K) \pm \frac{1}{2}\sigma(K, T)^2 T}{\sigma(K, T)\sqrt{T}}$$

When `Market.calibrate` fits an `fx_vol_surface` stage from `ATM`, `25RR`, and `25BF` quotes,
TenorQuant solves a smooth SABR smile slice at each expiry and propagates analytical AAD derivatives
back to **all three market pillars (`ATM`, `25RR`, `25BF`)**! Inspect the calibrated 6-month
`EUR/USD` smile and the risk decomposition of an OTM `1.1000` EUR call:

[fx-smile-and-vanilla.py](../../examples/fx-smiles-vanillas-and-digitals/fx-smile-and-vanilla.py)

Look at how clean that trader risk decomposition is:

- Because `25RR = -0.80%` (negative `EUR/USD` skew), 6-month implied volatility slopes downward from
  `9.008%` at `K = 1.0400` through `8.186%` at `K = 1.0850` down to `7.926%` at `K = 1.1400`.
- On `EURUSD-CALL-6M` (`K = 1.1000` on €10,000,000), `Trade Risk` automatically decomposes vega into
  parallel level (`FXOPT:EURUSD:6M:ATM` `+$303/bp`), **positive risk-reversal exposure**
  (`FXOPT:EURUSD:6M:25RR` `+$10.79/bp`, because an upside `1.1000` call gains when `25C - 25P` rises!),
  and wing curvature (`FXOPT:EURUSD:6M:25BF` `+$2.05/bp`), alongside spot delta (`+$501/pip`) and
  `USD`/`EUR` rate rho (`+$262/bp` / `−$276/bp`)!

## FX Digital options: why desks price with a call/put spread (`-dVol/dK`)

Suppose a client buys a 6-month `EUR/USD` **Digital Put** paying `$1,000,000 USD` cash if
$S_T \le K = 1.0600$ at expiry (`cash_or_nothing: true`). How should the desk value it?

In reality, no trader can delta-hedge an infinite-gamma step discontinuity at $S_T = 1.0600$ one
minute before expiry. Instead, the desk replicates (or slightly overhedges) the \$1,000,000 digital
put using a tight **vanilla put spread** of width $2\varepsilon$ (say `50 pips` = `0.0050`) — long
$\frac{\$1\text{M}}{2\varepsilon}$ puts at $K + \varepsilon$ and short $\frac{\$1\text{M}}{2\varepsilon}$
puts at $K - \varepsilon$. Taking the limit $\varepsilon \to 0$ on a *sloping* volatility smile
$\sigma(K)$ via Taylor's theorem yields the famous **digital skew formula**:

$$V_{\text{Digital Put}}^{\text{Smile}}(K) = -\frac{\partial V_{\text{Put}}\bigl(K, \sigma(K)\bigr)}{\partial K} = \underbrace{P_{\text{dom}}(0, T_d)\,N(-d_2)}_{\text{Flat-Strike Black--Scholes Digital}} + \underbrace{\mathcal{V}_{\text{Vanilla}}(K) \cdot \frac{\partial \sigma(K)}{\partial K}}_{\text{Smile-Slope Adjustment!}}$$

Look closely at the sign of the second term when `EUR/USD` skew is negative ($\frac{\partial \sigma}{\partial K} < 0$):
because the lower-strike put you *sell* in the put spread trades at a **higher implied volatility**
than the higher-strike put you *buy*, **negative skew makes a digital put significantly cheaper than
naive flat-strike Black–Scholes** — AND **reverses its risk-reversal vega**! Verify both effects
live below:

[digital-analytic-vs-callspread.py](../../examples/fx-smiles-vanillas-and-digitals/digital-analytic-vs-callspread.py)

Every FX options trainee should study those four lines carefully:

1. **\$62,334 digital skew discount (`302,535.46` vs `240,201.05 USD`):** Quoting the naive
   flat-strike analytic digital (`302,535.46 USD`) would **overcharge by `\$62,334.42`** (`6.23%` of
   payout!) relative to the replicable 50-pip put spread (`240,201.05 USD`)!
2. **Opposite-sign `25RR` Vega (`-89.85` vs `+169.46 USD/bp`):** Even more dangerously, the
   flat-strike analytic formula thinks a `1.0600` digital put is *short* `25RR` (`-89.85 USD/bp`,
   because steeper negative `25RR` raises the single volatility $\sigma(1.0600)$). In reality, the
   replicating put spread is **long `25RR` (`+169.46 USD/bp`)**: if `25RR` becomes *more* negative,
   the lower strike's vol rises faster than the upper strike's vol, *hurting* the put spread!

## Try it live — Day-1 desk drills

1. **Test a Digital Call (`K = 1.1150`, `call=True`):** Flip `call` to `True` and `strike` to
   `1.1150` in `digital-analytic-vs-callspread.py`. Show that with negative skew
   ($\frac{\partial \sigma}{\partial K} < 0$), a digital *call* (`+dV_call / dK` has $-\mathcal{V}\frac{\partial \sigma}{\partial K} > 0$!)
   is **more expensive** than flat-strike Black–Scholes!
2. **Shrink `call_spread_width` from `0.0050` (`50 pips`) to `0.0010` (`10 pips`):** Watch the
   finite-width spread price converge smoothly to the exact smile-slope derivative $-\partial V_{\text{Put}} / \partial K$.

See [Volatility](../../methods/volatility.md) and [FX and cross-currency](../../methods/fx-and-cross-currency.md)
for Reiswich–Wystup delta-to-strike root-finding and SABR smile interpolation. Next, **FX barriers
and structured forwards** extends smile dynamics to continuous barriers, Double-No-Touch options,
and path-dependent `TARF`s under Local-Stochastic Volatility.
