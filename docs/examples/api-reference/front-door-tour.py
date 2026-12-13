import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:1Y": 0.0418,
        "USD.SOFR.OIS:2Y": 0.0402,
        "USD.SOFR.OIS:5Y": 0.0388,
        "EUR.ESTR.OIS:1Y": 0.0238,
        "EUR.ESTR.OIS:2Y": 0.0228,
        "FX.SPOT:EURUSD": 1.0850,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "2Y", "5Y"],
        },
        {
            "type": "rate_curve",
            "convention": "EUR.ESTR.OIS",
            "tenors": ["1Y", "2Y"],
        },
        {"type": "fx_spot", "pair": "EURUSD"},
    ],
)

book = tq.Book.from_trades(
    [
        tq.Trade.ois(
            "USD-OIS-5Y",
            "USD.SOFR.OIS",
            "5Y",
            notional=10_000_000.0,
            fixed_rate=0.0375,
            pay_fixed=True,
            desk="Rates",
        ),
        tq.Trade.fx_forward(
            "EURUSD-FWD-1Y",
            "EURUSD",
            "1Y",
            base_notional=10_000_000.0,
            fixed_forward=1.1000,
            desk="FX",
        ),
    ]
)

print(f"TenorQuant version : {tq.version()}")
print(f"Snapshot SHA-256   : {quotes.hash()[:16]}...")
rep = book.report(market, reporting_currency="USD")
print(rep)
rep.show()
