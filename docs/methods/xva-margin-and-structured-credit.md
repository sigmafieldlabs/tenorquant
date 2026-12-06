# XVA, margin, structured credit, and desk-hardening analytics

This page documents the mathematical contracts, approximations, diagnostics, and independent verification evidence for Phase P5 (`MK03`, `PR03`, `AN02`, `AN03`, `AN04`, `AN06`, `AN07`, `CR04`–`CR07`, `FX06`, `RT09`, and `AP04`).

## Multi-currency CSAs, cheapest-to-deliver collateral, and EM FX routing (`MK03` / `DA01`)

### Credit Support Annex (`CsaSpec`, `schema/csa.schema.json`)

A `CsaSpec` (`schema_version = 1`) defines the contractual collateral parameters of a bilateral or cleared netting set:

- base currency, non-empty eligible variation-margin (`VM`) collateral currencies, and per-currency overnight rate spreads $s_c$;
- counterparty and own unsecured thresholds $H_C \ge 0$ and $H_B \ge 0$;
- counterparty and own minimum transfer amounts $\mathrm{MTA}_C \ge 0$ and $\mathrm{MTA}_B \ge 0$;
- net independent collateral amount (`NICA`, $> 0$ held, $< 0$ posted), Margin Period of Risk (`MPOR`, business days), and `rehypothecable` flag.

### Cheapest-to-deliver (`CTD`) collateral curve

Under Piterbarg (2010) and Fujii, Shimada & Takahashi (2011), a collateral poster holding optionality over eligible currencies $c \in \mathcal{C}$ delivers the currency maximising its effective collateral return in the base currency:

$$
r_{\mathrm{CSA}}(t) = \max_{c \in \mathcal{C}} \left( r_c^{\mathrm{OIS}}(t) + s_c + q_{c \to b}(t) \right),
$$

where $q_{c \to b}(t)$ is the cross-currency basis implied by the FX forward curve relative to single-currency OIS parity. `CheapestToDeliverCsaCurve<T>` evaluates deterministic piecewise maximization over simulation pillars in generic `T: Real` and emits diagnostic `market.csa.ctd-deterministic-approximation` noting that deterministic CTD ignores convexity from stochastic cross-currency basis switching.

### Onshore / offshore EM FX routing (`EmFxRouteStore`)

`EmFxRouteStore` separates deliverable onshore (`OnshoreDeliverable`), deliverable offshore (`OffshoreDeliverable`, e.g. `USD/CNH` Hong Kong), and cash-settled `NonDeliverableForward` venues (`USD/CNY` `SAEC`, `USD/KRW` `KFTC18`, `USD/INR` `FBIL`, `USD/TWD` `TAIFEX`, `USD/BRL` `PTAX`) for the same economic exposure without conflating curves or settlement calendars.

## Exposure simulation and XVA (`PR03` / `AN04`)

### Forward-measure `StateCurve` and seasoned floating resets

`simulate_exposure_cube` evolves state paths under the terminal $T^*$-forward measure (`HullWhite1F` / multi-factor `Model<T>`), wraps future curve states in AD-compatible `StateCurve<T>` via exact affine bond reconstruction $P(t, T; x_t)$, and records simulated floating-rate resets along `reset_schedules` into each path's `FixingStore` so mid-period observation dates and MPOR lookbacks value seasoned coupons accurately while preserving Andersen, Pykhtin & Sokol (2017) coupon-straddle spikes across cashflow dates.

With variation-margin lag $\Delta = \mathrm{MPOR}$, lookback mark-to-market $V(t - \Delta)$, and collateral balance

$$
C(t) = \mathrm{NICA} + \max\!\left(V(t - \Delta) - H_C, 0\right) - \max\!\left(-V(t - \Delta) - H_B, 0\right)
$$

(subject to $\mathrm{MTA}_C, \mathrm{MTA}_B$ transfer gates from `initial_collateral`), positive and negative collateralised exposures are $E^+(t) = \max(V(t) - C(t), 0)$ and $E^-(t) = \max(C(t) - V(t), 0)$, aggregated into `EE`, `ENE`, `EPE`, `PFE`, `DEPE`, and `DENE` under $N(0) / N(t)$ numeraire weighting.

### Unilateral & bilateral CVA, DVA, FVA, MVA, and pre-trade XVA

