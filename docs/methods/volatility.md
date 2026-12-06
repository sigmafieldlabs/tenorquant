# Volatility methods

This page defines the forward Black-76, shifted Black-76, Bachelier (normal), implied-volatility inversion, Hagan lognormal/shifted/normal SABR, natural SSVI, and strike/expiry surface conventions implemented in `tenorquant-market`. Expiries are supplied in volatility years; dates and calendars are not implicitly converted into a different time measure.

## Forward Black-76, shifted Black-76, and Bachelier

`VolatilityModel` selects between `Normal` (Bachelier), `Black76`, and `ShiftedBlack76 { shift }`. `forward_option_price` and `forward_option_vega` dispatch across all three conventions generically over `f64`, `Dual`, and `Dual2`.

### Black-76 and shifted Black-76

For forward $F$, strike $K$, non-negative shift $s$ ($s=0$ for standard Black-76), payment-currency discount factor $D>0$, annualised lognormal volatility $\sigma\ge 0$, and expiry $T\ge 0$, write $f=F+s>0$ and $k=K+s>0$:

$$
\begin{aligned}
d_1 &= \frac{\ln(f/k)+\tfrac{1}{2}\sigma^2T}{\sigma\sqrt{T}}, \\
d_2 &= d_1-\sigma\sqrt{T}.
\end{aligned}
$$

The call and put values are

$$
\begin{aligned}
C &= D\left[f\Phi(d_1)-k\Phi(d_2)\right], \\
P &= D\left[k\Phi(-d_2)-f\Phi(-d_1)\right],
\end{aligned}
$$

where $\Phi$ is the standard normal cumulative distribution function. Zero volatility or zero expiry returns discounted intrinsic value. Shifted forward $f$, shifted strike $k$, and discount factor $D$ must be strictly positive; negative-forward models are never substituted implicitly unless an explicit `ShiftedBlack76` or `Normal` model is chosen.

### Bachelier (normal) model

For arbitrary finite signed forward $F\in\mathbb{R}$, strike $K\in\mathbb{R}$, discount factor $D>0$, normal volatility $\sigma_N\ge 0$, and expiry $T\ge 0$, define $\omega=1$ for a call and $\omega=-1$ for a put, with $d=\omega(F-K)/(\sigma_N\sqrt{T})$:

$$
V_{\mathrm{N}} = D\left[\omega(F-K)\Phi(d)+\sigma_N\sqrt{T}\,\phi(d)\right],
$$

where $\phi$ is the standard normal probability density function. Put–call parity $C-P=D(F-K)$ holds across positive, zero, and negative rates.

### Implied-volatility inversion

`bachelier_implied_volatility`, `black_implied_volatility`, and `shifted_black_implied_volatility` bracket the target price against no-arbitrage bounds using Brent root-finding and polish the root with two analytical vega Newton steps. `forward_implied_volatility<T>` lifts the `f64` root through two analytical Newton iterations in `T`, propagating exact implicit-function gradients (`Dual`) and Hessians (`Dual2`) without finite differences.

## Hagan lognormal, shifted, and normal SABR

`SabrParameters<T>` contains $\alpha>0$, fixed $\beta\in[0,1]$, $\rho\in(-1,1)$, and $\nu\ge 0$. For displaced rates $f=F+s>0$ and $k=K+s>0$ ($s\ge 0$), define

$$
z=\frac{\nu}{\alpha}(fk)^{(1-\beta)/2}\ln(f/k),
$$

and

$$
x(z)=\ln\left(\frac{\sqrt{1-2\rho z+z^2}+z-\rho}{1-\rho}\right).
$$

With $\gamma=(1-\beta)^2\ln^2(f/k)$, the shifted-lognormal expansion's denominator and time correction are

$$
D(f,k)=(fk)^{(1-\beta)/2}\left(1+\frac{\gamma}{24}+\frac{\gamma^2}{1920}\right),
$$

$$
\mathcal{C}_{\mathrm{LN}}=\frac{(1-\beta)^2}{24}\frac{\alpha^2}{(fk)^{1-\beta}}
+\frac{\beta\rho\nu\alpha}{4(fk)^{(1-\beta)/2}}
+\frac{2-3\rho^2}{24}\nu^2.
$$

`shifted_sabr_volatility` (`sabr_volatility` when $s=0$) returns

$$
\sigma_{\mathrm{SABR}}(F,K,T)
=\frac{\alpha}{D(f,k)}\frac{z}{x(z)}\left(1+\mathcal{C}_{\mathrm{LN}}T\right).
$$

`sabr_normal_volatility` returns Hagan's normal (Bachelier) volatility $\sigma_N(F,K,T)$:

- For $\beta=0$, the exact normal-backbone formula uses $z=(\nu/\alpha)(F-K)$ (independent of $s$ and valid for arbitrary signed $F,K\in\mathbb{R}$):

$$
\sigma_N(F,K,T)=\alpha\frac{z}{x(z)}\left(1+\frac{2-3\rho^2}{24}\nu^2T\right).
$$

- For $\beta\in(0,1]$ with $f=F+s>0$ and $k=K+s>0$:

$$
\sigma_N(F,K,T)=\alpha(fk)^{\beta/2}
\frac{1+\frac{1}{24}\ln^2(f/k)+\frac{1}{1920}\ln^4(f/k)}{1+\frac{(1-\beta)^2}{24}\ln^2(f/k)+\frac{(1-\beta)^4}{1920}\ln^4(f/k)}
\frac{z}{x(z)}\left(1+\mathcal{C}_N T\right),
$$

where

$$
\mathcal{C}_N=-\frac{\beta(2-\beta)}{24}\frac{\alpha^2}{(fk)^{1-\beta}}
+\frac{\beta\rho\nu\alpha}{4(fk)^{(1-\beta)/2}}
+\frac{2-3\rho^2}{24}\nu^2.
$$

For $|z|\leq 10^{-8}$, both expansions use the smooth Taylor branch

$$
\frac{z}{x(z)}\approx 1-\frac{1}{2}\rho z-\frac{3\rho^2-2}{12}z^2.
$$

The denominator $1-\rho$ remains an AD expression; converting it to an ordinary value would discard the correlation derivative. The model validator rejects $|\rho|\geq 1$.

`calibrate_sabr` and `calibrate_normal_sabr` hold $\beta$ (and shift $s$) fixed and fit $\alpha,\rho,\nu$ by least squares over lognormal or normal volatility residuals. Their default numerical domain is $|\rho|<0.999$, enforced via $\rho=\rho_{\max}\tanh(u)$ (`calibrate_sabr_with_options` / `calibrate_normal_sabr_with_options`). Hagan's asymptotic expansion can still produce negative Breeden–Litzenberger densities in extreme low-strike, high-$\nu$, long-expiry wings; see [Rates options](rates-options.md) for cube butterfly-convexity checks.

## Natural SSVI

For fixed $\theta>0$, $\rho\in(-1,1)$, $\phi>0$, and log-moneyness $k=\ln(K/F)$,

$$
w(k)=\frac{\theta}{2}\left[1+\rho\phi k+\sqrt{(\phi k+\rho)^2+1-\rho^2}\right].
$$

`ssvi_total_variance` returns $w(k)$, not implied volatility. A smile at expiry $T$ uses

$$
\sigma(k,T)=\sqrt{\frac{w(k)}{T}}.
$$

`calibrate_ssvi` fits $\rho,\phi$ for fixed $\theta$ against total-variance residuals. Tests use an independent formula fixture and synthetic recovery.

## Surfaces and cubes

`VolatilitySurface<T>` stores ascending positive expiry and strike grids with `values[expiry_index][strike_index]`. Lookup is bilinear in expiry and strike and rejects extrapolation outside the grid. For total variance

$$
\mathcal{V}(K,T)=T\,\sigma^2(K,T),
$$

`validate_calendar_arbitrage` requires $\mathcal{V}(K,T_2)\geq\mathcal{V}(K,T_1)$ whenever $T_2>T_1$, within an absolute increment tolerance of $10^{-12}$. This check is a diagnostic, not a proof of butterfly or full static-arbitrage freedom.

`VolatilityCube<T>` maps typed underlying identifiers to surfaces through the immutable market extension store. All interpolation preserves the scalar's AD coefficients.

## Validation and limitations

- `crates/tenorquant-market/tests/volatility.rs` contains the QuantLib, formula, calibration, AD, surface, and invalid-input tests.
- `crates/tenorquant-market/tests/data/volatility.json` records the pinned reference inputs and outputs; its generator is `scripts/reference/volatility.py`.
- The Black and SABR references use QuantLib-Python 1.44. SSVI references are generated from the displayed natural-SSVI formula independently of the Rust implementation.
- Surface interpolation is deliberately simple and local. It does not assert that bilinear volatility is globally arbitrage-free, and it does not implement sticky-delta or sticky-moneyness dynamics.
- Calibration identifiability, weights, quote units, and the choice of model remain user inputs. A small objective alone is not evidence that the selected model is appropriate. Repeated full SVD steps also need benchmarking on larger surfaces and cubes, with QR/thin-decomposition alternatives considered before large-scale production use.

References: Hagan et al., *Managing Smile Risk*; Gatheral and Jacquier, *Arbitrage-free SVI volatility surfaces*; QuantLib's SABR implementation, exercised through the pinned QuantLib-Python 1.44 fixture.
