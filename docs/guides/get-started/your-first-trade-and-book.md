---
description: Price a new and off-market swap, check trader DV01 intuition, and aggregate a multi-currency derivatives book into a unified desk tearsheet.
numbers: [1, 4.5, 10000, 0.0001, 0.0030]
---

# Your first trade and book

Once a desk has calibrated its discount and forward curves, two daily workflows dominate trading
activity:

1. **Pre-trade structuring & quoting (`Trade`):** A client calls asking for a 5-year fixed-for-
   floating interest-rate swap, an FX forward hedge, or a credit default swap. You solve for the
   **par rate** (the mid-market level where initial $\text{PV} = 0$) and check the trade's
   **`DV01`** (dollar sensitivity to a $+1\text{ bp} = 0.0001$ rate move) to size your hedge and
   quote a bid/offer spread.
2. **Book valuation & multi-currency aggregation (`Book`):** Once executed, the trade enters a
   book holding positions across multiple currencies and desks. At any moment, the desk needs net
   present value, desk subtotals, and aggregated quote sensitivities in a single **reporting
   currency** (such as `USD`).

## Pricing a swap, solving par, and checking `DV01` by hand

Consider a 5-year **payer** Overnight Indexed Swap (`pay_fixed=True`) on \$25,000,000 notional
against `USD.SOFR.OIS`:

- **Pay-fixed (`pay_fixed=True`):** You pay the fixed coupon $K$ and receive compounded overnight
  `SOFR`. If market rates rise above $K$, the floating leg you receive becomes more valuable, so a
  payer swap **gains value when interest rates rise** ($\text{DV01} > 0$).
- **Receive-fixed (`pay_fixed=False`):** You receive the fixed coupon $K$ and pay floating `SOFR`.
  Like holding a fixed-rate bond, a receiver swap **gains value when interest rates fall**
  ($\text{DV01} < 0$).

Mathematically, if $S_{\text{par}}$ is the fair 5-year par swap rate and
$A(0) = \sum_{j=1}^{5} \alpha_j P(0, T_j)$ is the swap's **PV01 / annuity factor** (roughly $4.5$
for a 5-year swap at $\sim 4\%$ rates), then the present value of a payer swap struck at $K$ is:

$$\text{PV}_{\text{payer}}(K) = N \cdot \bigl(S_{\text{par}} - K\bigr) \cdot A(0)$$

Notice how clean that formula is! Before even running a computer, a trader can check any 5-year
swap PV on the back of a napkin: if $N = \$25{,}000{,}000$, $A(0) \approx 4.5$, and your fixed rate
$K$ is $30\text{ bps}$ ($0.0030$) below par, then your swap must be in-the-money by roughly
$\$25\text{M} \times 0.0030 \times 4.5 \approx +\$337{,}500$, with a parallel `DV01` of roughly
$\$25\text{M} \times 0.0001 \times 4.5 \approx +\$11{,}250\text{ / bp}$!

Verify both the exact par strike ($\text{PV} = 0$) and an off-market $3.65\%$ payer swap below:

[first-swap.py](../../examples/your-first-trade-and-book/first-swap.py)

> [!NOTE]
> **Sign convention rule across TenorQuant:** Every sensitivity in `risk.delta` is reported as
> **$\Delta\text{PV}$ per $+1\text{ bp}$ ($+0.0001$) increase in the market quote** (or $+0.0001$
> spot/vol unit). Because our payer swap profits when the 5-year `SOFR` quote rises by $+1\text{ bp}$,
> its `USD.SOFR.OIS:5Y` bucketed delta is positive. Flipping `pay_fixed` to `False` negates both
> `pv` and every delta entry identically.

## Building a multi-currency `Book` from trades

Real trading books rarely live in a single currency. A cross-border corporate desk might hold:

- A `USD` payer OIS (`USD-OIS-5Y`),
- A `EUR` receiver OIS (`EUR-OIS-5Y`, whose native PV is in `EUR`),
- An `EUR/USD` FX forward hedge (`EURUSD-FWD-1Y`), and
- An `ACME` 5-year single-name CDS protection hedge (`ACME-CDS-5Y`).

Assemble those four trades into a `Book` and generate a unified USD desk tearsheet:

[first-book.py](../../examples/your-first-trade-and-book/first-book.py)

Inspect how `Book` handles multi-currency risk automatically:

1. **Native vs reporting PV:** `EUR-OIS-5Y` is valued natively on the `EUR.ESTR.OIS` curve in `EUR`,
   then converted into `USD` using the calibrated `EUR/USD` spot rate (`1.0850`) inside the
   computational graph.
2. **Automatic FX translation delta:** Because `EUR-OIS-5Y` has a non-zero `EUR` mark-to-market PV,
   a move in `FX.SPOT:EURUSD` changes its `USD`-equivalent value — and TenorQuant's scalar-generic
   pricing graph captures that exact FX translation sensitivity alongside `EURUSD-FWD-1Y`'s direct
   FX delta without manual post-processing!
3. **Desk & strategy attribution:** Tagging trades with `desk="Rates"`, `desk="FX"`, or
   `desk="Credit"` automatically populates the **Exposure & Valuation by Desk** table and segmented
   SVG bar chart in the HTML tearsheet.

## Try it live — Day-1 desk drills

1. **Flip payer to receiver:** In `first-swap.py`, set `pay_fixed=False` (`payFixed: false` in
   JavaScript) on `off_mkt` and confirm that `pv` flips sign with zero residual while
   `par_rate_or_spread` stays unchanged.
2. **Scale position size with `quantity`:** Pass `quantity=2.0` or `quantity=-0.5` on any trade in
   `first-book.py` to see partial unwinds and position scaling propagate linearly across PV,
   `DV01`, and `CS01`.

With the five core objects under your belt, Module 2 (**Market and curves**) dives deep into
production market data: shorthand quote syntax, historical index fixings, CCP reference conventions,
direct zero/hazard curve injection, and post-2008 multi-curve / CSA / treasury-funding policies.
