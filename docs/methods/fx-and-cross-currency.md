# FX and cross-currency products

## Purpose and scope

TenorQuant stores spot FX and dated forward points in immutable market data and prices deliverable, non-deliverable, and cross-currency linear products with explicit currency and collateral conventions.

The main market interfaces are `CurrencyPair`, `FxRates`, `fx_forward_curve`, and `covered_interest_forward`. Product types live in `tenorquant-fx`.

## Pair orientation and units

A `CurrencyPair { base, quote }` uses quote-currency units per base-currency unit. For example, EURUSD `1.20` means USD 1.20 per EUR 1. Base and quote must differ.

Stored forward points are actual quote-currency amounts keyed by pair and settlement date, not undated pips. Pair convention data separately records pip size, point scale, settlement calendars, and provenance.

## Covered-interest forwards

With spot $S$, base discount factor $DF_{\mathrm{base}}(t)$, and quote discount factor $DF_{\mathrm{quote}}(t)$:

$$
F(t)=S\frac{DF_{\mathrm{base}}(t)}{DF_{\mathrm{quote}}(t)}.
$$

`FxForwardCurve` is a line curve, not a discount curve, so it cannot accidentally supply a discount-factor zero rate.

A deliverable forward purchasing base currency has quote-currency PV:

$$
PV_{\mathrm{quote}}=N_{\mathrm{base}}\left(F(t)-K\right)DF_{\mathrm{quote}}(t).
$$

An FX swap buying base at the near date and selling it at the far date prices the near forward minus the far forward. Near and far dates must be strictly ordered.

### Scalar example

```rust
use tenorquant::market::covered_interest_forward;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let forward = covered_interest_forward(1.20, 0.98, 0.95)?;
    assert!((forward - 1.20 * 0.98 / 0.95).abs() < 1e-14);
    Ok(())
}
```

The same expected value is checked in Rust, Python, and JavaScript.

## Non-deliverable forwards

An NDF calculates settlement in the pair's quote currency:

$$
\mathrm{Settlement}_{\mathrm{quote}}=N_{\mathrm{base}}(\mathrm{Fixing}-K),
$$

$$
PV_{\mathrm{quote}}=\mathrm{Settlement}_{\mathrm{quote}}\,DF_{\mathrm{quote}}(\mathrm{payment}).
$$

The base currency is not delivered. The fixing index must match the pair. If a stored fixing is present it is used; otherwise the forward is projected only when the date/policy permits it. A missing historical fixing is an error under the default strict policy.

## Cross-currency swaps

The current `CrossCurrencySwap` is float/float with a spread on the base leg and optional principal exchanges.

- Base-currency flows discount through the explicit `(base, quote)` collateral route and convert to quote currency at current spot.
- Quote-currency flows discount through `(quote, quote)`.
- Initial and final principal exchanges are included when enabled.
- A nonzero RFR spread requires explicit flat or ISDA spread handling; `SpreadHandling::None` is rejected rather than silently losing the spread.

The par spread is computed from the full principal-inclusive PV and base spread annuity, not from coupons alone.

## MTM notional resets

`MtmReset { payment_date, fixing_date }` separates the FX observation date from the cash-settlement date. This supports the usual T-2 convention without conflating the two dates or inferring a calendar unrelated to the fixing administrator.

For fixing date $t_f$ and reset payment date $t_p$, the forward FX and reset quote notional are

$$
F(t_f)=S_0\frac{D_{b,q}(t_f)}{D_{q,q}(t_f)},
\qquad
N_{q}=N_b(t_p)F(t_f),
$$

where $D_{b,q}$ is the `(base, quote)` collateral discount curve and $D_{q,q}$ is the `(quote, quote)` curve. This deliberately differs from NDS conversion, which retains the ordinary projection-curve forward convention. A historical reset uses its published fixing when supplied; otherwise strict policy reports missing data.

The initial principal must satisfy

$$
N_{q,0}=N_{b,0}X_0,
$$

where $X_0$ is `initial_fx_rate`. Inconsistent initial notionals return an error rather than leaving the field unused.

Reset differences are exchanged in cash, not capitalised. The quote-leg total includes

$$
-\left(N_{q,i}-N_{q,i-1}\right)D_{q,q}(t_{p,i}),
$$

and the final quote principal uses the latest reset notional. Receiving the base leg prices as base PV converted at current spot minus quote PV; `pay_base` reverses the sign.

The convention is independently verified rather than provisional. QuantLib-Python 1.44's native MTM instrument and an explicit custom T0 cashflow fixture agree within $2.4\times10^{-10}$ USD. Rust matches the native/custom T0 and explicit T-2 PVs within `1e-6` USD, reset notionals within `1e-8` USD, par repricing within `1e-8` USD, and the exact spot-derivative identity. The exact T-2 fixture uses independent `IborLeg` and `SimpleCashFlow` valuation because [QuantLib issue 2399](https://github.com/lballabio/QuantLib/issues/2399) documents the native engine's approximate reset timing.

## Non-deliverable swaps

An NDS converts each fixed and floating coupon from non-deliverable base currency into quote settlement currency using the relevant fixing or projected FX, then discounts with the quote curve.

The fixed annuity is calculated directly, so par fixed-rate calibration works even when the placeholder fixed coupon is zero. No base-currency principal is delivered by this product implementation.

## Pair-gated settlement and fixing conventions

