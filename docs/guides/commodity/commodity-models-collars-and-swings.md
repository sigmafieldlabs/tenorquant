---
description: Understand mean-reverting commodity factor models and the Samuelson effect, structure producer zero-cost collars, 3-way seagulls, and principal-protected Commodity-Linked Notes, and value volumetric gas swing contracts with Take-or-Pay bounds.
numbers: [1, 2, 3, 6, 39, 55, 365, 465, 1002, 1017]
---

# Structure commodity models, collars and swings

Spot oil and natural gas prices do not wander like equity indices. When winter weather or a supply
disruption drives crude or gas far above marginal extraction cost, high prices incentivize drilling,
LNG cargo diversions, and fuel switching; when prices collapse below cash lifting cost, rigs shut in.
That physical feedback loop creates **mean reversion** in the front of the curve and shapes every
corporate hedging structure on an energy derivatives desk — from exploration-and-production (`E&P`)
producer collars and institutional Commodity-Linked Notes (`CLN`s) to flexible pipeline **Take-or-Pay
swing** contracts.

## Mean-reverting commodity models and the Samuelson effect

In classical **Gibson–Schwartz (1990)**, **Schwartz (1997)**, and **Schwartz–Smith (2000)** factor
models ([commodity model methods](../../methods/equity-commodity-and-strategies.md)), log spot price
decomposes into a **short-term mean-reverting deviation** $\chi_t$ (capturing temporary inventory
squeezes or weather shocks) plus a **long-run equilibrium level** $\xi_t$ (driven by extraction
technology, reserve depletion, and inflation):

$$\ln S_t = \chi_t + \xi_t, \qquad \mathrm{d}\chi_t = -\kappa \chi_t\,\mathrm{d}t + \sigma_\chi\,\mathrm{d}W_t^\chi, \qquad \mathrm{d}\xi_t = \mu_\xi\,\mathrm{d}t + \sigma_\xi\,\mathrm{d}W_t^\xi$$

with instantaneous correlation $\mathrm{d}W_t^\chi \mathrm{d}W_t^\xi = \rho_{\chi\xi}\,\mathrm{d}t$
and mean-reversion speed $\kappa > 0$. Because a front-month shock $\chi_t$ decays exponentially at
rate $e^{-\kappa(T - t)}$ before a distant contract $F(t, T)$ delivers, the instantaneous volatility
of a futures contract with time-to-maturity $\tau = T - t$ is attenuated along the curve:

$$\sigma_F^2(\tau) = e^{-2\kappa \tau}\sigma_\chi^2 + \sigma_\xi^2 + 2\rho_{\chi\xi} e^{-\kappa \tau}\sigma_\chi \sigma_\xi$$

> [!NOTE]
> **The Samuelson (1965) volatility term-structure effect:** As delivery approaches ($\tau \to 0$),
> $e^{-\kappa \tau} \to 1$ and futures volatility spikes toward full spot volatility
> $\sqrt{\sigma_\chi^2 + \sigma_\xi^2 + 2\rho_{\chi\xi}\sigma_\chi\sigma_\xi}$ (e.g., `55%`+ on
> prompt winter Henry Hub gas). At long horizons ($\tau \gg 1/\kappa$), short-term shocks wash out
> and deferred futures trade at the much calmer equilibrium volatility $\sigma_\xi$. Always inspect
> the contract month's tenor-specific implied volatility rather than applying prompt volatility flat
> across a multi-year strip!

## Producer zero-cost collars, 3-way seagulls, and Commodity-Linked Notes

### Two-way zero-cost collars and the put-skew ceiling penalty

Reserve-based bank lenders routinely require `E&P` oil producers to hedge downside cashflow so debt
service stays covered if crude crashes, while producers resist spending upfront cash on standalone
puts. In a **two-way producer zero-cost collar** (`"type": "commodity_collar"`,
`producer_hedge=True`), the producer **buys an OTM put floor** $K_{\text{put}} < F_0$ and finances
it by **selling an OTM call ceiling** $K_{\text{call}} > F_0$ solved via Brent root-finding so net
inception premium vanishes:

$$\text{PV}_{\text{collar}}(0) = Q \cdot \bigl(P_{\text{Black}}(F_0, K_{\text{put}}, \sigma_{\text{put}}) - C_{\text{Black}}(F_0, K_{\text{call}}, \sigma_{\text{call}})\bigr) = 0$$

