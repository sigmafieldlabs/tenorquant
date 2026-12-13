---
description: Price defaultable corporate bonds off hazard-rate curves, measure the cash–synthetic Bond–CDS basis via Credit Asset Swaps, and run an idempotent ISDA auction settlement.
numbers: [100]
---

# Risky bonds, basis and credit events

In theory, both a corporate issuer's **cash bond** (`"type": "risky_bond"`) and its **single-name
Credit Default Swap** price the exact same default event on the exact same balance sheet. In
practice, cash corporate bonds and synthetic CDS are traded by different investor bases under
different funding, repo, and legal mechanics — creating one of the most actively traded relative-
value relationships in fixed income: the **Bond–CDS Basis**.

## Valuing a defaultable corporate bond and its Bond–CDS Basis

Consider a fixed-rate corporate bond with face $N$, coupon cashflows $c_i = N \cdot K \cdot \alpha_i$
at $t_1, \dots, t_m$, principal $N$ at $t_m$, and recovery-of-par rate $R$ upon default. Under the
issuer's calibrated survival curve $Q(0, t)$ and risk-free OIS discount curve $P(0, t)$, the bond's
present value sums survival-weighted coupons and principal plus discounted recovery on default:

$$\text{PV}_{\text{Risky Bond}} = \sum_{i=1}^{m} c_i \, P(0, t_i) \, Q(0, t_i) + N \, P(0, t_m) \, Q(0, t_m) + R \cdot N \int_0^{t_m} P(0, t)\,\bigl(-\text{d}Q(0, t)\bigr)$$

To compare an observed cash bond market clean price $P_{\text{clean}}$ (say `98.40` per `100` face)
against the 5-year CDS spread (`140.00 bps`), credit desks strip out interest-rate duration using a
**Par-Par Credit Asset Swap (`CreditAssetSwap`)**: the investor buys the cash bond at $P_{\text{clean}}$,
pays `100` par into the package, swaps the fixed bond coupons for `SOFR + s_{\text{ASW}}`, and solves
for the break-even asset-swap spread $s_{\text{ASW}}$. The **Bond–CDS Basis** is defined on every
credit desk as:

$$\text{Basis} = S_{\text{CDS}} - s_{\text{ASW}}$$

- **Negative basis ($\text{Basis} < 0$, $s_{\text{ASW}} > S_{\text{CDS}}$):** The cash bond offers
  *more* credit spread than CDS costs to insure! A **negative-basis trade** buys the cash corporate
  bond (funded in repo) and simultaneously buys CDS protection, locking in risk-free carry excess
  when funded cheaply.
- **Positive basis ($\text{Basis} > 0$, $S_{\text{CDS}} > s_{\text{ASW}}$):** Synthetic CDS trades
  wider than cash bonds (common when hedging demand spikes or bonds trade special in repo).

Price a 5-year `5.25%` `ACME` senior unsecured corporate bond off the calibrated `140 bp` CDS curve,
then measure the Bond–CDS basis when the cash bond trades on screen at `98.40` clean price:

[risky-bond-and-cds-basis.py](../../examples/risky-bonds-basis-and-credit-events/risky-bond-and-cds-basis.py)

Read the desk arbitrage signal above:

- At the `140 bp` CDS curve, the model-implied fair value of `ACME`'s `5.25%` bond is
  `9,938,239.44 USD` ($99.38$ per $100$ face).
- Because the cash bond is offered cheaper in the market at `98.40`, its par-par asset-swap spread
  over `USD.SOFR.OIS` is **`+163.60 bps`**, creating a **`-23.60 bps` negative Bond–CDS basis**
  (`140.00 - 163.60`) before repo funding Haircuts!

> [!WARNING]
> **Why negative-basis trades aren't "free money":** Buying a `98.40` bond + `100` par CDS notional
> still carries subtle residual risks: (1) term repo funding spread over `SOFR` can widen in a
> liquidity crunch, (2) a par-par ASW continues running even if the bond defaults (mismatch on the
> embedded interest-rate swap MTM!), and (3) cheapest-to-deliver bond optionality in the CDS auction.

## ISDA Credit Events, DC Auctions, and idempotent settlement ledgers

What actually happens on the desk when a reference entity misses an interest payment (`Failure to
Pay`), files Chapter 11 (`Bankruptcy`), or triggers a debt `Restructuring`?

1. **ISDA Determinations Committee (`DC`) ruling:** An regional ISDA DC rules that a Credit Event
   occurred on **Event Determination Date (`EDD`)** (stopping regular CDS coupon accrual!).
2. **Credit Event Auction (`R_{\text{auction}}`):** Dealers hold a two-stage IMM credit auction on
   deliverable senior bonds/loans to establish a single binding market-wide **auction recovery price**
   $R_{\text{auction}}$ (e.g., `36.5%` of par).
3. **Net Cash Settlement (`Protection − Accrued Rebate`):** Under standard CDS settlement, the
   protection seller pays $(1 - R_{\text{auction}})N$, *minus* the partial **accrued running coupon**
   owed by the protection buyer from the last IMM coupon date up to `EDD`!

Run `analyze_credit_event_report` on a \$10,000,000 `ACME` CDS (`100 bp` coupon) following an ISDA
auction fixing at `36.5%` recovery — and verify idempotent duplicate-message handling in
`CreditEventBook`:

[isda-auction-settlement.py](../../examples/risky-bonds-basis-and-credit-events/isda-auction-settlement.py)

Verify every line of the settlement cashflow breakdown by hand:

- **Protection Payout (`+$6,350,000`):** $(1 - 0.365) \times \$10{,}000{,}000 = +\$6{,}350{,}000$.
- **Accrued Premium Rebate (`−$12,500`):** From the March IMM coupon date (`2027-03-20`) to the
  `2027-05-05` determination date (`45` actual days on `ACT/360`), the buyer owes
  $\$10{,}000{,}000 \times 0.0100 \times \frac{45}{360} = \$12{,}500$ of accrued protection fee!
- **Net Cash Settlement (`+$6,337,500`):** Wired on `2027-05-12`, while `Idempotency status:
  Applied -> AlreadyApplied` guarantees that replaying the same ISDA DC feed message can never
  double-settle a position!

## Try it live — Day-1 desk drills

1. **Compare Market-Value vs Par-Par Credit ASW:** In `risky-bond-and-cds-basis.py`, set
   `"market_value_mode": True` on `ACME-ASW-5Y` (scaling swap funding to `98.40` actual cash
   proceeds rather than `100` par) and see how the proceeds ASW spread shifts!
2. **Flip to Protection Seller in the auction:** In `isda-auction-settlement.py`, change
   `"protection_buyer": False` and verify that both the `−$6,350,000` protection outflow and
   `+$12,500` accrued-coupon receipt flip sign symmetrically.

See [Credit](../../methods/credit.md) for full `CreditEventBook` state transitions and risky-bond
accrued-on-default conventions. Next, **Credit indices and CDS options** scales up from single names
to `CDX` / `iTraxx` portfolios and credit volatility swaptions.
