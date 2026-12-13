---
description: Master front-end money markets — cash deposits, discount vs money-market Treasury bill yields, general-collateral and special repos, and Forward Rate Agreements settled at accrual start.
numbers: [1, 2, 100, 182, 360, 365]
---

# Price deposits, bills, repos and FRAs

The front end of every fixed-income curve ($0$ to $24$ months) is governed by **money-market
instruments**: cash term deposits, sovereign Treasury bills, repurchase agreements (`repo`), and
Forward Rate Agreements (`FRA`s). Corporate treasurers use them to park or raise short-term cash,
central banks execute monetary policy through them, and derivatives desks rely on them to hedge
front-end rate expectations around central-bank policy meetings.

Unlike multi-year coupon bonds or swaps that compound periodically, money-market instruments accrue
**simple interest** over a single accrual fraction $\alpha = \alpha(T_{\text{start}}, T_{\text{end}})$
measured under [money-market day-count conventions](../../methods/time-and-schedules.md) (`ACT/360`
in `USD`, `EUR`, and `CHF`; `ACT/365F` in `GBP`, `JPY`, `CAD`, and `AUD`).

## Cash term deposits and spot-start mechanics

A **cash term deposit** (`Deposit`) is an unsecured placement of principal $N$ on the spot start
date $T_{\text{start}}$ (`T+2` business days for `USD` and `EUR`, `T+0` same-day for `GBP`) that
returns principal plus simple interest on maturity date $T_{\text{end}}$:

$$C_{\text{end}} = N \cdot \bigl(1 + r \cdot \alpha\bigr)$$

where:

- $N$ is the principal notional placed on $T_{\text{start}}$,
- $r$ is the annualized simple deposit rate (decimal), and
- $\alpha = \alpha(T_{\text{start}}, T_{\text{end}})$ is the accrual year fraction under the index
  day-count basis (`ACT/360` for `USD.SOFR`).

Discounting the maturity redemption back to today ($t = 0$) on discount curve $P(0, T)$ gives the
present value of a funded deposit asset:

$$\text{PV}_{\text{deposit}} = N \cdot \bigl(1 + r \cdot \alpha\bigr) \cdot P(0, T_{\text{end}})$$

At inception, a fair deposit has present value on $t = 0$ equal to the discounted principal outflow
$N \cdot P(0, T_{\text{start}})$, pinning down the **par deposit rate**:

$$r_{\text{par}} = \frac{1}{\alpha}\left(\frac{P(0, T_{\text{start}})}{P(0, T_{\text{end}})} - 1\right)$$

> [!NOTE]
> **Why a par `T+2` deposit has PV slightly below $N$ on trade date:** When `spot_lag = 2` (as in
> `USD.SOFR.OIS`), principal $N$ is placed two business days after `t = 0`. A par deposit pays
> $N(1 + r_{\text{par}}\alpha)$ at $T_{\text{end}}$, so its value discounted all the way to $t = 0$
> is $N \cdot P(0, T_{\text{start}})$, which sits four calendar days of discounting below $N$ across
> a Friday trade date.

## Sovereign bills: bank-discount yield vs money-market yield

Zero-coupon sovereign bills (`Bill`, such as 4-, 8-, 13-, 26-, and 52-week US Treasury bills) pay
$100$ per unit of par face at maturity $T_{\text{mat}}$ with no interim coupons. On dealer screens,
however, US Treasury bills are **not** quoted by price or by deposit add-on yield — they are quoted
on a **bank-discount rate** $d$ (`ACT/360`):

$$P_{\text{clean}} = 100 \cdot \bigl(1 - d \cdot \tau_{360}\bigr) \iff d = \frac{100 - P_{\text{clean}}}{100 \cdot \tau_{360}}$$

where $\tau_{360} = \frac{\text{days}}{360}$. Comparing a T-bill directly against a `SOFR` deposit
or a `ACT/ACT` Treasury note requires converting $P_{\text{clean}}$ into two add-on yields:

1. **Money-market add-on yield ($y_{\text{mm}}$, `ACT/360`):** Divides the dollar return
   $100 - P_{\text{clean}}$ by the **actual cash invested** $P_{\text{clean}}$ rather than $100$:

   $$y_{\text{mm}} = \frac{100 - P_{\text{clean}}}{P_{\text{clean}} \cdot \tau_{360}} = \frac{d}{1 - d \cdot \tau_{360}} > d$$

2. **Bond-Equivalent Yield ($\text{BEY}$, `ACT/365`):** Scales the simple return to a 365-day year
   (or 366 in a leap window, with semi-annual compounding beyond $182$ days) so portfolio managers
   can compare bills against semi-annual Treasury notes:

   $$\text{BEY} = \frac{100 - P_{\text{clean}}}{P_{\text{clean}}} \cdot \frac{365}{\text{days}} = y_{\text{mm}} \cdot \frac{365}{360} > y_{\text{mm}} > d$$

> [!WARNING]
> **Day-1 quoting trap:** Never subtract a screen T-bill discount quote $d$ directly from `SOFR` to
> compute a T-bill/OIS spread! Because $d$ divides by $100$ instead of $P_{\text{clean}}$, a 3-month
> bill at $\sim 4.30\%$ discount rate actually earns $\sim 4.35\%$ money-market yield (`ACT/360`)
> and $\sim 4.41\%$ `BEY` — a `5` to `11 bp` optical gap on the exact same cashflow.

## General-collateral (`GC`) vs special bond repos

A **repurchase agreement** (`BondRepo`) is a collateralized money-market loan. In a **reverse repo**
(`reverse_repo=True`), the desk lends cash today and receives sovereign bond collateral of market
dirty value $V_{\text{dirty}}(T_{\text{start}}) = P_{\text{dirty}}(T_{\text{start}}) \cdot \frac{N}{100}$,
protected by a fractional **haircut** $h \in [0, 1)$:

$$C_{\text{lent}} = V_{\text{dirty}}(T_{\text{start}}) \cdot (1 - h), \qquad C_{\text{repurchase}} = C_{\text{lent}} \cdot \bigl(1 + r_{\text{repo}} \cdot \tau_{\text{repo}}\bigr)$$

Two repo regimes coexist on every government-bond trading floor:

- **General Collateral (`GC`):** The cash lender accepts *any* basket-eligible Treasury bond. The
  `GC` repo rate tracks overnight `SOFR` closely because `SOFR` itself is a volume-weighted median
  of US Treasury repo transactions.
- **Specific / "Special" Repo:** Dealers who shorted a specific on-the-run benchmark bond must
  borrow *that exact CUSIP* in repo to make delivery. Scarcity drives its specific repo rate
  **below `GC`** (trading "on special"). Lending cash at a special repo rate $r_{\text{repo}} < r_{\text{GC}}$
  has negative financing standalone PV to the cash lender — the economic price paid to source scarce
  bond collateral.

Run the script below to value a `3M` cash deposit struck at `4.50%`, a 91-day US Treasury bill
(comparing its discount, money-market, and bond-equivalent yields), and a 91-day special reverse
repo at `3.95%` (`~40 bps` special to `GC`):

[money-market-deposits-and-bills.py](../../examples/deposits-bills-repos-and-fras/money-market-deposits-and-bills.py)

Check every line against trader napkin math:

- **`DEP-3M`:** Par `3M` SOFR is `4.3500%`. Striking at `4.50%` adds $+15\text{ bps}$ over
  $\alpha \approx 0.2556$, worth $\approx +\$3{,}833$ above the discounted `T+2` spot principal
  ($\$10\text{M} \times P(0, T_{\text{start}}) \approx \$9{,}995{,}190$), landing at
  `9,998,983.86 USD`.
- **`TBILL-91D`:** At `98.9124` clean price over `91` days, the three yield conventions obey the
  strict ordering `Disc 4.3024% < MM 4.3497% < BEY 4.4102%`, with `4.3497% * 365 / 360 = 4.4101%`.
- **`REPO-3M-SPEC`:** Lending `~9.87M` of haircut-adjusted cash at `3.95%` when the curve-implied
  `GC` break-even rate is `4.3497%` gives up `39.97 bps` for `91/360` of a year, costing
  `-9,854.15 USD` in present value.

