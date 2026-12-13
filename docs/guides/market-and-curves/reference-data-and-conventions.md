---
description: Master OTC convention identifiers, CCP clearing settlement profiles, ISDA credit keys, provisional governance, and deal-level amortizing convention overrides.
numbers: [0, 1, 2, 4, 20, 35, 40, 100, 360, 365, 500, 5.34, 58.6, 6000000]
---

# Navigate reference data and market conventions

When two interdealer swap traders agree on `"10Y USD SOFR at 3.88%"` over a voice line or electronic
venue, neither party wastes time negotiating effective-date spot lag, holiday calendars, coupon
frequencies, business-day roll rules, or payment delays. In liquid over-the-counter (`OTC`) markets,
all of those legal and operational mechanics are bound implicitly by a **market convention code**
and a **Central Counterparty (`CCP`) clearing profile**.

Getting a single convention detail wrong — such as pricing a Sterling swap on `ACT/360` instead of
`ACT/365F`, or missing a 2-business-day RFR payment delay — introduces multi-basis-point valuation
errors and breaks CCP variation-margin reconciliation on Day 1.

## G10 rate conventions and CCP clearing profiles

TenorQuant bundles an immutable, primary-source-attributed `ReferenceData` catalogue covering G10 and
major APAC benchmarks. Compare the five foundational linear-rates conventions every trainee meets on
the desk:

| Convention ID | Floating index | Spot lag | Fixed / float freq | Fixed / float day count | Payment lag & calendar |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `USD.SOFR.OIS` | `USD.SOFR` | `T+2` | Annual / Annual | `ACT/360` / `ACT/360` | `2D` (`US.SETTLEMENT`) |
| `EUR.ESTR.OIS` | `EUR.ESTR` | `T+2` | Annual / Annual | `ACT/360` / `ACT/360` | `1D` (`EUR.TARGET`) |
| `EUR.EURIBOR.6M.IRS` | `EUR.EURIBOR.6M` | `T+2` | Annual / Semi-annual | `30E/360` / `ACT/360` | `0D` (`EUR.TARGET`) |
| `GBP.SONIA.OIS` | `GBP.SONIA` | `T+0` | Annual / Annual | `ACT/365F` / `ACT/365F` | `0D` (`GB.LONDON`) |
| `JPY.TONA.OIS` | `JPY.TONA` | `T+2` | Annual / Annual | `ACT/365F` / `ACT/365F` | `2D` (`JP.TOKYO`) |

Notice why post-LIBOR RFR swaps introduce an explicit **payment delay** $k_{\text{pay}} \in \{0, 1, 2\}$
business days after each accrual period end $T_j$: because the final overnight rate of period
$[T_{j-1}, T_j)$ is not published until the morning of $T_j$, back-office operations need one or two
business days to settle net cashflows (except in `GBP.SONIA.OIS`, where early morning Bank of England
publication permits same-day `0D` settlement).

Even within a single currency, clearing houses can differ on payment lag elections. TenorQuant models
venue-specific overrides cleanly via `clearing_profile` identifiers:

- **Single-currency OIS CCP profiles:** `LCH.USD.SOFR.OIS` (`T+2`, `2D` pay lag),
  `LCH.EUR.ESTR.OIS` and `EUREX.EUR.ESTR.OIS` (`T+2`, `1D` pay lag), `LCH.GBP.SONIA.OIS` (`T+0`,
  `0D` pay lag), `JSCC.JPY.TONA.OIS` (`T+2`, `2D` pay lag), and `LCH.CHF.SARON.OIS` (`2D` pay lag)
  versus `EUREX.CHF.SARON.OIS.0D` (`0D` zero-lag election).
- **Cross-currency RFR basis profile:** `INTERDEALER.RFR.XCS.2D` (`T+2` joint spot and `2D` joint
  settlement payment delay across both legs).

## ISDA credit keys and provisional convention governance

Credit default swaps require an even stricter legal key because recovery and restructuring triggers
depend on debt seniority and jurisdiction. TenorQuant enforces the canonical four-part ISDA credit
identifier `ENTITY.TIER.CCY.DOCCLAUSE` (see [Credit derivatives](../../methods/credit.md)):

