---
description: Compute bilateral initial margin from ISDA SIMM CRIF sensitivities, evaluate BCBS 279 SA-CCR Exposure-at-Default with collateral offsets, and stress correlation scenarios under Basel III FRTB SBM.
numbers: [1, 2, 3, 9.2, 10]
---

# SA-CCR, ISDA SIMM and FRTB

Pricing a derivative accurately is only half of pre-trade structuring on a modern institutional
floor. Before quoting a tight client spread, a dealer must answer **three post-2008 regulatory
balance-sheet questions**:

1. **Initial Margin (`ISDA SIMM`):** How much segregated `10`-day `99%` initial margin must both
   counterparties post under Uncleared Margin Rules (`UMR`), driven by standardized **`CRIF`**
   (`Common Risk Interchange Format`) sensitivities?
2. **Counterparty Credit Capital (`BCBS 279 SA-CCR`):** What is the netting set's regulatory
   **Exposure at Default (`EAD`)** feeding credit Risk-Weighted Assets (`RWA`) and the leverage ratio?
3. **Market-Risk Capital (`BCBS d457 FRTB SBM`):** What is the trading desk's **Sensitivities-Based
   Method (`SBM`)** market-risk capital charge across Low (`0.75x`), Medium (`1.00x`), and High
   (`1.25x`) correlation stress regimes?

TenorQuant computes all three directly from the exact same `Book` and chained `AAD` quote Greeks!

## `CRIF` interchange & `ISDA SIMM` Initial Margin (`compute_simm`)

To prevent margin disputes between two dealers using different internal historical `VaR` engines,
`ISDA SIMM` standardizes initial margin around a flat JSON/TSV table of bucketed sensitivities called
**`CRIF`** (`Risk_IRCurve`, `Risk_IRVol`, `Risk_FX`, `Risk_FXVol`, `Risk_CreditQ`, `Risk_Equity`,
`Risk_Commodity`).

Inside each risk class $r$ and currency/sector bucket $b$, `SIMM` multiplies each net sensitivity
$s_{b,k}$ by a supervisory risk weight $\text{RW}_k$ and concentration threshold factor $\text{CR}_b$,
then aggregates vertices via intra-bucket correlations $\rho_{kl}$ and cross-bucket correlations
$\gamma_{bc}$:

$$K_b = \sqrt{\sum_k \text{WS}_k^2 + \sum_{k \neq l} \rho_{kl}\,f_{kl}\,\text{WS}_k\,\text{WS}_l}, \qquad \text{IM}_{\text{SIMM}} = \sqrt{\sum_r \text{IM}_r^2 + \sum_{r \neq s} \psi_{rs}\,\text{IM}_r\,\text{IM}_s}$$

Because `5Y` and `10Y` `USD` `OIS` vertices sit inside the **same `"USD"` interest-rate bucket** with
high positive correlation $\rho_{5\text{Y}, 10\text{Y}}$, putting on an offsetting `10Y` curve hedge
dramatically lowers `Risk_IRCurve` margin — whereas uncorrelated cross-asset `Risk_FX` risk
aggregates via $\psi_{\text{IR, FX}}$! Verify that exact margin compression with `compute_simm`:

[crif-isda-simm-margin.py](../../examples/saccr-simm-and-frtb/crif-isda-simm-margin.py)

Check the margin economics:

- An unhedged `+\$45,000/bp` `5Y USD OIS` delta paired with `\$12,000,000` `EUR` FX delta requires
  **`5,735,422.36 USD`** of `SIMM` initial margin.
- Adding a `-\$40,000/bp` `10Y USD OIS` curve hedge inside the `"USD"` bucket cuts initial margin by
  **`530,128.30 USD` (`-9.2%`)** down to **`5,205,294.06 USD`** — leaving only the residual `5s10s`
  curve-twist basis plus the `EUR` FX exposure!

## Unified `SA-CCR` `EAD`, `SIMM` & `FRTB SBM` Capital (`analyze_regulatory_capital_report`)