Because global `E&P` hedging flow structurally bids up downside oil puts relative to upside calls,
crude volatility surfaces often exhibit **put skew** ($\sigma_{\text{put}} > \sigma_{\text{call}}$).
Buying expensive `34%`-vol downside skew and financing it with cheaper `28%`-vol upside call skew
forces the zero-cost call strike $K_{\text{call}}$ painfully close to the current forward!

### Three-way producer seagulls (`+K_put - K_sub - K_call`)

To lift the upside participation cap without wiring cash premium, `E&P` treasurers frequently trade
a **three-way producer hedge ("seagull")**, adding `sub_put_strike` $K_{\text{sub}} < K_{\text{put}}$:

$$\text{PV}_{\text{3-way}}(0) = Q \cdot \bigl(P_{\text{Black}}(K_{\text{put}}, \sigma_{\text{put}}) - P_{\text{Black}}(K_{\text{sub}}, \sigma_{\text{sub}}) - C_{\text{Black}}(K_{\text{call}}, \sigma_{\text{call}})\bigr)$$

Selling the deep-OTM sub-floor put monetizes steep left-wing volatility ($\sigma_{\text{sub}} >
\sigma_{\text{put}}$) to buy back upside ceiling room — at the cost of converting the unlimited
put floor into a bounded `$12/bbl` protection corridor $[K_{\text{sub}}, K_{\text{put}}]$ below which
spot exposure resumes dollar-for-dollar.

### Principal-protected Commodity-Linked Notes (`CLN`s)

On the institutional investor side of the desk, pension funds seeking inflation-hedging commodity
upside without principal loss buy **Commodity-Linked Notes** (`"type": "commodity_linked_note"` on
`Trade.structured`). A capped bull-spread `CLN` with face notional $N$, redemption floor $f_{\text{red}}$
(`1.00` for `100%` principal protection), reference price $F_{\text{ref}}$, participation $g$, lower
call strike $k_1 F_{\text{ref}}$, and cap $k_2 F_{\text{ref}}$ decomposes cleanly into a zero-coupon
bond floor plus a geared Black-76 call spread:

$$\text{PV}_{\text{CLN}}(0) = N \cdot f_{\text{red}} \cdot P(0, T) + \frac{N \cdot g}{F_{\text{ref}}}\Bigl(C_{\text{Black}}(F_0, k_1 F_{\text{ref}}) - C_{\text{Black}}(F_0, k_2 F_{\text{ref}})\Bigr)$$

Run the script below on `Z27` WTI (`F_0 = 70.20 USD/bbl`) to compare a `$64.00` producer zero-cost
collar, a `52/64/80` three-way seagull, and a `$10,000,000` principal-protected `WTI` bull `CLN`:

[producer-collar-and-cln.py](../../examples/commodity-models-collars-and-swings/producer-collar-and-cln.py)

Examine all three desk results:

- **Skew compression on the 2-way collar:** Even though the `$64.00` put floor sits `$6.20/bbl`
  below `70.20`, the `6`-vol-point put skew (`0.34` vs `0.28`) pulls the zero-cost ceiling down to
  **`73.95`** — leaving the producer only `$3.75/bbl` of upside above forward!
- **Seagull ceiling lift:** Selling the `$52.00` sub-put (`vol_sub_put = 0.38`) finances lifting the
  call ceiling by `+$6.05/bbl` up to **`80.00`** and still leaves the package at `-80,127.37 USD`
  mark-to-market (`put(64) < put(52) + call(80)`), meaning the dealer pays the producer an upfront
  credit of `$80,127.37` (`$0.80/bbl`) at inception (or could solve for an even higher zero-cost cap
  above `$82/bbl`).
- **Dual rate + commodity AAD risk on the `CLN`:** At `10,384,790.87 USD` (`103.85%` of par), the
  `100%` bond floor plus `110%`-geared `100%–125%` call spread produces **`+$4.37/bp`** (`+$43,700`
  per `+$1/bbl`) on `CM.FWD:WTI:Z27` alongside **`-$1,017/bp`** combined `SOFR` duration (`-$16.98`
  on `6M` and `-$1,000` on `1Y`, matching `$10.385M * 1.005 * 1e-4 / 1.041 ≈ $1,002/bp`).

