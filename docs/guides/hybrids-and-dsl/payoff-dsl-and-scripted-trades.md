---
description: Author bespoke path-dependent structured products in TenorQuant's causal Payoff DSL, enforce static no-lookahead and observable-registry checks, and run smoothed Monte Carlo AAD on mid-life seasoned states.
numbers: [1, 2, 15, 0.5]
---

# Payoff DSL and scripted trades

Every major derivatives trading bank eventually faces the **"Friday afternoon term-sheet problem"**:
a corporate treasurer or private-bank client asks for a bespoke payoff tweak — say, a hybrid
`EUR/USD` Target-Redemption note where the second period switches to a corridor coupon *only* if the
remaining unpaid target is positive — and needs an executable price, `DV01`, and spot delta before
the `4:00 PM` London close.

Waiting two weeks for core C++ or Rust library engineers to implement, test, bind, and deploy a new
compiled `struct` kills the trade. Letting desk quants ship unchecked ad-hoc Python scripts outside
risk governance is even worse.

TenorQuant solves both sides of that tension with its **Payoff Domain-Specific Language (`Payoff DSL`)**
(`validate_payoff_dsl` / `validatePayoffDsl` and `StructuredTemplateSpec::PayoffDsl`).

## Anatomy & static safety guarantees of a `Payoff DSL` script

A `Payoff DSL` script compiles into a strongly typed, schema-versioned Abstract Syntax Tree
(`Payoff`, `schema_version = 1`) composed of four declarative building blocks:

1. **Header (`payoff "<NAME>" currency <CCY> collateral <CCY>`):** Declares the trade identifier,
   reporting currency, and CSA collateral discounting route.
2. **Mutable path registers (`state <var> = <init>;` and `set <var> = <expr>;`):** Carries
   path-dependent memory (accumulated `TARF` profit, Snowball unpaid coupon registers, barrier
   knock-in flags, running best/worst fixings) forward from event to event — and doubles as the
   **mid-life seasoned trade state**!
3. **Chronological events (`event YYYY-MM-DD { ... }`):** Evaluates `observe("<ID>", YYYY-MM-DD)`,
   arithmetic/comparison combinators (`select`, `between`, `min`, `max`), cash settlements
   (`pay <expr> <CCY> on YYYY-MM-DD;`), and early knock-out (`terminate;`).
4. **Compile-time static safety (`analyse_payoff`):** Before a single Monte Carlo path executes, the
   compiler enforces **strict causal no-lookahead** (an event on date $t_i$ can *never* observe a
   fixing date $t_{\text{obs}} > t_i$ or pay in the past $t_{\text{pay}} < t_i$) and **observable-
   registry membership** (`standard_observable_registry`).

Compile a 2-event `EUR/USD` Snowball-Corridor `TARF` script and verify that both a future-lookahead
bug and an unregistered ticker are caught at compile time:

[dsl-validation-and-no-lookahead.py](../../examples/payoff-dsl-and-scripted-trades/dsl-validation-and-no-lookahead.py)

Check the three lines of compiler output:

- **Deterministic AST extraction:** `EURUSD_SNOWBALL_TARF` parses cleanly into `Events 2` and
  `States 1` (`paid = 0.0`) under `USD` reporting and collateral routing.
- **Zero-simulation bug rejection:** When `ILLEGAL_LOOKAHEAD` tries to `observe("FX.EURUSD", 2027-11-22)`
  inside `event 2027-05-20` (a subtle copy-paste date error that silently corrupts ad-hoc spreadsheet
  simulations into crystal-ball profits!), `validate_payoff_dsl` rejects the script immediately — just
  as it rejects `"UNREGISTERED.FX.PAIR"`.

## Pricing, mid-life state resumption & automatic `AAD` Greeks

Once compiled, how does a user-written string script produce **exact analytical `AAD` quote deltas**
across `USD.SOFR.OIS`, `EUR.ESTR.OIS`, and `FX.SPOT:EURUSD`?

Because `MonteCarloEngine::price_payoff` evaluates every DSL AST operator (`+`, `-`, `*`, `min`,
`max`, `select`, `if`, `between`, `terminate`) generically over TenorQuant's **`Real` scalar trait
(`f64`, `Dual`, `Dual2`)**! Setting `smoothing_half_width = 0.005` replaces discontinuous branching
(`if s > K`, `between`, `terminate`) with continuously differentiable C-infinity ramp transitions of
half-width `0.005` (`50 pips`), propagating exact pathwise derivatives back to market quotes:

$$V(q) = \mathbb{E}^{\mathbb{Q}}\!\left[\sum_{k=1}^{m} \frac{\Phi_k^{\text{smooth}}\bigl(X_{t_1}(q), \dots, X_{t_k}(q);\, S_{k-1}\bigr)}{N(T_{\text{pay}, k};\, q)}\right]$$

Price both a **fresh `DSL-EURUSD-TARF`** (`state paid = 0.0`) and a **mid-life seasoned trade** that
has already paid `\$25,000` toward its `\$40,000` lifetime target cap (`state paid = 25000.0`), and
inspect the fresh trade's full-chain `AAD` risk blotter:

[dsl-snowball-pricing-and-aad.py](../../examples/payoff-dsl-and-scripted-trades/dsl-snowball-pricing-and-aad.py)

Look at what you get without writing a single line of derivative code:

- **Target-cap exhaustion (`26,383.81 USD` -> `11,220.95 USD`):** Having `\$25,000` of prior coupons
  already accrued in `state paid` leaves only `\$15,000` of remaining lifetime cap (`\$40,000 - \$25,000`),
  compressing remaining MTM value to **`11,220.95 USD`** and raising early-termination probability!
- **Full multi-curve quote `AAD` on a custom script:** `Trade Risk` automatically differentiates
  through the Garman–Kohlhagen forward drift ($r_{\text{USD}} - r_{\text{EUR}}$) and `USD` discounting
  factors, reporting `+$16.99/bp` to `FX.SPOT:EURUSD`, `−$7.23/bp` and `−$3.94/bp` to `EUR.ESTR.OIS`,
  and `+$6.12/bp` and `+$3.29/bp` to `USD.SOFR.OIS`!

> [!TIP]
> You can inspect the exact `Payoff` AST generated by *any* built-in structured template (`FxTarf`,
> `FxKiko`, `EquityAccumulator`) by calling `expand_structured_payoff_json(template)` — proving that
> built-in templates and custom `Payoff DSL` scripts run on the exact same verified interpreter!

## Try it live — Day-1 desk drills

1. **Add leveraged downside (`2x` short put):** In `dsl-snowball-pricing-and-aad.py`, change `0.0`
   inside `select(s > 1.07, 1000000.0 * (s - 1.07), 0.0)` to `(-2000000.0) * (1.07 - s)` and find
   the zero-cost par strike where `Fresh DSL TARF PV` crosses `0.00 USD`!
2. **Test `smoothing_half_width` sensitivity:** Compare `.risk(market)` with `smoothing_half_width`
   at `0.001` vs `0.005` vs `None` to see why digital `between(s, 1.05, 1.18)` corridors need smooth
   gate transitions for low-variance pathwise Greeks.

See [Models, engines and payoffs](../../methods/models-engines-and-payoffs.md) for the complete
`Payoff DSL` grammar, AST schema, and fuzzy-logic barrier smoothing. Next, **Shared numerical
engines** benchmarks the Fourier, lattice, PDE, and Quasi-Monte Carlo solvers underneath `PricingSetup`.
