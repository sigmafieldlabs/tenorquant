# Methods and numerical contracts

These pages define what TenorQuant computes: formulas, conventions, assumptions, implementation behavior, limitations, and independent numerical validation. They are method references, not task tutorials.

| Page | Covers |
| --- | --- |
| [Time and schedules](time-and-schedules.md) | Civil dates, calendars, business-day adjustment, accrual fractions, schedule generation, and turn weights |
| [Calibration and solver chains](calibration-and-solver-chains.md) | Weighted residuals, optimisation, SVD sensitivity, Hessians, parent stages, and chain composition |
| [FX and cross-currency products](fx-and-cross-currency.md) | Pair orientation, covered-interest forwards, NDFs, collateral routing, XCS, MTM resets, and NDS |
| [Inflation](inflation.md) | CPI/RPI observation lags, daily interpolation, product bounds, TIPS redemption floor, and fixing revisions |
| [Portfolio and P&L explain](portfolio-and-pnl.md) | Ordered valuation, currency conversion, market rolls, theta, first- and second-order attribution, and cash |
| [Volatility](volatility.md) | Black-76, shifted Black-76, Bachelier, implied vol, Hagan lognormal/shifted/normal SABR, natural SSVI, surfaces, and cubes |
| [Rates options and CMS replication](rates-options.md) | Swaption cubes, ISDA cash-settled swaptions, Bartlett SABR delta, caplet stripping, RFR in-arrears caplets, futures options, and Hagan CMS replication |
| [Credit](credit.md) | Survival curves, hazard rates, midpoint CDS timing, par spreads, upfront signs, and intrinsic indices |
| [Market risk](market-risk.md) | Historical and parametric VaR/ES, covariance aggregation, quote shocks, and full-revaluation scenarios |
| [Listed equity-index options](listed-options.md) | HSI/SPX contract metadata, expiry rules, multipliers, and forward-Black surfaces |
| [Models, shared engines, payoffs, and reverse-mode AD](models-engines-and-payoffs.md) | `AdjointTape` checkpointing, arbitrage-free SABR, `Payoff` DSL & smoothing, Fourier/Tree/PDE/LSMC engines, Hull–White/G2++/Cheyette/Jarrow–Yildirim, Heston/Dupire/LSV, and rates/FX structured products |
| [XVA, margin, structured credit, and desk-hardening analytics](xva-margin-and-structured-credit.md) | Multi-currency CSAs & CTD collateral, EM FX routes, forward-measure exposure cubes, CVA/DVA/FVA/MVA, SA-CCR, ISDA SIMM, FRTB SBM, CDS options, Gaussian copula & base correlation, CLNs/FtD/tranches, replication, two-model dynamic hedging, and CDM/FpML interop |
| [Single-stock equity, commodities, and systematic strategy indices](equity-commodity-and-strategies.md) | Contract months, units & LME prompts, corporate actions, discrete-dividend American PDE/tree, single-stock parity, variance swaps, Heston/Dupire/LSV/Merton, autocallables/cliquets/worst-ofs, dispersion, WTI CMA swaps, Turnbull–Wakeman APOs, spread options, Schwartz–Smith/Gabillon/HJM forward curves, collars, and HSI vol-target indices |
| [Cross-asset hybrids, quanto adjustments, PRDCs, convertibles, and wrong-way-risk CVA](hybrids-and-wrong-way-risk.md) | PSD $3 \times 3$ correlation elliptope, two-currency Hull–White + FX, asset + stochastic rates, `JDCEV`, quanto/composite forwards/options/CMS/CDS, callable/TARN PRDCs, convertible bonds, contingent CDS, cross-asset worst-of notes, and Hull–White (2012) WWR CVA |

## Shared conventions

- **Rates and spreads** are decimals: `0.03` means 3%. Basis-point risk uses `1 bp = 0.0001` in the same canonical quote unit.
- **Dates** are ISO 8601 civil dates unless a timestamp is explicitly required. Timestamps are currently UTC with whole-second precision.
- **FX rates** are quote-currency units per base-currency unit. The pair's base and quote currencies are always explicit.
- **Present values** carry an explicit currency. Cross-currency conversion requires an explicit pair and orientation.
- **Signs** are defined per product. Pay/receive flags and quote-residual signs are never inferred from a display label.
- **Scalars** are `f64`, `Dual`, or `Dual2`, allowing the same implementation to carry values, gradients, and Hessians.
- **Errors** return structured `Result` values for missing data, invalid specifications, domain failures, and non-convergence.
- **Determinism** means identical inputs produce identical ordered results on one platform, regardless of native thread count.

## Validation policy

Each page identifies the evidence used: a hand-derived example, algebraic identity, independent implementation, synthetic truth, or full bump-and-revalue comparison. A tolerance applies to its stated test and convention, not universally to every market or input.

Passing a numerical test supports the implementation of the stated model. It does not prove that a provisional market convention is appropriate for every venue or product. Read limitations alongside formulas and results.

The independent generators live in `scripts/reference/`; integration tests live beside each crate's `tests/` directory. See [Testing and definition of done](../03-testing.md).
