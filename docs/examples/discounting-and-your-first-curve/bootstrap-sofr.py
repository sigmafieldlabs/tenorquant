import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:3M": 0.0430,
        "USD.SOFR.OIS:6M": 0.0418,
        "USD.SOFR.OIS:1Y": 0.0405,
        "USD.SOFR.OIS:2Y": 0.0392,
        "USD.SOFR.OIS:5Y": 0.0388,
        "USD.SOFR.OIS:10Y": 0.0402,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["3M", "6M", "1Y", "2Y", "5Y", "10Y"],
        }
    ],
)

bench_5y = tq.Trade.ois("CHK-5Y", "USD.SOFR.OIS", "5Y", notional=10_000_000.0)
par_5y = (bench_5y.valuation(market).par_rate_or_spread or 0.0) * 100.0
fwd_2y3y = market.forward_rate("USD.SOFR", "2028-11-20", "2031-11-20") * 100.0

print(f"Repriced 5Y OIS par : {par_5y:.4f}% | 2Y->5Y fwd : {fwd_2y3y:.4f}%")
print(market.report())
market.report().show()
