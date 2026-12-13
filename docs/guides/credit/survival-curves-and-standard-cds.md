---
description: Bootstrap ISDA hazard-rate survival curves from standard quarterly IMM CDS quotes, convert between par spreads and Big-Bang upfront settlements, and interpret CS01 and Jump-to-Default.
numbers: [1, 100, 500, 2009, 2014]
---

# Survival curves and standard CDS

A **Credit Default Swap (`CDS`)** is a bilateral default-insurance contract on a corporate,
financial, or sovereign **reference entity** (such as `ACME.SNRFOR.USD.XR14`). Understanding how
single-name CDS contracts quote, bootstrap into survival probabilities, and behave under both small
spread moves (`CS01`) and sudden default (`Jump-to-Default`, `JTD`) is the foundation of every
credit, XVA, and structured-notes desk.

## Post-2009 ISDA "Big Bang" standard CDS mechanics

Since the 2009 ISDA Big Bang (and 2014 Credit Derivatives Definitions), liquid single-name CDS
contracts follow strict standardized rules designed to make contracts fungible and central-clearing
ready:

1. **Four-part canonical credit key (`ENTITY.TIER.CCY.DOCCLAUSE`):** Credit risk is never generic to
   a company ticker alone — it depends on **seniority tier** (`SNRFOR` senior unsecured vs `SUBLT2`
   subordinated) and **restructuring clause** (`XR14` No-Restructuring in North America, `MM14`
   Modified-Modified Restructuring in Europe, `CR14` Complete Restructuring in Japan/EM).
2. **Quarterly IMM maturity dates:** Standard CDS roll onto the `20th` of March, June, September,
   and December (`2027-12-20`, `2029-12-20`, `2031-12-20`), with **full first-coupon accrual** from
   the preceding IMM coupon boundary (`ACT/360` premium day count).
3. **Standard running coupon ($C_{\text{std}}$) + Upfront cash settlement:** Rather than trading
   bespoke running coupons equal to each day's market par spread $S_{\text{par}}$, North American
   investment-grade CDS trade with a fixed **`100 bps` (`0.0100`) running coupon** (or `500 bps` for
   high yield; `25 / 100 / 500 bps` in Europe). When $S_{\text{par}} > 100\text{ bps}$, the
   protection buyer pays the difference as an **upfront cash payment** on `T + 3` cash settlement!

## Hazard rates, survival probabilities, and the Credit Triangle

Under a reduced-form Poisson intensity model with piecewise-constant hazard rate $\lambda(t) \ge 0$,
the risk-neutral **survival probability** from today ($t = 0$) to date $T$ is:

$$Q(0, T) = \exp\!\left(-\int_0^T \lambda(u)\,\text{d}u\right)$$

and the probability of default inside a small interval $[t, t + \text{d}t]$ is $-\text{d}Q(0, t) = \lambda(t) Q(0, t)\,\text{d}t$.
A **protection buyer** (`protection_buyer=True`) on notional $N$ with recovery rate $R \in [0, 1)$
values two opposing legs:

- **Protection (contingent) leg:** Receives Loss-Given-Default $(1 - R)N$ at default time $\tau \le T$:

  $$\text{PV}_{\text{prot}} = (1 - R) N \int_0^T P(0, t) \, \bigl(-\text{d}Q(0, t)\bigr)$$

- **Premium (fee + accrued-on-default) leg:** Pays running coupon $C$ on every quarterly IMM date
  $t_i$ *contingent on survival*, plus accrued coupon from $t_{i-1}$ to $\tau$ if default occurs
  mid-quarter, summarized by the **risky PV01 (`RPV01`)**:

  $$\text{PV}_{\text{prem}}(C) = N \cdot C \cdot \text{RPV01}, \qquad \text{PV}_{\text{Buyer}} = \text{PV}_{\text{prot}} - N \cdot C \cdot \text{RPV01}$$

Setting $\text{PV}_{\text{Buyer}}(S_{\text{par}}) = 0$ gives the par CDS spread
$S_{\text{par}} = \frac{\text{PV}_{\text{prot}} / N}{\text{RPV01}}$, the upfront conversion
$\text{Upfront} = N(S_{\text{par}} - C_{\text{std}})\,\text{RPV01}$, and the famous trader napkin
rule — the **Credit Triangle**:

$$\lambda \approx \frac{S_{\text{par}}}{1 - R}$$

> [!TIP]
> **Napkin check with the Credit Triangle:** If `ACME` 5-year par CDS trades at `145 bps` (`0.0145`)
> with `40%` senior recovery ($1 - R = 0.60$), the average annual hazard rate is
> $\lambda \approx \frac{0.0145}{0.60} \approx 2.42\% / \text{yr}$, implying a 5-year survival
> probability of $Q(0, 5\text{Y}) \approx e^{-5 \times 0.0242} \approx e^{-0.121} \approx 88.6\%$!

Bootstrap `ACME.SNRFOR.USD.XR14` (`75 bp` 1Y, `110 bp` 3Y, `145 bp` 5Y) and inspect survival
probabilities, upfront valuation, bucketed quote `CS01`, and `Jump-to-Default` below:

[cds-bootstrap-and-upfront.py](../../examples/survival-curves-and-standard-cds/cds-bootstrap-and-upfront.py)

Look at every figure in that blotter:

1. **Survival curve & exact par recovery:** `ACME`'s calibrated 5-year IMM survival probability
   `Q(0, 2031-12-20)` is **`88.004%`** (right beside our $88.6\%$ flat-hazard Credit-Triangle
   estimate!), and `Par` recovers `145.00 bp` identically.
2. **Upfront PV (`+198,900.79 USD`):** Because `ACME` trades at `145 bps` while the standard coupon
   is `100 bps`, buying \$10,000,000 of 5-year protection requires paying `\$198,900.79` upfront
   ($45\text{ bps} \times \$10\text{M} \times 4.42\text{ RPV01}$).
3. **`CS01` vs `Jump-to-Default` (`+$5,801,099`):** A $+1\text{ bp}$ widening in `CDS.ACME...:5Y`
   earns `+$4,387` (`+$2,551` parallel hazard `CS01`), while an **instantaneous default today** pays
   $(1 - 0.40) \times \$10\text{M} = \$6{,}000{,}000$ minus the existing `\$198,901` mark-to-market
   asset = **`+$5,801,099` net Jump-to-Default P&L**!

## Recovery-rate sensitivity (`40%` Senior vs `20%` Subordinated)

What happens if we calibrate the **exact same `285 bp` market CDS spreads** assuming `20%`
subordinated recovery ($1 - R = 0.80$) instead of `40%` senior recovery ($1 - R = 0.60$)?

[recovery-and-doc-clauses.py](../../examples/survival-curves-and-standard-cds/recovery-and-doc-clauses.py)

Notice a classic credit-quant insight:

- Changing the assumed recovery rate from `40%` to `20%` barely moves the mark-to-market upfront
  (`+775,676.06` vs `+795,441.34 USD`, only a $\sim 2.5\%$ shift!) because lower recovery implies a
  proportionally *higher* survival probability (`82.91%` vs `77.80%`, via $\lambda \approx S / (1-R)$),
  leaving $\lambda(1 - R) \approx S$ nearly invariant!
- By contrast, **Jump-to-Default leaps by nearly \$2 million (`+5,224,323.94` -> `+7,204,558.66 USD`)**
  because conditional on an actual default today, `20%` recovery pays `\$8,000,000` instead of
  `\$6,000,000`!

## Try it live — Day-1 desk drills

1. **Test a High-Yield `500 bp` standard coupon:** In `cds-bootstrap-and-upfront.py`, change
   `coupon=0.0500` on `ACME-CDS-5Y` (while keeping `145 bp` market spreads) and confirm that
   `Upfront PV` turns **negative** (the protection *seller* pays upfront cash to the protection
   *buyer* when $S_{\text{par}} < 500\text{ bps}$!).
2. **Check OIS rate-sensitivity (`IR01`) of an upfront CDS:** Observe the negative `USD.SOFR.OIS`
   deltas (`−$21.59/bp` at 5Y) on `ACME-CDS-5Y` — higher discount rates shrink the present value of
   your positive `\$198,901` mark-to-market protection asset!

See [Credit](../../methods/credit.md) for ISDA IMM date-rolling, accrual-on-default midpoint/exact
integrals, and hazard-curve bootstrapping equations. Next, **Risky bonds, basis and credit events**
connects synthetic CDS curves to cash corporate bonds and ISDA credit-event auctions.
