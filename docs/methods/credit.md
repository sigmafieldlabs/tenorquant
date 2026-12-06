# Credit methods

This page defines the survival-curve and midpoint CDS conventions implemented in `tenorquant-credit`. Recovery is a modelling assumption. Entity, seniority, documentation clause, and currency are all part of the curve key.

## Survival probabilities and hazard rates

A survival curve returns $Q(t)=\Pr(\tau>t)$. `SurvivalCurve<T>` requires a unit-probability origin, positive probabilities at or below one, and non-increasing nodes. Log-linear interpolation gives piecewise-constant hazard rates. Between adjacent nodes $t_j$ and $t_{j+1}$,

$$
\ln Q(t)=(1-\omega)\ln Q(t_j)+\omega\ln Q(t_{j+1}),
\qquad
\omega=\frac{y(t)-y(t_j)}{y(t_{j+1})-y(t_j)},
$$

where $y$ is the curve's day-count year fraction. Equivalently,

$$
Q(t)=\exp\left(-\int_0^t\lambda(u)\,du\right),
\qquad
\bar{\lambda}(a,b)=-\frac{\ln\!\left(Q(b)/Q(a)\right)}{y(a,b)}.
$$

Flat-forward extrapolation extends the final discrete hazard rate. Increasing survival, invalid origins, and invalid hazard intervals return errors rather than being clamped.

`survival_curve` resolves the complete `CreditCurveKey` through the typed `SurvivalCurveRouting` extension object. `SurvivalCurveBuilder` adds the curve and its route through the ordinary scalar-generic calibration framework. A parent discount market can be attached with `ParentMarket`, so a survival calibration need not create an independent discounting path.

## CDS legs and timing switches

For each premium period $i$, let $\delta_i$ be its accrual fraction under the selected day count, $N$ the protected notional, $R$ the recovery assumption, $D_i=D(d_i)$ the payment-date discount factor, and

$$
P_i=Q(t_{i-1})-Q(t_i)
$$

the default probability over the interval. The midpoint default date $t_{\mathrm{mid},i}$ is the integer-day midpoint of the interval. The scheduled premium contribution for a unit coupon is

$$
A_i^{\mathrm{scheduled}}=N\,\delta_i\,D_i\,Q(d_i),
$$

where $d_i$ is the actual payment date. If `settles_accrual` is true, the default-accrual contribution is

$$
A_i^{\mathrm{default}}=
\begin{cases}
N P_i D(t_{\mathrm{mid},i})\,\delta(t_{i-1},t_{\mathrm{mid},i}),
& \texttt{pays\_at\_default\_time}=\mathrm{true},\\[4pt]
N P_iD_i\delta_i,
& \texttt{pays\_at\_default\_time}=\mathrm{false}.
\end{cases}
$$

The second branch intentionally uses the full period accrual fraction, matching the selected reference engine's period-end convention. If `settles_accrual` is false, $A_i^{\mathrm{default}}=0$.

The protection contribution is

$$
V_i^{\mathrm{protection}}=N(1-R)P_iD(\tau_i),
\qquad
\tau_i=
\begin{cases}
t_{\mathrm{mid},i}, & \texttt{pays\_at\_default\_time}=\mathrm{true},\\
d_i, & \texttt{pays\_at\_default\_time}=\mathrm{false}.
\end{cases}
$$

These branches are explicit timing approximations, not an exact continuous-time default integral.

Define the unit-coupon risky annuity and total protection PV as

$$
A=\sum_i\left(A_i^{\mathrm{scheduled}}+\mathbf{1}_{\mathrm{settles\_accrual}}A_i^{\mathrm{default}}\right),
\qquad
V^{\mathrm{protection}}=\sum_iV_i^{\mathrm{protection}}.
$$

For running coupon $c$, the protection-buyer and seller PVs are

$$
V_{\mathrm{buyer}}=V^{\mathrm{protection}}-cA,
\qquad
V_{\mathrm{seller}}=-V_{\mathrm{buyer}}.
$$

The fair spread and the simplified upfront fraction paid by the protection buyer are

$$
c_{\mathrm{fair}}=\frac{V^{\mathrm{protection}}}{A},
\qquad
U_{\mathrm{buyer}}=\frac{(c_{\mathrm{fair}}-c)A}{N}.
$$

A negative upfront value is received by the buyer (paid by the seller). Accrued rebates and standard-contract quote transformations are not included.

