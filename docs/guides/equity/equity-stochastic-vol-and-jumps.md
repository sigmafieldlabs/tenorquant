---
description: Model dynamic equity skew and smile convexity with Heston stochastic volatility and Merton jump-diffusion, understand the Feller condition and Little Heston Trap, and benchmark COS Fourier, Carr-Madan FFT, PDE, and Sobol quasi-Monte Carlo engines.
numbers: [1, 2, 3, 20.74, 20.9, 30.0, 200, 300]
---

# Model equity stochastic vol and jumps

A calibrated `SSVI` surface from the previous chapter pins down today's static implied volatility
$\sigma_{\text{imp}}(K, T)$ for every European call and put. By Breeden–Litzenberger (1978), that
fixes the **marginal** risk-neutral distribution of $S_T$ at each maturity $T$ — which is all you
ever need to value a static portfolio of single-expiry European options.

The moment a client asks for a **forward-starting option**, a **path-monitored barrier**, or a
**volatility-sensitive structured payoff**, static marginal distributions are no longer enough: two
models can match today's `1Y` vanilla smile to the penny while implying wildly different **forward
smiles** $\sigma_{\text{imp}}(K, T_2 \mid S_{T_1}, v_{T_1})$ six months from now! Modelling joint
spot-and-volatility dynamics requires **stochastic volatility** (`EquityHeston`) and **jump-
diffusion** (`MertonJumpDiffusion`).

## Heston (1993) stochastic volatility and endogenous crash skew

In the **Heston (1993)** model (`"type": "equity_heston"` on `ModelTemplate`), spot equity $S_t$
evolves alongside a mean-reverting Cox–Ingersoll–Ross (`CIR`) instantaneous variance process $v_t$
([stochastic-volatility methods](../../methods/models-engines-and-payoffs.md)):

$$\frac{\mathrm{d}S_t}{S_t} = (r - q - b)\,\mathrm{d}t + \sqrt{v_t}\,\mathrm{d}W_t^S$$

$$\mathrm{d}v_t = \kappa(\theta - v_t)\,\mathrm{d}t + \xi\sqrt{v_t}\,\mathrm{d}W_t^v, \qquad \mathrm{d}W_t^S\,\mathrm{d}W_t^v = \rho\,\mathrm{d}t$$

Every parameter maps directly to an observable feature of the equity volatility surface:

- **Initial vs long-run variance ($v_0, \theta$) and mean reversion ($\kappa > 0$):** Control the ATM
  volatility term structure; $\sqrt{v_0}$ sets short-dated ATM vol while $\sqrt{\theta}$ anchors
  long-dated ATM vol, decaying exponentially at speed $\kappa$.
- **Vol-of-vol ($\xi > 0$):** Injects kurtosis (fat tails) into log-returns, lifting **both** OTM put
  and OTM call wings (**smile convexity / butterfly**).
- **Spot–variance leverage correlation ($\rho \in (-1, 1)$):** Controls **skew slope**. On equity
  indices, $\rho$ typically calibrates between `-0.65` and `-0.85`: when `SPX` drops ($\mathrm{d}W_t^S
  < 0$), instantaneous variance $v_t$ surges ($\mathrm{d}W_t^v > 0$), fattening the left crash tail
  while thinning the right rally tail!

> [!WARNING]
> **The Feller condition ($2\kappa\theta > \xi^2$) and the "Little Heston Trap":** Analytically, $v_t$
> stays strictly positive ($v_t > 0$ a.s.) if and only if $2\kappa\theta > \xi^2$. In real equity
> markets, steep short-dated smile curvature often calibrates $\xi$ high enough to **violate**
> $2\kappa\theta > \xi^2$ (`v_t` touches zero and reflects). In Monte Carlo, naive Euler steps can
> push $v_t < 0$ unless full-truncation / reflection schemes are applied; in Fourier engines, the
> original Heston (1993) characteristic function suffers complex-logarithm branch-cut discontinuities
> at long maturities unless formulated via the **Albrecher–Mayer–Schoutens–Tistaert (2007) "Little
> Heston Trap"** representation implemented in TenorQuant.

Run the script below to value `10`-contract (`$1,000/pt`) monthly-stepped `SPX` OTM crash puts
(`K = 5200`) and OTM upside calls (`K = 6800`) via `Trade.structured` (`payoff_dsl` + scrambled Sobol
quasi-Monte Carlo) across flat `20%` `EquityBlackScholes`, zero-correlation `EquityHeston`
($\rho = 0$), and skewed `EquityHeston` ($\rho = -0.75$):

[heston-vs-bsm-skew.py](../../examples/equity-stochastic-vol-and-jumps/heston-vs-bsm-skew.py)

Inspect how turning on $\rho = -0.75$ tilts the wings in opposite directions while preserving AAD:

- **Endogenous negative skew (`+20.9%` put lift, `-30.0%` call discount):** Relative to `20%`-vol
  `BSM` (`v_0 = \theta = 0.04`), setting $\rho = -0.75$ lifts the `5200` crash put from
  `138,049.93 USD` to **`166,910.30 USD`** (`+$28,860`) while compressing the `6800` upside call
  from `213,185.48 USD` down to **`149,291.21 USD`** (`-$63,894`)!
- **Pathwise AAD sensitivities:** Differentiating through all `4,096` Sobol paths exposes
  `EQ.SPOT:SPX = -$0.02/bp` (`-$200` per `+1` `SPX` point, or `-0.20` delta across `1,000` units) and
  `USD.SOFR.OIS:1Y = -$103/bp` put rho.

## Why short-dated crash wings need jumps (Merton / Bates)

Pure diffusive stochastic volatility has one structural blind spot: over a very short horizon
$\Delta t \to 0$ (`1W` to `1M` expiries), continuous Brownian variance $v_t$ simply does not have
enough time to diffuse from `16%` to `45%` before the option expires! Real equity markets can gap
down `-8%` overnight on geopolitical or macro shocks.

**Merton (1976)** augments diffusion with a compound Poisson jump process $N_t$ (intensity $\lambda$
jumps/year) and lognormal jump sizes $\ln(1 + J) \sim \mathcal{N}(\mu_J, \sigma_J^2)$, compensated by
$\bar{k} = e^{\mu_J + \frac{1}{2}\sigma_J^2} - 1$ so discounted spot remains a martingale
([jump-diffusion methods](../../methods/equity-commodity-and-strategies.md)):

$$\frac{\mathrm{d}S_t}{S_{t^-}} = (r - q - \lambda \bar{k})\,\mathrm{d}t + \sigma\,\mathrm{d}W_t + J\,\mathrm{d}N_t$$

Combining Heston stochastic variance (anchoring medium- and long-term skew) with Merton jumps
(anchoring explosive `1W`–`3M` crash wings) yields the **Bates (1996)** model.

## Benchmarking Fourier (`COS`, `Carr–Madan`), PDE, Tree, and `Sobol` engines

Because Heston and Merton both admit closed-form log-price characteristic functions
$\phi_T(u) = \mathbb{E}[e^{\mathrm{i} u \ln S_T}]$, European options price in microseconds via
**Fang–Oosterlee (2008) Fourier-Cosine (`COS`)** series or **Carr–Madan (1999) damped FFT**, which
serve as machine-precision benchmarks for validating PDE, lattice, and Monte Carlo engines:

[engine-convergence-report.py](../../examples/equity-stochastic-vol-and-jumps/engine-convergence-report.py)

Study three essential numerical lessons across the three printed convergence tables:

- **`Sobol` QMC vs pseudo-random `Pcg64` (`300x` error reduction on `BSM`):** Against exact
  Black–Scholes (`164.0081`), `COS (N=128)` and `Carr-Madan (N=512)` match to **`0.0000`** (`4`
  decimal places), while scrambled `Sobol + Bridge` with `4,096` paths lands within **`-0.0196`** —
  `300x` closer than `8,192` pseudo-random `Pcg64` paths (`-5.9887`)!
- **Fourier duality & time-discretization discipline on `Heston`:** On the `1Y` `5300` Heston put,
  `COS` (`184.7476`) and `Carr-Madan` (`184.7477`) agree to **`+0.0001`** (`+20.74` index points
  above flat `20%` `BSM`!). Notice why single-date terminal MC (`160.28` / `163.99`) understates
  Heston skew unless intermediate variance sub-steps are scheduled (as we did with monthly `event`
  dates in `heston-vs-bsm-skew.py`!).
- **Short-dated `3M` crash-jump tail (`46.2957`):** Adding `0.80` jumps/yr with `-8%` mean jump
  size (`12%` jump std) on top of `16%` diffusive vol prices the `3M` `5300` crash put at
  **`46.2957`** (`COS`) and **`46.2958`** (`Carr-Madan`) — over `4x` a pure `16%` diffusive `3M` put!

## Try it live — Day-1 desk drills

1. **Flip equity crash skew into commodity-style call skew:** In `heston-vs-bsm-skew.py`, flip
   `"rho": -0.75` to `"rho": +0.75` on `hes_neg` and watch the `6800` upside call surge above `BSM`
   while the `5200` downside put drops below `BSM`!
2. **Switch off crash jumps in `3M` Merton:** In `engine-convergence-report.py`, set
   `"jump_intensity": 0.0` on `merton_rep` and observe the `3M` `5300` put collapse from `46.2957`
   down to pure `16%`-vol Black–Scholes (`~11.16`).
