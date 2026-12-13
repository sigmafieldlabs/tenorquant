---
description: Price equity index and single-stock forwards under continuous carry and discrete cash-dividend plus repo-borrow overrides, value exchange-listed CME E-mini index futures, and structure Total-Return versus Price-Return equity swaps and dividend swaps.
numbers: [1, 2, 10.47, 12.50, 16.54, 29.8, 35, 50.8, 80.58, 98.54, 133, 6500]
---

# Price equity forwards, futures and swaps

Every equity derivatives desk — from delta-one prime finance and index arbitrage to single-stock
options and structured notes — rests on **spot–forward cash-and-carry arbitrage**. Before a trader
can quote a single call option, variance swap, or total-return swap (`TRS`), they must pin down the
arbitrage-free forward price $F(0, T)$ connecting today's equity spot (`EQ.SPOT:SPX`, `EQ.SPOT:AAPL`)
to funding rates (`USD.SOFR.OIS`), expected cash dividends, and stock-loan / repo borrow spreads.

## Equity spot–forward parity: dividends and stock-borrow repo

Suppose an equity delta-one desk sells a cash-settled forward contract on an index or stock at strike
$K$ maturing at $T$, and hedges by buying `1` share of spot today at $S_0$:

1. **Funding cost ($+r$):** Buying the share requires borrowing $S_0$ cash at the risk-free OIS rate
   $r$, accruing interest toward $S_0 / P(0, T)$ at maturity.
2. **Dividend income ($-q$ or $-D_i$):** Holding the physical share entitles the hedger to receive
   cash dividends paid before $T$, reducing the net cost of carrying the position.
3. **Stock-lending / repo borrow fee ($-b$):** Lending out hard-to-borrow shares in the securities-
   lending market earns an additional annualized borrow rebate $b \ge 0$ (`equity_repo_spread`),
   further lowering the break-even forward price!

### Continuous implied carry vs escrowed discrete cash dividends

On liquid equity indices (`SPX`, `SX5E`, `HSI`), hundreds of constituents go ex-dividend across the
year, so desks bootstrap a smooth **implied dividend-plus-borrow discount curve** $P_{\text{div}}(0, T)
= e^{-\int_0^T (q_u + b_u)\,\mathrm{d}u}$ (`EquityDividendCurve`) directly from liquid forward or
synthetic-forward quotes (`EQ.FWD:SPX:3M`, `6M`, `1Y`):

$$F_{\text{cont}}(0, T) = S_0 \cdot \frac{P_{\text{div}}(0, T)}{P_{\text{ccy}}(0, T)} = S_0 \, e^{(r - q - b)T}$$

On single stocks or near-dated index tenors where individual ex-dividend dates $t_1 < \dots < t_m \le
T$ and cash amounts $D_i$ are announced (`discrete_dividends` in `convention_overrides`), subtracting
the present value of escrowed cash dividends before growing at net financing carry
([equity forward methods](../../methods/equity-commodity-and-strategies.md)) yields:

$$F_{\text{disc}}(0, T) = \left(S_0 - \sum_{t_i \le T} D_i \, P_{\text{ccy}}(0, t_i)\right)\frac{P_{\text{div}}(0, T) \, e^{-b T}}{P_{\text{ccy}}(0, T)}$$

### OTC cash-settled forwards vs listed index futures (`CME.ES.FUT`)

An **OTC equity forward** (`"type": "index_forward"`) pays $M \cdot (S_T - K)$ at maturity $T$, so
its today's mark-to-market PV is **discounted** by $P_{\text{ccy}}(0, T)$:

$$\text{PV}_{\text{fwd}}(0) = M \cdot P_{\text{ccy}}(0, T) \cdot \bigl(F(0, T) - K\bigr)$$

An **exchange-listed index future** (`"type": "index_future"`, such as `CME.ES.FUT` — the CME E-mini
S&P 500 future with `$50` index-point multiplier, `0.25`-point = `$12.50` minimum tick, settling to
the third-Friday morning Special Opening Quotation `SOQ` on `H`, `M`, `U`, `Z` quarterly months)
settles **undiscounted daily variation margin**:

$$\text{VM}_{\text{fut}}(0) = N_{\text{contracts}} \cdot M_{\text{contract}} \cdot \bigl(F(0, T_{\text{SOQ}}) - K_{\text{trade}}\bigr)$$

> [!TIP]
> **Quote-coordinate delta on a forward-calibrated `Market`:** When `Market` calibrates
> `EquityDividendCurve` from `EQ.FWD:SPX:1Y`, bumping `EQ.SPOT:SPX` while holding `EQ.FWD:SPX:1Y`
> constant simply recalibrates implied dividend carry so the `1Y` forward stays pinned at `6,065.00`!
> Consequently, in calibrated quote coordinates, a `1Y` OTC forward's equity risk sits cleanly on
> `EQ.FWD:SPX:1Y` rather than `EQ.SPOT:SPX`.

Run the script below to compare a continuous-carry `1Y` `SPX` OTC forward (`multiplier = 100`), an
escrowed discrete-dividend + `+50 bps` repo-spread forward, and `2` contracts (`2 * $50 = $100/pt`)
of December `Z27` `CME.ES.FUT`:

[forwards-dividends-and-futures.py](../../examples/equity-forwards-futures-and-swaps/forwards-dividends-and-futures.py)

Check all three desk sanity checks:

- **Exact forward calibration & OTC discounting:** `SPX-FWD-1Y-CLEAN` recovers `Fair = 6,065.00`
  (`EQ.FWD:SPX:1Y`), giving undiscounted payoff `100 * (6065 - 6000) = $6,500` and discounted PV
  **`+6,238.91 USD`** (`$6,500 * 0.95983`).
- **Discrete dividends + repo spread drop (`-80.58` pts):** Escrowing `$50.00` of March/June cash
  dividends (`~$50.8` forward value) plus `+50 bps` borrow spread (`~$29.8` forward points) lowers
  the fair `1Y` forward to **`5,984.42`**, flipping PV on the `6,000`-strike contract to
  **`-1,495.62 USD`**.
- **Third-Friday `Z27` carry & undiscounted variation margin:** `Z27` expires on `2027-12-17` (one
  month past `1Y` Nov-2027, adding `+10.47` pts of positive net carry to **`6,075.47`**), and settles
  undiscounted variation margin `2 * 50 * (6075.4739 - 6000.00) = +7,547.39 USD`.

## Equity Total-Return Swaps (`TRS`) and Dividend Swaps

Institutional hedge funds and asset managers seeking synthetic leveraged equity exposure without
funding physical balance sheet trade **Equity Total-Return Swaps** (`"type": "equity_trs"`). Over
each reset period $[T_{j-1}, T_j]$ on $N_{\text{sh}}$ shares with initial fixing $S_{\text{init}}$,
the **equity receiver** collects price appreciation plus a pass-through fraction $\theta_{\text{div}}
\in [0, 1]$ of realised dividends, and pays floating `SOFR` plus funding spread $s_{\text{TRS}}$ on
the initial cash notional $N_{\text{sh}} S_{\text{init}}$:

$$\text{Equity Leg} = N_{\text{sh}}\Bigl((S_T - S_{\text{init}}) + \theta_{\text{div}}\,D_{[0,T]}\Bigr), \qquad \text{Funding Leg} = N_{\text{sh}} S_{\text{init}} \sum_{j=1}^{n} \alpha_j \bigl(R_j^{\text{RFR}} + s_{\text{TRS}}\bigr)$$

> [!WARNING]
> **Total-Return ($\theta_{\text{div}} = 1.0$) vs Price-Return ($\theta_{\text{div}} = 0.0$) `TRS`
> spread trap:** When $\theta_{\text{div}} = 1.0$, the dealer passes `100%` of cash dividends through
> to the client, so the fair `TRS` funding spread over `SOFR` sits near **`0 bps`** (plus dealer
> balance-sheet/repo margin). When $\theta_{\text{div}} = 0.0$ (**Price-Return Swap**), the dealer
> **retains** the physical dividends (`~133 bps/yr` on `SPX`) on its cash-equity hedge — so no-
> arbitrage forces the par funding spread to go **negative** by the implied dividend yield
> ($s_{\text{par}} \approx -q$)!

To trade dividend expectations directly without equity price delta, desks use **Dividend Swaps**
(`"type": "dividend_swap"`), exchanging realised cumulative index dividend points $D_{\text{real}} +
D_{\text{proj}}$ over $[T_{\text{start}}, T_{\text{end}}]$ against a fixed dividend strike
$K_{\text{div}}$:

$$\text{PV}_{\text{div}}(0) = M \cdot P_{\text{ccy}}(0, T_{\text{end}}) \cdot \Bigl(D_{\text{real}} + \mathbb{E}_0\bigl[D_{(t, T_{\text{end}}]}\bigr] - K_{\text{div}}\Bigr)$$

Price `1,000`-unit `1Y` Total-Return and Price-Return `SPX` swaps alongside unseasoned and seasoned
`SPX` dividend swaps:

[equity-trs-and-dividend-swap.py](../../examples/equity-forwards-futures-and-swaps/equity-trs-and-dividend-swap.py)

Verify the exact arbitrage relationships in the output:

- **Total-Return vs Price-Return par spread (`-0.91 bps` vs `-132.60 bps`):** Passing `100%` of
  dividends prices virtually flat to `SOFR` (`-0.91 bps` from `ACT/360` money-market accrual versus
  continuous curve time), whereas retaining dividends (`dividend_pass_through = 0.0`) rebates the
  entire `~1.33%` implied dividend yield (`-132.60 bps`) on the funding leg!
- **Implied dividend points (`78.54` index pts) & seasoned MTM:** `1.326%` of `5,900` spot equals
  `~78.5` `SPX` dividend points. With `20.00` points already realised mid-period, total expected
  dividends reach `98.54` points, leaving a `K_div = 82.00` swap worth
  `1,000 * (98.54 - 82.00) * P(0, 1Y) = +15,874.67 USD` (`16.54` discounted points).

## Try it live — Day-1 desk drills

1. **Test a hard-to-borrow single-stock short squeeze:** In `forwards-dividends-and-futures.py`,
   raise `"equity_repo_spread"` from `0.0050` (`50 bps`) to `0.0450` (`450 bps`, exceeding `4.10%`
   `SOFR`!) and watch the equity forward curve flip into **backwardation** ($F(0, 1) < S_0$).
2. **Verify `50%` withholding-tax dividend pass-through:** In `equity-trs-and-dividend-swap.py`, set
   `"dividend_pass_through": 0.85` (typical `15%` treaty dividend tax withholding net pass-through)
   on `trs_tr` and verify that the par `TRS` spread lands `15%` of the way toward `-132.60 bps`
   (`~ -20.7 bps`).