Now combine all three regulatory pillars on `sample_book()` (`5` G10 Rates, FX, XCS, and Credit
positions with `\$25,000` of variation collateral held):

- **Basel `SA-CCR` (`EAD = \alpha \times (\text{RC} + \text{PFE})`, $\alpha = 1.4$):**
  $$\text{RC} = \max(V - C,\, 0), \qquad \text{PFE} = \text{multiplier}\bigl(V - C,\, \text{AddOn}^{\text{agg}}\bigr)\times \text{AddOn}^{\text{agg}}$$
  where negative over-collateralization ($V - C < 0$) dampens the `PFE` multiplier exponentially down
  toward a `5%` floor!
- **Basel `FRTB SBM` (`Low 0.75x`, `Medium 1.00x`, `High 1.25x` correlations):** To guard against
  correlation breakdown during market crises, `FRTB` re-evaluates bucket and cross-bucket quadratic
  forms after scaling all supervisory correlations $\rho, \gamma$ by `0.75`, `1.00`, and `1.25`
  (capped at `1.0`), setting the desk's binding capital charge to the **maximum across all three
  regimes**:
  $$K_{\text{FRTB}}^{\text{binding}} = \max\!\bigl(K_{0.75\rho},\; K_{1.00\rho},\; K_{1.25\rho}\bigr)$$

Run the end-to-end regulatory capital tearsheet (`analyze_regulatory_capital_report`):

[unified-saccr-simm-frtb-report.py](../../examples/saccr-simm-and-frtb/unified-saccr-simm-frtb-report.py)

Inspect why correlation direction determines which `FRTB` scenario binds:

- **`SA-CCR` `1.4x` multiplier (`$1,069,177 EAD`):** Subtracting `$25,000` held collateral from
  `$48,051` book PV leaves **`$23,051` Replacement Cost (`RC`)**; adding **`$740,647` `PFE` Add-On**
  and multiplying by Basel's `1.4x` alpha factor yields **`$1,069,177` `EAD`**.
- **Automatic `AAD`-to-`CRIF` `SIMM` (`$296,203`):** TenorQuant maps the book's `10` active `AAD`
  quote deltas directly into `CRIF` rows and computes **`$296,203`** of initial margin.
- **Why `FRTB Low (0.75x)` binds (`$700,024` vs `$674,481` Medium vs `$647,229` High):** Look back at
  `sample_book()`'s deltas — long `USD 5Y` (`+$4,498/bp`) is partially offset by short `EUR 2Y`
  (`−$1,063/bp`) and `GBPUSD XCS` (`−$965/bp`)! Because those cross-currency rate positions have
  **opposite signs**, *lowering* cross-currency correlation (`0.75x Low`) *weakens* the hedge offset
  and produces the highest capital charge (**`$700,024`**, `Binding (Low)`)! On an unhedged directional
  book where all deltas share the same sign, `High (1.25x)` binds instead!

## Try it live — Day-1 desk drills

1. **Over-collateralize `SA-CCR` (`PFE` multiplier damping):** In `unified-saccr-simm-frtb-report.py`,
   increase `"collateral_held"` from `25_000.0` to `250_000.0` (`V - C < 0`): watch `RC` drop to
   `$0` *and* `SA-CCR PFE Add-On` shrink below `$740,647` via the Basel exponential collateral
   multiplier!
2. **Pre-trade marginal `SIMM` check:** Add a third `CRIF` row `"Risk_FX", "qualifier": "EUR",
   "amount_usd": -12_000_000.0` to `hedged_records` in `crif-isda-simm-margin.py` and quantify how
   flattening spot FX risk collapses `SIMM` initial margin below `\$500,000`!

See [XVA, margin and structured credit](../../methods/xva-margin-and-structured-credit.md) for
`SA-CCR` supervisory add-on trees, `ISDA SIMM` concentration thresholds, and `FRTB SBM` curvature formulas.
Next, **QIS, vol-target and replication** explores systematic Quantitative Investment Strategies,
static option-strip replication, and two-model discrete delta-hedging P&L leakage.
