# References

These references define the mathematics and market conventions used by TenorQuant. Each implementation cites the relevant chapter, section, definition, paper, or official worked example in its module specification and review guide.

## Rates and fixed income

- J H M Darbyshire, *Pricing and Trading Interest Rate Derivatives: A Practical Guide to Swaps*, 3rd edition.
- ISDA, 2021 Interest Rate Derivatives Definitions and Floating Rate Option matrix.
- ISDA, 2020 IBOR Fallbacks Protocol and Supplement.
- ICMA Rule Book, rule 251.
- ARRC, Bank of England, ECB, Federal Reserve, and exchange product specifications.
- Henrard, *Interest Rate Modelling in the Multi-curve Framework*.
- Hagan and West, *Interpolation methods for curve construction*.
- Andersen and Piterbarg, *Interest Rate Modeling*.

## Numerical methods and automatic differentiation

- Savine, *Modern Computational Finance: AAD and Parallel Simulations*.
- Nocedal and Wright, *Numerical Optimization*.
- de Boor, *A Practical Guide to Splines*.
- Glasserman, *Monte Carlo Methods in Financial Engineering*.
- Wichura, AS241: the percentage points of the normal distribution.

## FX, credit, equity, and commodities

- Clark, *Foreign Exchange Option Pricing*.
- O'Kane, *Modelling Single-name and Multi-name Credit Derivatives*.
- Hull, *Options, Futures, and Other Derivatives*.
- Gatheral, *The Volatility Surface*.
- Bergomi, *Stochastic Volatility Modeling*.
- Geman, *Commodities and Commodity Derivatives*.
- Clewlow and Strickland, *Energy Derivatives*.
- Schwartz and Smith (2000), *Short-Term Variations and Long-Term Dynamics in Commodity Prices*, Management Science.
- Gabillon (1991), *Analyzing the Forward Curve*, Risk Books.
- Turnbull and Wakeman (1991), *A Quick Algorithm for Pricing European Average Options*, JFQA.
- Kirk (1995), *Correlation in the Energy Markets*, Managing Energy Price Risk.
- Vellekoop and Nieuwenhuis (2006), *Efficient Pricing of Derivatives on Assets with Discrete Dividends*, Applied Mathematical Finance.
- Tsiveriotis and Fernandes (1998), *Valuing Convertible Bonds with Credit Risk*, Journal of Fixed Income; Goldman Sachs (1994), *Valuing Convertible Bonds as Derivatives*.
- Piterbarg (2005), *A Multi-Currency Model with FX Volatility Skew*, Working Paper (callable PRDCs).
- Hull and White (2012), *CVA and Wrong-Way Risk*, Financial Analysts Journal.
- Chan et al., *Financial Mathematics, Derivatives and Structured Products*.
- Hagan, Kumar, Lesniewski and Woodward, *Managing Smile Risk*.
- Gatheral and Jacquier, *Arbitrage-free SVI volatility surfaces*.
- [S&P/ISDA CDS Indices Methodology](https://www.spglobal.com/spdji/en/documents/methodologies/methodology-sp-isda-cds-indices.pdf).
- [HKEX HSI option specifications](https://www.hkex.com.hk/Products/Listed-Derivatives/Equity-Index/Hang-Seng-Index-(HSI)/Hang-Seng-Index-Options?sc_lang=en).
- [Cboe SPX fact sheet](https://cdn.cboe.com/resources/spx/spx-fact-sheet.pdf).
- [QuantLib MidPointCdsEngine reference implementation](https://codebrowser.dev/quantlib/quantlib/ql/pricingengines/credit/midpointcdsengine.cpp.html).
- [QuantLib RiskyBondEngine reference implementation](https://rkapl123.github.io/QLAnnotatedSource/db/dd7/class_quant_lib_1_1_risky_bond_engine.html).

## Independent validation

QuantLib, ORE, rateslib, official standard models, clearing-house examples, exchange examples, and published papers may supply independently generated reference values. Runtime dependencies remain permissively licensed; no reference library is linked into TenorQuant solely for validation.

## Rust

- The Rust Book, especially ownership, error handling, traits, and testing.
- The Rustonomicon, for understanding why safe abstractions are preferred.
- The Clippy and rustdoc lint references.
- `wasm-bindgen`, PyO3, Serde, Schemars, Rayon, and Proptest documentation when those components are introduced.
