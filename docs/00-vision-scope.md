# Vision and scope

TenorQuant is a Rust library for pricing, risk-managing, and analysing global derivatives across interest rates, foreign exchange, credit, equity, commodities, and hybrids. Rates comes first. Shared market, calibration, pricing, risk, and analytics abstractions serve every asset class.

## Users and capabilities

| User | Required capability |
|---|---|
| Rates and FX traders | Curve construction, linear and option pricing, bucketed risk, carry, and hedging |
| Credit traders | Survival curves, standard CDS and indices, spread and default risk |
| Equity and commodity traders | Forwards, listed and exotic options, term structures, and structured payoffs |
| Structurers | Versioned product and payoff descriptions priced by multiple models and engines |
| Strategists | Relative value, scenarios, backtests, hedge construction, and replication |
| Risk and product control | Reproducible portfolios, P&L explain, VaR, stress, exposure, XVA, and margin |
| Quant developers | Generic automatic differentiation, explicit extension points, and independent validation |

## Language surfaces

- Rust is the primary API and the semantic-versioning boundary.
- Python bindings expose the same Rust calculations.
- JavaScript and TypeScript use a thin WebAssembly binding.
- Workstation applications are separate repositories and consume these packages.

## Engineering scope

- Immutable market state and explicit calculation contexts.
- No global evaluation date, hidden service, or market-data connector.
- Generic first- and second-order automatic differentiation from the foundation onward.
- Versioned reference data, products, snapshots, specifications, and results.
- Deterministic sequential and native parallel execution.
- Every computational crate compiles to WebAssembly.
- Permissively licensed dependencies and no redistributed proprietary market data.

## Non-goals

TenorQuant does not book trades, operate an order-management system, fetch or distribute market data, provide a graphical workstation, file regulatory reports, or price hourly power-delivery shapes.

## Initial desk-readiness criteria

| Area | Initial criterion |
|---|---|
| Internal identities | Relative tolerance `1e-12` unless a method states otherwise |
| Calibration | Residuals within `1e-10` in quote units |
| AD validation | Within `0.1%` of independent bump-and-revalue risk |
| Rates validation | Par rates within `0.01 bp` of an independent implementation on identical conventions |
| Reproducibility | Same inputs give identical results on one platform regardless of native thread count |
| Documentation | Every public item documented; every persisted format versioned |
| Execution | All computational crates build and run their numerical tests for WebAssembly |