`ConventionVerification` distinguishes independently checked reference metadata from provisional entries. Verification is pair- and fixing-specific: a shared currency or administrator does not make every related convention verified. Older documents without a status load as `provisional`.

The verified pair subset is EUR/USD, USD/JPY, GBP/USD, AUD/USD, NZD/USD, USD/CAD, USD/CHF, EUR/GBP, EUR/JPY, USD/HKD, and USD/CNH. Their joint settlement calendars and point scales have been checked against the sources recorded in their provenance. USD/CAD settles one joint business day after trade; the other reviewed pairs use two. USD/CNH uses the US and Hong Kong settlement calendars, not the mainland-China calendar.

The verified fixing subset comprises ten WM/Reuters `16:00 London` indices, ECB EUR/USD concertation at `14:10 CET`, and the TMA USD/CNY(HK) fixing at `11:00 Hong Kong`. ECB publication around `16:00 CET` is distinct from its concertation time. The TMA fixing uses the Hong Kong calendar. PTAX and the other nine emerging-market pair entries remain provisional; no production-verification claim is made for them.

Settlement uses the union of configured business-day holidays:

$$
t_{\mathrm{spot}}=\operatorname{AddBusinessDays}_{\mathcal C_{\mathrm{pair}}}(t_0,n_{\mathrm{pair}}),
$$

where $n_{\mathrm{pair}}$ is the explicitly stored pair lag. Fixing-date adjustment uses the fixing administrator's own calendar and adjustment, not a generic currency or preceding-day fallback.

## FX option conventions, delta/smile calibration, and vanillas/digitals

`FxOptionConvention` (`data/reference/fx.json`) records pair-specific cut times (`NY 10:00`, `TKY 15:00`), premium currency, short/long-dated delta conventions (`Spot`, `Forward`, `PremiumAdjustedSpot`, `PremiumAdjustedForward`), horizon switch tenors (`SpotToForwardAtTenor`), ATM straddle conventions (`DeltaNeutralStraddle`), and broker butterfly conventions.

Under Garman–Kohlhagen with domestic discount factor $D_d$, foreign discount factor $D_f$, forward $F=S_0 D_f / D_d$, volatility $\sigma$, and volatility time $T$:

- Unadjusted spot delta is $\Delta_{\mathrm{spot}}=\omega D_f\Phi(\omega d_1)$ and forward delta is $\Delta_{\mathrm{fwd}}=\omega\Phi(\omega d_1)$ with $\omega=+1$ for calls and $-1$ for puts.
- Premium-adjusted forward delta subtracts the foreign-currency option premium $(K/F)$ term:

$$
\Delta_{\mathrm{pa,fwd}}=\omega\frac{K}{F}\Phi(\omega d_2),
\qquad
\Delta_{\mathrm{pa,spot}}=D_f\,\Delta_{\mathrm{pa,fwd}}.
$$

- Delta-neutral ATM strike solves $\Delta_{\mathrm{call}}(K_{\mathrm{ATM}})+\Delta_{\mathrm{put}}(K_{\mathrm{ATM}})=0$, yielding $K_{\mathrm{ATM}}=F\exp(+\tfrac{1}{2}\sigma^2 T)$ for unadjusted deltas and $K_{\mathrm{ATM}}=F\exp(-\tfrac{1}{2}\sigma^2 T)$ for premium-adjusted deltas.

`calibrate_fx_smile_slice` and `FxSmileSurfaceBuilder` fit lognormal SABR ($\beta=1$) slices to `ATM`, `25RR` ($\sigma_{25C}-\sigma_{25P}$), and `25BF` ($\tfrac{1}{2}(\sigma_{25C}+\sigma_{25P})-\sigma_{\mathrm{ATM}}$) quotes, pricing `FxVanillaOption`, `FxOptionStrategy`, and `FxDigitalOption` (`DomesticCashOrNothing` and `ForeignCashOrNothing`, analytic or call-spread replicated) in agreement with QuantLib 1.44 `GarmanKohlhagenProcess` and `BlackDeltaCalculator`.

## Errors and limitations

- Unknown pairs, dates, discount routes, or fixings return missing-data errors.
- Mismatched currencies, discount-curve valuation dates, notionals, and schedule dates return specification errors.
- Pair settlement calendars, point scaling, and administrator fixing rules are verified only for the explicit subset above. Other emerging-market pairs and PTAX remain provisional.
- No generic preceding-business-day fixing fallback is assumed for every administrator.
- Current XCS support is float/float; it is not a general fixed-leg or option-adjusted cross-currency model.

## Validation

1. Covered-interest outrights, points, deliverable PV, and spot derivatives match direct formulas.
2. FX swaps decompose exactly into near and far forwards.
3. NDF and NDS published-fixing examples match direct quote-currency settlement.
4. XCS and NDS par quotes reprice to zero within `1e-8` currency units in synthetic tests.
5. Native/custom T0 references agree with each other and with Rust PV; explicit T-2 reset notionals, PV and spot derivatives match independent cashflows, and principal-exchange par swaps reprice to zero.
6. Invalid initial principal and reset chronology return errors; NDS retains its independent conversion route.
7. A two-stage FX chain recovers truth to `1e-10` and matches full-chain risk revaluation within `0.1%`, including in WebAssembly. The explicit T-2 reset notional and PV also pass in a real WASM runtime.

Relevant tests are in `crates/tenorquant-market/tests/fx.rs` and `crates/tenorquant-fx/tests/{linear,cross_currency,mtm_resets,chain}.rs`.
