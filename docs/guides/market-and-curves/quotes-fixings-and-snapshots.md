---
description: Assemble auditable multi-asset market snapshots from shorthand quotes, CSV feeds, and historical RFR index fixings with SHA-256 content verification.
numbers: [1, 2, 8, 64, 360]
---

# Capture quotes, fixings and market snapshots

Every official mark-to-market (`MTM`), risk report, and end-of-day (`EOD`) P&L explain on an
institutional derivatives desk starts with a frozen **market snapshot**. Before any curve solver or
option model runs, the desk must answer four audit questions unambiguously:

1. **Valuation date and close cutoff (`as_of`):** Are we marking to `2026-11-20` at London close,
   New York close (`NY_EOD`), or a joint cross-border close (`LDN_NY_EOD`)?
2. **Live forward screen quotes:** What mid, bid, or ask levels were observed across interest-rate
   swaps, FX spot/forwards, cross-currency basis, credit default swaps, and option volatility grids?
3. **Historical index fixings:** What realised overnight risk-free rates (`SOFR`, `ESTR`, `SONIA`,
   `TONA`) or CPI prints have already published on past business days for seasoned trades?
4. **Provenance and cryptographic integrity:** What data source and reference-data catalogue version
   produced the close, and what is its deterministic SHA-256 content hash so Independent Price
   Verification (`IPV`) and regulators can reproduce the run down to the last cent?

TenorQuant wraps this audit-grade `MarketSnapshot` inside the ergonomic `Quotes` container so Day-1
scripts stay concise without sacrificing a single byte of production provenance.

## Close cutoffs, provenance sources and IPV governance

Why does an institutional derivatives desk care so deeply about **when** and **where** a quote was
captured, rather than storing a plain dictionary of numbers? Consider a global cross-currency desk
marking a `EUR/USD` basis book:

- If European `EUR.ESTR.OIS` swap rates are snapped at `16:15` London close while `USD.SOFR.OIS` and
  `FX.SPOT:EURUSD` are snapped five hours later at `17:00` New York close (`NY_EOD`), any afternoon
  macroeconomic release in New York moves `USD` rates and `FX` spot against stale `EUR` rates —
  manufacturing phantom P&L and false arbitrage residuals!
- Independent Price Verification (`IPV`) teams therefore mandate synchronized close tags (`EOD`,
  `NY_EOD`, or synchronized `LDN_NY_EOD`), explicit feed provenance identifiers (`source`), and a
  pinned `reference_data_version` (such as `"2026.11.28"`) inside every serialized `MarketSnapshot`:

| Snapshot header / store | Canonical JSON field | Desk & audit role |
| :--- | :--- | :--- |
| Valuation date & cutoff | `as_of: { date, close }` | Pins `YYYY-MM-DD` and close window (`EOD`, `NY_EOD`, `LDN_NY_EOD`) |
| Reference-data version | `reference_data_version` | Locks holiday calendars and convention rules used to interpret quotes |
| Canonical quote map | `quotes` | Sorted live quotes with canonical decimal value, `input_unit`, `source`, and `status` |
| Historical fixing store | `fixings` | Realised `(index, date)` fixings with publication timestamps and revision flags |
| Content integrity digest | `hash` | Deterministic 64-hex-character SHA-256 over all headers, quotes, and fixings |

> [!TIP]
> **Deterministic snapshot diffs in EOD control:** Because `Quotes` stores instruments under
> canonical `QuoteKey` coordinates sorted deterministically, comparing yesterday's close against
> today's close (`q_prev.diff(&q_curr)` in Rust) isolates genuine quote moves and newly published
> index fixings cleanly for Day-over-Day P&L explain.

## Market conventions and the shorthand quote grammar

On interdealer broker screens, traders quote instruments in heterogeneous market units: swap rates
in percent (`3.88%`), cross-currency basis and CDS spreads in basis points (`-14.0 bp`, `95.0 bp`),
normal swaption volatilities in annualised basis points (`82.0 bp`), FX risk-reversals in vol points
(`-0.45%`), and FX or equity spot in price units (`1.0850`, `5950.0`).

Internally, TenorQuant normalises every rate, spread, and volatility into **canonical decimal units**
($1\% = 0.01$, $1\text{ bp} = 0.0001$) while preserving the raw `input_unit` metadata inside the
snapshot audit record. Across Python, JavaScript, and Rust, `Quotes` accepts a uniform colon-delimited
shorthand grammar:

| Asset class / observable | Shorthand syntax | Canonical unit example |
| :--- | :--- | :--- |
| OIS / IRS / STIR par rate | `<CONVENTION>:<TENOR>` | `"USD.SOFR.OIS:5Y": 0.0388` |
| FX spot rate | `FX.SPOT:<PAIR>` | `"FX.SPOT:EURUSD": 1.0850` |
| RFR cross-currency basis | `<PAIR>.XCS:<TENOR>` | `"GBPUSD.XCS:5Y": -0.0014` |
| Single-name standard CDS | `CDS.<ENTITY>.<TIER>.<CCY>.<DOC>:<TENOR>` | `"CDS.ACME.SNRFOR.USD.XR14:5Y": 0.0095` |
| Swaption normal / Black vol | `SWAPTION:<CONV>:<EXP>x<SWAP>` | `"SWAPTION:USD.SOFR.OIS:1Yx5Y": 0.0082` |
| FX smile pillar (`ATM`/`25RR`/`25BF`) | `FXOPT:<PAIR>:<EXP>:<PILLAR>` | `"FXOPT:EURUSD:6M:25RR": -0.0045` |
| Equity or single-stock spot | `EQ.SPOT:<INDEX>` | `"EQ.SPOT:SPX": 5950.0` |
| Historical index fixing | `FIXING:<INDEX>:<YYYY-MM-DD>` | `"FIXING:USD.SOFR:2026-11-19": 0.0432` |

> [!WARNING]
> **Day-1 unit pitfall (`from_pairs` vs `from_csv`):** `Quotes.from_pairs` (`Quotes.fromPairs` in
> JavaScript) always expects **canonical decimal or price values** (`0.0388` for `3.88%`, `-0.0014`
> for `-14 bps`). Passing `3.88` to `from_pairs` means a $388\%$ interest rate! When ingesting raw
> vendor or spreadsheet feeds quoted in `percent` or `bp`, use `Quotes.from_csv` with an explicit
> `unit` column (`decimal`, `percent`, `bp`, or `price`) so TenorQuant converts units deterministically.

## Why seasoned swaps require historical RFR fixings

Before the post-LIBOR transition, a 3-month or 6-month IBOR coupon fixed **in advance** two business
days before the accrual period started. Once set, the entire coupon cashflow was known.

Modern Overnight Indexed Swaps (`USD.SOFR.OIS`, `EUR.ESTR.OIS`, `GBP.SONIA.OIS`, `JPY.TONA.OIS`) pay
**compounded-in-arrears** overnight rates. For an accrual period $[T_{j-1}, T_j)$ spanning business
days $t_0 < t_1 < \dots < t_{m} = T_j$ with daily accrual fractions $\delta_k = \alpha(t_k, t_{k+1})$,
the floating coupon rate $R_j$ evaluated on a valuation date $t \in (T_{j-1}, T_j)$ splits into two
multiplicative factors (see [Time, calendars and schedules](../../methods/time-and-schedules.md)):

$$1 + \alpha(T_{j-1}, T_j)\,R_j(t) = \underbrace{\prod_{t_k < t} \bigl(1 + \delta_k \, r^{\text{fixed}}_{t_k}\bigr)}_{\text{locked-in historical fixings}} \times \underbrace{\prod_{t_k \ge t} \bigl(1 + \delta_k \, F(t; t_k, t_{k+1})\bigr)}_{\text{forward projection from live curve}}$$

where:

- $r^{\text{fixed}}_{t_k}$ is the official central-bank overnight rate published for past business
  day $t_k < t$, looked up from the snapshot's `FixingStore` (`FIXING:USD.SOFR:YYYY-MM-DD`), and
- $F(t; t_k, t_{k+1}) = \delta_k^{-1}\bigl(P(t, t_k)/P(t, t_{k+1}) - 1\bigr)$ is the forward
  overnight rate projected from today's calibrated curve $P(t, \cdot)$.

Without historical fixings in the snapshot, a pricing engine cannot value any swap whose current
coupon period started prior to `as_of`!

## Building `Quotes` from key-value pairs and multi-unit CSV feeds

