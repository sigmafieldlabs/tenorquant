# Time and schedules

## Purpose and scope

TenorQuant represents civil dates, business calendars, tenors, accrual conventions, and deterministic schedules explicitly. Pricing does not consult a global evaluation date or infer a holiday calendar from a currency alone.

The main interfaces are `Date`, `Tenor`, `Calendar`, `DayCount`, `ScheduleSpec`, and `make_schedule` in `tenorquant-core`. Turn and meeting curves are in `tenorquant-rates`.

## Civil dates and tenors

`Date` stores a proleptic Gregorian day and supports checked arithmetic for days, months, month ends, Easter, IMM dates, and ordinal weekdays. Impossible dates return errors rather than being normalised silently.

A `Tenor` is a number of days, weeks, months, or years. Month and year addition clamps to the destination month end where necessary. Schedule roll rules remain separate from tenor arithmetic.

## Calendars and adjustment

A calendar has a stable `CalendarId`, weekend rules, explicit holidays, and exception dates. Joint calendars require a date to be a business day in every constituent calendar.

Business-day conventions are:

| Convention | Adjustment |
| --- | --- |
| `Unadjusted` | Keep the input date |
| `Following` | Move to the next business day |
| `ModifiedFollowing` | Move forward unless that changes month, then move backward |
| `Preceding` | Move to the previous business day |
| `ModifiedPreceding` | Move backward unless that changes month, then move forward |

Accrual, payment, and fixing calendars are separate schedule inputs. Explicit holiday tables in `data/reference/initial.json` cover 2024–2030 across 23 calendars. Seven statutory Gregorian/Easter calendars (`EUR.TARGET`, `US.SETTLEMENT`, `US.GOVERNMENT_BOND`, `US.SOFR`, `US.NYSE`, `CH.ZURICH`, and `CANADA.SETTLEMENT`) attach verified recurrence rules (`rules_from_year: 2031`, including `WeekendSubstitution::SundayToMonday` on NYSE New Year's Day, `HolidayRule::ConsecutiveFixed` for cascading Boxing Day, and `HolidayRule::WeekdayInRange` for Victoria Day) verified day-for-day against QuantLib 1.44 through 2060. Lunar/proclaimed calendars remain bounded to their explicit holiday tables; schedules exceeding table coverage emit `time.calendar.outside-coverage` warnings under `CalendarCoveragePolicy::Warn` or fail strictly under `CalendarCoveragePolicy::Error`.

## Accrual fractions

For accrual start $d_0$ and end $d_1$, common conventions are:

| Day count | Year fraction |
| --- | --- |
| Act/360 | $\dfrac{d_1-d_0}{360}$ |
| Act/365F | $\dfrac{d_1-d_0}{365}$ |
| Act/365L | $\dfrac{d_1-d_0}{366}$ when the period contains 29 February, otherwise $\dfrac{d_1-d_0}{365}$ |
| Act/Act ISDA | split at calendar-year boundaries and divide by each year's actual length |
| Act/Act ICMA | actual days divided by reference-period length and periods per year |
| 30/360 variants | computed from adjusted day/month components under the named convention |
| One/One | one whole year per accrual period |
| Bus/252 | business days divided by 252; requires a calendar |

ICMA calculations require the notional regular schedule. Bus/252 requires its business calendar. Missing context is an error.

`Thirty360Eurobond` and the existing `ThirtyE360` alias cap both day-of-month values at 30, including February month end. `ThirtyE360Isda` applies the same treatment except when `end` is the contractual termination date and falls on February month end. `year_fraction_with_termination` accepts the exact optional termination date; `year_fraction` retains its previous no-exception behavior. `FixedRateBond::cashflows` passes the schedule's termination date so only the final accrual can use the ISDA exception.

## Schedule generation

`ScheduleSpec` contains:

- unadjusted effective and termination dates;
- frequency and roll convention;
- accrual and payment calendars;
- business-day convention, payment lag, and fixing offset;
- forward or backward generation and short/long/none stub policy.

Backward generation places a required stub at the front; forward generation places it at the back. `Short` merges an irregular interval into a short stub, while `Long` merges it with an adjacent regular interval. `None` rejects an irregular boundary rather than silently creating a stub.

Accrual dates are adjusted first. Payment and fixing dates are then calculated with their own calendars and offsets. `make_schedule` and `make_schedule_with_policy` preserve the original following-payment/fixing behavior. `ScheduleConventions` and `make_schedule_with_conventions` provide independent accrual, payment, and fixing conventions for products that need them. An unadjusted payment convention requires zero payment lag; the legacy API remains unchanged.

Periods that collapse to zero length after adjustment are removed by default, but each removal now emits an ordered `Warning` with stable code `time.schedule.collapsed-period-removed`. `Schedule::diagnostics()` exposes the unadjusted start/end, adjusted collapse date, removal statement, and accrual/payment calendar context. Warnings round-trip through JSON; schedules without findings omit the diagnostic collection.

`CollapsedPeriodPolicy::Error` retains the strict behavior and returns an error before a schedule is produced. An entirely empty schedule remains an error. Cross-leg parity is not silently repaired: callers should compare schedules and diagnostics when very short stubs or unusual adjustments are used, since one leg may lose a coupon period while another retains it.

## Turn adjustments

An overnight turn is an additive forward-rate bump with a start date and an accrual period ending on the next business day. Its discount-factor multiplier is

$$
\exp\!\left(-b_{\mathrm{forward}}\,y(t_{\mathrm{turn}},t_{\mathrm{accrual\ end}})\right),
$$

where $b_{\mathrm{forward}}$ is the forward bump and $y$ is the applicable day-count year fraction. The multiplier applies only for query dates on or after the accrual end. It does not apply at the turn's start.

`RateCurveBuilder` resolves the day count and fixing calendar from `RateIndex`, independently of `CurveSpec::day_count`. This is important when an interpolation time convention differs from the index's accrual convention.

For example, a USD.SOFR turn starting on Friday 2026-11-20 ends on Monday 2026-11-23. A 1% forward bump has integrated weight

$$
0.01\times\frac{3}{360},
$$

and no adjustment is made on 20 November itself.

Meeting curves instead integrate supplied continuously compounded forwards piecewise between meeting dates using their selected day count.
