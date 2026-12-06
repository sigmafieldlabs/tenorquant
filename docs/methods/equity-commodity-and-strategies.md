# Single-stock equity, commodities, and systematic strategy indices

This page documents the mathematical contracts, approximations, scope boundaries, and independent verification evidence for Phase P6 (`CO02`, `DA01`, `DA02`, `PR01`–`PR03`, `EQ01`–`EQ07`, `CM01`–`CM07`, `AN01`, `AN04`–`AN06`, `RT09`, `FX06`, `CR07`, `AP05`, and `AP06`).

## Asset data, units of measure, and LME prompt rules (`CO02` / `DA01` / `DA02`)

### Contract months and dimensional units

- `ContractMonth` represents exchange delivery months (`F` January through `Z` December) with chronological ordering, month-offset arithmetic, and exact first/last calendar day helpers.
- `UnitOfMeasure` groups units into strict `DimensionFamily` classes (`Volume`: `Barrel = 42 Gallon = 0.158987294928 CubicMeter`; `Mass`: `MetricTon`, `ShortTon`, `Kilogram`, `Pound`, `TroyOunce`; `Energy`: `MmBtu`, `Therm`, `MegawattHour`, `Gigajoule`; `AgriculturalBushel`; `Share`; `IndexPoint`; `Contract`). Cross-family conversions fail explicitly.
- `resolve_lme_prompt_date` implements official London Metal Exchange (`UK.LME`) prompt rules coupled with `US.SETTLEMENT`:
  - `Cash`: two LME business days after trade date, rolled forward if `US.SETTLEMENT` is closed;
  - `ThreeMonth`: calendar day $+3$ months clamped to month-end, rolling Saturday back to preceding Friday (when open and within the target month) and rolling Sunday or holidays via joint `ModifiedFollowing`;
  - `ThirdWednesday`: third Wednesday of `contract_month` rolled via joint `ModifiedFollowing`.
- `AssetHistoryDataset` (`schema/asset-history.schema.json`) stores dividend, stock-borrow, and commodity settlement histories with deterministic SHA-256 content hashes and causal `as_of(cutoff)` slicing.

## Corporate actions, discrete-dividend American engines, and averaging (`PR01`–`PR03`)

### Corporate action adjustments (`CorporateAction`)

