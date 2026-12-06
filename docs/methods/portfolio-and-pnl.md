# Portfolio and P&L explain

## Purpose and scope

TenorQuant values heterogeneous instruments in an ordered portfolio, converts each position explicitly into a reporting currency, applies lifecycle data, and explains PV changes using carry, quote risk, realised cash, and an unexplained residual.

The main interfaces are `Trade`, `Portfolio`, `end_of_day`, `Market::rolled`, `Portfolio::theta`, `explain`, `explain_chain`, `explain_second_order`, and `explain_chain_second_order`.

## Trades and currency conversion

A trade contains a stable ID, type-erased `Instrument`, signed quantity, raw-PV currency, optional conversion pair, and scheduled contractual cashflows. Portfolio construction rejects duplicate IDs, non-finite quantities, and unsorted cashflows.

For raw position PV $V$, conversion to reporting currency uses the supplied pair:

- if raw currency is the pair base and reporting currency is its quote,
  $$V_{\mathrm{reporting}}=V\times\mathrm{spot};$$
- if raw currency is the pair quote and reporting currency is its base,
  $$V_{\mathrm{reporting}}=\frac{V}{\mathrm{spot}}.$$

Missing or unrelated pairs are errors. No implicit triangulation is applied.

Independent trades are priced with ordered `parallel::try_map`; position results remain in trade input order and total PV is summed in that order. Sequential and native parallel runs return identical results.

## Lifecycle and end of day

`end_of_day` requires strictly ordered snapshot dates, a matching valuation date, and exact equality between the current snapshot and market fixing stores.

It reports:

- current ordered portfolio valuation;
- quantity-adjusted contractual cashflows paid between closes;
- cash totals converted at current FX;
- fixings added or revised between snapshots.

Lifecycle cashflows are explicit trade data. The portfolio layer does not invent coupon amounts or silently use a different fixing history.

## Immutable rolls and theta

A market roll creates a new market with the same curve IDs, routes, extension objects, and fixings.

For a discount-factor-like curve:

$$
DF_{\mathrm{rolled}}(t)=\frac{DF_{\mathrm{original}}(t)}{DF_{\mathrm{original}}(\mathrm{roll\ date})}.
$$

This preserves the original forward shape. Line curves, including CPI and FX forward lines, retain their original values and historical domain rather than being normalised like discount factors.

`Portfolio::theta` is rolled PV minus current PV with trade terms fixed. Products with past accruals still require their documented historical fixings.

## First-order P&L explain

For previous close $t_0$ and current close $t_1$:

$$
\mathrm{Carry}=PV_{\mathrm{previous\ market\ rolled\ to\ }t_1}-PV_{\mathrm{previous}},
$$

$$
\mathrm{MarketMove}=PV_{\mathrm{current}}-PV_{\mathrm{previous\ market\ rolled\ to\ }t_1}.
$$

For each changed quote $i$, first-order attribution is

$$
\mathrm{Contribution}_i=\Delta_i\left(q_{i,\mathrm{current}}-q_{i,\mathrm{previous}}\right).
$$

Delta is evaluated on the previous calibrated market and includes solver sensitivity. Chained attribution uses the composed upstream sensitivity matrix.

Added or removed quotes return an error because they do not provide a complete before/after pair.

## Second-order P&L explain

`explain_second_order` accepts a single `SolverProgram<Dual2>` and retains the first-order result in `SecondOrderPnlExplain::base`. `explain_chain_second_order` provides the same attribution across ordered `SolverStage<Dual2>` programs.

Every ordered quote pair contributes

$$
\mathrm{Contribution}_{ij}=\frac{1}{2}H_{ij}\,\Delta q_i\,\Delta q_j.
$$

$H_{ij}$ includes direct portfolio PV Hessians and implicit instrument-calibration terms. Off-diagonal quote pairs represent cross-gamma; the calculation is not a diagonal finite-difference approximation. Chained attribution uses the complete parent-Hessian recurrence documented in [Calibration and solver chains](calibration-and-solver-chains.md), so cross-stage quote pairs are included rather than approximated from the final stage alone.

Total explained market move is first-order risk plus second-order risk. The second-order residual is

$$
\mathrm{Unexplained}_{\mathrm{second\ order}}
=\mathrm{MarketMove}-\mathrm{Risk}_{\mathrm{first\ order}}-\mathrm{Risk}_{\mathrm{second\ order}}.
$$

Both APIs preserve the same carry, realised-cashflow, FX-conversion, fixing, and incomplete-diff behavior as their first-order counterparts.

## Cash and accounting identity

Realised contractual cash between closes is converted at current FX and shown separately:

$$
\mathrm{TotalP\&L}=PV_{\mathrm{current}}-PV_{\mathrm{previous}}+\mathrm{RealisedCash}.
$$

The report also satisfies exactly:

$$
\mathrm{TotalP\&L}=\mathrm{Carry}+\mathrm{MarketMove}+\mathrm{RealisedCash}.
$$

Unexplained P&L describes only market move after quote-risk attribution; it is not a plug added to force this identity.

## Validation and tolerances

1. Ordered USD/EUR positions match direct PV and conversion signs in sequential and parallel runs.
2. Theta matches an explicit immutable roll and leaves the original market unchanged.
3. EOD tests check realised amounts and newly applied fixings.
4. A small first-order synthetic shock keeps unexplained P&L within 2% of market move.
5. A one-stage chain returns the same total and first-order risk as direct explain.
6. Every second-order contribution matches quote gamma, including nonzero cross-gamma. A moderate two-quote OIS shock reduces residual from first order and meets a 0.5%-of-market-move budget.

These budgets are regression thresholds for their fixtures, not desk-wide production guarantees. Larger shocks can leave higher-order residual.

Relevant tests are in `crates/tenorquant-analytics/tests/{portfolio,pnl,pnl_second_order,risk}.rs`.