Run the example below to build two snapshots on `2026-11-20` — one from canonical decimal pairs and
one from a multi-unit CSV feed (`percent`, `bp`, and `price`) — inspect their quote counts and
12-character SHA-256 hash prefixes, and confirm that both calibrate the exact same 5-year `USD`
discount factor:

[from-pairs-and-csv.py](../../examples/quotes-fixings-and-snapshots/from-pairs-and-csv.py)

Inspect three subtle production details in the printed output:

- **Quotes vs fixings separation (`quotes=8`):** Both inputs contain nine entries, yet `len(q_pairs)`
  reports `8` canonical live quotes because `FIXING:USD.SOFR:2026-11-19` is routed automatically into
  the snapshot's dedicated historical `FixingStore`.
- **Identical calibrated economics (`0.824234`):** Converting `3.88` (`percent`) in CSV produces the
  exact same canonical `0.0388` decimal rate as `from_pairs`, yielding identical 5-year discount
  factors (`0.824234`) to full double precision.
- **Provenance-sensitive SHA-256 hashes (`eb66da890f33` vs `174e4a060d2f`):** Why do the two hashes
  differ when the canonical values match? Because TenorQuant's 64-character SHA-256 digest hashes
  every quote's **raw provenance metadata** (`input_unit`, `source`, `close`, observation timestamp,
  and reference-data version) alongside its canonical value (see
  [Calibration and solver chains](../../methods/calibration-and-solver-chains.md)). An auditor can
  tell immediately whether a snapshot came from a raw `bp`/`percent` CSV feed or pre-scaled decimals.

> [!NOTE]
> **Immutability by construction:** `Quotes` and `MarketSnapshot` are strictly immutable once built.
> Applying a trader mark override (via `with_overrides` in Rust) never mutates a snapshot in place —
> it produces a new `Quotes` instance with an author-attributed audit record and a new SHA-256 hash.

## Round-tripping canonical `MarketSnapshot` JSON and pricing a seasoned swap

In production risk pipelines, an upstream market-data service captures the official close once,
serializes it via `to_snapshot_json()`, and distributes that immutable JSON payload to downstream
pricing workers. On load, `from_snapshot_json()` recomputes the SHA-256 digest over the canonical
entries and rejects the payload immediately if even a single digit has been tampered with.

Verify the lossless JSON round-trip and price a seasoned 1-year \$10,000,000 `USD.SOFR.OIS` payer
swap traded four days earlier on Monday `2026-11-16` (effective Wednesday `2026-11-18`, two `T+2`
business days prior to Friday `2026-11-20`):

[snapshot-roundtrip.py](../../examples/quotes-fixings-and-snapshots/snapshot-roundtrip.py)

Check the seasoned swap PV (`+942.18 USD`) on the back of an envelope:

- Our swap struck at `4.05%` (`0.0405`) has accrued two overnight business days (`2026-11-18` and
  `2026-11-19`) at realised `SOFR` fixings of `4.55%` (`0.0455`) — exactly $+50\text{ bps}$ above the
  `4.05%` fixed coupon — while the remaining forward `1Y` curve still sits near `4.05%`.
- Two days of $+50\text{ bps}$ carry on \$10,000,000 under `ACT/360` generates roughly
  $\$10{,}000{,}000 \times 0.0050 \times (2 / 360) \approx +\$278$ of locked-in fixing carry, plus
  the slight roll-down / stub alignment between `2027-11-18` and the `1Y` pillar (`2027-11-24`),
  bringing the exact present value to `+942.18 USD`.

## Try it live — Day-1 desk drills

1. **Trigger a missing-fixing error:** Comment out `"FIXING:USD.SOFR:2026-11-18": 0.0455` in
   `snapshot-roundtrip.py` and run it. Observe how TenorQuant refuses to guess a past realised
   fixing and raises a structured `ValidationError` naming the exact missing `(USD.SOFR, 2026-11-18)`
   observation date.
2. **Test tamper detection:** Replace `"0.0388"` with `"0.0389"` inside `snapshot_json` before
   calling `Quotes.from_snapshot_json(snapshot_json)` and watch the SHA-256 integrity check reject
   the corrupted close immediately.

Next, **Reference data and conventions** opens the hood on how strings like `"USD.SOFR.OIS"` and
`"ACME.SNRFOR.USD.XR14"` expand into complete legal schedules, CCP clearing lags, and deal-level
overrides.