Given cum-event spot $S_{\mathrm{cum}} > 0$, `CorporateAction` computes theoretical ex-event ratio $R = S_{\mathrm{ex}} / S_{\mathrm{cum}}$ across `StockSplit`, `SpecialCashDividend`, `SpinOff`, and `RightsIssue` (via theoretical ex-rights price $\mathrm{TERP}$), adjusting option strikes, contract multipliers, and contract counts under either `RatioFactor` ($K' = R K$, $M' = M / R$, or whole-integer forward split contract multiplication) or US `OccStrikeReduction` ($K' = K - D_{\mathrm{special}}$).

### Discrete-dividend American PDE and Vellekoop–Nieuwenhuis tree

For a single stock paying discrete cash dividends $d_i \ge 0$ and proportional dividends $\alpha_i \in [0, 1)$ at ex-dates $0 < t_1 < \dots < t_m < T$ alongside continuous yield + borrow rate $q + b$:

- Between ex-dates, log-spot evolves with diffusive drift $r - (q + b) - \frac{1}{2}\sigma^2$.
- Across each ex-dividend date $t_i$, no-arbitrage value continuity enforces the jump condition

$$
V(t_i^-, S) = V\!\left(t_i^+,\; \max\!\left(S(1 - \alpha_i) - d_i,\, 0\right)\right),
$$

evaluated via monotone cubic/linear interpolation in both `price_discrete_dividend_pde1d` (Crank–Nicolson with Rannacher startup half-steps and Brennan–Schwartz / PSOR early-exercise projection) and `price_discrete_dividend_tree` (spot-centered Vellekoop–Nieuwenhuis recombining tree preserving exact `Dual` and `AdjointTape` derivatives).

## Full equity pack (`EQ01`–`EQ07`)

### Spot–dividend–borrow parity and linear products (`EQ02` / `EQ03`)

With settlement-currency discount curve $D_r(T)$, continuous dividend curve $D_q(T)$, stock-borrow curve $D_b(T)$, and discrete dividends $(t_i, d_i, \alpha_i)$, the arbitrage-free equity forward price is

$$
F(0, T) = \frac{\left(S_0 \prod_{t_i \le T} (1 - \alpha_i) - \sum_{t_i \le T} d_i D_r(t_{\mathrm{pay},i})\right) D_q(T) D_b(T)}{D_r(T)}.
$$

`SingleStockForward`, `SingleStockFuture`, `EquitySwap` (`PriceReturn` and `TotalReturn` leg scheduling), and `DividendSwap` reprice directly off this forward curve and expose BCBS 279 `SaCcrDecomposable` trade attributes (`SF = 32%` single-name, `SF = 20%` index).

### Variance swaps (`EQ04`)

`fair_variance_strike_from_ssvi` replicates the log-contract under Demeterfi–Derman–Kamal–Zou (1999):

$$
K_{\mathrm{var}}^2 = \frac{2}{T D_r(T)} \left( \int_0^{F_0} \frac{P(K)}{K^2}\,\mathrm{d}K + \int_{F_0}^\infty \frac{C(K)}{K^2}\,\mathrm{d}K \right).
$$

Transforming to $k = \ln(K / F_0)$ and splitting the quadrature interval at the ATM Put/Call slope discontinuity $k = 0$ achieves fourth-order $O(\Delta k^4)$ composite Simpson accuracy while preserving `T: Real` sensitivities. `vega_to_variance_notional` maps market vega notional $N_{\mathrm{vega}}$ via $N_{\mathrm{var}} = N_{\mathrm{vega}} / (2 K_{\mathrm{vol}})$.

### Equity models, structured notes, and dispersion (`EQ05`–`EQ07`)

- **Models (`EQ05`):** `EquityBlackScholesModel`, `EquityDupireLocalVol`, Albrecher Little-Heston-Trap `EquityHestonModel`, `EquityLocalStochasticVol`, and `MertonJumpDiffusionModel` ($\lambda, \mu_J, \sigma_J$ exact Poisson Black–Scholes mixture + characteristic function for `CosEngine`).
- **Structured notes (`EQ06`):** Phoenix/Athena memory-coupon `AutocallableNote`, `EquityLinkedNote`, `EquityAccumulator`, `EquityBarrierOption`, forward-smile-sensitive `CliquetOption`, and correlated multi-asset `WorstOfBasketNote` (scrambled Sobol + smooth log-sum-exp soft-minimum for stable correlation vega and `Dual` delta).
- **Dispersion (`EQ07`):** `evaluate_dispersion_trade` solves for implied basket correlation

$$
\rho_{\mathrm{imp}} = \frac{\sigma_{\mathrm{index}}^2 - \sum_{i=1}^n w_i^2 \sigma_i^2}{\sum_{i \ne j} w_i w_j \sigma_i \sigma_j}
$$

and computes vega-neutral index-vs-constituent variance leg weights.

## Commodity pack (`CM01`–`CM07`)

### Exchange prompt calendars, seasonal curves, and CMA swaps (`CM01`–`CM03`)

- `PromptDateRule` resolves exchange termination dates for `NYMEX.CL.FUT` (3 NYSE business days before the 25th of the prior month, or 4 business days prior when the 25th is a non-business day), `ICE.BRN.FUT`, `NYMEX.NG.FUT`, `COMEX.GC.FUT`, and `LME.CA.3M`.
- `CommodityForwardCurve<T>` combines discrete `ContractMonth` pillars with normalized 12-month multiplicative `MonthlySeasonalityProfile` factors and additive location/grade `CommodityBasisCurve<T>` differentials.
- `AveragePriceSwap` implements Calendar-Month Average (`CMA`) prompt-contract rolling (rolling automatically from front contract to second contract after front expiration inside the averaging month) and mid-month seasoned valuation (`realised_fixings` for past dates $< t_{\mathrm{val}}$).
- `CrackSpread` converts refined-product curves (`Gallon` vs `Barrel`) dimensionally to price $3:2:1$ and custom refinery margins.

### Average-price options, spread options, and forward-curve models (`CM04`–`CM07`)

- `AveragePriceOption` matches the first two moments $(M_1, M_2)$ of remaining future fixings (`Turnbull–Wakeman` 1991), adjusting strike and notional scale for $k$ already-settled fixings via $K_{\mathrm{eff}} = ((k + m)K - S_{\mathrm{past}}) / m$, cross-checked against a Kemna–Vorst geometric-average control-variate Monte Carlo estimator.
- `CommoditySpreadOption` provides both Kirk (1995) analytical pricing and exact 1D-conditioned 32-node Gauss–Hermite quadrature (`price_exact_quadrature`, supporting positive, zero, and negative spread strikes $K$ with full `T: Real` AD).
- **Forward-curve models (`CM05`):** `SchwartzSmithModel` (short-term Ornstein–Uhlenbeck deviation $\chi_t$ + equilibrium Brownian motion $\xi_t$), `GabillonModel` (spot + mean-reverting convenience yield $\delta_t$), and `MultiFactorForwardCurveModel` (Clewlow–Strickland multi-factor HJM futures curve model fitting any initial forward curve identically).
- **Structured hedges & swing scope boundary (`CM06`):** `CommodityLinkedNote`, `CommodityAccumulator`, `ZeroCostCollar` (with Brent root-finder `solve_zero_cost_call_strike`), and `ThreeWayProducerHedge`. `SwingContractScopeSpec` accepts decoupled daily strips when cumulative `ACQ` bounds are non-binding and explicitly rejects coupled inter-temporal volumetric swing contracts rather than silently approximating them.

## Fixing-driven volatility-target indices and strategy notes (`AN06`)

`compute_volatility_target_index` constructs excess-return rolling futures sub-indices (`ER_t`) and applies causal lagged volatility targeting (`execution_lag_days >= 1`):

$$
e_t = \min\!\left(\frac{\sigma_{\mathrm{target}}}{\max(\hat{\sigma}_{t - \mathrm{lag}}, 10^{-4})},\; L_{\max}\right), \qquad I_t = I_{t-1}\left(1 + e_{t-1} r^{\mathrm{ER}}_t - c_{\mathrm{fee}}\Delta\tau_t\right),
$$

gated by `no_trade_band`. `StrategyLinkedNote` prices principal-protected and participation notes on `StrategyIndexSpec` both analytically at forward ratio $e^{-c_{\mathrm{fee}} T}$ and via multi-path stochastic-volatility simulation (`price_mc_vol_control`). Approved cross-asset signal templates (`RatesCarryRollSignalRule`, `FxCarryMomentumSignalRule`, `CreditRollCarrySignalRule`, `EquityVolTargetRollRule`, `CommodityRollYieldSignalRule`) run through the self-financing `run_strategy_single_path` engine.

## Independent verification summary

| Script / Fixture | Independent Reference | Key Verified Tolerance |
| --- | --- | --- |
| `scripts/reference/reference_data.py --check` | QuantLib 1.44 `UnitedStates.NERC` & `UnitedKingdom.Metals` (`UK.LME`) | Exact holiday bit-identity through 2060 |
| `scripts/reference/equity_full_p6.py --check` | QuantLib 1.44 `FdBlackScholesVanillaEngine` (`DividendVector`), `AnalyticHestonEngine`, Merton Poisson series, Simpson SSVI variance swap | `< 3e-2` American discrete-div PDE/Tree, `< 2e-4` Heston, `< 1e-10` Merton, `< 1e-9` VarSwap |
| `scripts/reference/commodity_p6.py --check` | QuantLib 1.44 `TurnbullWakemanAsianEngine` (unseasoned & seasoned), `FdBlackScholesVanillaEngine` American futures option, NYMEX CMA swap, Kirk spread, Schwartz–Smith | `< 1e-12` APO & Schwartz–Smith, `< 1e-9` WTI CMA PV, `< 1.5e-2` American futures PDE/Tree |
| `scripts/reference/systematic_p6.py --check` | Independent Python HKEX HSI-futures 15%-vol-target index & participation note | `< 1e-12` ER/VT index levels & exposures, `< 1e-9` analytical note PV |