- **`ACME.SNRFOR.USD.XR14` (Standard North American Corporate):** Senior Unsecured (`SNRFOR`),
  `USD`, ISDA 2014 **No-Restructuring (`XR14`)**, `100 bps` / `500 bps` standard running coupons,
  and `40%` conventional senior recovery.
- **`EUROTECH.SNRFOR.EUR.MM14` (Standard European Corporate):** Senior Unsecured, `EUR`, ISDA 2014
  **Modified-Modified Restructuring (`MM14`)**, and `40%` conventional recovery.
- **`NIPPONMFG.SNRFOR.JPY.CR14` (Standard Japan Corporate):** Senior Unsecured, `JPY`, ISDA 2014
  **Full Restructuring (`CR14`)**, and `35%` conventional recovery.

> [!IMPORTANT]
> **Verified vs `Provisional` convention gating (`allow_provisional`):** Every entry in TenorQuant's
> reference catalogue carries a verification status (`Verified` vs `Provisional`). Conventions whose
> local venue rulebooks require desk-specific legal sign-off (such as `SEK.SIOR.OIS`,
> `NZD.NZIONA.OIS`, or emerging-market sub-matrices) are marked `Provisional` and **rejected by
> default**. Passing `allow_provisional=True` (`allowProvisional: true` in JavaScript,
> `.allow_provisional(true)` in Rust) explicitly admits them while recording diagnostic warning
> `api.conventions.provisional-admitted` on the calibrated `Market`.

## Valuation mathematics of day count, payment lag and amortization

For a general swap whose period-$j$ notional $N_j$ may amortize over accrual intervals
$[T_{j-1}, T_j)$ with payment dates $T_j^{\text{pay}} = T_j \oplus k_{\text{pay}}$, the fixed-leg
present value and swap annuity factor $A(0)$ are (see
[Time, calendars and schedules](../../methods/time-and-schedules.md)):

$$\text{PV}_{\text{fixed}} = K \sum_{j=1}^{m} N_j \, \alpha_{\text{fix}}(T_{j-1}, T_j) \, P\bigl(0, T_j^{\text{pay}}\bigr), \qquad A(0) = \sum_{j=1}^{m} \frac{N_j}{N_1} \, \alpha_{\text{fix}}(T_{j-1}, T_j) \, P\bigl(0, T_j^{\text{pay}}\bigr)$$

Two consequences jump straight out of this equation:

1. **`ACT/360` vs `ACT/365F` zero-rate scaling:** Over a 365-day year, an `ACT/360` swap accrues
   $\alpha_{\text{fix}} = 365 / 360 \approx 1.01389$ years of interest! At an identical quoted par
   rate $K$, an `ACT/360` `USD.SOFR.OIS` curve therefore implies a lower 1-year discount factor —
   and a higher `ACT/365F` continuously compounded zero rate
   $z \approx \ln\bigl(1 + K \cdot \tfrac{365}{360}\bigr)$ — than an `ACT/365F` `GBP.SONIA.OIS`
   curve ($z \approx \ln(1 + K)$).
2. **Payment-delay discounting:** Shifting $T_j^{\text{pay}}$ by $+2$ business days multiplies every
   net cashflow by $P(0, T_j \oplus 2\text{D}) / P(0, T_j) < 1$ (in positive-rate markets), trimmed
   slightly on both fixed and floating legs.

Compare G10 conventions, `allow_provisional` governance on `SEK.SIOR.OIS`, and `LCH` (`2D`) versus
`Eurex` (`0D`) clearing profiles on a 5-year `CHF.SARON.OIS` swap:

[clearing-profiles-and-g10.py](../../examples/reference-data-and-conventions/clearing-profiles-and-g10.py)

Check the printed figures by hand:

- **Same `4.00%` par quote, `+5.34 bps` zero-rate gap:** For `GBP` (`ACT/365F`),
  $\ln(1.04) = 3.9220\%$. For `USD` (`ACT/360`), $\ln(1 + 0.04 \times 365/360) = 3.9754\%$ — an
  exact `5.34 bps` convention gap!
- **CCP payment-lag delta (`+73122.69 CHF` vs `+73128.35 CHF`):** Settling each positive net coupon
  two business days earlier on `EUREX.CHF.SARON.OIS.0D` avoids two days of `~1.35%` discounting,
  adding `+5.66 CHF` to the in-the-money payer swap PV.

