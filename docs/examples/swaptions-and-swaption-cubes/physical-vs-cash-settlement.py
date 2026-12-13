import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:1Y": 0.0418,
        "USD.SOFR.OIS:2Y": 0.0402,
        "USD.SOFR.OIS:5Y": 0.0388,
        "USD.SOFR.OIS:10Y": 0.0398,
        "USD.SOFR.OIS:15Y": 0.0406,
        "SWAPTION:USD.SOFR.OIS:1Yx5Y": 0.0086,
        "SWAPTION:USD.SOFR.OIS:1Yx10Y": 0.0082,
        "SWAPTION:USD.SOFR.OIS:2Yx5Y": 0.0089,
        "SWAPTION:USD.SOFR.OIS:2Yx10Y": 0.0085,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "2Y", "5Y", "10Y", "15Y"],
        },
        {
            "type": "swaption_atm_cube",
            "convention": "USD.SOFR.OIS",
            "expiries": ["1Y", "2Y"],
            "swap_tenors": ["5Y", "10Y"],
            "model": {"type": "normal"},
        },
    ],
)

modes = [
    ("Physical                 ", {"type": "physical"}),
    (
        "Collateralized cash (T+2)",
        {"type": "collateralized_cash_price", "settlement_lag_days": 2},
    ),
    (
        "Par-yield curve     (T+2)",
        {"type": "par_yield_curve", "settlement_lag_days": 2},
    ),
]
hdr = "Settlement convention     |      PV (USD) | Rate DV01/bp |  Vol Vega/bp"
print(hdr)
print("-" * len(hdr))

for label, settlement in modes:
    sw = tq.Trade.swaption(
        "SWPT-2Yx10Y",
        "USD.SOFR.OIS",
        "2Y",
        "10Y",
        notional=25_000_000.0,
        strike=0.0380,
        payer=True,
        settlement=settlement,
    )
    rsk = sw.risk(market)
    dv01 = sum(
        d for k, d in zip(rsk.quote_keys, rsk.delta) if k.startswith("USD.")
    )
    vega = sum(
        d
        for k, d in zip(rsk.quote_keys, rsk.delta)
        if k.startswith("SWAPTION:")
    )
    print(
        f"{label} | ${rsk.pv:12.2f} | ${dv01:+11.2f} | ${vega:+11.2f}"
    )
