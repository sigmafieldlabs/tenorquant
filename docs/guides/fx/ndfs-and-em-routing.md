---
description: Price cash-settled Emerging-Market Non-Deliverable Forwards, calibrate offshore NDF-implied curves under provisional convention governance, and track fixing-date settlement mechanics.
numbers: [1, 2]
---

# NDFs and EM routing

In G10 deliverable FX markets (`EUR/USD`, `USD/JPY`, `GBP/USD`), an FX forward settles physically by
wiring euros against US dollars through `CLS` or local correspondent banks. Across many major
emerging-market currencies — including Brazilian real (`BRL`), onshore Chinese yuan (`CNY`), Korean
won (`KRW`), Indian rupee (`INR`), and Taiwan dollar (`TWD`) — domestic capital controls restrict
offshore counterparties from holding or delivering onshore local currency.

To allow global corporates and macro investors to hedge currency risk offshore, interbank EM desks
trade **Non-Deliverable Forwards (`NDF`s)** (`"type": "fx_ndf"`):

1. **Zero principal exchange:** No local currency ever changes hands.
2. **Official EMTA fixing (`T - 1` or `T - 2`):** One or two business days prior to the maturity
   value date $T_s$, the contract observes an official central-bank or benchmark spot fixing
   $S_{\text{fix}}(T_f)$ (for example, the Banco Central do Brasil `PTAX` fixing for `USD/BRL`).
3. **Net settlement cashflow:** On value date $T_s$, the difference between the contracted NDF rate
   $K$ and the realized fixing $S_{\text{fix}}$ is settled as a single net cash wire (natively
   expressed in quote units $N_{\text{base}}(S_{\text{fix}} - K)$ and converted at $S_{\text{fix}}$
   into deliverable `USD`!).

## Offshore NDF-implied curves vs onshore local rates

Because capital controls prevent frictionless cross-border cash arbitrage, Covered Interest Parity
between **onshore** local interest rates (such as Brazil's domestic `CDI` rate) and `USD` `SOFR`
frequently diverges from traded **offshore NDF forwards**!

EM desks therefore invert offshore `NDF` forward points directly into an **offshore NDF-implied
yield curve** $P_{\text{EM}}^{\text{NDF}}(0, T)$ (`DirectRateCurve`, e.g. `BRL.NDF.IMPL`):

$$F_{\text{NDF}}(0, T) = S_0 \cdot \frac{P_{\text{USD}}(0, T)}{P_{\text{EM}}^{\text{NDF}}(0, T)} \quad \Longrightarrow \quad P_{\text{EM}}^{\text{NDF}}(0, T) = P_{\text{USD}}(0, T) \cdot \frac{S_0}{F_{\text{NDF}}(0, T)}$$

> [!IMPORTANT]
> **Provisional EM convention governance (`allow_provisional`):** In TenorQuant's bundled reference
> data, G10 CLS-cleared conventions are marked `Verified`, whereas regional EM NDF conventions
> (`USDBRL`, `USDSGD`, Asia ex-Japan & LatAm matrices) whose local EMTA fixing cutoffs require desk
> sign-off are marked `Provisional`. Attempting to calibrate a provisional pair without explicit
> opt-in raises a structured `ValidationError` — pass `allow_provisional=True` (`allowProvisional:
> true` in JavaScript, `.allow_provisional(true)` in Rust) to admit them consciously!

## Pricing a 6-month `USD/BRL` NDF and reading its offshore curve delta

Calibrate `USD.SOFR.OIS` alongside an offshore `BRL.NDF.IMPL` zero-rate curve (`11.20%`–`11.70%`)
and `USDBRL` spot (`5.8000`), then price and risk-manage a \$10,000,000 6-month `USD/BRL` NDF
struck at `5.9500`:

[ndf-pricing-and-fixing.py](../../examples/ndfs-and-em-routing/ndf-pricing-and-fixing.py)

Examine the valuation and risk ladder above:

- Because Brazilian offshore implied rates (`11.45%` at 6M) exceed `USD` `SOFR` (`4.30%`) by over
  $700\text{ bps}$, the fair 6-month `USD/BRL` NDF rate sits well above `5.8000` spot at **`6.0139`**.
- Buying \$10,000,000 base USD forward at `5.9500` is therefore in the money by `639 pips` per USD,
  yielding a discounted present value of **`+602,799.82 BRL`** ($\approx +\$103{,}931$ at `5.8000`
  spot).
- Look at the two opposing rate-delta legs in `Trade Risk`: rising offshore `BRL` implied yields
  (`ZERO:BRL.NDF.IMPL:6M` `+2,724 BRL/bp`) push the fair `USD/BRL` forward higher (benefiting the
  long-USD NDF holder), whereas rising `USD.SOFR.OIS:6M` rates (`−2,793 BRL/bp`) pull the `USD/BRL`
  forward lower!

## Short-dated NDF fixing mechanics (`PTAX.USDBRL`)

As an NDF approaches its value date (`2026-11-24`), short-end spot sensitivity dominates rate-curve
duration until the EMTA fixing (`FIXING:PTAX.USDBRL:...`) locks in the final payoff:

[ndf-vs-deliverable-risk.py](../../examples/ndfs-and-em-routing/ndf-vs-deliverable-risk.py)

Notice how on the short 4-day stub into `2026-11-24`, time-discounting shrinks toward $1.0$, so a
`+1 bp` (`0.0001`) move in `FX.SPOT:USDBRL` on \$10,000,000 base notional produces `+999.51` units
of delta (`~1,000` per pip on 10M base!). Once the valuation `as_of` date rolls past the `T-2`
fixing date with `FIXING:PTAX.USDBRL:<fix_date>` recorded in `Quotes`, spot delta drops identically
to zero and only short-stub discounting to cash value date remains.

## Try it live — Day-1 desk drills

1. **Test an offshore NDF liquidity squeeze:** In `ndf-pricing-and-fixing.py`, widen
   `ZERO:BRL.NDF.IMPL:6M` from `0.1145` to `0.1345` (`+200 bps` EM currency stress while spot stays
   at `5.8000`) and watch `Par NDF` jump above `6.07`!
2. **Aggregate into a USD-reported `Book`:** Wrap `ndf_6m` in `Book.from_trades([ndf_6m])` and call
   `book.valuation(market, reporting_currency="USD")` to convert the native `BRL` valuation into
   `USD` reporting currency automatically.

See [FX and cross-currency](../../methods/fx-and-cross-currency.md) for EMTA fixing-lag calendars
and multi-currency reporting conversion rules. Next, **Cross-currency basis swaps** moves from short-
dated FX forwards and NDFs to multi-year cross-currency funding and principal-resetting MTM basis
swaps.
