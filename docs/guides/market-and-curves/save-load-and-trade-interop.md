---
description: Persist single deals and multi-desk books via versioned TradeEnvelope and BookEnvelope JSON, load CSV blotters, and normalize ISDA CDM JSON and FpML 5.x XML trades.
numbers: [1, 3, 5, 10, 573.38]
---

# Save, load and normalize trade formats

In a real derivatives operation, pricing code rarely constructs trades by hand on the same machine
that runs risk. Pre-trade structuring tools run in a salesperson's browser, risk batches execute on
distributed Linux workers, blotter spreadsheets arrive as comma-separated files (`CSV`), and cleared
or interdealer confirmations arrive from middleware hubs formatted as **ISDA / FINOS Common Domain
Model (`CDM`)** JSON or **Financial products Markup Language (`FpML` 5.x)** XML.

TenorQuant provides pure-library, zero-I/O serialization and format normalization across all three
languages — meaning the exact same trade payload round-trips between Python notebooks, browser
WebAssembly workers, and native Rust risk services without database state or external `C` XML
dependencies.

## Versioned `TradeEnvelope`, `BookEnvelope` and blotter CSVs

Every `Trade` in TenorQuant serializes into a deterministic, schema-versioned **`TradeEnvelope`**
(`"schema_version": 1`) carrying five orthogonal layers:

1. **Identity and position sizing:** `trade_id`, signed `quantity` (supporting partial unwinds and
   short positions), and optional `conversion_pair`.
2. **Attribution `metadata`:** `desk`, `strategy`, `counterparty`, and `csa` tags used by `Book`
   reports and regulatory margin groupings.
3. **Deal-level `valuation_policy`:** `curve_framework` (`mono_curve`, `bi_curve`,
   `multi_curve_csa`), `collateral_currency`, and Treasury `funding_mode` / `funding_spread`.
4. **Unmasked `convention_overrides`:** Custom coupon frequencies, day counts, RFR
   `lookback`/`lockout` settings, amortizing `notional_profile` schedules, seasoned fixings, or
   equity discrete dividends.
5. **Economic `payload`:** A `"type"`-tagged `TradePayloadSpec` (`"ois"`, `"ibor_swap"`,
   `"fx_forward"`, `"cross_currency_swap"`, `"standard_cds"`, `"swaption"`, `"fx_option"`,
   `"structured"`, and over two dozen specialized OTC and listed contracts).

An ordered collection of `TradeEnvelope` records forms a **`BookEnvelope`** (`Book.to_json()` /
`Book.from_json()`). For rapid desk prototyping and spreadsheet ingestion, `Book.from_csv()` also
parses compact `10`-column blotter tables directly:

```text
id,type,instrument,term,notional,strike_or_rate,side,desk,strategy,trade_date
```

Compare the four trade representations supported out of the box across Python, JavaScript, and Rust:

| Format | Entrypoint | Scope & fidelity | Typical desk workflow |
| :--- | :--- | :--- | :--- |
| `TradeEnvelope` JSON | `Trade.to_json` / `Trade.from_json` | Lossless (`schema_version: 1`, all policies, overrides & products) | Passing structured deals between browser UI, Python, and Rust workers |
| `BookEnvelope` JSON | `Book.to_json` / `Book.from_json` | Lossless multi-trade portfolio + desk/strategy/CSA metadata | Official EOD book archival, VaR/XVA batch runs, and P&L explain |
| Blotter `CSV` | `Book.from_csv` / `Book.fromCsv` | Compact `10`-column flow blotter (`ois`, `swaption`, `fx_forward`, `xcs`, `cds`, options) | Rapid spreadsheet upload and desk training blotters |
| ISDA `CDM` & `FpML` 5.x | `validate_trade_import("cdm" \| "fpml", ...)` | Bounded `1 MiB` pure-Rust normalization into `TradeEnvelope` | Ingesting CCP clearing feeds and post-trade affirmation messages |

## Serialization invariance and book aggregation mathematics

For a `Book` holding $K$ trades on a calibrated `Market` $M$, total reporting-currency present value
in currency $C_{\text{rep}}$ is a policy-aware linear functional (see
[Portfolio valuation and P&L explain](../../methods/portfolio-and-pnl.md)):

$$\text{PV}_{\text{book}}(M, C_{\text{rep}}) = \sum_{k=1}^{K} q_k \, \text{PV}_{k}\bigl(\mathcal{T}_k(M)\bigr) \, \Phi\bigl(C_k \to C_{\text{rep}}; M\bigr)$$

where:

- $q_k$ is trade $k$'s signed `quantity`,
- $\mathcal{T}_k(M)$ applies trade $k$'s `valuation_policy` and `convention_overrides` to the scalar
  or `Dual` market graph in microseconds while preserving all underlying parameter derivatives, and
- $\Phi(C_k \to C_{\text{rep}}; M)$ converts native valuation currency $C_k$ into $C_{\text{rep}}$ at
  calibrated FX spot inside the automatic-differentiation tape.

Because `TradeEnvelope` captures $q_k$, $\mathcal{T}_k$, metadata, and economic payload completely,
serialization is an exact algebraic homomorphism: `Trade.from_json(trade.to_json())` and
`Book.from_json(book.to_json())` reproduce present value, par rates, and chained `Dual` / `Dual2`
sensitivities to the last bit of IEEE-754 floating-point precision.

