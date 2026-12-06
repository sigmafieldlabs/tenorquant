# Rates options and CMS replication

This page defines the swaption volatility cubes, caplet surfaces, caplet stripping, European swaptions, caps/floors, listed futures options, and static-replication constant-maturity swap (CMS) products implemented in `tenorquant-rates`.

## Volatility cubes and caplet surfaces

### Swaption cubes

`SwaptionCube<T>` is stored in `Market<T>` under `SWAPTION_CUBES_ID` (`"RATES.SWAPTION_CUBES"`), keyed by swap `ConventionId`. Three representations are supported under `VolatilityModel` (`Normal`, `Black76`, or `ShiftedBlack76`):

1. **ATM 2D grids (`SwaptionCube::new_atm`):** pillars $(T_i,\tau_j)$ interpolate linearly in volatility along swap tenor $\tau$ and linearly in total variance $w(T,\tau)=T\,\sigma^2(T,\tau)$ along option expiry $T$, clamped flat in volatility outside the pillar range.
2. **SABR smile grids (`SwaptionCube::new_sabr`):** each $(T_i,\tau_j)$ node stores `SabrParameters<T>` with shift $s\ge 0$. Surrounding nodes evaluate `sabr_normal_volatility` (under `Normal`) or `shifted_sabr_volatility` (under `Black76` / `ShiftedBlack76`) at $(F,K,T_i)$ before interpolating linearly in swap tenor and linearly in total variance along expiry.
3. **Strike-offset 3D cubes (`SwaptionCube::new_strike_offsets`):** interpolates linearly in $(K-F)$ at each $(T_i,\tau_j)$ slice before tenor/variance interpolation.

`SwaptionAtmCubeBuilder` and `SwaptionSabrCubeBuilder` implement `MarketObjectBuilder<T>` so swaption cubes participate directly in `SolverProgram` and multi-stage `SolverChain` AD risk. `SwaptionCube::validate_arbitrage` checks both calendar total-variance monotonicity and discrete Breeden–Litzenberger call-price convexity ($\partial^2 C/\partial K^2\ge 0$), flagging negative Hagan densities in extreme low-strike, long-expiry wings.

### Caplet surfaces and stripping

`CapletSurface<T>` is stored under `CAPLET_SURFACES_ID` (`"RATES.CAPLET_SURFACES"`), keyed by `IndexId`. It supports flat-strike optionlet curves (`strikes == None`) and signed-strike 2D grids, interpolating linearly across strike and linearly in total variance across expiry.

`strip_caplet_volatilities` sequentially bootstraps optionlet volatilities at the final active optionlet expiry of each ordered `TermCapQuote` using Brent root-finding, reproducing every benchmark cap/floor price within $10^{-11}$ implied-volatility units. `strip_smooth_caplet_volatilities` adds a second-difference penalty $\sqrt{\lambda}\,(\sigma_{i-1}-2\sigma_i+\sigma_{i+1})$ solved by Levenberg–Marquardt over positive log-volatilities.

## European swaptions and settlement measures

`Swaption` prices a European payer (call on par swap rate $S$) or receiver (put on $S$) option on a forward-starting `Ois` swap with strike `SwaptionStrike` (`Absolute(K)`, `Atm`, or `RelativeToAtm(dK)`):

$$
V = \mathrm{sign}\cdot A\cdot \mathrm{Opt}_{\mathrm{model}}\bigl(S, K, \sigma(T_{\mathrm{exp}},\tau,S,K), T_{\mathrm{exp}}\bigr),
$$

where the discounted settlement annuity $A$ depends on `SwaptionSettlement` (ISDA 2006 / 2021 Definitions):

- **`Physical`:** physical entry into the forward-starting swap; $A=\sum_{j=1}^m N_j\alpha_j D(t_0,p_j)$ discounted on the collateral curve.
- **`CollateralizedCashPrice { settlement_lag_days }`:** ISDA 2021 collateralized cash price settled on $t_{\mathrm{settle}}$ (validating non-negative business-day lag on the payment calendar) and discounted on the collateral OIS curve, yielding the same collateral-curve annuity $\sum_{j=1}^m N_j\alpha_j D(t_0,p_j)$.
- **`ParYieldCurve { settlement_lag_days }`:** legacy ISDA 2006 par-yield-curve cash settlement on $t_{\mathrm{settle}}$ with fixed-leg frequency $f$:

$$
A_{\mathrm{ParYield}}(S)=D(t_0,t_{\mathrm{settle}})\sum_{j=1}^m N_j\alpha_j\left(1+\frac{S}{f}\right)^{-f\,\tau_{\mathrm{fix}}(t_{\mathrm{eff}},\,p_j)}.
$$

Because $A_{\mathrm{ParYield}}(S)$ is evaluated in scalar `T`, `Dual` and `Dual2` automatically include annuity-slope ($\partial A/\partial S$) and annuity-convexity ($\partial^2 A/\partial S^2$) terms in rate delta, gamma, and rate-volatility cross-gamma.

`SwaptionStrategy` packages `straddle`, `strangle`, and `risk_reversal` legs. `swaption_bucket_vega` and `sabr_parameter_risk` compute exact `Dual` pillar sensitivities, while `Swaption::bartlett_delta` computes Bartlett's (2006) SABR-consistent delta:

$$
\Delta_{\mathrm{Bartlett}}
=\left.\frac{\partial V}{\partial S}\right|_{\alpha,\rho,\nu}
+\left.\frac{\partial V}{\partial \alpha}\right|_{S,\rho,\nu}\frac{\rho\nu}{(S+s)^\beta}.
$$

