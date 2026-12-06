# Inflation methods

This page defines the CPI observation, year-on-year bound, indexed-redemption, and fixing-revision conventions in `tenorquant-rates` and `tenorquant-data`.

## Observation conventions

`InflationObservation` contains the CPI curve ID, whole-month observation lag, and interpolation rule. Named defaults are:

| Profile | Curve ID | Observation lag | Interpolation |
|---|---|---:|---|
| `InflationObservation::us_cpi()` | `US.CPI` | 3 months | Daily linear |
| `InflationObservation::uk_rpi()` | `UK.RPI` | 2 months | Reference month only |

Callers can replace the curve ID, lag, or interpolation explicitly. QuantLib's one-month index-availability lag is a different concept and is not used as the swap observation lag.

For daily interpolation, let $M$ be the lagged reference month, $I_M$ its CPI value, $I_{M+1}$ the following month's CPI value, $t$ the payment date, and $D$ the number of days in the month containing $t$. Then

$$
I(t)=I_M+\frac{\operatorname{day}(t)-1}{D}\left(I_{M+1}-I_M\right).
$$

The denominator is the payment month's length, not the lagged month's length. This matches the Treasury reference-CPI formula without imposing CUSIP-specific rounding. `ReferenceMonth` interpolation instead returns $I_M$ directly. Official publication calendars, historical index availability, CUSIP-level rounding, and security-specific dated-date conventions remain explicit product/reference-data concerns.

`CpiCurve` stores raw monthly CPI nodes and supports optional multiplicative seasonality with documented provenance. Seasonality is not enabled by the named conventions themselves.

## Zero-coupon and year-on-year inflation

For base CPI $I_0$, final CPI $I_T$, fixed annual growth $r$, and year fraction $y$, the receiver-inflation zero-coupon PV before discounting is

$$
N\left(\frac{I_T}{I_0}-1-\left[(1+r)^y-1\right]\right).
$$

Each unbounded year-on-year coupon uses

$$
r_{\mathrm{YoY}}=\frac{I_T}{I_{T-12M}}-1.
$$

`InflationRateBounds` applies an optional product-level floor $f$ and cap $c$:

$$
r_{\mathrm{bounded}}=\min\!\left(\max(r_{\mathrm{YoY}},f),c\right).
$$

Bounds never change CPI curve observations. They affect only the coupon payoff and preserve AD where the rate is not clipped; clipped rates have zero derivative in the corresponding region.

## Indexed bonds and the TIPS principal floor

`InflationLinkedBond` indexes real coupons by $I_i/I_0$. `minimum_redemption` applies only to final real redemption, not to coupons or market price:

$$
V_{\mathrm{redemption}}=N\max\!\left(\frac{I_T}{I_0},f\right),
$$

where $f$ is the optional minimum indexation multiplier. `InflationLinkedBond::us_tips` selects the three-month daily-interpolated US CPI observation and $f=1$, representing the TIPS original-principal floor. The final coupon remains indexed without that floor. Purchase premiums, secondary-market price protection, CUSIP-specific rounding, and pre-2005 index-linked-gilt conventions are not inferred.

## Fixing publications and revisions

`FixingStore` retains every publication vintage for an index and fixing date. `get` returns the latest value, while `get_known_at` selects the latest publication with timestamp no later than a supplied cutoff:

$$
\operatorname{Fixing}(i,d,k)=\operatorname{latest}\{v_{i,d,p}:p\leq k\}.
$$

- Identical publication input is idempotent.
- A changed value must be marked `revised` and is appended as a new publication; the original remains available.
- Conflicting data at the same publication timestamp and sequence returns an error rather than relying on timestamp tie-breaking.
- Changed values not marked revised return an error.
- JSON and CSV snapshots persist all vintages in deterministic index/date and publication order.
- Calibration-chain, scenario, and P&L merges also preserve every publication vintage and reject only conflicting or invalid publications.

`EventOrder { timestamp, sequence }` adds an explicit ordering for same-time publications. `get_ordered_at` and `as_ordered_at` select history at a caller-supplied timestamp/sequence cutoff, so intraday and EOD consumers can select different valid histories at one timestamp. Legacy `None` sequences remain deterministic, and JSON/CSV preserve optional sequence values without a snapshot schema-version change.

This supports final-series policies without allowing silent overwrites. US CPI-U and CPI-W are considered final when issued, while UK RPI is never revised after publication. Corrections for other indices or explicit corrected publications remain possible without destroying point-in-time history.

## Verification

- The Treasury example for 15 April 1996 reproduces $154.40+(154.90-154.40)\times14/30=154.633333\ldots$ before optional official rounding.
- The UK RPI profile uses the two-month reference value 240.8 without interpolating to the payment day.
- QuantLib-Python 1.44 independently returns uncapped/capped/floored YoY rates of 4.8%, 4%, and 5% for the deterministic bounded-coupon fixture.
- The TIPS test verifies a unit redemption floor alongside an indexed but unfloored coupon.
- Fixing tests verify original-value preservation, cutoff selection, idempotence, revision validation, timestamp conflicts, and JSON/CSV round trips.
- Same-timestamp sequence tests verify explicit ordering, ordered cutoffs, duplicate-sequence errors, and sequence-preserving JSON/CSV persistence.
- US interpolation, UK observation, product bounds, and revision history also run in a real WASM runtime.

The independent fixture is generated by `scripts/reference/inflation_conventions.py`. Sources: [TreasuryDirect 31 CFR 356, Appendix B](https://treasurydirect.gov/files/laws-and-regulations/auction-regulations-uoc/31-cfr-part-356.pdf), [BLS CPI technical note](https://www.bls.gov/news.release/pdf/cpi.pdf), [ONS publication and RPI revisions policy](https://www.ons.gov.uk/economy/inflationandpriceindices/methodologies/howwepublishourconsumerpricesoutputs), and [Bloomberg Inflation Swap Tracker conventions](https://assets.bbhub.io/professional/sites/27/Bloomberg-Inflation-Swap-Tracker-Indices-Methodology.pdf).

## Current boundaries

Inflation options, full seasonality estimation, official security-level rounded cashflows, pre-2005 gilt conventions, and a complete index publication-calendar catalogue remain separate work. No cap, floor, or revision policy is silently applied at the curve level.
