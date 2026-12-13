---
description: Master the five core objects — Quotes, Market, Trade, Book and Report — and understand how immutable market containers and scalar-generic automatic differentiation eliminate pricing drift.
---

# How TenorQuant works

On a real investment-bank trading desk, derivatives analytics often fragment across disconnected
spreadsheets and scripts: one tool bootstraps curves, another prices swaps, a third finite-
differences bumps quotes one by one for risk, and Product Control rebuilds everything overnight to
explain daily P&L. Whenever two tools disagree on a calendar rule, an interpolation spline, or a
quote bump size, unexplained P&L and hedging errors appear.

TenorQuant solves this structurally by routing **every workflow** through five immutable front-door
objects backed by a single scalar-generic computational graph:

| Front-door object | Desk role | Key property |
| --- | --- | --- |
| `Quotes` | Raw broker screen & historical index fixings | Content-hashed (`SHA-256`), validated upfront, never fetches hidden external data |
| `Market` | Calibrated multi-stage curves, FX forwards, volatility surfaces & survival curves | Immutable; lazily lifts the exact same solver chain to `Dual` (Jacobians) and `Dual2` (Hessians) |
| `Trade` | A single contractual derivative or structured note | Convention-aware, par-solvable, portable via versioned `TradeEnvelope` JSON |
| `Book` | Multi-currency, multi-desk trading portfolio | Evaluates FX conversion *inside* the AD graph so cross-currency delta and cross-gamma appear automatically |
| `Report` | 80-column plain-text desk blotter & light/dark HTML5 + inline SVG tearsheet | Identical deterministic presentation in terminals, notebooks, web pages, and CI |

## From raw quotes to a priced multi-desk book

Every workflow follows the same four-step pipeline:

$$\text{Quotes} \;\xrightarrow{\text{SolverChain}}\; \text{Market} \;\xrightarrow{\text{Priceable}\langle T\rangle}\; \text{Valuation \& AAD Risk} \;\xrightarrow{\text{Display / HTML}}\; \text{Report}$$

1. **Supply `Quotes`:** You pass market quotes (`"USD.SOFR.OIS:5Y"`, `"FX.SPOT:EURUSD"`,
   `"CDS.ACME.SNRFOR.USD.XR14:5Y"`) and historical index fixings (`"FIXING:USD.SOFR:2026-11-20"`).
   TenorQuant never reaches over the network behind your back.
2. **Calibrate `Market`:** Stages solve in strict topological dependency order — domestic risk-free
   rate curves first, then FX spot and cross-currency basis curves, credit survival curves, and
   implied-volatility surfaces (`SABR`, `SSVI`, swaption cubes, caplet surfaces).
3. **Evaluate `Trade` or `Book`:** Pure present values and par rates evaluate at native `f64`
   speed. First-order sensitivities (`delta`) propagate analytical `Dual` derivatives backward
   through every calibration stage via the implicit-function theorem:

   $$\frac{\mathrm{d}V}{\mathrm{d}q} = \frac{\partial V}{\partial \theta} \left(-\left[\frac{\partial R}{\partial \theta}\right]^{-1} \frac{\partial R}{\partial q}\right) + \frac{\partial V}{\partial q}$$

   where $R(\theta, q) = 0$ is the calibration residual vector linking market quotes $q$ to curve
   and surface parameters $\theta$. No bump-size tuning or $N+1$ re-bootstrapping loop is required.

[front-doors.py](../../examples/how-tenorquant-works/front-doors.py)

Look closely at the three outputs printed above:

- **Par rate solving:** When `Trade.ois` omits `fixed_rate`, TenorQuant solves for the fair fixed
  coupon that makes initial present value zero (`par_rate_or_spread`), and pricing a payer swap
  struck below par when rates are higher yields a positive mark-to-market PV.
- **Multi-desk aggregation:** `datasets.desk_book()` holds 20 positions across four desks (`Rates`,
  `FX & Basis`, `Equity Vol`, and `Credit`) and four currencies (`USD`, `EUR`, `GBP`, `JPY`),
  converting every native PV into the requested reporting currency (`USD`).
- **Quote-coordinate `DV01`, vega, `CS01`, and `JTD`:** `book.risk(...)` differentiates the entire
  20-trade book with respect to all calibrated market quotes in one pass, returning exact dollar
  sensitivities per `+1 bp` quote move alongside credit `CS01` and Jump-to-Default (`JTD`).

## Typed programmatic results and visual tearsheets

Every valuation, risk, scenario, and P&L-explain call returns **both** typed numerical fields for
downstream code (`pv`, `par_rate_or_spread`, `quote_keys`, `delta`, `gamma`) **and** a
presentation-ready `Report`.

- Printing the outcome (`print(result)` in Python, `` console.log(`${result}`) `` in JavaScript,
  `println!("{result}")` in Rust) formats a deterministic 80-column plain-text desk blotter.
- Calling `.show()` dispatches a self-contained HTML5 + inline SVG tearsheet with automatic light
  and dark theme support — rendered directly beneath the code runner on this page.

[results-and-reports.py](../../examples/how-tenorquant-works/results-and-reports.py)

> [!NOTE]
> Naming conventions follow each language's native idiom while sharing identical JSON schemas:
> Python uses `snake_case` (`par_rate_or_spread`, `reporting_currency="USD"`), JavaScript uses
> `camelCase` (`parRateOrSpread`, `{ reportingCurrency: "USD" }`), and Rust uses typed builders and
> structs (`Currency::new("USD")?`).

## Multi-issue input validation

In production pipelines — especially when ingesting CSV spreadsheets or external trade feeds —
stopping at the first bad cell wastes hours of back-and-forth debugging. TenorQuant validates
entire quote tables, market specifications, and trade blotters at once, returning a structured
`ValidationError` (`Error::Validation(ValidationReport)` in Rust) whose `issues` list carries the
exact row or JSON field path for every independent problem simultaneously:

[validation.py](../../examples/how-tenorquant-works/validation.py)

Notice how both invalid rows (`rows[0]` missing its instrument key and carrying a non-numeric
value, and `rows[1]` carrying an unrecognised shorthand prefix with `NaN`) are caught and reported
with zero partial state mutation.

## Try it live — Day-1 desk drills

1. **Change the reporting currency:** In `front-doors.py` above, switch the book valuation and risk
   currency from `"USD"` to `"EUR"`. Notice how `total_pv` converts cleanly at the calibrated
   `EUR/USD` spot rate and how `FX.SPOT:EURUSD` delta flips to reflect the `USD` positions now
   being translated into `EUR`!
2. **Turn on second-order cross-gamma:** Pass `gamma=True` (`{ gamma: true }` in JavaScript,
   `RiskOptions::new().with_gamma(true)` in Rust) to `ois.risk(...)` in `results-and-reports.py`
   and inspect the diagonal convexity of the 5-year swap.

Next, **Time, calendars and schedules** opens the hood on the foundational date arithmetic that
governs every coupon, accrual fraction, and settlement date on a derivatives desk.