## Volumetric gas swing and Take-or-Pay contracts (`CM06`)

Natural gas utilities and industrial plants cannot predict exact daily heating load months ahead.
Physical pipeline supply agreements (`"type": "commodity_swing"`) therefore grant volumetric
**swing flexibility** across $N_d$ delivery days at fixed contract strike $K$, subject to:

1. **Daily Contract Quantity (`DCQ`) bounds:** Each day $i \in \{1, \dots, N_d\}$, nominated volume
   must satisfy $q_{\min} \le q_i \le q_{\max}$.
2. **Annual / Period Cumulative Quantity (`ACQ`) bounds:** Total period off-take must satisfy
   $Q_{\min} \le \sum_{i=1}^{N_d} q_i \le Q_{\max}$ (the minimum $Q_{\min}$ is the mandatory
   **Take-or-Pay** commitment).

### Decoupled strip vs coupled dynamic-programming bounds

When cumulative bounds do **not** bind beyond daily physical limits — specifically when
$Q_{\min} \le N_d \, q_{\min}$ and $Q_{\max} \ge N_d \, q_{\max}$ — each day's optimal volume choice
($q_i = q_{\max}$ if $F_{T_i} > K$, else $q_{\min}$) is independent of prior nominations. The contract
then decomposes **analytically** into a mandatory **Take-or-Pay forward** on $N_d \, q_{\min}$ plus a
strip of $N_d$ upside call options on the daily swing increment $(q_{\max} - q_{\min})$:

$$\text{PV}_{\text{decoupled}}(0) = N_d \, q_{\min}\,P(0, T)\bigl(F_0 - K\bigr) + N_d\bigl(q_{\max} - q_{\min}\bigr)\,C_{\text{Black}}(F_0, K, \sigma, T)$$

> [!WARNING]
> **Never price a coupled `ACQ` swing as a decoupled call strip (`CM06`):** When
> $Q_{\max} < N_d \, q_{\max}$ (for instance, `31` January days allowing up to `25,000` MMBtu/day
> = `775,000` MMBtu unconstrained, capped at `Q_max = 500,000` MMBtu), pulling max gas today
> consumes scarce cumulative quota needed during a late-month polar vortex. Summing decoupled calls
> ignores that inter-temporal constraint and **strictly overprices** the contract! TenorQuant
> enforces explicit scope guard `CM06` ([solver validation](../../methods/calibration-and-solver-chains.md)),
> raising `ValidationError` whenever `ACQ` bounds couple daily exercise decisions rather than
> returning an unhedged upper bound.

Price a January `F27` Henry Hub (`4.10 USD/MMBtu`, `strike = 4.00`, `55%` winter volatility)
mandatory `310,000` MMBtu Take-or-Pay baseline, a decoupled `10k–25k` MMBtu/day swing contract, and
verify the `CM06` guard on a coupled `500,000` MMBtu cumulative cap:

[gas-swing-take-or-pay.py](../../examples/commodity-models-collars-and-swings/gas-swing-take-or-pay.py)

Check the napkin arithmetic:

- **Take-or-Pay forward baseline:** `310,000 MMBtu * (4.10 - 4.00) = $31,000` undiscounted;
  discounted `39` days to `2026-12-29` at `4.25%` SOFR (`0.99545`), it equals **`+30,859.10 USD`**.
- **Embedded swing flexibility value:** Expanding daily nomination capacity from `10,000` to
  `25,000` MMBtu/day adds `465,000` MMBtu (`31 * 15,000`) of `55%`-vol winter call optionality worth
  **`+158,682.96 USD`** (`$0.341/MMBtu` of swing capacity), bringing total contract value to
  **`+189,542.05 USD`**.

## Try it live — Day-1 desk drills

1. **Eliminate put skew on the producer collar:** In `producer-collar-and-cln.py`, set `"vol_put":
   0.28` equal to `"vol_call": 0.28` on `zcc` and re-run to watch the solved zero-cost ceiling jump
   by over `+$2.30/bbl` once the `6`-vol-point skew penalty disappears!
2. **Solve a zero-cost 3-way seagull ceiling:** In `producer-collar-and-cln.py`, raise
   `"call_strike"` on `seagull` from `80.00` toward `82.55` until `PV` crosses `+0.00 USD`, verifying
   how much extra upside participation the `$52.00` sub-put buys at true zero upfront cost.