The payment convention is explicit on the CDS. `Unadjusted` uses the accrual-end date with zero payment lag; other conventions use the schedule's adjusted payment date. This is important because the shared schedule type also supports payment-calendar adjustments for other asset classes.

## Intrinsic CDS indices

`CdsIndex` applies the same schedule, coupon, timing, and side to each constituent. Weights must be non-negative and sum to one. The aggregate legs and intrinsic spread are

$$
A_{\mathrm{index}}=\sum_jw_jA_j,
\qquad
V_{\mathrm{index}}^{\mathrm{protection}}=\sum_jw_jV_j^{\mathrm{protection}},
$$

$$
c_{\mathrm{intrinsic}}=\frac{V_{\mathrm{index}}^{\mathrm{protection}}}{A_{\mathrm{index}}}.
$$

For a quoted index spread $c_{\mathrm{quoted}}$, the reported basis is

$$
\mathrm{Basis}=c_{\mathrm{quoted}}-c_{\mathrm{intrinsic}}.
$$

The undated `CdsIndex` does not infer a correlation, tranche, default-event, roll, or auction model. Dated constituent changes are explicit in the next section.

## Dated CDS-index versions

`DatedCdsIndex` attaches a family, positive series and version number, and effective date to an intrinsic index. Live versions require positive notional, unique entities, and positive weights summing to one. Applying a default returns a new version rather than modifying the predecessor. For defaulted constituent $k$ with predecessor weight $w_k$, the surviving notional factor and successor terms are

$$
\phi=1-w_k,
\qquad
N'=\phi N,
\qquad
w_j'=\frac{w_j}{\phi}\quad(j\neq k).
$$

The successor increments the version, retains family and series, and uses the event determination date as its effective date. A final-constituent default produces a terminal version with $N'=0$ and no constituents; intrinsic valuation remains live-only.

The defaulted claim is separate from the successor. Its notional is $N_k=w_kN$, and `DefaultEventPosition` calculates recovery and accrued premium on that weighted notional. Consequently, recovery is neither included in the surviving legs nor counted a second time. `CreditEventBook` supplies `Applied` or `AlreadyApplied` status; identical reapplication to the same predecessor has no additional effect. Auction settlement does not create another notional reduction.

