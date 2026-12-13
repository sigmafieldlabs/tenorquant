---
description: Structure funded floating- and fixed-rate Credit-Linked Notes, decompose principal funding plus embedded short CDS protection, and quantify Dual-Default bank-issuer credit risk.
numbers: [100]
---

# Credit-linked notes

Many real-money asset managers, private-wealth accounts, and insurance portfolios are prohibited by
mandate from signing unfunded ISDA Master Agreements or posting daily variation margin on standalone
Credit Default Swaps — yet still want to earn corporate or sovereign credit spread pickup.

A **Credit-Linked Note (`CLN`)** (`StructuredTemplateSpec::CreditLinkedNote`) bridges that gap by
packaging **funded cash principal** together with **embedded short CDS protection** inside a single
Medium-Term Note (`MTN`):

1. **Upfront funding ($t = 0$):** The investor pays `100%` cash principal $N$ (`\$10,000,000`) to
   the issuer (either a collateralized Special Purpose Vehicle `SPV` holding risk-free collateral,
   or directly onto an issuing bank's balance sheet).
2. **Enhanced periodic coupons:** So long as the reference entity (`ACME.SNRFOR.USD.XR14`) survives,
   the note pays either a **floating spread over RFR** (`SOFR + s`, `is_floating_spread=True`) or an
   **enhanced fixed coupon** (`K`, `is_floating_spread=False`).
3. **Contingent principal redemption:**
   - If the reference entity **survives to maturity $T_m$**, the investor receives `100%` of face
     principal $N$ back.
   - If the reference entity **defaults at $\tau \le T_m$**, coupon accrual stops (with accrued
     interest settled to $\tau$) and the note redeems early at the **recovery value $R \cdot N$**
     (`40%` = `\$4,000,000`), absorbing the $(1 - R)N$ credit loss!

## Risk-free SPV `CLN` decomposition

When issued out of a fully collateralized `SPV` (`issuer_credit: None`), the investor faces credit
risk *only* to the reference entity $Q_{\text{ref}}(0, t)$. Valuing the survival-contingent coupons,
survival-contingent par redemption, and default recovery stream gives:

$$\text{PV}_{\text{CLN}}^{\text{SPV}} = \sum_{i=1}^{m} C_i \, P(0, t_i) \, Q_{\text{ref}}(0, t_i) + N \, P(0, t_m) \, Q_{\text{ref}}(0, t_m) + R_{\text{ref}} N \int_0^{t_m} P(0, t)\,\bigl(-\text{d}Q_{\text{ref}}(0, t)\bigr)$$

Notice the fundamental replication identity: a floating-rate SPV `CLN` paying `SOFR + S_{\text{CDS}}`
is economically equivalent to a **par risk-free floating-rate note (`PV = N`) *minus* a short-
protection CDS** (`PV = 0` at $s = S_{\text{CDS}}$), so a floating `CLN` paying the exact 3-year par
CDS spread (`135 bps`) prices right at **100% par (`\$10,000,000`)**!

Verify both a 3-year `SOFR + 135 bp` floating `CLN` and a `5.35%` fixed-coupon `CLN`, and inspect
the fixed-coupon `CLN`'s dual interest-rate (`DV01`) and credit (`CS01`) sensitivity ladder:

[funded-cln-par-and-risk.py](../../examples/credit-linked-notes/funded-cln-par-and-risk.py)

Look at what the valuation and risk report show:

- **Near-par pricing (`9,996,520.41` and `9,990,081.26 USD`):** Both the `SOFR + 135 bp` floating
  note and the `5.35%` fixed note ($\approx 4.02\%\text{ 3Y SOFR} + 1.35\%\text{ 3Y CDS}$) price
  within `10 bps` of \$10,000,000 par!
- **Dual rate + credit duration on a fixed `CLN`:** Because `CLN-FIXED-3Y` locks in a fixed `5.35%`
  coupon *and* puts principal at risk to `ACME`, `Trade Risk` exhibits **negative delta to both
  curves**: `−$2,630/bp` to `USD.SOFR.OIS:3Y` (rising risk-free rates discount fixed coupons) *and*
  `−$2,730/bp` to `CDS.ACME.SNRFOR.USD.XR14:3Y` (widening `ACME` credit spreads lower the note's
  mark-to-market price, just like a cash corporate bond!).

## Bank-issued Dual-Default `CLN`s (`issuer_credit`)

In practice, most structured `CLN`s sold by investment banks are issued **directly off the bank's
own MTN program** rather than through a ring-fenced SPV! Why does that matter to the investor and
to the structuring desk?

Because in a **direct bank-issued `CLN`**, the investor's principal is exposed to **two default
processes**:

1. If the **reference entity (`ACME`)** defaults first, the note redeems at $R_{\text{ref}} N$.
2. If the **issuing bank (`ISSUERBK`)** defaults while `ACME` is still solvent, the note becomes a
   senior unsecured claim on the bankrupt bank, recovering only $R_{\text{iss}} N$!

Under joint survival $Q_{\text{joint}}(0, t) = Q_{\text{ref}}(0, t)\,Q_{\text{iss}}(0, t)$ (funded
note discounting on the bank's own risky survival/funding curve!), the bank-issued `CLN` trades at
an **issuer credit / funding discount** relative to a collateralized SPV `CLN` — which is precisely
how the bank's treasury recognizes its own funding benefit while compensating the investor with an
extra funding spread! Quantify that exact wedge when `ISSUERBK` trades at `65–85 bps` hazard rate:

[dual-default-issuer-cln.py](../../examples/credit-linked-notes/dual-default-issuer-cln.py)

Check the economic intuition:

- Adding `ISSUERBK`'s `65–85 bps` senior hazard curve lowers the fair value of the exact same
  `5.35%` `ACME` note from `9,990,190.95 USD` (`SPV`) to **`9,853,994.22 USD`** — a
  **`-136,196.73 USD` (`~45 bps/yr` running)** issuer credit/funding discount! To issue the bank
  `CLN` at `100%` par to an institutional buyer, the structuring desk must pass through roughly
  $+45\text{–}50\text{ bps}$ of the bank's own treasury funding spread on top of `ACME`'s CDS spread!

## Try it live — Day-1 desk drills

1. **Solve the par coupon of the Bank-Issued `CLN`:** In `dual-default-issuer-cln.py`, raise
   `coupon_or_spread` on `BANK-CLN-3Y` from `0.0535` toward `0.0585` (`5.85%`) until
   `Bank-Issued Dual-Default PV` reaches `10,000,000 USD` par!
2. **Compare floating vs fixed `CLN` rate duration:** In `funded-cln-par-and-risk.py`, switch
   `cln_fixed.risk(market)` to `cln_float.risk(market)` and verify that `USD.SOFR.OIS:3Y` rate
   duration collapses near zero while `CDS.ACME...:3Y` credit `CS01` stays intact!

See [Credit](../../methods/credit.md) and
[XVA, margin and structured credit](../../methods/xva-margin-and-structured-credit.md) for joint
first-to-default `CLN` survival integrals. Next, **Gaussian-copula baskets and tranches** generalizes
from two-name survival to multi-name correlation trading (`Nth-to-Default` baskets and `CDO` / index
tranches).
