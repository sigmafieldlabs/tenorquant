import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:6M": 0.0432,
        "USD.SOFR.OIS:1Y": 0.0418,
        "EUR.ESTR.OIS:6M": 0.0246,
        "EUR.ESTR.OIS:1Y": 0.0238,
        "FX.SPOT:EURUSD": 1.0850,
        "FXOPT:EURUSD:6M:ATM": 0.0805,
        "FXOPT:EURUSD:6M:25RR": -0.0080,
        "FXOPT:EURUSD:6M:25BF": 0.0026,
        "FXOPT:EURUSD:1Y:ATM": 0.0845,
        "FXOPT:EURUSD:1Y:25RR": -0.0095,
        "FXOPT:EURUSD:1Y:25BF": 0.0032,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["6M", "1Y"],
        },
        {
            "type": "rate_curve",
            "convention": "EUR.ESTR.OIS",
            "tenors": ["6M", "1Y"],
        },
        {"type": "fx_spot", "pair": "EURUSD"},
        {
            "type": "fx_vol_surface",
            "pair": "EURUSD",
            "expiries": ["6M", "1Y"],
        },
    ],
)

for k in [1.0400, 1.0850, 1.1400]:
    vol = market.fx_vol("EURUSD", "2027-05-20", k) * 100.0
    print(f"6M EURUSD Implied Vol @ K={k:.4f} : {vol:.3f}%")

call_6m = tq.Trade.fx_option(
    "EURUSD-CALL-6M",
    "EURUSD",
    "6M",
    strike=1.1000,
    base_notional=10_000_000.0,
    call=True,
)
risk = call_6m.risk(market)
print(risk)
risk.show()
