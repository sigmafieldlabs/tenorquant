---
description: Price continuous and discrete FX barrier options, double-no-touch range options, Dual Currency Investments, and path-dependent TARFs and KIKOs under Local-Stochastic Volatility.
numbers: [2, 62, 512]
---

# FX barriers and structured forwards

Once a corporate treasurer or macro hedge fund moves beyond vanilla FX options, nearly every
structured FX solution on a corporate sales desk is built from **barrier contingencies** and
**asymmetric geared forward strips**:

1. **Knock-Out & Knock-In Barrier Options (`FxBarrierOption`):** Reducing option premium by
   extinguishing the option (`Knock-Out`) or delaying activation (`Knock-In`) if spot $S_t$ touches
   a lower level $L$ or upper level $U$ before expiry.
2. **One-Touch & Double-No-Touch Options (`FxTouchOption`):** Paying a fixed cash rebate if spot
   touches (`OneTouch`) or stays strictly inside a range $(L, U)$ (`DoubleNoTouch`, `DNT`) across
   $[0, T]$ — the primary building block for FX range views and corridor structured deposits.
3. **Dual Currency Investments (`DualCurrencyInvestment`, `DCI`):** Short-dated wealth-management
   structured deposits paying an enhanced yield (say `7.80%` annualized) in exchange for giving the
   bank the right to convert the investor's principal into the alternate currency at $K_{\text{conv}}$
   if spot finishes against the strike at expiry.
4. **Target Accrual Redemption Forwards (`FxTarf`, `TARF`), Accumulators & `KIKO`s:** Multi-fixing
   corporate hedging strips where the client buys or sells currency at an improved off-market strike
   with **$2\times$ downside leverage** (`downside_gearing: 2.0`), subject to automatic early
   termination once cumulative positive client gains reach a **target profit cap** (`target_profit`)
   or hit a knock-in / knock-out corridor (`FxKiko`).

## Barrier in-out parity, `DNT`s, and Dual Currency Investments

Under continuous barrier monitoring in a Garman–Kohlhagen lognormal market, reflection-principle
formulas (Reiner & Rubinstein) price single-barrier options analytically. Regardless of model, any
zero-rebate barrier pair on the exact same underlying, strike $K$, barrier $B$, and delivery date
satisfies **Knock-In + Knock-Out = Vanilla parity**:

$$\text{PV}_{\text{Down-and-Out}}(K, B) + \text{PV}_{\text{Down-and-In}}(K, B) = \text{PV}_{\text{Vanilla}}(K)$$

because across every possible spot path $\{S_t\}_{0 \le t \le T}$, either $\inf_{t \le T} S_t > B$
(only the knock-out pays at $T$) or $\inf_{t \le T} S_t \le B$ (only the knock-in activates and pays
at $T$).

Similarly, a **Dual Currency Investment (`DCI`)** with quote-currency principal $N_q$ (`USD`),
enhanced coupon $c_{\text{enh}}$, accrual $\alpha$, and conversion strike $K$ decomposes into a
risk-free money-market deposit *minus* a short FX put (when $N_q$ is in quote currency `USD` on
`EUR/USD`, so if `EUR/USD` falls below $K$, the investor receives $N_q (1 + c_{\text{enh}}\alpha) / K$
Euros worth less than their USD cash!):

$$\text{PV}_{\text{DCI}} = P_{\text{USD}}(0, T_d)\,N_q\bigl(1 + c_{\text{enh}}\alpha\bigr) - \frac{N_q\bigl(1 + c_{\text{enh}}\alpha\bigr)}{K}\,\text{PV}_{\text{EUR Put}}(K)$$

Verify barrier parity, a 6-month `EUR/USD` `[1.04, 1.13]` Double-No-Touch, and a `7.80%` enhanced-
yield `DCI` below:

[barrier-and-dci.py](../../examples/fx-barriers-and-structured-forwards/barrier-and-dci.py)

Inspect the numbers and risk blotter above:

- **Barrier cost reduction & parity:** On €5,000,000 notional struck at `1.0900`, adding a
  down-and-out barrier at `1.0300` trims the call premium from `213,919.93 USD` (`DKO + DKI`, settled
  on the expiry date; compare `214,272.64 USD` with `T+2` vanilla delivery lag) down to
  `189,229.84 USD`, with the `24,690.09 USD` difference sitting inside the complementary Down-and-In
  call.
- **DCI fair structuring check (`1,082,977.79 USD` on \$1,085,000 principal):** Paying an eye-catching
  `7.80%` coupon (well above $\sim 4.3\%$ `USD` `SOFR`) still values the note slightly *below* par
  (`1,082,977.79 USD`), leaving $\sim \$2{,}022$ (`~19 bps`) of structuring margin for the issuing
  desk because the investor sold an ATM `1.0850` EUR put!

