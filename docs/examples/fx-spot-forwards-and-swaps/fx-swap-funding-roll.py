import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:3M": 0.0442,
        "USD.SOFR.OIS:6M": 0.0432,
        "USD.SOFR.OIS:1Y": 0.0418,
        "EUR.ESTR.OIS:3M": 0.0252,
        "EUR.ESTR.OIS:6M": 0.0246,
        "EUR.ESTR.OIS:1Y": 0.0238,
        "FX.SPOT:EURUSD": 1.0850,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["3M", "6M", "1Y"],
        },
        {
            "type": "rate_curve",
            "convention": "EUR.ESTR.OIS",
            "tenors": ["3M", "6M", "1Y"],
        },
        {"type": "fx_spot", "pair": "EURUSD"},
    ],
)

outright = tq.Trade.fx_forward(
    "OUTRIGHT-6M",
    "EURUSD",
    "6M",
    base_notional=10_000_000.0,
    fixed_forward=1.0950,
)
fx_swap = tq.Trade.from_payload(
    "FX-SWAP-3Mx6M",
    {
        "type": "fx_swap",
        "pair": "EURUSD",
        "near_tenor": "3M",
        "far_tenor": "6M",
        "base_notional": 10_000_000.0,
        "near_rate": 1.0900,
        "far_rate": 1.0950,
    },
)


def spot_delta(trade: tq.Trade) -> float:
    r = trade.risk(market)
    for k, v in zip(r.quote_keys, r.delta):
        if k == "FX.SPOT:EURUSD":
            return float(v)
    return 0.0


print(f"Outright 6M Forward spot delta : {spot_delta(outright):+,.2f} USD/bp")
print(f"3Mx6M FX Swap net spot delta   : {spot_delta(fx_swap):+,.2f} USD/bp")
swap_risk = fx_swap.risk(market)
print(swap_risk)
swap_risk.show()
