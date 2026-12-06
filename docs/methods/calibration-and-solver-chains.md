# Calibration and solver chains

## Purpose and scope

TenorQuant calibrates curves and other typed market objects to snapshot quotes without making the asset-neutral solver depend on product types. A calibration program owns ordered market-object builders, instruments, variables, initial values, weights, and stopping options.

The main interfaces are `CalibrationInstrument<T>`, `MarketObjectBuilder<T>`, `SolverProgram<T>`, `solve`, `SolverStage<T>`, and `solve_chain`.

## Residual model

For parameter vector $p$ and quote vector $q$, instrument $i$ has model value $m_i(p)$ and residual

$$
F_i(p,q_i)=m_i(p)-q_i.
$$

The solver minimises weighted squared residuals in canonical quote units:

$$
\min_p\sum_i\left[w_iF_i(p,q_i)\right]^2.
$$

Every builder receives exactly the parameter slice corresponding to `builder.variables()`. Construction rejects duplicate variables, duplicate quote keys, invalid weights, non-finite initial values, and inconsistent dimensions.

Quotes and reference-data versions are validated before solving. Missing required quotes are reported together in stable order.

## Algorithms

Implemented methods are:

- Levenberg–Marquardt global least squares;
- Gauss–Newton global least squares;
- sequential Brent bootstrap for exactly determined ordered systems;
- warm starts from a previous parameter vector.

Residual evaluation is generic over `f64`, `Dual`, and `Dual2`. Native independent instrument evaluations preserve order under optional parallelism; WebAssembly evaluates sequentially.

## First-order sensitivity

Let the model Jacobian be

$$
J_{ij}=\frac{\partial m_i}{\partial p_j},
$$

and let $W=\operatorname{diag}(w_i)$. Final parameter sensitivity uses a one-sided Jacobi SVD pseudo-inverse:

$$
S=\frac{\partial p}{\partial q}=(WJ)^+W.
$$

For an exactly determined full-rank square system this reduces to $J^{-1}$. Because residuals are $\mathrm{model}-\mathrm{quote}$, the displayed sign is part of the public contract.

Quote delta for a product is

$$
\frac{\partial\mathrm{PV}}{\partial q}
=\frac{\partial\mathrm{PV}}{\partial p}\,S.
$$

`SolveResult` contains the calibrated immutable market, parameters, residuals, model Jacobian, sensitivity, decomposition, and diagnostics. Diagnostics include iterations, residual norm, damping, numerical rank, condition number, and default-versus-warm-start provenance.

## Second-order sensitivity

`SolveResult<Dual2>` also contains instrument Hessians. Second-order quote risk includes direct PV Hessians and implicit calibration terms rather than differentiating optimiser iterations.

The same checked second-derivative kernel is used for quote gamma and single-program second-order P&L explain. Independent diagonal and mixed full-re-solve differences check every ordered quote pair within `0.1%`.

B-spline fitting and reusable `least_squares_svd` now use SVD without forming normal equations. Full column rank is required, and solutions report rank, condition number, and residual norm. Calibration sensitivity uses the same SVD approach. Near-collinear and rank-deficient cases have explicit tests, including an independent NumPy comparison in the intended $10^4$-conditioning regime.

## Dependent solver chains

`SolverStage<T>` pairs a program with its snapshot. `ParentMarket<T>` stores upstream builders, original variable identifiers, and solved values so each stage reconstructs its parent market immutably.

For residual derivatives with respect to parent parameters $J_{\mathrm{parent}}$, the direct child/parent sensitivity is

$$
\frac{\partial p_{\mathrm{child}}}{\partial p_{\mathrm{parent}}}
=-SJ_{\mathrm{parent}}.
$$

The chain composes this with the previous cumulative parameter/quote matrix. Its final block matrix contains every parameter's sensitivity to every stage quote, including implicit upstream dependencies.

Chain construction enforces:

- non-empty stage names;
- unique variables and quote keys across stages;
- no pre-attached parent, because the chain owns dependency composition;
- consistent matrix dimensions;
- identical fixing entries deduplicated and conflicting index/date values rejected.