## Why `TARF`s and `KIKO`s require Local-Stochastic Volatility (`LSV`)

Consider a 1-year quarterly `EUR/USD` **Target Accrual Redemption Forward (`TARF`)** struck at
`1.0750` (below current `1.0850` spot and forward, giving a European importer or USD seller an
immediate per-fixing gain when `EUR/USD > 1.0750`):

- **Upside (capped by `target_profit`):** Whenever $S_{T_i} > 1.0750$, the client earns
  $N_{\text{base}}(S_{T_i} - 1.0750)$, accumulated toward the **\$60,000 target profit cap**
  (`exact_cap: true`). As soon as cumulative payouts hit \$60,000, the remaining fixings knock out!
- **Downside ($2\times$ geared, uncapped!):** Whenever $S_{T_i} < 1.0750$, the client incurs a
  **$2\times$ leveraged loss** $2 \cdot N_{\text{base}}(S_{T_i} - 1.0750)$, which does *not* reduce
  or trigger the target cap.

> [!WARNING]
> **Why pure Dupire Local Volatility misprices `TARF`s:** Even when a pure Dupire Local Volatility
> model (`mixing_factor = 0.0`) fits every today's vanilla FX option price across strikes and
> expiries, it generates **overly flat forward volatility smiles** and understates volatility-of-
> volatility. On a `TARF`, forward vol-of-vol directly governs how rapidly paths either hit the
> \$60,000 target knock-out early *or* whip back into the $2\times$-geared downside! FX exotics
> desks therefore price `TARF`s, Accumulators, and `KIKO`s under **Local-Stochastic Volatility
> (`LocalStochasticVol`, `LSV`)**, blending Dupire's leverage function with Heston stochastic
> variance via the **mixing factor $\eta_{\text{mix}} \in [0, 1]$** (calibrated on the desk from
> Double-No-Touch and barrier market quotes, typically $\eta_{\text{mix}} \approx 0.50\text{–}0.65$).

Compare the exact same `EUR/USD` `TARF` across pure Dupire Local Vol (`mix=0.00`), desk-standard
blended `LSV` (`mix=0.55`), and pure Heston Stochastic Vol (`mix=1.00`), plus a **mid-life seasoned
`TARF`** (`paid_to_date = 40,000 USD` of its \$60,000 cap already exhausted!) and a **`KIKO`
forward**:

[tarf-and-kiko-lsv.py](../../examples/fx-barriers-and-structured-forwards/tarf-and-kiko-lsv.py)

Look at the model-risk and lifecycle dynamics revealed above:

1. **The \$62k `LV` vs `LSV` model-risk gap (`-137,748.44` vs `-199,798.29 USD`):** Moving from pure
   Dupire Local Vol (`mix=0.00`) to `55%` `LSV` shifts the client's `TARF` valuation by more than
   `$-\$62{,}000$` (and out to `-267,948.49 USD` at `mix=1.00`)! Higher stochastic vol-of-vol increases
   the dispersion of future paths into the uncapped $2\times$ downside relative to the \$60,000-capped
   upside.
2. **Mid-life `ProductState` seasoning (`-205,738.79 USD`):** Once a client has already collected
   `\$40,000` of their `\$60,000` target cap (`paid_to_date: 40_000.0`), only `\$20,000` of upside
   headroom remains before knock-out, while the $2\times$ downside obligation stays alive until
   knock-out — making the seasoned `TARF` slightly more negative to the client until the remaining
   `\$20,000` target is actually reached!

## Try it live — Day-1 desk drills

1. **Knock out the seasoned `TARF`:** In `tarf-and-kiko-lsv.py`, raise `paid` in
   `build_tarf(0.55, 60_000.0)` to `60_000.0` (the full target cap) and confirm the residual PV
   collapses cleanly!
2. **Solve a zero-cost `TARF` strike:** Increase `strike` on `EURUSD-TARF-1Y` from `1.0750` upward
   toward `1.1150` (giving the client an even richer per-fixing buy strike!) or adjust `target_profit`
   to see how sales desks solve zero-upfront corporate `TARF` terms.

See [FX and cross-currency](../../methods/fx-and-cross-currency.md) and
[Models, engines and payoffs](../../methods/models-engines-and-payoffs.md) for full `LSV` Dupire-
Heston mixing and Savine–Andreasen barrier smoothing formulations. Module 6 (**Credit and structured
credit**) next introduces hazard rates, ISDA standard CDS, credit events, CLNs, and Gaussian-copula
tranches.
