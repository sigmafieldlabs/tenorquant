import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:3M": 0.0320,
        "USD.SOFR.OIS:6M": 0.0335,
        "USD.SOFR.OIS:1Y": 0.0355,
        "USD.SOFR.OIS:2Y": 0.0385,
        "USD.SOFR.OIS:5Y": 0.0435,
        "EUR.ESTR.OIS:3M": 0.0245,
        "EUR.ESTR.OIS:1Y": 0.0235,
        "FX.SPOT:EURUSD": 1.0850,
        "FXOPT:EURUSD:3M:ATM": 0.0820,
        "FXOPT:EURUSD:3M:25RR": -0.0065,
        "FXOPT:EURUSD:3M:25BF": 0.0022,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["3M", "6M", "1Y", "2Y", "5Y"],
        },
        {
            "type": "rate_curve",
            "convention": "EUR.ESTR.OIS",
            "tenors": ["3M", "1Y"],
        },
        {"type": "fx_spot", "pair": "EURUSD"},
        {"type": "fx_vol_surface", "pair": "EURUSD", "expiries": ["3M"]},
    ],
)

carry_leg = tq.Trade.from_payload(
    "USD-BOND-5Y",
    {
        "type": "fixed_bond",
        "currency": "USD",
        "issue_date": "2026-11-20",
        "maturity_date": "2031-11-20",
        "coupon_rate": 0.0450,
        "notional": 25_000_000.0,
        "frequency": "semi_annual",
        "day_count": "act_act_icma",
    },
)
opt_leg = tq.Trade.fx_option(
    "EURUSD-3M-CALL",
    "EURUSD",
    "2027-02-22",
    strike=1.0880,
    base_notional=25_000_000.0,
    call=True,
    trade_date="2026-11-20",
)

b_carry = tq.Book.from_trades([carry_leg])
b_opt = tq.Book.from_trades([opt_leg])
b_comb = tq.Book.from_trades([carry_leg, opt_leg])

horizons = [
    ("1D  (2026-11-21)", "2026-11-21"),
    ("7D  (2026-11-27)", "2026-11-27"),
    ("30D (2026-12-20)", "2026-12-20"),
]
for label, dt in horizons:
    th_c = b_carry.theta(market, dt, reporting_currency="USD")
    th_o = b_opt.theta(market, dt, reporting_currency="USD")
    th_n = b_comb.theta(market, dt, reporting_currency="USD")
    print(
        f"{label} | Carry {th_c:+10,.2f} | "
        f"Option {th_o:+10,.2f} | Net {th_n:+10,.2f} USD"
    )