The final market retains AD derivatives to all parent and child parameters and includes the merged upstream fixing history.

## Chained second-order composition

`ChainSolveResult<Dual2>::parameter_hessians` contains one global quote Hessian per calibrated parameter. A dependent stage stores residual Hessians in joint `[parent, own]` order, including parent–parent, parent–own, and own–own blocks.

Let $z$ denote upstream parameters, $x$ the current-stage parameters, $q$ all chain quotes, and $F(x,z,q)$ the current residual vector. Let $Z_i=\partial z/\partial q_i$, $X_i=\partial x/\partial q_i$, and $H^z_{ij}=\partial^2z/(\partial q_i\partial q_j)$. For each ordered quote pair $(i,j)$, define the residual vector

$$
C_{ij}=\left(X_i^\mathsf{T}F_{xx}X_j\right)
+\left(X_i^\mathsf{T}F_{xz}Z_j+Z_i^\mathsf{T}F_{zx}X_j\right)
+\left(Z_i^\mathsf{T}F_{zz}Z_j\right)
+F_zH^z_{ij}.
$$

With $S=(WJ)^+W$ as in the single-stage sensitivity, the new parameter Hessian is

$$
H^x_{ij}=-SC_{ij}.
$$

Current-stage quote columns have zero direct parent derivatives. Incoming parent Hessians occupy the upstream quote block and are expanded with zero blocks whenever a new stage adds quotes. This recurrence composes every stage rather than applying the single-program formula to only the final market.

For instrument value $V(p)$, `chain_gamma` then evaluates

$$
H^V_{ij}=X_i^\mathsf{T}V_{pp}X_j+\sum_k\frac{\partial V}{\partial p_k}H^{p_k}_{ij},
$$

where $X$ is the full chain parameter/quote Jacobian. This includes mixed cross-stage gamma. `bump_and_revalue_chain_gamma` independently checks all ordered pairs with full chain re-solves. A three-stage FX fixture also verifies nonzero parent curvature reaching the third stage and checks chained second-order P&L contributions.

## Example: covered-interest parent dependency

For a pair with spot $S$, base discount factor $DF_{\mathrm{base}}$, and quote discount factor $DF_{\mathrm{quote}}$:

$$
F=S\frac{DF_{\mathrm{base}}}{DF_{\mathrm{quote}}}.
$$

So a USD discount parameter inferred from the forward satisfies

$$
DF_{\mathrm{quote}}=S\frac{DF_{\mathrm{base}}}{F},
$$

and, holding the other inputs fixed,

$$
\frac{\partial DF_{\mathrm{quote}}}{\partial S}=\frac{DF_{\mathrm{quote}}}{S}.
$$

The FX solver-chain tests recover spot and discount nodes to `1e-10`, check this parent sensitivity directly, and compare chain quote delta with independent full-chain revaluation within `0.1%`.

## Errors and conditioning

Invalid dimensions, duplicate identities, missing data, version mismatches, numerical-domain failures, and non-convergence return structured errors. SVD exposes rank and condition diagnostics; rank-deficient output must not be described as a unique calibration.

No elapsed-time stopping rule or platform-dependent parallel reduction is used.

## Validation and performance

- Synthetic single- and multi-builder truths recover parameters to `1e-10`.
- Bootstrap and global solves agree on exactly determined systems.
- Delta and all diagonal/off-diagonal gamma entries agree with full re-solve within `0.1%`.
- Upstream fixings survive into the final chained market; conflicting entries return errors.
- The FX chain runs natively and in a real WebAssembly runtime, including chained second-order gamma.
- A three-stage FX fixture verifies all 16 chain-gamma entries against independent full-chain re-solves within `0.1%`, nonzero cross-stage gamma, and every chained second-order P&L contribution.
- The measured 30-instrument local baseline is documented in [Performance](../performance.md), without extrapolating it to larger portfolios.

Relevant tests are in `crates/tenorquant-market/tests/calibration.rs`, `crates/tenorquant-fx/tests/chain.rs`, and `crates/tenorquant-analytics/tests/{risk,synthetic_builders,pnl_second_order}.rs`.
