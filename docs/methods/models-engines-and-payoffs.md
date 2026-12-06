# Models, shared engines, payoffs, and reverse-mode AD

This page defines the Phase P4 numerical contracts across `tenorquant-core`, `tenorquant-market`, `tenorquant-pricing`, `tenorquant-analytics`, `tenorquant-rates`, `tenorquant-fx`, and `tenorquant-api`.

## Reverse-mode `Adjoint` and `DenseDual` (`CO03`)

`Real` is implemented by five scalars: `f64`, sparse forward `Dual`, second-order `Dual2`, contiguous forward `DenseDual`, and reverse-mode `Adjoint`.

- **`Adjoint` and `AdjointTape`:** `Adjoint` is a 24-byte `Copy` handle `(value, node, tape_id)` recording binary/unary partial weights $(w_{\text{lhs}}, w_{\text{rhs}})$ onto an arena-allocated `AdjointTape` scoped by RAII `TapeScope`.
- **Monte Carlo checkpointing:** For $M$ simulated paths of a path-dependent payoff $V = \frac{1}{M}\sum_{m=1}^M g_m(\theta)$, calling `checkpoint()` before path $m$ and `accumulate_and_rewind(cp, g_m)` after path $m$ accumulates $\nabla_\theta g_m$ and rewinds the arena cursor so peak tape memory is $O(1)$ in path count $M$.
- **Implicit calibration VJP:** Given parameter sensitivity $S = \partial \theta^* / \partial q$ from SVD solver sensitivity, reverse-mode quote delta evaluates in one reverse sweep via

$$
\nabla_q V = (\nabla_\theta V)^\top S.
$$

## Arbitrage-free SABR and smile dynamics (`MK04`)

`ArbitrageFreeSabr` solves the Hagan, Kumar, Lesniewski & Woodward (2014) 1D Fokker–Planck partial differential equation in finite-volume conservation form on $[F_{\min}, F_{\max}]$ with absorbing boundary flux accumulation, guaranteeing interior probability density $Q_j \ge 0$ and convex call prices across strikes even under high vol-of-vol $\nu$.

`SmileDynamics` distinguishes three market-move conventions around base forward $F_0$:
- `StickyStrike`: $\sigma(K; F) = \sigma_0(K)$;
- `StickyMoneyness`: $\sigma(K; F) = \sigma_0(K + F_0 - F)$ (additive spread invariance);
- `StickyDelta`: $\sigma(K; F) = \sigma_0(K \cdot F_0 / F)$ (proportional log-moneyness invariance preserving Black $d_1$).

## Causal payoff language and indicator smoothing (`PR02`)

`Payoff` (`schema/payoff.schema.json`) is a loop-free chronological list of `PayoffEvent` blocks (`let`, `set_state`, `pay`, `if`, `terminate`). `analyse_payoff` enforces causal observation (`observe.date <= decision_date`) and non-retroactive settlement (`payment_date >= decision_date`).

When `SmoothingConfig { half_width: eps }` is active ($\varepsilon > 0$), discontinuous comparisons $x \ge 0$ are replaced by the $C^1$ cubic Hermite ramp

$$
H_\varepsilon(x) = \begin{cases}
0, & x \le -\varepsilon, \\
\frac{1}{2} + \frac{3}{4} u - \frac{1}{4} u^3, & u = x / \varepsilon \in (-1, 1), \\
1, & x \ge +\varepsilon,
\end{cases}
$$

blending `If` branches and `Terminate` survival weights `alive_weight` smoothly for pathwise `Adjoint` differentiation.

## Shared numerical engines (`PR03`)

- **Fourier:** `CosEngine` (Fang & Oosterlee 2008 cosine series) and `CarrMadanEngine` (damped FFT/Simpson integral).
- **Lattice & PDE:** `TrinomialTreeEngine`, 1D Crank–Nicolson / Rannacher `Pde1DEngine` (with 4-point Gauss–Legendre terminal cell averaging for smooth strike-kink sensitivities), and 2D Hundsdorfer–Verwer ADI `Pde2DEngine`.
- **Monte Carlo:** `MonteCarloEngine` supporting `Pcg64` (`for_path` jump-ahead), 64-D Joe–Kuo `SobolGenerator` + `BrownianBridge`, antithetic variates, two-pass Longstaff–Schwartz (`Lsmc`) regression (`Monomial`, `Laguerre`, `WeightedLaguerre`), and checkpointed `Adjoint` Greeks.

## Rates, inflation, and FX models (`RT05`, `RT07`, `RT08`, `FX04`, `FX05`)

- **Rates (`RT07`, `RT08`):** 1-factor `HullWhite1F` (exact $T^*$-forward MC, Arrow–Debreu trinomial tree, 1D PDE, Jamshidian swaption), 2-factor `G2PlusPlus` (Gauss–Hermite swaption quadrature, 2D ADI PDE, correlated $T^*$-forward MC), 2D Markovian HJM `CheyetteModel`, `ForwardMarketModel`, `BermudanSwaption`, `CallableSwap`, `CallableBond`, `CmsSpreadOption`, `RangeAccrualTemplate`, `SnowballTemplate`, and `TargetRedemptionNoteTemplate`.
- **Inflation (`RT05`):** `ZeroCouponInflationCapFloor`, `YoYInflationCapFloor`, and 3-factor `JarrowYildirimModel` with analytical YoY convexity adjustment and log-ratio variance.
- **FX (`FX04`, `FX05`):** `GarmanKohlhagenModel`, Gatheral total-variance `DupireLocalVol`, Little-Heston-Trap `HestonModel`, `LocalStochasticVol`, `FxBarrierOption` (Reiner–Rubinstein + Broadie–Glasserman–Kou discrete shift $\beta_1 \approx 0.5826$), `FxTouchOption` (`OneTouch`, `NoTouch`, `DoubleNoTouch`, `DoubleOneTouch`), `DualCurrencyInvestment` (`Note`), `FxAccumulatorTemplate`, `FxTarfTemplate`, `FxPivotTemplate`, and `FxKikoTemplate`.

## Validation summary

Independent QuantLib 1.44 reference generators (`scripts/reference/advanced_volatility.py`, `rates_models.py`, `inflation_p4.py`, `fx_models_p4.py`) verify Jamshidian and G2++ swaptions, Bermudan swaptions across Tree/PDE1D/PDE2D/LSMC, ZCIIS/YoY caps and Jarrow–Yildirim YoY convexity, Heston COS/Carr–Madan/2D-ADI barrier prices, and all 8 Reiner–Rubinstein single barriers plus single/double touch options.
