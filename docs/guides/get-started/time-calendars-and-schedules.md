---
description: Understand financial holiday calendars, business-day roll rules, day-count conventions and coupon schedule generation — and see how one day of accrual shifts swap valuations.
numbers: [25, 360, 365, 2060]
---

# Time, calendars and schedules

Before a trader prices a bond, a swap, or an exotic structured note, the desk must answer two
deceptively subtle questions:

1. **When do cashflows actually occur?** If a quarterly coupon falls on a Saturday, Good Friday, or
   US Thanksgiving, which date becomes the legal accrual boundary and which date becomes the cash
   wire date?
2. **How much of a year elapsed between two dates?** Does the contract divide actual calendar days
   by $360$ (`ACT/360`), by $365$ (`ACT/365F`), or treat every month as having $30$ days
   (`30E/360`)?

On a \$100 million notional swap paying a $4.00\%$ coupon, a single extra day of `ACT/360` accrual
is worth:

$$\Delta \text{Cashflow} = \$100{,}000{,}000 \times 0.04 \times \frac{1}{360} \approx \$11{,}111.11$$

Understanding calendars, roll rules, and day-count fractions is therefore the Day-1 foundation of
fixed-income and derivatives trading.

## Financial holiday calendars and business-day conventions

TenorQuant ships 25 exchange and settlement calendars — including `US.SETTLEMENT`, `US.NYSE`,
`EUR.TARGET`, `GB.LONDON`, `JP.TOKYO`, `CH.ZURICH`, `CA.TORONTO`, `AU.SYDNEY`, `HK.HKEX`, and
`SG.SINGAPORE` — with statutory holiday rules verified through 2060.

When an unadjusted roll date $d$ lands on a weekend or holiday, a **business-day convention** moves
it to a valid settlement day:

| Business-day convention | Desk rule | Typical market usage |
| --- | --- | --- |
| `Following` | Roll forward to the next good business day | Bond payment dates, spot settlement |
| `ModifiedFollowing` | Roll forward *unless* doing so crosses into the next calendar month, in which case roll backward | Standard OTC swaps (`SOFR`, `ESTR`, `SONIA`, `EURIBOR`), FRAs, deposits |
| `Preceding` | Roll backward to the previous good business day | Specialized structured-note observation cutoffs |
| `Unadjusted` | Keep the calendar date unchanged even on weekends/holidays | US Treasury bond accrual boundaries (`ACT/ACT ICMA`) |

> [!WARNING]
> **Why `ModifiedFollowing` exists:** Money-market and swap desks keep accounting and liquidity
> buckets aligned to calendar months. Without the month-end reversal rule, a month-end maturity on
> Saturday 31 May would roll into June, distorting month-end balance-sheet and turn-of-month
> funding calculations.

## Day-count conventions (`ACT/360` vs `ACT/365F` vs `30/360`)

Once the adjusted accrual start date $d_1$ and accrual end date $d_2$ of a coupon period are fixed,
the **day-count convention** maps $(d_1, d_2)$ to the year fraction $\alpha(d_1, d_2)$:

- **`ACT/360` (Money-market convention):**

  $$\alpha_{\text{ACT/360}}(d_1, d_2) = \frac{d_2 - d_1}{360}$$

  Used by `USD` (`SOFR`), `EUR` (`ESTR`, `EURIBOR`), `CHF` (`SARON`), and `JPY` money markets.
  Notice that over a normal 365-day year, `ACT/360` accrues $\frac{365}{360} \approx 1.013889$
  years of interest! A $4.00\%$ `ACT/360` rate therefore pays the same annual cash as a
  $4.00\% \times \frac{365}{360} \approx 4.0556\%$ `ACT/365F` rate.
- **`ACT/365F` (Actual/365 Fixed):**

  $$\alpha_{\text{ACT/365F}}(d_1, d_2) = \frac{d_2 - d_1}{365}$$

  Standard across Commonwealth markets: `GBP` (`SONIA`), `CAD` (`CORRA`), `AUD` (`AONIA`), `HKD`
  (`HONIA`), and `SGD` (`SORA`), as well as `JPY` (`TONA`) OIS.
- **`30/360` & `30E/360` (Bond basis):** Treats each calendar month as 30 days and each year as
  360 days so semi-annual corporate bond coupons pay almost identical dollar amounts every six
  months ($\alpha = 0.500000$).
- **`ACT/ACT ISDA`:** Splits any period crossing a leap-year boundary into days falling inside a
  365-day year ($\div 365$) and days falling inside a 366-day leap year ($\div 366$).

Run `inspect_schedule_report` below on a 3-year semi-annual `US.SETTLEMENT` schedule (`2026-11-24`
to `2029-11-24`) to inspect every adjusted period and compare the cumulative cash difference between
`ACT/360` and `ACT/365F`:

[schedule-inspect.py](../../examples/time-calendars-and-schedules/schedule-inspect.py)

Look at the summary metrics and period table above:

- **Weekend roll adjustment:** `2029-11-24` is a Saturday, so `ModifiedFollowing` on
  `US.SETTLEMENT` rolls Period 6's end and payment date forward to Monday `2029-11-26` (extending
  Period 6's `ACT/360` fraction above $0.51$).
- **The `365 / 360` cash wedge:** Over three years on a \$10,000,000 notional at $4.00\%$,
  `ACT/360` pays thousands of dollars more undiscounted coupon cash than `ACT/365F` purely from the
  denominator difference.

## Backward generation, stubs and deal convention overrides

Standard OTC swaps generate dates **backward from maturity** (`GenerationDirection::Backward`) so
that if a client trades an odd maturity — say, 2 years and 4 months — the irregular **stub period**
sits cleanly at the front of the trade (`Short` front stub), while every subsequent coupon aligns
with regular market roll dates.

When structuring bespoke corporate hedges, TenorQuant lets you override any convention (payment
frequency, day count, business-day convention, or custom schedule dates) directly on a `Trade` via
`convention_overrides`. Compare a standard annual `USD.SOFR.OIS` swap (`ACT/360`) against a custom
semi-annual `30E/360` corporate hedge on the exact same calibrated curve:

[day-count-override.py](../../examples/time-calendars-and-schedules/day-count-override.py)

Notice how changing the fixed-leg day count from `ACT/360` to `30E/360` raises the fair par fixed
rate by roughly the theoretical $\frac{365.25}{360}$ ratio (`~5–6 bps` on a $\sim 4\%$ swap rate):
because `30E/360` accrues a smaller year fraction over 3 calendar years ($\approx 3.000$ vs
$\approx 3.044$), the fixed coupon rate must be higher to match the same present value of floating
`SOFR` payments!

## Try it live — Day-1 desk drills

1. **Test a month-end reversal:** In `schedule-inspect.py`, change `effective_date` to
   `"2026-05-29"`, `termination_date` to `"2028-05-31"`, and set `"end_of_month": True`. Observe
   how month-end dates falling on weekends stay inside their respective calendar months under
   `ModifiedFollowing`.
2. **Compare `GBP.SONIA.OIS` vs `USD.SOFR.OIS`:** Switch the calendar in `schedule-inspect.py` from
   `"US.SETTLEMENT"` to `"GB.LONDON"` or `"EUR.TARGET"` and see how regional public holidays shift
   individual period boundaries.

See [Time and schedules](../../methods/time-and-schedules.md) for the formal statutory calendar
coverage rules and edge-case validation matrix. Next, **Discounting and your first curve** shows
how market quotes turn these schedules into a continuous discount-factor curve.
