---
description: Strip forward caplet volatilities from term caps, verify Cap–Floor–OIS parity, and understand Lyashenko–Mercurio backward-looking in-arrears RFR variance accrual.
numbers: [1, 3, 2019]
---

# Caps, floors and in-arrears RFR options

While a European swaption gives the holder *one* option to enter a multi-year swap at a single
expiry date $T_e$, an **interest-rate Cap** (or **Floor**) protects a floating-rate borrower (or
lender) on **every individual coupon reset** across the life of a loan:

- **Interest-rate Cap (`Cap`):** A portfolio of independent European call options (**caplets**) on
  each coupon period $[T_{i-1}, T_i]$, paying $N \cdot \alpha_i \cdot \max(R_i - K_c, 0)$ at $T_i$.
  Commercial real-estate and leveraged-loan borrowers buy `SOFR` or `EURIBOR` caps so their floating
  debt service can never exceed $K_c$.
- **Interest-rate Floor (`Floor`):** A portfolio of independent European put options (**floorlets**),
  paying $N \cdot \alpha_i \cdot \max(K_f - R_i, 0)$ at $T_i$ — embedded in floating-rate mortgages,
  CLO liabilities, and structured notes.
- **Interest-rate Collar (`Collar`):** Buying a cap at $K_c$ and simultaneously selling an
  out-of-the-money floor at $K_f < K_c$ to subsidize (or completely zero out) the upfront cap
  premium.

## Forward-looking IBOR vs backward-looking in-arrears RFR caplets

Post-LIBOR cessation introduced one of the most important option-pricing changes in modern rates
markets, formalized by **Lyashenko & Mercurio (2019)**:

1. **Forward-looking IBOR caplets (`EURIBOR`):** The coupon rate $L(T_{i-1}, T_i)$ for period
   $[T_{i-1}, T_i]$ fixes entirely at the **start** of the accrual period $T_{i-1}$. Once calendar
   time reaches $T_{i-1}$, the coupon is 100% known and stops fluctuating. Under normal volatility
   $\sigma_N$, total variance accumulated up to fixing is simply:

   $$\text{Var}_{\text{IBOR}} = \sigma_N^2 \, T_{i-1}$$

2. **Backward-looking daily compounded in-arrears RFR caplets (`SOFR`, `ESTR`, `SONIA`):** The
   realized compounded rate $R(T_{i-1}, T_i) = \frac{1}{\alpha_i}\bigl(\prod_{d \in [T_{i-1}, T_i)} (1 + r_d \delta_d) - 1\bigr)$
   is **not known at $T_{i-1}$**! Overnight fixings continue arriving day by day *throughout* the
   accrual window $[T_{i-1}, T_i]$, with the remaining unfixed fraction decaying linearly from $1$
   at $t = T_{i-1}$ down to $0$ at $t = T_i$. Integrating that linear decay weight
   $w(t) = \frac{T_i - t}{T_i - T_{i-1}}$ over $[T_{i-1}, T_i]$ adds an extra **one-third of the
   accrual period** to the effective option variance:

   $$\text{Var}_{\text{RFR}} = \sigma_N^2 \!\left(T_{i-1} + \int_{T_{i-1}}^{T_i} \left(\frac{T_i - t}{T_i - T_{i-1}}\right)^{\!2} \text{d}t\right) = \sigma_N^2 \!\left(T_{i-1} + \frac{T_i - T_{i-1}}{3}\right)$$

> [!IMPORTANT]
> **Why `1Y` RFR caps have non-zero option value from Day 1:** Under legacy 12-month LIBOR (or a
> 3M LIBOR cap whose first period is already fixed at spot!), the first period had $T_0 = 0$ option
> expiry and zero time value. Under daily compounded `SOFR` OIS, even the very first annual period
> $[0, 1\text{Y}]$ accrues $\frac{1}{3}$ of a year of volatility ($\sqrt{1/3} \approx 0.577\text{ yr}$
> effective $\sqrt{T_{\text{eff}}}$), so every single coupon period in an in-arrears RFR cap carries
> genuine optionality — and $\text{Cap}(K) - \text{Floor}(K)$ matches the full spot-starting OIS
> swap $\text{OIS}_{\text{payer}}(K)$ identically!

## Verifying Cap–Floor–OIS parity and Collar decomposition

Because $\max(R_i - K, 0) - \max(K - R_i, 0) \equiv R_i - K$ period by period, a long cap minus a
long floor struck at the same rate $K$ on the same schedule must equal a **payer OIS swap** struck
at $K$, independent of volatility:

$$\text{PV}_{\text{Cap}}(K) - \text{PV}_{\text{Floor}}(K) = \text{PV}_{\text{Payer OIS}}(K)$$

And a long $K_c / K_f$ collar decomposes additively into $\text{PV}_{\text{Cap}}(K_c) - \text{PV}_{\text{Floor}}(K_f)$.
Verify both identities to the penny on a calibrated 5-year `USD.SOFR.OIS` curve + `CapletSurface`:

[cap-floor-collar-parity.py](../../examples/caps-floors-and-in-arrears-rfr/cap-floor-collar-parity.py)

Inspect the exact arbitrage identities printed above:

- On \$10,000,000 notional struck at `4.00%` (slightly above the `3.92%` 5Y par OIS rate), the
  `4.00%` cap is worth `+215,440.16 USD` and the `4.00%` floor is worth `+251,510.51 USD`.
- Their difference (`Cap - Floor = -36,070.36 USD`) matches the standalone `5Y 4.00% Payer OIS PV`
  (`-36,070.36 USD`) to the cent!
- Selling the OTM `3.50%` floor reduces the borrower's net hedge outlay from `+215,440.16 USD` down
  to `+55,849.33 USD` (`decomp diff 0.00 USD`).

## Caplet stripping ("bootstrapping volatility") and chained AAD risk

Brokers do not quote individual forward caplets (`2Y->3Y` or `4Y->5Y`) on screen; instead, they quote
**flat term cap volatilities** (`1Y` cap at `72 bp`, `2Y` cap at `82 bp`, `3Y` cap at `88 bp`, `5Y`
cap at `92 bp`). Just as par swap rates must be bootstrapped into zero-coupon discount factors, term
cap prices must be **stripped** sequentially into forward caplet normal volatilities
$\sigma_{\text{caplet}}(T_i, K)$!

Notice a classic desk relationship: when the term cap volatility curve slopes **upward** (`72 bp` ->
`82 bp` -> `88 bp` -> `92 bp`), each marginal forward caplet must carry a normal volatility *higher*
than the average term cap quote to pull the cumulative average up! Inspect the stripped forward
caplet volatilities and chained AAD delta/vega of a \$25,000,000 5-year `SOFR` cap below:

[caplet-surface-and-risk.py](../../examples/caps-floors-and-in-arrears-rfr/caplet-surface-and-risk.py)

Check both outputs:

1. **Upward-sloping caplet bootstrap:** Even though the quoted 5Y term cap normal vol is `92.00 bp/yr`
   (`0.0092`), the stripped forward caplet curve rises above the par quote to `95.35 bp/yr` at `3.0Y`
   and `95.75 bp/yr` at `5.0Y` — both accounting for the upward volatility term structure *and* the
   Lyashenko–Mercurio in-arrears effective variance scaling.
2. **Joint rate delta + term-cap vega:** Because `SOFR-CAP-5Y` is a 5-year cap at the `4.00%` pillar
   strike, its analytical vega concentrates cleanly on the `CAP:USD.SOFR.OIS:5Y:0.0400` benchmark
   quote (`+$6,273` per $+1\text{ bp}$ normal vol shift), while its positive rate delta (`+$5,073/bp`
   on `USD.SOFR.OIS:5Y` and `+$443/bp` on `USD.SOFR.OIS:1Y`, roughly half the DV01 of an ATM 5Y
   swap!) reflects its $\approx 50\%$ ATM call-option delta across the five annual caplets.

## Try it live — Day-1 desk drills

1. **Solve a zero-cost collar:** In `cap-floor-collar-parity.py`, adjust `floor_strike` on `COLLAR-5Y`
   upward from `0.0350` toward `0.0385` until `4.00%/X% Collar PV` crosses `0.00 USD`!
2. **Invert the cap vol term structure:** In `caplet-surface-and-risk.py`, set `1Y` cap vol to
   `0.0098` and `5Y` cap vol to `0.0078` (typical during central-bank policy uncertainty spikes),
   and verify that stripped long-end forward caplet vols drop *below* the 5Y flat cap quote.

See [Rates options](../../methods/rates-options.md) and [Volatility](../../methods/volatility.md) for
the full in-arrears RFR caplet variance derivation and strike/expiry caplet-stripping solver rules.
Next, **CMS swaps and static replication** shows what happens when floating coupons reference a
10-year swap rate instead of a single-period RFR.