Verify policy-preserving `Trade` JSON round-tripping alongside a 3-desk CSV blotter exported and
reloaded through `BookEnvelope` JSON:

[envelope-and-csv-book.py](../../examples/save-load-and-trade-interop/envelope-and-csv-book.py)

Inspect the two consistency checks in the output:

- **Lossless foreign-CSA policy persistence (`+111783.12` vs `+112356.50 USD`):** Notice that
  `OIS-USD-5Y` in the CSV blotter and `CSA-EUR-5Y` share identical swap economics (`5Y`,
  $\$10{,}000{,}000$ notional, `3.80%` fixed coupon), yet `CSA-EUR-5Y` prices `573.38 USD` lower
  (`+111783.12 USD`) because its `EUR` CSA policy applies `EURUSD.XCS` discounting — and
  `Trade.from_json(csa_swap.to_json())` recovers `+111783.12 USD` identically!
- **Multi-desk attribution preserved across `Book.to_json()`:** Reloading the serialized book retains
  every `Rates`, `FX`, and `Credit` desk tag, aggregating `+112,356.50`, `+35,274.60`, and
  `−8,846.22` into `+138784.88 USD` net present value.

> [!WARNING]
> **Unique trade IDs inside a `Book`:** `Book` enforces strict `trade_id` uniqueness across every
> constituent position so P&L attribution, EOD cashflow ledgers, and position drilldowns can never
> silently overwrite or double-count a deal. Duplicate or blank IDs fail fast with a structured
> `ValidationError` pointing to `trades[i].id`.

## Normalizing ISDA `CDM` JSON and pure-Rust `FpML` 5.x XML

When ingesting trades from external affirmation platforms or clearing brokers, desks face two
industry wire standards (see
[Models, numerical engines and payoffs](../../methods/models-engines-and-payoffs.md)):

- **ISDA / FINOS Common Domain Model (`"cdm"`):** CamelCase JSON documents carrying `tradeId`,
  optional `tradeDate` and `counterparty`, and a `"payoutType"`-tagged `payout` (`interestRateSwap`,
  `crossCurrencySwap`, `fxForward`, or `creditDefaultSwap`).
- **FpML 5.x XML (`"fpml"`):** Legacy XML `<FpML><trade>...</trade></FpML>` confirmations containing
  `<swap>`, `<fxSingleLeg>`, or `<creditDefaultSwap>` product blocks. TenorQuant parses FpML using a
  bounded `1 MiB` pure-Rust tag scanner — eliminating XML External Entity (`XXE`) attack surfaces
  and running identically inside browser WebAssembly sandboxes.

In Python and JavaScript, `validate_trade_import(format_name, payload)` (`validateTradeImport` in JS,
`validate_trade_import_json` in Rust) validates `"envelope"`, `"cdm"`, or `"fpml"` inputs and
normalizes them directly into canonical `TradeEnvelope` JSON ready for `Trade.from_json`:

[cdm-and-fpml-import.py](../../examples/save-load-and-trade-interop/cdm-and-fpml-import.py)

Trace how all three external formats unify into a single risk-ready `Book`:

- **`CDM-IRS-5Y` (`+134827.79 USD`):** Imported from ISDA CDM `interestRateSwap` JSON (`3.85%` fixed
  on $\$15{,}000{,}000$ vs `4.05%` 5Y `SOFR` par: $\$15\text{M} \times 0.0020 \times 4.49 \approx +\$134.8\text{k}$).
- **`FPML-FX-2027` (`+41578.88 USD`):** Imported from FpML `<fxSingleLeg>` XML buying `EUR 8,000,000`
  for delivery `2027-12-16` at `1.0820` against a covered-interest-parity 1-year `EUR/USD` forward
  near `1.0874` (`EUR` rates sit ~`200 bps` below `USD` rates, so `EUR/USD` forward trades at a
  premium to `1.0650` spot!).
- **`FPML-CDS-5Y` (`-8846.22 USD`):** Imported from FpML `<creditDefaultSwap>` XML (`100 bps` running
  coupon vs `98 bps` 5Y market par spread, matching `CDS-ACME-5Y` in our CSV blotter to the penny!).

## Try it live — Day-1 desk drills

1. **Inspect the normalized `TradeEnvelope` JSON:** In `cdm-and-fpml-import.py`, add
   `print(tq.validate_trade_import("fpml", fpml_fx))` to inspect the exact `"schema_version": 1`
   dictionary produced from the XML `<fxSingleLeg>` confirmation.
2. **Test fuzz-safe XML validation:** Change `<baseNotional>8000000</baseNotional>` to `-8000000` or
   delete `<currencyPair>EURUSD</currencyPair>` in `fpml_fx` and observe the structured validation
   path (`fxSingleLeg` / `fxSingleLeg.currencyPair`) reported by `ValidationError`.

You now command the entire Module 2 market-data and curve pipeline — from SHA-256-verified snapshots
and CCP conventions to topological solver chains, direct zero/hazard AAD, foreign-CSA / Treasury FVA
routing, and CDM/FpML trade interop. Module 3 (**Linear rates and inflation**) puts these curves to
work pricing money-market instruments, OIS/IBOR swaps, STIR and Treasury bond futures, asset swaps,
and inflation linkers.