Given counterparty survival $Q_C(t)$ (recovery $R_C$) and own survival $Q_B(t)$ (recovery $R_B$) under independent default times:

$$
\begin{aligned}
\mathrm{CVA}_{\mathrm{uni}} &= (1 - R_C) \sum_{k=1}^{m} \mathrm{DEPE}_{\mathrm{mid}, k} \, \left(Q_C(t_{k-1}) - Q_C(t_k)\right), \\
\mathrm{CVA}_{\mathrm{bi}} &= (1 - R_C) \sum_{k=1}^{m} \mathrm{DEPE}_{\mathrm{mid}, k} \, Q_{B, \mathrm{mid}, k} \, \left(Q_C(t_{k-1}) - Q_C(t_k)\right), \\
\mathrm{DVA}_{\mathrm{bi}} &= (1 - R_B) \sum_{k=1}^{m} \mathrm{DENE}_{\mathrm{mid}, k} \, Q_{C, \mathrm{mid}, k} \, \left(Q_B(t_{k-1}) - Q_B(t_k)\right), \\
\mathrm{FCA} &= \sum_{k=1}^{m} s_F^{+}(t_k) \, \mathrm{DEPE}_{\mathrm{mid}, k} \, Q_{C, \mathrm{mid}, k} \, Q_{B, \mathrm{mid}, k} \, \Delta t_k, \\
\mathrm{MVA} &= \sum_{k=1}^{m} s_{\mathrm{IM}}(t_k) \, \mathrm{DIM}_{\mathrm{mid}, k} \, Q_{C, \mathrm{mid}, k} \, Q_{B, \mathrm{mid}, k} \, \Delta t_k.
\end{aligned}
$$

- **Diagnostics:** `compute_xva_generic` always emits `analytics.xva.no-wrong-way-risk` (`Info`) to make the exposure/hazard independence assumption explicit; `DynamicInitialMarginSpec::QuantileScaling` emits `analytics.xva.dim-quantile-scaling-approximation`.
- **Adjoint CVA hazard sensitivities:** `adjoint_cva_survival_node_sensitivities` propagates `Dual` through `compute_xva_generic` in a single pass over survival-curve nodes, matching central finite differences within $10^{-6}$.
- **Pre-trade incremental XVA:** `evaluate_pre_trade_xva` diffs standalone vs post-trade netting-set exposure cubes (`incremental_cva`, `incremental_dva`, `incremental_fva`, `incremental_mva`, and `all_in_hurdle_pv`).

## Regulatory counterparty & market risk (`AN04` / `AN03`)

### BCBS 279 SA-CCR (`compute_saccr_ead`)

`SaCcrDecomposable` maps rates, FX, and credit products into supervisory `SaCcrTradeInput` records. `compute_saccr_ead` computes:

$$
\mathrm{EAD} = \alpha \cdot (\mathrm{RC} + \mathrm{PFE}), \qquad \alpha = 1.4, \qquad \mathrm{PFE} = m \cdot \mathrm{AddOn}^{\mathrm{aggregate}},
$$

with floor-5% exponential multiplier

$$
m = \min\!\left(1,\; 0.05 + 0.95 \exp\!\left(\frac{V - C}{2 \cdot 0.95 \cdot \mathrm{AddOn}^{\mathrm{aggregate}}}\right)\right),
$$

3-bucket IR correlation matrix (`[[1, 0.7, 0.3], [0.7, 1, 0.7], [0.3, 0.7, 1]]`), FX hedging-set add-ons, and single-factor systematic/idiosyncratic credit and equity aggregation.

### ISDA SIMM (`CrifDocument`, `schema/crif.schema.json`, `compute_simm`)

`compute_simm` consumes standard `CRIF` sensitivity records (`Risk_IRCurve`, `Risk_IRVol`, `Risk_FX`, `Risk_FXVol`, `Risk_CreditQ`, `Risk_CreditVol`, `Risk_Equity`, `Risk_Commodity`) and an explicit caller-supplied `SimmParameterSet`. Because official ISDA SIMM risk weights and correlations require an ISDA SIMM license for commercial margin calculation, `TenorQuant` ships only `SimmParameterSet::public_illustrative()` (tagged `is_illustrative: true`, emitting `analytics.margin.simm-illustrative-parameters`) while accepting licensed production parameter tables via JSON without code changes.