This follows the default-factor behavior described by the [S&P/ISDA CDS Indices Methodology](https://www.spglobal.com/spdji/en/documents/methodologies/methodology-sp-isda-cds-indices.pdf): defaulted weight is removed, total notional falls, and surviving constituents are reweighted.

## ISDA-compatible standard CDS

`StandardCds` is a separate contract and engine for the standard quarterly IMM convention. It does not change the midpoint model above. `StandardCdsConvention::usd()` supplies Act/360 premiums, Act/365F curve day counts, the US settlement calendar, and a three-business-day cash-settlement lag.

The generated dates include:

- an unadjusted maturity on the 20th of March, June, September, or December;
- the adjusted IMM accrual begin preceding the trade, with the first accrual date adjusted for business days;
- protection step-in at $T+1$ calendar day;
- upfront cash settlement at $T+3$ business days.

`StandardCdsDates` exposes the resulting periods. The engine integrates protection and default accrual over the union of discount/survival curve nodes. For effective protection start $t_e$, integration begins at $t_e-1$ day and ends at the unadjusted maturity. The standard engine requires Act/365F curve metadata and rejects incompatible curves.

The accrued premium is calculated from the adjusted accrual begin $d_a$ to trade date $T$, inclusive of both dates. If $\operatorname{Days}(d_a,T)$ is the actual civil-day difference,

$$
A_{\mathrm{accrued}}=\frac{N c\,\bigl(\operatorname{Days}(d_a,T)+1\bigr)}{360}.
$$

For protection-side sign $\sigma\in\{+1,-1\}$ for buyer/seller, the dirty cash-settlement amount and clean upfront amount are

$$
V_{\mathrm{dirty}}=\sigma\frac{V^{\mathrm{protection}}-V^{\mathrm{premium}}}{D(d_{\mathrm{cash}}}),
\qquad
V_{\mathrm{clean}}=V_{\mathrm{dirty}}+\sigma A_{\mathrm{accrued}}.
$$

`dirty_upfront` and `clean_upfront_fraction` divide these amounts by $N$. `accrued_rebate_npv` is the signed accrued-premium amount discounted to the cash-settlement date, and `npv` includes that rebate. The fair running spread is

$$
c_{\mathrm{fair}}=\frac{c\,V^{\mathrm{protection}}}{V^{\mathrm{premium}}-A_{\mathrm{accrued}}D(d_{\mathrm{cash}})}.
$$

`implied_hazard_rate` solves the inverse conversion for a protection buyer. For target clean upfront fraction $u_{\mathrm{target}}$, it uses a Brent root solve over a non-negative flat hazard rate $h$:

$$
u_{\mathrm{clean}}(h)-u_{\mathrm{target}}=0,
$$

holding the coupon, discount curve, recovery, schedule, and accrued-premium convention fixed. `clean_upfront` evaluates the forward conversion again at the fitted or supplied curve.

The independent `crates/tenorquant-credit/tests/data/standard_cds.json` fixture is generated by `scripts/reference/standard_cds.py` using QuantLib-Python 1.44 `IsdaCdsEngine`. Tests compare adjusted dates, accrued rebate, both legs, NPV, fair spread, dirty/clean upfront, side signs, and the 2% flat-hazard round trip.

## Risky bonds and credit risk

`RiskyBond` values a fixed-rate bullet bond using the same survival and discount curves. For contractual cashflow $CF_i$ at payment date $d_i$, the survival-weighted value is

$$
V_{\mathrm{survival}}=\sum_i CF_i\,D(d_i)\,Q(d_i).
$$

For each accrual interval $[t_{i-1},t_i]$, the default-recovery value uses integer-day midpoint $t_{\mathrm{mid},i}$:

$$
V_{\mathrm{recovery}}=R N\sum_i D(t_{\mathrm{mid},i})\left[Q(t_{i-1})-Q(t_i)\right].
$$

The total is $V=V_{\mathrm{survival}}+V_{\mathrm{recovery}}$. `dirty_price` divides by the settlement discount and scales to 100 face; `clean_price` subtracts accrued interest per 100 face. The current implementation is for fixed-rate bullet bonds, not amortising schedules.

The shared `CreditProduct` interface supplies `cs01`, `recovery_risk`, and `jump_to_default_pnl` for risky bonds, midpoint CDS, and standard CDS. A parallel hazard shift changes survival as

$$
Q_\pm(t)=Q(t)\exp\!\left(\mp h\,y(t)\right),
\qquad h=10^{-4},
$$

and computes

$$
\mathrm{CS01}=\frac{V(h)-V(-h)}{2}.
$$

Recovery sensitivity uses a central bump $b$:

$$
\mathrm{RecoveryRisk}(b)=\frac{V(R+b)-V(R-b)}{2b}.
$$

Immediate-default P&L is the default payment at valuation minus current PV. For a CDS the payment is $\sigma N(1-R)D(d)$ with protection-side sign $\sigma$; for a risky bond it is $RN D(d)$. This is intentionally not an integration of all future cashflows after default.

## Bond–CDS basis

`bond_cds_basis` implements the CDS-minus-par-asset-swap convention

$$
b_{\mathrm{CDS-ASW}}=s_{\mathrm{CDS}}-s_{\mathrm{ASW}},
$$

where $s_{\mathrm{CDS}}$ is `StandardCds::fair_spread` and $s_{\mathrm{ASW}}$ is an explicit market or independently calculated par-asset-swap fair spread. The function validates the complete credit key, currency, maturity, notional, and recovery assumption before calculating the difference. The CDS result and basis preserve automatic-differentiation values; the asset-swap spread is a value-only market input in this explicit-input API.

`ParAssetSwap` calculates the spread internally for a new-issue fixed-rate bullet bond. For fixed-leg PV $B$ including contractual redemption, floating-coupon PV $F$ excluding final notional, final floating-notional PV $N D(T)$, clean price $P$ per 100 face, and spread annuity $A$, the upfront amount is

$$
U=(P-100)\frac{N}{100}D(t_0).
$$

For the fixed-payer package with upfront inclusion indicator $\mathbb{1}_{U}$ and floating spread $s$,

$$
V(s)=F+\mathbb{1}_{U}U+sA-B+ND(T),
$$

so the fair spread is

$$
s_{\mathrm{ASW}}=\frac{B-F-\mathbb{1}_{U}U-ND(T)}{A}.
$$

The default includes the upfront. `with_upfront_included(false)` explicitly reproduces engines that exclude valuation-date flows; this policy changes the numerical spread and must not be left implicit. `bond_cds_basis_with_asset_swap` uses the risky bond's AD-preserving clean price, reports the fair-spread zero-NPV diagnostic, and retains asset-swap curve derivatives in the basis. The sign remains $s_{\mathrm{CDS}}-s_{\mathrm{ASW}}$.

This is not a generic bond-yield spread. A z-spread or adjusted-z-spread basis must be named and implemented separately. The explicit convention follows the asset-swap/CDS-basis definition discussed in the [ISDA single-name CDS literature review](https://www.isda.org/a/KSiDE/single-name-cds-literature-review-culp-van-der-merwe-staerkle-isda.pdf).

The independent fixture in `crates/tenorquant-credit/tests/data/bond_cds_basis.json` is generated by `scripts/reference/bond_cds_basis.py` using QuantLib-Python 1.44 `RiskyBondEngine`, `AssetSwap`, and `IsdaCdsEngine`. The new-issue, front-stub bond and standard CDS share trade date, maturity, notional, recovery, discount curve, and hazard curve. Tests verify both upfront policies, zero NPV at fair spread, the matched-bond clean price, both spreads, the basis, mismatch errors, and AD propagation. Seasoned settlement, ex-coupon, non-par repayment, gearing, and amortising bonds remain outside the current internal-pricer scope.

## Credit events

`CreditEventBook` registers `Default` and `AuctionSettlement` events by stable event ID. Identical reapplication returns `AlreadyApplied` and does not create another payment; conflicting reuse of an ID is an error. Determination dates after valuation are rejected. Auction settlement requires an explicit recovery rate; a default can use the product's recovery assumption.

`CreditEvent.sequence` optionally distinguishes events sharing a determination date. `events_in_order` returns determination date, sequence, then stable-ID order; duplicate explicit sequences on one date are errors. Legacy events without sequence retain deterministic ordering.

`DefaultEventPosition` reports recovery and accrued premium separately. For settlement date $d_s$,

$$
V_{\mathrm{recovery}}=\sigma\,A_{\mathrm{default}}(R)\,D(d_s),
\qquad
V_{\mathrm{accrual}}=-\sigma A_{\mathrm{premium}}D(d_s),
$$

where $A_{\mathrm{default}}(R)=N(1-R)$ for CDS and $A_{\mathrm{default}}(R)=RN$ for a risky bond. The total is $V_{\mathrm{recovery}}+V_{\mathrm{accrual}}$. Accrued premium is calculated through the default date using the product's accrual schedule; the risky-bond recovery engine uses no additional default coupon accrual.

## Validation and limitations

- `crates/tenorquant-credit/tests/credit.rs` checks leg-level QuantLib agreement, payment schedules, fair-spread repricing, buy/sell symmetry, hazard checks, two-quote calibration recovery, and weighted-index identities.
- `crates/tenorquant-credit/tests/standard_cds.rs` checks the independent ISDA-compatible standard dates, legs, clean/dirty amounts, inverse hazard conversion, CS01, recovery risk, jump-to-default, and event accrual signs.
- `crates/tenorquant-credit/tests/risky_bond.rs` checks QuantLib `RiskyBondEngine` prices/cashflows, independent CS01 and recovery-risk values, and idempotent default/auction settlement.
- `crates/tenorquant-credit/tests/basis.rs` checks independent par-asset-swap/CDS values, matching errors, and AD preservation. `tests/dated_index.rs` checks version identity, notional factors, weight normalisation, weighted recovery, idempotence, validation, and terminal versions.
- The independent fixtures are generated by `scripts/reference/credit.py`, `standard_cds.py`, `risky_bond.py`, and `bond_cds_basis.py` using QuantLib-Python 1.44 and explicitly record all timing inputs. Day counts are evaluated from actual dates, including leap days.
- The implementation does not claim every regional legal-contract variant, official recovery schedule, credit-event auction calendar, seasoned/non-par/geared asset-swap support, or a complete production credit-reference-data catalogue. Those remain separate implementation and review gates.

References: [S&P/ISDA CDS Indices Methodology](https://www.spglobal.com/spdji/en/documents/methodologies/methodology-sp-isda-cds-indices.pdf), [ISDA single-name CDS literature review](https://www.isda.org/a/KSiDE/single-name-cds-literature-review-culp-van-der-merwe-staerkle-isda.pdf), [QuantLib MidPointCdsEngine implementation](https://codebrowser.dev/quantlib/quantlib/ql/pricingengines/credit/midpointcdsengine.cpp.html), [QuantLib RiskyBondEngine reference](https://rkapl123.github.io/QLAnnotatedSource/db/dd7/class_quant_lib_1_1_risky_bond_engine.html), and O'Kane, *Modelling Single-name and Multi-name Credit Derivatives*.