## Structuring bespoke corporate hedges with `convention_overrides`

Interdealer hedges trade on pure benchmark conventions, whereas corporate and project-finance clients
routinely demand bespoke terms matching their underlying loan facilities: quarterly `30/360` coupons,
arithmetic RFR `averaging` with a 2-day observation `lookback` and 2-day `lockout` (so treasury
teams know the exact cashflow two days before payment), and a **linearly amortizing notional** that
pays down principal alongside project cashflows.

Rather than forcing you to abandon convention-based constructors, TenorQuant lets any `Trade` unmask
and override individual schedule, RFR, or notional fields via `convention_overrides`:

| Override category | `ConventionOverridesSpec` fields | Common corporate & structured desk use case |
| :--- | :--- | :--- |
| Schedule dates & lags | `spot_lag`, `payment_lag`, `fixing_lag`, `effective_date`, `maturity_date` | Forward-starting acquisition hedges and broken-date corporate swaps |
| Leg frequencies & day counts | `fixed_frequency`, `floating_frequency`, `fixed_day_count`, `floating_day_count` | Matching quarterly `thirty360_bond_basis` loan or bond coupons |
| Calendars, rolls & stubs | `accrual_calendar`, `payment_calendar`, `roll`, `stub`, `schedule_direction` | End-of-month (`end_of_month`), `imm` rolls, or long front/back stubs |
| In-arrears RFR mechanics | `rfr_method`, `lookback_days`, `lockout_days`, `observation_shift`, `rate_rounding` | Treasury cashflow-certainty `lookback`/`lockout` and arithmetic `averaging` |
| Notional profile | `notional_profile` (`bullet`, `linear_amortizing`, `custom_schedule`) | Project-finance linear amortization or rollercoaster construction schedules |
| Equity & seasoned overrides | `current_period_fixing`, `seasoned_fixings`, `equity_repo_spread`, `discrete_dividends` | Bespoke deal-ticket fixings, stock-borrow repo spreads, and cash dividends |

Run the example below to compare a standard 5-year bullet `USD.SOFR.OIS` swap against a quarterly
`30/360` linearly amortizing project-finance hedge:

[convention-overrides-amortizing.py](../../examples/reference-data-and-conventions/convention-overrides-amortizing.py)

Interpret the risk shift between the bullet swap and the amortizing corporate hedge:

- **Shrinking `DV01` (`+4426.65` $\to$ `+2595.75 USD/bp`):** Stepping notional linearly from
  $\$10{,}000{,}000$ down to $\$2{,}000{,}000$ across 20 quarterly periods reduces average
  outstanding principal to roughly $\$6{,}000{,}000$, cutting parallel `DV01` to `58.6%` of the
  bullet swap.
- **Front-loaded bucketed delta ladder (`+$182`, `+$706`, `+$1,707`):** A 5-year bullet swap keeps
  nearly all of its `DV01` on the `5Y` benchmark quote. Because our amortizing swap sheds principal
  every quarter, its floating-leg resets leak substantial sensitivity into `USD.SOFR.OIS:1Y`
  (`+$182/bp`) and `USD.SOFR.OIS:2Y` (`+$706/bp`) — telling the flow trader immediately that hedging
  this client deal with a 5-year bullet interdealer swap alone would leave a massive curve-steepener
  mismatch!

## Try it live — Day-1 desk drills

1. **Test provisional convention gating:** In `clearing-profiles-and-g10.py`, change
   `allow_provisional=True` (`allowProvisional: true` in JavaScript) to `False` and run. Confirm
   that TenorQuant blocks `SEK.SIOR.OIS` with a clear `Provisional` governance validation message.
2. **Switch linear amortization to bullet:** In `convention-overrides-amortizing.py`, change
   `"final_notional": 2_000_000.0` to `10_000_000.0` so only the `quarterly` `30/360` and RFR
   `averaging` / `lookback` / `lockout` overrides remain active, isolating the pure basis between
   compounded `ACT/360` and averaged `30/360` coupons.

Next, **Solver chains and direct curves** shows how TenorQuant stages multi-asset calibration into a
directed acyclic dependency graph — and how to bypass bootstrapping altogether by injecting raw zero
and hazard curves with full analytical automatic differentiation.