### BCBS d457 FRTB Sensitivities-Based Method (`compute_frtb_sbm`) & correlation estimation

`compute_frtb_sbm` aggregates `Delta`, `Vega`, and `Curvature` capital charges across `Low` ($0.75\times$ correlation), `Medium` ($1.0\times$), and `High` ($1.25\times$ capped at $1$) correlation scenarios and takes the maximum across scenarios. `estimate_history_correlation` provides Pearson, EWMA, and Ledoit-Wolf shrinkage correlation matrices with optional Higham PSD projection (`analytics.risk.correlation-psd-projected`).

## Credit options, Gaussian copula, base correlation, and structured credit (`CR04`–`CR07` / `AP04`)

### Single-name & index CDS options (`CR04`)

Under Black (1976) / Schönbucher (2004) survival-measure spread volatility $\sigma_S$ on forward risky annuity $\mathrm{RPV01}_{\mathrm{fwd}}(T_e, T_m)$, a knock-out payer swaption with strike spread $K$ has value

$$
V_{\mathrm{payer}}^{\mathrm{KO}} = N \, \mathrm{RPV01}_{\mathrm{fwd}} \left[ S_{\mathrm{fwd}} \Phi(d_1) - K \Phi(d_2) \right],
$$

where front-end protection (`FEP`) adds $(1 - R) N \, D(T_e) \left(1 - Q(T_e)\right)$ for non-knock-out / index options (`CdsIndexOption`), and `CdsOptionStrike::UpfrontPrice` converts upfront points to equivalent spread via `(upfront / RPV01_fwd) + coupon`. QuantLib 1.44 `BlackCdsOptionEngine` matches knock-out payer/receiver PVs within $10^{-11}$.

### One-factor Gaussian copula & base correlation (`CR05`)

Under latent factor $X_i = \sqrt{\rho_i}\,M + \sqrt{1 - \rho_i}\,\varepsilon_i$, conditional default probabilities are

$$
p_i(M) = \Phi\!\left(\frac{\Phi^{-1}(P_i(t)) - \sqrt{\rho_i}\,M}{\sqrt{1 - \rho_i}}\right).
$$

`OneFactorGaussianCopula` implements the Andersen, Sidenius & Basu (2003) exact discrete loss-unit recursion in generic `T: Real` (`f64`, `Dual`, `Adjoint`) integrated over Gauss-Hermite nodes, plus exact conditional $P(N(t) < k \mid M)$ DP recursion for heterogeneous $k$-th-to-default baskets (`Hull & White 2004`).

`calibrate_base_correlation` bootstraps equity attachment correlations $\rho_{\mathrm{base}}(K_j)$ from bespoke or index tranche quotes (`[0, 3%]`, `[3%, 7%]`, `[7%, 10%]`, `[10%, 15%]`, `[15%, 30%]`), and `check_base_correlation_monotonicity` emits `credit.copula.base-correlation-non-monotone` whenever steep correlation skew violates expected-loss concavity $\mathrm{EL}_{[0, K_2]} < \mathrm{EL}_{[0, K_1]}$.

### CLNs, $k$-th-to-default baskets, and CDS index tranches (`CR06`, `CR07`, `AP04`)

- **`CreditLinkedNote`:** prices fixed or floating-spread survival-contingent coupons, principal redemption $N D(T_m) Q(T_m)$, and midpoint default recovery $R_{\mathrm{ref}} N$ over reference survival $Q_{\mathrm{ref}}(t)$ (and optional independent issuer survival $Q_{\mathrm{iss}}(t)$, emitting `credit.cln.independent-issuer-reference` because joint issuer-reference wrong-way correlation belongs to `P7` `HY03`). Notice that for a single reference entity with zero funding spread and par coupon, `CLN PV - RiskFreeBond PV = ShortProtectionCDS PV` holds to machine precision.
- **`NthToDefaultBasket`:** supports both exact semi-analytic Gauss-Hermite conditional DP (`Priceable<T>`) and `GaussianCopulaDefaultModel` Monte Carlo (`price_mc`), agreeing within $2$ standard errors and matching homogeneous 1-name `CreditDefaultSwap` exactly for $k = 1, N = 1$.
- **`CdsIndexTranche`:** prices `[A, D]` tranches under either `Compound` or `BaseCurve` correlation, satisfies full-capital-structure conservation $\sum_j \mathrm{PV}_{[K_{j-1}, K_j]} = \mathrm{PV}_{[0, 1]}$ to $< 10^{-10}$, and computes hedge-equivalent `index_delta`.
- **Strategy & registration (`CR07`, `AP04`):** `evaluate_credit_curve_trade` (`Cs01Neutral` / `JumpToDefaultNeutral`), `evaluate_index_intrinsic_basis`, `build_credit_hedge_set`, and `StructuredTemplateSpec::{CreditLinkedNote, NthToDefaultBasket, CdsIndexTranche}` via `Trade::structured`.

