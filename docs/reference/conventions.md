# Shared conventions

This page records conventions that apply across multiple methods. Instrument-specific rules take precedence and are defined on the relevant method page.

## Numbers and units

- Interest rates, spreads, yields, and volatilities are decimals rather than percentages.
- Quote delta is PV per basis point; quote gamma is PV per basis point squared. One basis point is `0.0001` in canonical quote units.
- Prices have explicit price units. Bond clean and dirty prices are per 100 face unless another convention is stated.
- Notionals and present values are currency amounts, with the currency carried explicitly.
- Non-finite inputs are rejected at public data boundaries. Calculations do not use NaN as a missing-value marker.

## Dates and calendars

- Dates use the proleptic Gregorian calendar and ISO `YYYY-MM-DD` text.
- Business-day adjustment requires explicit calendars. Generated holiday coverage and its limits are described in [Data formats and conventions](../data.md).
- Accrual, payment, fixing, and settlement dates are distinct inputs. A payment lag does not replace an observation lag.
- Schedule stubs and zero-length adjusted periods follow the generated schedule policy described in [Time and schedules](../methods/time-and-schedules.md).

## Market data

- A quote key identifies a template or security, measure, and side; source and timestamp are provenance rather than identity.
- Snapshots are immutable and content-hashed. Market objects are built from snapshots and explicit reference data rather than hidden services.
- Missing historical fixings return an error under the default strict policy. Forecast-with-warning must be selected explicitly.
- Added and removed quotes remain explicit in snapshot diffs. P&L attribution rejects incomplete before/after pairs.

## Products and risk

- Pay/receive behavior is explicit. A positive PV is always interpreted using the product's documented perspective and currency.
- Calibration residuals are `model - quote`; parameter sensitivity therefore has the sign documented in [Calibration and solver chains](../methods/calibration-and-solver-chains.md).
- First-order P&L leaves convexity unexplained. Single-program second-order P&L includes direct and implicit Hessians, including cross-gamma.
- Native parallelism preserves input order. WebAssembly executes the same calculations sequentially.

## Provisional conventions

Generated calendars, venue payment lags, some FX settlement/fixing details, MTM cross-currency reset mechanics, and index-specific inflation rules require review before production use. Where these limitations affect a calculation, the relevant method page repeats them rather than treating a passing synthetic test as convention approval.
