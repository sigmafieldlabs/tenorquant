import tenorquant as tq

base_pairs = {
    "USD.SOFR.OIS:1Y": 0.0418,
    "USD.SOFR.OIS:2Y": 0.0402,
    "USD.SOFR.OIS:5Y": 0.0388,
    "USD.SOFR.OIS:10Y": 0.0398,
    "EUR.ESTR.OIS:1Y": 0.0238,
    "EUR.ESTR.OIS:2Y": 0.0228,
    "FX.SPOT:EURUSD": 1.0850,
    "FXOPT:EURUSD:1Y:ATM": 0.0845,
    "FXOPT:EURUSD:1Y:25RR": -0.0095,
    "FXOPT:EURUSD:1Y:25BF": 0.0032,
}
stages = [
    {
        "type": "rate_curve",
        "convention": "USD.SOFR.OIS",
        "tenors": ["1Y", "2Y", "5Y", "10Y"],
    },
    {
        "type": "rate_curve",
        "convention": "EUR.ESTR.OIS",
        "tenors": ["1Y", "2Y"],
    },
    {"type": "fx_spot", "pair": "EURUSD"},
    {"type": "fx_vol_surface", "pair": "EURUSD", "expiries": ["1Y"]},
]

m_base = tq.Market.calibrate(
    tq.Quotes.from_pairs("2026-11-20", base_pairs), stages=stages
)
book = tq.Book.from_trades(
    [
        tq.Trade.fx_option(
            "EURUSD-CALL-1Y",
            "EURUSD",
            "1Y",
            strike=1.1300,
            base_notional=25_000_000.0,
            call=True,
        ),
        tq.Trade.ois(
            "USD-OIS-10Y",
            "USD.SOFR.OIS",
            "10Y",
            notional=25_000_000.0,
            fixed_rate=0.0398,
            pay_fixed=False,
        ),
    ]
)

risk = book.risk(m_base, reporting_currency="USD", gamma=True)

shocked = dict(base_pairs)
for k in shocked:
    if k.startswith("USD.SOFR.OIS:"):
        shocked[k] += 0.0050
shocked["FX.SPOT:EURUSD"] += 0.0300

m_shock = tq.Market.calibrate(
    tq.Quotes.from_pairs("2026-11-20", shocked), stages=stages
)
exact_pnl = (
    book.valuation(m_shock, reporting_currency="USD").total_pv - risk.pv
)

keys = risk.quote_keys
dq_bp = [(shocked[k] - base_pairs[k]) * 1e4 for k in keys]
n = len(keys)

delta_pnl = sum(risk.delta[i] * dq_bp[i] for i in range(n))
diag_gamma = 0.5 * sum(risk.gamma[i][i] * dq_bp[i] ** 2 for i in range(n))
full_gamma = 0.5 * sum(
    risk.gamma[i][j] * dq_bp[i] * dq_bp[j]
    for i in range(n)
    for j in range(n)
)
taylor_diag = delta_pnl + diag_gamma
taylor_full = delta_pnl + full_gamma

print(f"Exact Full-Reval P&L            : {exact_pnl:+,.2f} USD")
print(
    f"1st-Order Delta Only            : {delta_pnl:+,.2f} USD "
    f"(Err {exact_pnl - delta_pnl:+,.2f} USD)"
)
print(
    f"2nd-Order (Delta + Diag Gamma)  : {taylor_diag:+,.2f} USD "
    f"(Err {exact_pnl - taylor_diag:+,.2f} USD)"
)
print(
    f"2nd-Order (Full Cross-Gamma)    : {taylor_full:+,.2f} USD "
    f"(Err {exact_pnl - taylor_full:+,.2f} USD)"
)