## Desk hardening, replication, dynamic hedging, and product interop (`FX06`, `RT09`, `AN06`, `AN07`, `AN02`)

- **FX strategy (`FX06`):** `evaluate_fx_carry` (forward-implied carry, `carry_to_vol`, and `EmFxRouteStore` venue routing), `evaluate_fx_vol_relative_value` (realised vs implied variance spread, butterfly curvature, RR skew z-score), `build_fx_vanilla_hedge_set` (respecting pair-specific `Spot` vs `SpotPremiumAdjusted` delta conventions), and `build_fx_carry_basket`.
- **Rates desk hardening (`RT01` / `RT09`):** verified APAC/EM OIS conventions (`HKD.HONIA.OIS`, `CNY.FR007.OIS`, `KRW.KOFR.OIS`), allocation-free $O(|\mathcal{D}_{\mathrm{unique}}|)$ `CachedSwapBookRepricer` matching full book revaluation to $10^{-11}$, and Avellaneda-Stoikov `quote_ois_electronic` inventory-skewed swap quoting.
- **Strategy engine & Deflated Sharpe Ratio (`AN06`):** `run_strategy_single_path` and `run_strategy_multi_path` enforce the exact self-financing accounting identity $E_t = E_{t-1}(1 + r_{\mathrm{cash}}\Delta t) + \sum_i q_{i, t-1}\Delta P_{i, t} - \mathrm{TC}_t$ and compute Bailey & López de Prado (2014) multiple-testing `deflated_sharpe_prob`.
- **Replication & two-model dynamic hedging (`AN07`):** Demeterfi-Derman-Kamal-Zou / Carr-Madan piecewise-linear static replication (`replicate_static_carr_madan`, exact at strike knots), Tikhonov-regularised SVD scenario replication (`replicate_scenario_least_squares`), Avellaneda-Stoikov reservation/spread quotes (`avellaneda_stoikov_quotes`), and `simulate_dynamic_hedge` separating `world_model` path generation from `pricing_model` delta re-hedging (e.g. hedging an `LSV` true world with `HestonModel` vs `GarmanKohlhagenModel`).
- **Zero-booking product interoperability (`AN02`):** `TradeEnvelope` / `BookEnvelope` (`schema/trade-envelope.schema.json`), ISDA/FINOS `CDM` JSON subset (`import_cdm_trade_json`), and bounded pure-Rust `FpML 5.x` XML subset (`import_fpml_trade_xml`, fuzzed by `fuzz_product_interop`) with zero file/network/database side-effects.

## Independent validation summary

| Script / Suite | Independent Reference | Verified Tolerance |
| --- | --- | --- |
| `scripts/reference/xva_simm_saccr_p5.py --check` | QuantLib 1.44 `DiscountingSwapEngine` + `JamshidianSwaptionEngine`, BCBS 279 SA-CCR, ISDA SIMM, BCBS d457 FRTB SBM | `HullWhite1F` uncollateralised swap CVA within `< 1.5%` MC convergence; `SA-CCR`, `SIMM`, and `FRTB SBM` within `< 1e-10` |
| `scripts/reference/credit_structured_p5.py --check` | QuantLib 1.44 `BlackCdsOptionEngine`, ASB (2003) 1F Gaussian copula recursion, 25-name base correlation, Hull-White (2004) $k$-th-to-default | CDS options `< 1e-11`; tranche EL & base correlation `< 1e-11`; $k$-th-to-default semi-analytic `< 1e-10` |
| `scripts/reference/rates_conventions.py --check` | QuantLib 1.44 `OvernightIndexedSwap` & `JointCalendar` (`HKD`, `CNY`, `KRW`) | Exact schedules (`0` day mismatches) and par rates `< 1e-12` |