## Caps, floors, RFR in-arrears caplets, and listed futures options

`CapFloor` values caps, floors, and collars under two observation conventions:

- **`CapletObservation::InAdvance { skip_first_period }`:** forward-looking IBOR or term-rate caplets with variance accruing to the period fixing date (`t_fix`).
- **`CapletObservation::InArrearsRfr { fixing }`:** backward-looking compounded/averaged RFR caplets following Lyashenko and Mercurio (2019). Because daily fixings accrue volatility linearly across $[T_s,T_e]$ ($\tau=T_e-T_s$), the effective variance time is

$$
T_{\mathrm{eff}}(t)=
\begin{cases}
(T_s-t)+\tfrac{1}{3}\tau, & t\le T_s, \\[4pt]
\dfrac{(T_e-t)^3}{3\tau^2}, & T_s<t<T_e, \\[6pt]
0, & t\ge T_e.
\end{cases}
$$

`StirFutureOption` maps a call (put) on listed STIR futures price $P=100(1-R)$ at strike $K_P$ to a floorlet (caplet) on implied rate $R$ at strike $K_R=1-K_P/100$, supporting `DiscountedUpfront` and `FuturesMargined` (`DF = 1`) conventions. `BondFutureOption` prices European (closed-form Black-76) and American (`FuturesExerciseStyle::American { tree_steps }`, zero-drift Cox–Ross–Rubinstein futures binomial tree) options on `BondFuture::fair_futures_price`.

## CMS swaps, caps, and floors by static replication

`CmsCoupon` implements Hagan (2003) static swaption replication using the standard yield-annuity ratio (`GFunctionFactory::Standard`, zero mean reversion). For a reference swap with $n$ fixed periods at frequency $q$ and Act/365F payment delay $\delta=q\,\tau_{365}(t_{\mathrm{eff}},t_{\mathrm{pay}})$, define $u(x)=1+x/q$:

$$
G(x)=\frac{u(x)^{-\delta}}{\sum_{j=1}^n \frac{1}{q}u(x)^{-j}},
\qquad
h(K)=\frac{G(K)}{G(F)},
$$

with exact analytical derivatives $G'(x),G''(x)$ in scalar `T`. Given explicit `CmsReplicationConfig { lower_strike, upper_strike, quadrature_intervals }`, the payment-measure expected swap rate is

$$
\mathbb{E}^{\mathbb{Q}_p}[S_T]
=F
+\int_{K_{\min}}^{F}\bigl[2h'(K)+(K-F)h''(K)\bigr]\hat{P}(K)\,\mathrm{d}K
+\int_{F}^{K_{\max}}\bigl[2h'(K)+(K-F)h''(K)\bigr]\hat{C}(K)\,\mathrm{d}K,
$$

where $\hat{C}(K)$ and $\hat{P}(K)$ are undiscounted (`DF = 1`) payer and receiver swaptions queried from `SwaptionCube<T>`. Both wings use composite Simpson quadrature with nodes affine in $F\in T$ ($K_i(F)=K_{\min}+\frac{i}{M}(F-K_{\min})$ and $K_i(F)=F+\frac{i}{M}(K_{\max}-F)$) so `Dual` and `Dual2` differentiate the moving ATM split point with exact Leibniz boundary terms.

Out-of-the-money CMS caplets ($K_*\ge F$) and floorlets ($K_*\le F$) integrate OTM swaptions directly:

$$
\begin{aligned}
\mathrm{Caplet}_{\mathrm{OTM}}(K_*) &= h(K_*)\hat{C}(K_*)+\int_{K_*}^{K_{\max}}\bigl[2h'(K)+(K-K_*)h''(K)\bigr]\hat{C}(K)\,\mathrm{d}K, \\
\mathrm{Floorlet}_{\mathrm{OTM}}(K_*) &= h(K_*)\hat{P}(K_*)+\int_{K_{\min}}^{K_*}\bigl[-2h'(K)+(K_*-K)h''(K)\bigr]\hat{P}(K)\,\mathrm{d}K.
\end{aligned}
$$

In-the-money CMS caplets and floorlets are evaluated via OTM put–call parity ($\mathrm{Caplet}(K_*)-\mathrm{Floorlet}(K_*)=\mathbb{E}^{\mathbb{Q}_p}[S_T]-K_*$), avoiding the parity-leakage truncation error caused by integrating ITM options over a finite strike cut-off. `CmsLeg`, `CmsSwap`, and `CmsCapFloor` assemble multi-period CMS swaps and options.

## Validation and limitations

- `crates/tenorquant-rates/tests/options.rs` and `crates/tenorquant-rates/tests/data/rates_options.json` (`scripts/reference/rates_options.py --check`) cross-check Bachelier, shifted Black-76, normal/shifted SABR, physical/collateralized-cash/par-yield swaptions, term caps/floors, and CMS swaplets and OTM caplets/floorlets against QuantLib-Python 1.44, alongside real-WASM runtime checks in `bindings/wasm/tests/rates_options.rs`.
- `CmsCoupon` uses the single-factor zero-mean-reversion standard yield-annuity ratio $G(S)$; multi-curve exact $G$-functions, nonzero mean-reversion TSR parameters, Bermudan swaptions, and correlated CMS spread options belong to later short-rate/Cheyette model scope (`RT07`/`RT08`).

References: Hagan (2003), *Convexity Conundrums: Pricing CMS Swaps, Caps, and Floors*; Lyashenko and Mercurio (2019), *Looking Forward to Backward-Looking Rates*; Bartlett (2006), *Hedging Under SABR Model*; ISDA 2006 and 2021 Interest Rate Derivatives Definitions.
