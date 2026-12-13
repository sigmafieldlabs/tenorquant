---
description: Understand TenorQuant's strict separation of Product, Model, and Engine, benchmark COS Fourier, Carr-Madan FFT, Trinomial Trees, Rannacher PDEs, and Sobol QMC, and hot-swap solvers via PricingSetup.
numbers: [1, 2, 3, 5.8, 6]
---

# Shared numerical engines

In legacy quantitative libraries, products, stochastic models, and numerical solvers are often fused
together into monolithic classes (`HestonMonteCarloBarrierPricer`, `HullWhiteTreeSwaptionPricer`).
Whenever a model-validation team asks *"Does your Bermudan swaption tree agree with a 1D Crank–
Nicolson PDE and Longstaff–Schwartz Monte Carlo under the exact same Hull–White calibration?"*,
quants end up comparing three separate code paths with subtle convention discrepancies.

TenorQuant enforces a **strict three-way separation (`ADR-0021`)** governed by an explicit,
versioned **`PricingSetup`**:

$$\underbrace{\text{Product / Payoff}}_{\text{Contractual cashflows}} \quad \times \quad \underbrace{\text{Model }\mathcal{M}\langle T \rangle}_{\text{Stochastic dynamics}} \quad \times \quad \underbrace{\text{Engine }\mathcal{E}}_{\text{Numerical solver}} \quad \xrightarrow{\text{PricingSetup}} \quad \text{PV} + \text{AAD Greeks}$$

No silent engine fallbacks exist: `PricingSetup` maps each `product_category` (with optional per-
`trade_id` overrides) to a named `ModelId` and an explicit `EngineSpec`.

## When to deploy each of TenorQuant's 6 numerical engines

| `EngineSpec` | Mathematical Method | Complexity & Sweet Spot |
| --- | --- | --- |
| `ClosedForm` | Exact analytical Black / Bachelier / Reiner–Rubinstein / Kirk / Gaussian-copula integrals | Microseconds; vanillas, continuous barriers, digitals, quantos |
| `Cos` | Fang–Oosterlee Fourier-cosine expansion of the characteristic function $\phi(u)$ (`N=128`) | Exponential convergence in $N$; Heston, Merton jump-diffusion vanillas |
| `CarrMadan` | Damped log-strike Fast Fourier Transform (`FFT`, `N=512`, $\alpha = 1.5$) | Prices an entire strike slice simultaneously from $\phi(u)$ |
| `TrinomialTree` | Recombining backward-induction lattice (`HullWhite1F`, discrete-dividend equity) | Fast early-exercise (`American` / `Bermudan`) in `1` factor |
| `Pde1D` / `Pde2D` | Crank–Nicolson finite differences + **Rannacher** half-step implicit damping (`ADI` in 2D) | Eliminates digital/strike kink oscillations; barriers, callables, local-vol |
| `MonteCarlo` | `Pcg64` or Owen-scrambled **`Sobol` + Brownian Bridge** + **Longstaff–Schwartz (`LSMC`)** | Scales to high-dimensional baskets, path-dependent `TARF`s, `Payoff DSL` |

### Why Fourier (`COS` vs `Carr–Madan`) and `Sobol + Bridge` matter

For affine models like Heston or Merton Jump-Diffusion, the risk-neutral density $f(y \mid x)$ has
no closed form, *but* its **characteristic function** $\phi(u) = \mathbb{E}[\text{e}^{\text{i}u \ln S_T}]$
is known analytically! **Fang–Oosterlee `COS`** reconstructs the density on $[a, b]$ via cosine
series coefficients $F_k = \frac{2}{b-a}\operatorname{Re}\!\bigl\{\phi(\frac{k\pi}{b-a})\text{e}^{-\text{i}k\pi\frac{a}{b-a}}\bigr\}$, converging to `4+` decimal places in just `128` terms!

Meanwhile, in Monte Carlo, replacing pseudo-random `Pcg64` draws ($O(M^{-1/2})$ convergence) with
**low-discrepancy Sobol sequences paired with Brownian-bridge path construction** concentrates the
leading Sobol dimensions on the coarsest terminal and mid-life shocks first — slashing integration
error by `5x` at half the path count!

Verify all four Heston engines side by side on a 1-year `95`-strike crash put (`spot = 100`,
$\xi = 0.42$, $\rho = -0.70$):

[fourier-tree-pde-mc-benchmark.py](../../examples/shared-numerical-engines/fourier-tree-pde-mc-benchmark.py)

Look at the convergence table:

- **Machine-level Fourier cross-check (`5.1026` vs `5.1026`):** `COS Fourier (N=128)` and
  `Carr-Madan FFT (N=512)` agree to four decimal places (`0.0000` diff!), giving model validators an
  airtight semi-analytical benchmark.
- **Quasi-Monte Carlo variance reduction (`+0.0095` vs `−0.0552`):** `4,096` scrambled `Sobol +
  Brownian Bridge` paths land **`5.8x` closer** to the `5.1026` benchmark (`+0.0095`, under `1` cent!)
  than `8,192` standard pseudo-random `Pcg64` paths (`−0.0552`) in half the simulation work!

## Hot-swapping solvers on one trade via `PricingSetup`

Now put `ADR-0021`'s product/model/engine decoupling to work on a path-dependent early-exercise
product: take **one identical `\$10,000,000` `1Yx3Y` `USD` Bermudan Payer Swaption** under **one
identical `USD.HW1F` model** ($a = 0.03$, $\sigma = 85\text{ bps}$), and hot-swap `PricingSetup`
across three completely different numerical algorithms — a `120`-step **Trinomial Tree**, a
`120x80` **1D Rannacher PDE**, and a `2,048`-path **Sobol Longstaff–Schwartz (`LSMC`) Monte Carlo**
with degree-`2` Laguerre basis polynomials:

[pricing-setup-engine-hotswap.py](../../examples/shared-numerical-engines/pricing-setup-engine-hotswap.py)

Inspect that cross-validation discipline:

- Without altering a single field of `berm_spec` or `USD.HW1F`, `Trinomial Tree` (`104,732.94 USD`),
  `1D Rannacher PDE` (`106,535.21 USD`), and `Sobol LSMC` (`106,943.78 USD`) bracket the `\$10M`
  Bermudan swaption within `~2 bps` of notional across three independent mathematical methods
  (recombining lattice backward induction, Crank–Nicolson finite differences with Rannacher damping,
  and forward path simulation with Laguerre least-squares continuation regression!).

## Try it live — Day-1 desk drills

1. **All 6 engines on Black–Scholes:** In `fourier-tree-pde-mc-benchmark.py`, switch `"model": "heston"`
   to `"model": "black_scholes"` to include `Trinomial Tree (200 steps)` and `1D Rannacher PDE`
   alongside `COS`, `Carr-Madan`, `Pcg64`, and `Sobol + Bridge` in a single 6-engine table!
2. **Test `LSMC` basis functions:** In `pricing-setup-engine-hotswap.py`, swap `"kind": "laguerre"`
   for `"kind": "monomial"` or `"kind": "hermite"` (`degree: 3`) and increase `paths` from `2048` to
   `8192` to observe Longstaff–Schwartz exercise-boundary convergence toward the PDE benchmark.

See [Models, engines and payoffs](../../methods/models-engines-and-payoffs.md) for Rannacher time-
stepping, `ADI` 2D splitting, Brownian-bridge construction, and `LSMC` regression. Next, **Beneath
the front door: Rust engine extension** drops down into Rust's Tier-2 `Priceable` trait to show how
writing *one* generic function unlocks `f64` pricing, `Dual` delta, and `Dual2` gamma automatically.
