# Cross-asset hybrids, quanto adjustments, PRDCs, convertibles, and wrong-way-risk CVA

Cross-asset hybrid derivatives depend jointly on interest rates, foreign exchange, equity or commodity prices, and issuer or counterparty default intensity. `tenorquant::hybrids` (`tenorquant-hybrids`) and `tenorquant::analytics` (`tenorquant-analytics`) implement joint stochastic models (`HY01`), quanto and composite instruments (`HY02`), structured hybrids (`HY03`), correlation sensitivities (`AN01`), and Hull–White (2012) hazard-exposure wrong-way-risk CVA (`AN04`).

## Joint models and component vanilla recovery

### Three-factor correlation elliptope

`ThreeFactorCorrelation` validates pairwise correlations $(\rho_{12}, \rho_{13}, \rho_{23}) \in (-1, 1)^3$ and requires strict positive-definiteness of the $3 \times 3$ correlation matrix:

$$
\det(\Sigma) = 1 + 2 \rho_{12} \rho_{13} \rho_{23} - \rho_{12}^2 - \rho_{13}^2 - \rho_{23}^2 > 10^{-10}.
$$

For correlation bump-and-revalue risk (`compute_three_factor_correlation_risk`), perturbed matrices that approach or cross the boundary of the elliptope are projected back into the strictly positive-definite interior by uniform off-diagonal shrinkage (`ThreeFactorCorrelation::psd_projected`).

### Two-currency Hull–White 1F + spot FX model

Let $X_t$ denote domestic currency units per 1 unit of foreign currency (`DOM / FOR`, matching `CurrencyPair { base: FOR, quote: DOM }`), coupled with domestic and foreign 1-factor Hull–White short rates $(r_{d, t}, r_{f, t})$ with mean reversions $(a_d, a_f) > 0$, normal volatilities $(\sigma_d, \sigma_f) \ge 0$, spot FX volatility $\sigma_X > 0$, and correlation $(\rho_{df}, \rho_{dx}, \rho_{fx})$.

With $B_k(\tau) = (1 - e^{-a_k \tau}) / a_k$, the integrated variance of the $T$-forward FX rate $F_X(t, T) = X_t P_f(t, T) / P_d(t, T)$ over $[0, T]$ is exact in closed form:

$$
V_X(T) = \sigma_X^2 T + \sigma_d^2 I_{dd}(T) + \sigma_f^2 I_{ff}(T) - 2 \rho_{df} \sigma_d \sigma_f I_{df}(T) + 2 \rho_{dx} \sigma_d \sigma_X J_d(T) - 2 \rho_{fx} \sigma_f \sigma_X J_f(T),
$$

where $J_k(T) = \int_0^T B_k(u)\,\mathrm{d}u$ and $I_{kl}(T) = \int_0^T B_k(u) B_l(u)\,\mathrm{d}u$. Under the domestic risk-neutral measure $\mathbb{Q}_d$, the foreign Ornstein–Uhlenbeck short-rate state carries the $-\rho_{fx} \sigma_f \sigma_X$ quanto drift shift so discounted simulated FX paths match $X_0 P_f(0, T)$ without bias.

`TwoCurrencyRatesFxModel` recovers each marginal component identically:
- `price_domestic_zero_bond_option` matches standalone domestic `HullWhite1F`;
- `price_foreign_zero_bond_option` matches standalone foreign `HullWhite1F`;
- `price_fx_vanilla_option` recovers Garman–Kohlhagen when $\sigma_d = \sigma_f = 0$, and `calibrate_to_fx_vol_term_structure` fits $(\sigma_X, \rho_{dx})$ to long-dated FX implied-volatility pillars inside the PSD elliptope.

### Asset + stochastic rates and jump-to-default equity-credit models

- `AssetStochasticRatesModel` couples an equity or commodity spot $S_t$ with a domestic `HullWhite1F` short rate $r_t$:

$$
V_S(T) = \sigma_S^2 T + \sigma_r^2 I_{rr}(T) + 2 \rho_{Sr} \sigma_S \sigma_r J_r(T),
$$

  recovering Black–Scholes–Merton identically when $\sigma_r = 0$.
- `CreditEquityJumpToDefaultModel` (`JDCEV`, Linetsky 2006) couples pre-default equity diffusion with state-dependent hazard intensity $h(S_t) = h_0 (S_0 / S_t)^p$ ($p \ge 0$), compensating the pre-default equity drift by $+h(S_t)$ and sending $S_\tau \to 0$ upon default (European calls pay $0$ on default; European puts pay $K$ on default).

## Quanto and composite instruments

For a foreign asset $S_t$ denominated in `FOR` and spot FX $X_t$ (`DOM / FOR`), converting expectation from $\mathbb{Q}_f$ to $\mathbb{Q}_d$ introduces the instantaneous quanto drift adjustment $-\rho_{SX} \sigma_S \sigma_X$:

- **Quanto forward and option (`QuantoForward`, `QuantoOption`):** $F_{\mathrm{quanto}}(T) = S_0 \exp((r_f - q_S - \rho_{SX} \sigma_S \sigma_X) T)$, discounted at $P_d(0, T)$ with volatility $\sigma_S$ and fixed domestic conversion multiplier $Q_{\mathrm{quanto}}$.
- **Composite option (`CompositeOption`):** payoff $\max(\pm(X_T S_T - K_d), 0)$ in domestic currency has domestic forward $X_0 S_0 \exp((r_d - q_S) T)$ and composite variance $\sigma_{\mathrm{comp}}^2 = \sigma_S^2 + \sigma_X^2 + 2 \rho_{SX} \sigma_S \sigma_X$.
- **Quanto CMS coupon (`QuantoCmsCoupon`):** combines Hagan swap-annuity convexity adjustment with the $-\rho_{SX} \sigma_{\mathrm{CMS}} \sigma_X$ quanto rate shift.
- **Quanto CDS (`QuantoCds`):** scales default-leg loss settlement by $(1 + \gamma_{\mathrm{FX}})$ to capture sovereign or corporate currency devaluation upon default.

## Structured hybrids

- **Long-dated stochastic-rates FX options (`LongDatedStochasticRatesFxOption`):** closed-form valuation from $V_X(T)$ cross-checked against domestic-measure antithetic Monte Carlo.
- **Power Reverse Dual Currency notes (`CallablePrdc`):** structured coupon at $T_j$ pays

$$
N \tau_j \min\left(\max\left(g_f \frac{X_{T_j}}{X_0} - g_d, 0\right), c_{\max}\right).
$$

  Non-callable strips decompose into exact analytical stochastic-rates FX call options or bull spreads; Bermudan issuer callability and `TARN` target caps use two-pass `BasisRegression` Longstaff–Schwartz Monte Carlo (`price_lsmc`) with independent regression and valuation paths. Note that an uncapped PRDC is long long-dated FX vega ($\partial V / \partial \rho_{dx} > 0$), whereas a deep-in-the-money capped PRDC can become short FX vega ($\partial V / \partial \rho_{dx} < 0$).
- **Convertible bonds (`ConvertibleBond`):** recombining CRR lattice with conversion-probability-blended risky discounting $r_{\mathrm{adj}} = u_{i,j} r + (1 - u_{i,j})(r + s_c)$ (Goldman Sachs 1994 / QuantLib `DiscretizedConvertible`), supporting coupon schedules, European or American conversion, soft/hard issuer calls, investor puts, and generic `T: Real` equity, rate, and credit-spread sensitivities.
- **Contingent CDS (`ContingentCds`) and cross-asset worst-of notes (`CrossAssetWorstOfNote`):** `ContingentCds` simulates correlated mark-to-market exposure and lognormal hazard intensity; `CrossAssetWorstOfNote` uses scrambled Sobol quasi-Monte Carlo with quanto leg drifts and a shifted log-sum-exp soft-minimum for smooth AD Greeks and correlation vega.

## Wrong-way-risk CVA

`compute_hull_white_wwr_cva` implements the Hull–White (2012) hazard-exposure wrong-way-risk model on positive exposure paths $V_{p, k} \ge 0$:

$$
\lambda_p(t_k) = \exp(a(t_k) + b V_{p, k}),
$$

solving at every grid date $t_k$ for the unique intercept $a(t_k)$ via monotone bisection so the path-averaged survival probability reproduces the market CDS survival curve $S_{\mathrm{mkt}}(t_k)$ identically:

$$
\frac{1}{P} \sum_{p=1}^P \exp\left(-\sum_{j=1}^k \lambda_p(t_j) \Delta t_j\right) = S_{\mathrm{mkt}}(t_k).
$$

When $b = 0$, the formula reduces to standard independent unilateral CVA; $b > 0$ produces wrong-way risk ($\mathrm{CVA}(b > 0) > \mathrm{CVA}(0)$) and $b < 0$ produces right-way risk ($\mathrm{CVA}(b < 0) < \mathrm{CVA}(0)$).

## Limitations and independent validation

- `ConvertibleBond` uses deterministic risk-free rate and credit spread along the equity lattice; full stochastic-credit-intensity jump-to-default convertible lattices (`CreditEquityJumpToDefaultModel`) are evaluated separately via `HY01`.
- Validated against QuantLib 1.44 (`scripts/reference/hybrids_p7.py`, `crates/tenorquant-hybrids/tests/hybrids_p7.rs`):
  - `QuantLib.QuantoVanillaOption` + `QuantoEuropeanEngine`: `< 1e-12` absolute difference;
  - Analytical `CompositeOption`, `TwoCurrencyRatesFxModel` 10Y integrated variance (`< 1e-13`), 10Y FX call (`< 1e-12`), and 5Y non-callable PRDC coupon strip (`< 1e-8`);
  - `QuantLib.ConvertibleFixedCouponBond` + `BinomialConvertibleEngine("crr", 400)` non-callable and callable/puttable benchmarks: `< 0.01` on `100` par;
  - Hull–White (2012) WWR CVA (`b = -0.35`, `0.0`, `+0.35`): `< 1e-10` survival and CVA parity.
