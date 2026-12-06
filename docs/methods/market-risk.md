# Market-risk methods

This page defines the deterministic historical, parametric, and scenario calculations in `tenorquant-analytics`. P&L gains are positive and losses are negative P&L. VaR and expected shortfall are reported in loss units; a profitable tail can therefore produce a negative VaR.

## Historical VaR and expected shortfall

For $n$ P&L observations $X_i$, form losses $L_i=-X_i$ and sort them in increasing order:

$$
L_{(1)}\leq L_{(2)}\leq\cdots\leq L_{(n)}.
$$

At confidence $c$, the tail size is

$$
k=\max\left(1,\left\lceil(1-c)n\right\rceil\right).
$$

The empirical VaR and expected shortfall are

$$
\operatorname{VaR}_c=L_{(n-k+1)},
\qquad
\operatorname{ES}_c=\frac{1}{k}\sum_{j=n-k+1}^{n}L_{(j)}.
$$

The implementation treats a mathematically integer $k$ consistently when floating-point multiplication differs by round-off. It does not interpolate between order statistics, so small samples can produce discrete step changes. Empty or non-finite observations and confidence values outside $(0,1)$ return errors.

## Parametric normal VaR and expected shortfall

For portfolio P&L $X\sim\mathcal{N}(\mu,\sigma^2)$, let $z_c=\Phi^{-1}(c)$, where $\Phi$ is the standard normal CDF and $\varphi$ is its density. Then

$$
\operatorname{VaR}_c=-\mu+z_c\sigma,
\qquad
\operatorname{ES}_c=-\mu+\sigma\frac{\varphi(z_c)}{1-c}.
$$

`covariance_var` first aggregates factor means $m$ and covariance $\Sigma$ using exposure weights $w$:

$$
\mu=w^\top m,
\qquad
\sigma^2=w^\top\Sigma w.
$$

Negative exposures are allowed. Invalid dimensions, non-finite values, and materially negative portfolio variance return errors. The inverse normal calculation uses a rational approximation followed by a Halley correction; the test suite checks independent 95%, 97.5%, and 99% values.

This is an analytic normal model, not a claim that actual P&L is Gaussian. Regulatory capital rules remain outside this slice.

## Sample/EWMA covariance, PCA, Euler component VaR, and backtesting

`sample_covariance` and `ewma_covariance` ($\lambda\in(0,1)$, RiskMetrics $\lambda=0.94$) estimate factor return covariances from `MarketHistory` return series. `pca_covariance` computes a deterministic cyclic-Jacobi symmetric eigendecomposition $\Sigma=V\Lambda V^\top$ with canonical eigenvector sign orientation so principal-component loadings (`PC1` level, `PC2` slope, `PC3` curvature) are bit-reproducible across native and WebAssembly targets.

`component_covariance_var` decomposes parametric normal VaR into Euler-additive component contributions:

$$
\operatorname{CVaR}_i = w_i\left(-m_i + z_c\frac{(\Sigma w)_i}{\sigma}\right),
\qquad
\sum_{i=1}^{d}\operatorname{CVaR}_i = \operatorname{VaR}_c.
$$

`historical_full_revaluation` and `historical_chain_full_revaluation` re-solve 1-year (252-day) historical shock sequences from `MarketHistory` onto the current `MarketSnapshot` without first-order delta approximations. `kupiec_pof_backtest` (unconditional coverage likelihood ratio $LR_{\mathrm{uc}}\sim\chi^2_1$) and `christoffersen_backtest` (serial independence $LR_{\mathrm{ind}}\sim\chi^2_1$ and conditional coverage $LR_{\mathrm{cc}}=LR_{\mathrm{uc}}+LR_{\mathrm{ind}}\sim\chi^2_2$) evaluate realised exception counts against forecast VaR series.

## Quote scenarios

A `Scenario` contains unique quote-keyed shocks. For an original quote $q$ and shock amount $a$:

$$
q_{\mathrm{absolute}}'=q+a,
\qquad
q_{\mathrm{relative}}'=q(1+a),
\qquad
q_{\mathrm{shifted\ log}}'=(q+s)e^a-s.
$$

Relative shocks require $a>-1$ so an inverse exists. Shifted-log shocks require $q+s>0$.

`Scenario::inverse` negates absolute and log-return shocks and uses

$$
a_{\mathrm{relative\ inverse}}=-\frac{a}{1+a}
$$

for relative shocks. `apply_scenario` preserves every original quote's metadata and all fixings, rebuilds the content hash, rejects duplicate/missing keys and invalid domains, and leaves the base snapshot unchanged.

`run_scenario` re-solves a `SolverProgram<Dual>` and reprices the instrument before and after the shock. It reports

$$
\Delta V=V(q')-V(q),
$$

where $V(q)$ is `base_pv` and $V(q')$ is `shocked_pv`. `scenario_pnl` preserves caller scenario order and returns the first calibration or pricing error instead of dropping failed scenarios or silently replacing them with delta approximations.

For portfolio risk reports that must retain partial results, `evaluate_scenarios` returns a `ScenarioBatch`. Each input position is either `ScenarioOutcome::Success` or `ScenarioOutcome::Rejected`, with the rejection error retained. Its P&L vector uses `None` for a rejected scenario, never zero:

$$
\mathrm{pnl}_i=
\begin{cases}
V_i(q_i')-V_i(q_i), & \text{scenario }i\text{ valued successfully},\\
\mathrm{None}, & \text{scenario }i\text{ rejected}.
\end{cases}
$$

Thus successful scenarios remain available while failures are explicit. `scenario_pnl` remains the all-or-nothing alternative when a complete P&L vector is required.

## Validation and limitations

- `crates/tenorquant-analytics/tests/market_risk.rs` checks independent NumPy historical tails, a correlated two-factor normal portfolio, normal tail values, scenario inversion, metadata/hash preservation, and full re-solve P&L.
- `crates/tenorquant-analytics/tests/data/market_risk.json` is generated by `scripts/reference/market_risk.py` using NumPy and Python's independent `statistics.NormalDist` implementation.
- These measures are model-dependent risk diagnostics, not regulatory capital calculations. Historical results depend on the supplied observations and tail convention; parametric results depend on the supplied moments and normal assumption.

References: Jorion, *Value at Risk*; Glasserman, *Monte Carlo Methods in Financial Engineering*; Wichura, AS241 normal percentage points.
