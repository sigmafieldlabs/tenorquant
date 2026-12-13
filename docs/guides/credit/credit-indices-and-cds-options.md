---
description: Value dated CDX and iTraxx credit index portfolios from constituent curves, measure index intrinsic skew, and price Knock-Out vs Front-End-Protected CDS swaptions.
numbers: [43, 125]
---

# Credit indices and CDS options

Macro credit investors rarely hedge market-wide credit risk one corporate name at a time. Instead,
the majority of daily credit volume flows through standardized **CDS Indices** (`CDX.NA.IG` covering
125 North American investment-grade issuers, `CDX.NA.HY` covering 100 high-yield issuers, and
`ITRAXX.EUROPE` covering 125 European issuers) and **Credit Swaptions (`CDS Options`)** on both
single names and indices.

## Dated CDS Indices, intrinsic valuation, and index skew

Every March and September (`20th` IMM roll), a new on-the-run index **Series** launches (such as
`CDX.NA.IG` Series 43, Version 1) with equal constituent weights $w_i = 1 / M$ and a fixed running
coupon (`100 bps` for `IG`, `500 bps` for `HY`).

Economically, buying \$20,000,000 of index protection is equivalent to holding a bundle of $M$
single-name CDS positions of notional $w_i N$:

$$\text{PV}_{\text{Index}}^{\text{Intrinsic}} = \sum_{i=1}^{M} w_i \, \text{PV}_{\text{CDS}, i}(C_{\text{idx}}), \qquad S_{\text{Intrinsic}} = \frac{\sum_{i=1}^{M} w_i \, S_{\text{par}, i} \, \text{RPV01}_i}{\sum_{i=1}^{M} w_i \, \text{RPV01}_i}$$

Notice that the **intrinsic index par spread** $S_{\text{Intrinsic}}$ is the **RPV01-weighted**
(duration-weighted!) average of the single-name par spreads — *not* a simple arithmetic mean, because
wider/riskier names have shorter survival-weighted `RPV01`s!

In live markets, the screen-quoted index spread $S_{\text{Quoted}}$ can diverge by several basis
points from $S_{\text{Intrinsic}}$ due to macro hedging flow — a difference known as **Index Skew**
($S_{\text{Quoted}} - S_{\text{Intrinsic}}$), actively arbitraged by index-arb desks! Price a
two-issuer exemplar `CDX.NA.IG` Series 43 index position (`ACME` + `BETA`) and inspect its constituent
bucketed AAD sensitivities below:

[cdx-intrinsic-and-skew.py](../../examples/credit-indices-and-cds-options/cdx-intrinsic-and-skew.py)

Inspect the intrinsic decomposition and risk blotter:

- Combining `ACME` (`120 bp` 5Y CDS) and `BETA` (`155 bp` 5Y hazard rate, $\approx 93\text{ bp}$
  par spread at `40%` recovery) produces an RPV01-weighted **Intrinsic CDX Par Spread of
  `105.23 bps`** (`-13.23 bps` index skew versus a `92.00 bp` market index quote).
- `Trade Risk` automatically attributes analytical quote delta across *both* `CDS.ACME...` pillars
  (`+$4,449/bp` at 5Y) and `HAZARD:BETA...` pillars (`+$2,450/bp` at 5Y), reporting aggregate
  `Credit CS01` (`+$5,280`) and total basket `Jump-to-Default` (`+$11,953,145`).

## Credit Swaptions (`CDS Options`): Knock-Out vs Front-End Protection (`FEP`)

A **Payer CDS Option** (`payer=True`) gives the holder the right at expiry $T_e$ to **buy CDS
protection** (pay the credit spread) at strike spread $K$ — making a **Payer CDS Option equivalent
to a Put on credit quality** (it profits when credit spreads *widen*!). Conversely, a **Receiver CDS
Option** (`payer=False`) is the right to *sell* protection at $K$, profiting when spreads *tighten*.

Under Pedersen (2003) and Brigo–Morini's market-standard model, using the forward risky annuity
$\text{RPV01}(t; T_e, T_m)$ as numeraire makes the forward CDS spread $F_t$ a lognormal martingale
with spread volatility $\sigma_S$:

$$V_{\text{Payer}}^{\text{KO}}(0) = N \cdot \text{RPV01}(0; T_e, T_m) \cdot \bigl[F_0 \, N(d_1) - K \, N(d_2)\bigr]$$

> [!IMPORTANT]
> **Single-Name Knock-Out (`KO`) vs Index Front-End Protection (`FEP`):** What happens if the
> reference entity **defaults *before* option expiry** ($\tau \le T_e$)?
> - **Single-Name CDS Option (`front_end_protection=False`):** The option **knocks out worthless**!
>   You cannot exercise at $T_e$ into a single-name CDS on a company that already defaulted — so a
>   single-name payer option has **zero immediate Jump-to-Default protection (`JTD = 0`)**!
> - **Index CDS Option (`front_end_protection=True`):** Index options **do not knock out**! If any
>   index constituent defaults prior to $T_e$, exercising the payer index option entitles the holder
>   to collect the $(1 - R) w_i N$ default payout at expiry (**Front-End Protection**, `FEP`).

Compare a `6Mx5Y` Payer vs Receiver CDS Option (`strike_spread = 175 bps`, `48%` spread vol) and
verify the `KO` vs `FEP` Jump-to-Default contrast below:

[cds-swaption-ko-vs-fep.py](../../examples/credit-indices-and-cds-options/cds-swaption-ko-vs-fep.py)

Look at those three lines:

- Because `ACME`'s spot spread curve slopes upward (`120 bp` 1Y -> `175 bp` 5Y), the forward
  `6Mx5Y` CDS spread (`181.97 bps`) sits $+6.97\text{ bps}$ *above* the `175.00 bp` strike — making
  the Payer option in-the-money (`106,771.90 USD`) relative to the OTM Receiver option
  (`79,814.59 USD`).
- Look at `Immediate JTD`: if `ACME` defaults unexpectedly tomorrow morning, the single-name `KO`
  payer option pays **`+0.00 USD`**, whereas the `FEP` payer option captures **`+5,682,856.89 USD`**
  of immediate default protection! Never use a single-name knock-out payer swaption expecting
  overnight jump-to-default protection!

## Try it live — Day-1 desk drills

1. **Verify Payer − Receiver KO Parity:** In `cds-swaption-ko-vs-fep.py`, change `spread_volatility`
   from `0.48` to `0.20` and verify that `val_p.pv - val_r.pv` (`+26,957.31 USD`, the forward
   starting CDS value!) stays completely invariant to volatility!
2. **Add a defaulted constituent to `CDX`:** Widen `BETA`'s hazard rate in
   `cdx-intrinsic-and-skew.py` from `0.0155` to `0.0800` (`800 bps` distressed name) and observe how
   its shorter `RPV01` lowers its relative weight in `Intrinsic CDX Par Spread` compared to a naive
   `50/50` arithmetic average!

See [Credit](../../methods/credit.md) and
[XVA, margin and structured credit](../../methods/xva-margin-and-structured-credit.md) for
upfront-strike-to-equivalent-spread bijection and `CdsIndexOption` `FEP` integration rules. Next,
**Credit-linked notes** packages CDS protection into funded investor notes and examines dual-default
issuer risk.
