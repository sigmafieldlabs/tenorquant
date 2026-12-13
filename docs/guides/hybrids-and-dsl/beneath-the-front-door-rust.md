---
description: "Extend TenorQuant in Rust by implementing the scalar-generic Priceable trait over T: Real, unlocking f64 valuation, Dual chained AAD delta, and Dual2 Hessian gamma with zero derivative boilerplate."
numbers: [1, 2, 18, 0.5]
---

# Beneath the front door: Rust engine extension

Across the first forty-three chapters of this workbook, every instrument, structured template, and
`Payoff DSL` script ran identically across Python, JavaScript/WebAssembly, and Rust through
TenorQuant's **Tier-1 practitioner front door** (`Quotes`, `Market`, `Trade`, `Book`, `Report`).

What happens when your quantitative-research group invents a brand-new closed-form or PDE pricing
kernel in **Rust** — say, a bespoke non-linear power-equity hybrid — and wants it to plug seamlessly
into `Trade`, multi-currency `Book` aggregation, full-chain `Dual` quote `AAD`, and `Dual2`
cross-gamma matrices *without* hand-coding a single partial derivative?

That is the superpower of TenorQuant's **Tier-2 scalar-generic `Priceable` architecture**.

## One generic function, three scalar worlds (`T: Real`)

Inside `tenorquant::core`, the `Real` trait abstracts elementary smooth arithmetic (`+`, `-`, `*`,
`/`, `exp`, `ln`, `sqrt`, `sin`, `cos`, `erf`, `norm_cdf`) across three concrete scalar types:

1. **`T = f64` (Primal valuation):** Zero-overhead IEEE-754 hardware floating-point execution.
2. **`T = Dual` (First-order forward/chained `AAD`):** Carries `(value, sparse_gradient)` through
   curve evaluation and pricing, then chains against the implicit-function-theorem calibration
   Jacobian $-J_\theta^{-1} J_q$ to produce exact quote deltas ($\partial V / \partial q_k$).
3. **`T = Dual2` (Second-order hyper-dual Hessian):** Carries `(value, gradient, sparse_hessian)`
   through `Market`'s lazy `OnceLock` `Dual2` solver cache to produce exact diagonal gamma and
   off-diagonal cross-gamma ($\partial^2 V / \partial q_i \partial q_j$).

```rust
pub trait Priceable: Send + Sync {
    fn price<T: Real>(
        &self,
        market: &tenorquant::market::Market<T>,
        context: &PricingContext,
    ) -> tenorquant::market::Result<PricingResult<T>>;
}
```

Notice the object-safety trick underneath `Instrument::new(product)`: because a generic method
`fn price<T: Real>` is not directly `dyn`-compatible in Rust, `Instrument` monomorphizes and
type-erases all three entrypoints (`price::<f64>`, `price::<Dual>`, `price::<Dual2>`) behind a single
thread-safe `Arc` handle! Calling `Trade::from_instrument(id, product, currency)` wraps that
type-erased `Instrument` directly into a first-class front-door `Trade`.

## Walkthrough: implementing a Power-Equity Forward (`(S_T / S_0)^p`)

Consider a 2-year **Power-Equity Forward** paying:

$$\text{Payoff}(T) = N \left[\left(\frac{S_T}{S_{\text{ref}}}\right)^p - K\right]$$

Under lognormal spot dynamics $S_T = S_t \exp\bigl((r - \tfrac{1}{2}\sigma^2)\tau + \sigma\sqrt{\tau}Z\bigr)$
with exponent $p = 1.5$ and volatility $\sigma = 18\%$, completing the square in the Gaussian
moment-generating function gives the exact discounted present value:

$$V(S_t, r) = P(t, T)\,N\left[\left(\frac{S_t}{S_{\text{ref}}}\right)^p \exp\!\Bigl(p\,r\,\tau + \tfrac{1}{2}p(p - 1)\sigma^2\tau\Bigr) - K\right]$$

Look closely at the net interest-rate exponent on the power leg: because $P(t, T) = \text{e}^{-r\tau}$
multiplies $\text{e}^{p r \tau} = \text{e}^{1.5 r \tau}$, the leading term scales as
**$\text{e}^{+0.5 r \tau}$**, while the fixed strike leg $-K\,\text{e}^{-r\tau}$ *also* rises when
$r$ rises! Unlike a standard fixed-income cashflow, a $p = 1.5$ power forward has **strongly
positive interest-rate delta (`DV01 > 0`)**!

Implement `Priceable` for `PowerEquityForward` in pure Rust, wrap it via `Trade::from_instrument`,
and run `trade.risk(&market, RiskOptions::new().with_gamma(true))`:

[custom-priceable.rs](../../examples/beneath-the-front-door-rust/custom-priceable.rs)

> [!NOTE]
> Because `Priceable` and `Real` are compile-time Rust traits monomorphized by `rustc`, this chapter
> is the **only Rust-exclusive example** in the entire workbook. Once compiled into a Rust crate
> (or registered as a `StructuredTemplateSpec`), your custom `Priceable` can immediately be exposed
> to Python (`PyO3`) and WebAssembly (`wasm-bindgen`) with zero duplicated math.

Examine what `rustc` synthesized automatically from those ~25 lines of `price<T: Real>`:

- **Primal `f64` valuation (`888219.60 USD`):** At $S_0 = S_{\text{ref}} = 5900$, `2Y` `SOFR`
  $\approx 4.05\%$, and $p = 1.5$, both positive drift $(1.5 \times 4.05\% \times 2)$ and positive
  power convexity $\tfrac{1}{2}(1.5)(0.5)(0.18)^2(2) = +2.43\%$ lift $\mathbb{E}[(S_T/S_0)^{1.5}]$
  well above the `1.06` strike (`PV = \$888,219.60`).
- **Chained `Dual` quote deltas:** Without a single finite-difference bump, `Trade Risk` propagates
  sensitivities through the bootstrapped `USD.SOFR.OIS` solver chain and `EQUITY.SPOTS` store,
  confirming **`+$2,972/bp`** positive `2Y` rate delta alongside `+$0.27/bp` `SPX` spot sensitivity!
- **Exact `Dual2` Hessian gamma (`-0.2578 USD/bp^2`):** Passing `.with_gamma(true)` lifts the exact
  same `price<T>` body to `Dual2`, extracting the `2Y` OIS second derivative `-0.2578 USD/bp^2`.

## Three rules for writing `AAD`-clean `Priceable` code in Rust

1. **Keep active quantities in `T`:** Convert fixed contract constants (`self.notional`, `self.power`)
   via `T::from_f64(...)`, and never downcast a market-dependent `T` via `.value()` inside your
   pricing formula (calling `.value()` detaches the variable from the `Dual` / `Dual2` derivative
   graph!).
2. **Avoid discontinuous hard branches on `T`:** If a custom Monte Carlo or tree kernel branches on
   `x.value() > barrier`, apply smooth transition gates (or `tenorquant::pricing` barrier-smoothing
   helpers) so pathwise gradients remain continuous across strikes and barriers.
3. **Implement `SaCcrDecomposable` when regulatory EAD decomposition is needed:** Optional Tier-2
   trait implementations let custom trades participate in `SA-CCR` supervisory delta/add-on bucketing.

See [API and bindings](../../reference/api.md) and
[Calibration and solver chains](../../methods/calibration-and-solver-chains.md) for `Real`, `Dual`,
`Dual2`, and `AdjointTape` internals. Next, **Risk, AAD and P&L explain** turns full-chain quote
sensitivities into institutional trading-desk risk management, stress testing, `VaR`, and EOD
attribution.
