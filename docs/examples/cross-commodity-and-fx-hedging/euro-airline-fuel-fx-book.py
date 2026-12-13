import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:6M": 0.0425,
        "USD.SOFR.OIS:1Y": 0.0410,
        "USD.SOFR.OIS:2Y": 0.0395,
        "EUR.ESTR.OIS:6M": 0.0245,
        "EUR.ESTR.OIS:1Y": 0.0235,
        "EUR.ESTR.OIS:2Y": 0.0230,
        "FX.SPOT:EURUSD": 1.0850,
        "CM.FWD:BRENT:Q27": 76.20,
        "CM.FWD:BRENT:U27": 75.60,
        "CM.FWD:BRENT:V27": 75.10,
        "CM.FWD:BRENT:Z27": 74.20,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["6M", "1Y", "2Y"],
        },
        {
            "type": "rate_curve",
            "convention": "EUR.ESTR.OIS",
            "tenors": ["6M", "1Y", "2Y"],
        },
        {"type": "fx_spot", "pair": "EURUSD"},
        {
            "type": "commodity_forward_curve",
            "index": "BRENT",
            "contract_months": ["Q27", "U27", "V27", "Z27"],
        },
    ],
)

book = tq.Book.from_trades(
    [
        tq.Trade.from_payload(
            "BRENT-APS-JUN27",
            {
                "type": "average_price_swap",
                "index": "BRENT",
                "start_date": "2027-06-01",
                "end_date": "2027-06-30",
                "payment_date": "2027-07-06",
                "quantity": 100_000.0,
                "fixed_price": 74.50,
                "pay_fixed": True,
            },
            desk="Fuel Hedging",
            strategy="Peak Summer",
        ),
        tq.Trade.from_payload(
            "BRENT-CAP-JUL27",
            {
                "type": "average_price_option",
                "index": "BRENT",
                "start_date": "2027-07-01",
                "end_date": "2027-07-31",
                "payment_date": "2027-08-05",
                "quantity": 100_000.0,
                "strike": 78.00,
                "call": True,
                "volatility": 0.28,
                "past_fixing_count": 0,
                "past_running_sum": 0.0,
                "long": True,
            },
            desk="Fuel Hedging",
            strategy="Peak Summer",
        ),
        tq.Trade.fx_forward(
            "EURUSD-FX-HEDGE",
            "EURUSD",
            "2027-07-06",
            base_notional=7_000_000.0,
            fixed_forward=1.0960,
            quantity=-1.0,
            desk="FX Treasury",
            strategy="USD Fuel Cover",
        ),
        tq.Trade.ois(
            "EUR-DEBT-OIS-2Y",
            "EUR.ESTR.OIS",
            "2Y",
            notional=10_000_000.0,
            fixed_rate=0.0225,
            pay_fixed=True,
            desk="FX Treasury",
            strategy="Debt Hedge",
        ),
    ]
)

rep = book.report(market, reporting_currency="EUR")
print(rep)
rep.show()
