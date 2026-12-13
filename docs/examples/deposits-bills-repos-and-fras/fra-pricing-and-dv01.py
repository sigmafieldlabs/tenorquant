import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:3M": 0.0435,
        "USD.SOFR.OIS:6M": 0.0422,
        "USD.SOFR.OIS:1Y": 0.0405,
        "USD.SOFR.OIS:2Y": 0.0390,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["3M", "6M", "1Y", "2Y"],
        }
    ],
)

fra_3x6 = tq.Trade.from_payload(
    "FRA-3X6",
    {
        "type": "fra",
        "convention": "USD.SOFR.OIS",
        "start_tenor": "3M",
        "length_tenor": "3M",
        "notional": 25_000_000.0,
        "fixed_rate": 0.0390,
    },
)
val_3x6 = fra_3x6.valuation(market)
par_3x6 = (val_3x6.par_rate_or_spread or 0.0) * 100.0

fra_6x12 = tq.Trade.from_payload(
    "FRA-6X12",
    {
        "type": "fra",
        "convention": "USD.SOFR.OIS",
        "start_tenor": "6M",
        "length_tenor": "6M",
        "notional": 25_000_000.0,
    },
)
val_6x12 = fra_6x12.valuation(market)
par_6x12 = (val_6x12.par_rate_or_spread or 0.0) * 100.0
pv_6x12 = 0.0 if abs(val_6x12.pv) < 1e-9 else val_6x12.pv

print(
    f"3x6 FRA (3.90% K) : PV {val_3x6.pv:+.2f} USD | "
    f"Par fwd {par_3x6:.4f}%"
)
print(
    f"6x12 FRA (at par) : PV {pv_6x12:+.2f} USD | "
    f"Par fwd {par_6x12:.4f}%"
)
risk = fra_3x6.risk(market)
print(risk)
risk.show()
