import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:3M": 0.0430,
        "USD.SOFR.OIS:6M": 0.0418,
        "USD.SOFR.OIS:1Y": 0.0405,
        "USD.SOFR.OIS:2Y": 0.0392,
        "USD.SOFR.OIS:5Y": 0.0388,
        "FIXING:USD.SOFR:2026-11-18": 0.0455,
        "FIXING:USD.SOFR:2026-11-19": 0.0455,
    },
)

snapshot_json = quotes.to_snapshot_json()
reloaded = tq.Quotes.from_snapshot_json(snapshot_json)
same_hash = "yes" if quotes.hash() == reloaded.hash() else "no"

market = tq.Market.calibrate(
    reloaded,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["3M", "6M", "1Y", "2Y", "5Y"],
        }
    ],
)
seasoned = tq.Trade.ois(
    "SOFR-SEASONED-1Y",
    "USD.SOFR.OIS",
    "1Y",
    notional=10_000_000.0,
    fixed_rate=0.0405,
    pay_fixed=True,
    trade_date="2026-11-16",
)
val = seasoned.valuation(market)

print(
    f"Snapshot JSON : {len(snapshot_json)} bytes"
    f" | hash={reloaded.hash()[:12]} | verified={same_hash}"
)
print(f"Seasoned 1Y   : PV {val.pv:+.2f} {val.currency}")
print(val)
val.show()
