import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:1Y": 0.0420,
        "USD.SOFR.OIS:2Y": 0.0405,
        "USD.SOFR.OIS:3Y": 0.0398,
        "USD.SOFR.OIS:5Y": 0.0392,
        "CAP:USD.SOFR.OIS:1Y:0.04": 0.0072,
        "CAP:USD.SOFR.OIS:2Y:0.04": 0.0082,
        "CAP:USD.SOFR.OIS:3Y:0.04": 0.0088,
        "CAP:USD.SOFR.OIS:5Y:0.04": 0.0092,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "2Y", "3Y", "5Y"],
        },
        {
            "type": "caplet_surface",
            "convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "2Y", "3Y", "5Y"],
            "strike": 0.04,
            "model": {"type": "normal"},
        },
    ],
)

for yr in [1.0, 2.0, 3.0, 5.0]:
    vol_bp = market.caplet_vol("USD.SOFR", yr, 0.04) * 10_000.0
    print(
        f"Stripped forward caplet normal vol @ T={yr:.1f}Y : "
        f"{vol_bp:.2f} bp/yr"
    )

cap_5y = tq.Trade.from_payload(
    "SOFR-CAP-5Y",
    {
        "type": "cap_floor",
        "convention": "USD.SOFR.OIS",
        "tenor": "5Y",
        "notional": 25_000_000.0,
        "cap_strike": 0.0400,
        "long": True,
    },
)
risk = cap_5y.risk(market)
print(risk)
risk.show()