## Forward Rate Agreements (`FRA`s) and start-date settlement discounting

A **Forward Rate Agreement** (`Fra`) locks in a simple interest rate $K$ over a future accrual
window $[T_1, T_2)$ of year fraction $\delta = \alpha(T_1, T_2)$. Desk shorthand `3x6` ("three by
six") means $T_1$ starts `3M` from spot (`start_tenor="3M"`) and ends `6M` from spot
(`length_tenor="3M"`), whereas `6x12` covers the 6-month window from `6M` to `12M`
(`start_tenor="6M"`, `length_tenor="6M"`).

Had the FRA settled in arrears at $T_2$, the borrower (pay-fixed $K$, receive forward rate $F$)
would receive $N \cdot (F - K) \cdot \delta$ on date $T_2$. By universal money-market convention,
however, **an FRA settles in cash at the start of the forward accrual period ($T_1$)** once the
reference rate fixes, discounting the $T_2$ interest differential back from $T_2$ to $T_1$ at the
realized/projected simple rate $1 + F \cdot \delta$:

$$\text{Settlement}(T_1) = N \cdot \frac{\bigl(F(0; T_1, T_2) - K\bigr)\,\delta}{1 + F(0; T_1, T_2)\,\delta}$$

Discounting that $T_1$ settlement payment back to $t = 0$ by $P(0, T_1)$ — and using the single-curve
identity $\frac{P(0, T_1)}{1 + F\,\delta} = P(0, T_2)$ — yields the FRA valuation formula:

$$\text{PV}_{\text{FRA}}(0) = N \cdot P(0, T_1) \cdot \frac{\bigl(F(0; T_1, T_2) - K\bigr)\,\delta}{1 + F(0; T_1, T_2)\,\delta}$$

where $F(0; T_1, T_2)$ is the fair forward rate over $[T_1, T_2)$ from the forecast curve. Notice
that `PV = 0` when $K = F(0; T_1, T_2)$, and because $F$ appears in **both** the numerator and the
settlement-discounting denominator $1 + F\,\delta$, an FRA exhibits slight positive convexity toward
falling rates!

Price an off-market `3x6` FRA struck at `3.90%`, verify a par-struck `6x12` FRA, and inspect
[chained analytical quote sensitivities](../../methods/calibration-and-solver-chains.md) on the
`3x6` position:

[fra-pricing-and-dv01.py](../../examples/deposits-bills-repos-and-fras/fra-pricing-and-dv01.py)

> [!TIP]
> **Read the `3x6` FRA quote-risk ladder carefully:** Why is the `USD.SOFR.OIS:6M` delta (`+$1,216`)
> roughly **twice as large and opposite in sign** to `USD.SOFR.OIS:3M` (`-$625`)? Because the
> 6-month rate is approximately the average of the first 3 months and the `3x6` forward:
> $R_{6\text{M}} \approx \frac{1}{2}(R_{3\text{M}} + F_{3\times 6}) \implies F_{3\times 6} \approx 2 R_{6\text{M}} - R_{3\text{M}}$.
> On `$25M` notional over `~0.25` years (`~$610/bp` forward DV01), a `+1 bp` rise in `6M` lifts
> $F_{3\times 6}$ by `~2 bps` (`+$1,216`), while a `+1 bp` rise in `3M` lowers $F_{3\times 6}$ by
> `~1 bp` (`-$625`).

## Try it live — Day-1 desk drills

1. **Eliminate repo specialness:** In `money-market-deposits-and-bills.py`, change `"repo_rate"`
   from `0.0395` to `0.043497` (the printed `GC` break-even rate) and confirm that the reverse
   repo's standalone financing PV collapses to zero.
2. **Verify FRA settlement convexity (second-order gamma):** In `fra-pricing-and-dv01.py`, pass
   `gamma=True` to `fra_3x6.risk(market, gamma=True)` (`fra3x6.risk(market, true)` in JavaScript)
   and inspect `risk.gamma` — even on a single linear curve, start-date discounting
   $1 / (1 + F\delta)$ makes `FRA` gamma non-zero!
