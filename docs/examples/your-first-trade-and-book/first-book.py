import tenorquant as tq

quotes = tq.datasets.g10_cross_currency_quotes()
market = tq.datasets.calibrate_g10_market(quotes)

book = tq.Book.from_trades(
    [
        tq.Trade.ois(
            "USD-OIS-5Y",
            "USD.SOFR.OIS",
            "5Y",
            notional=20_000_000.0,
            fixed_rate=0.0375,
            pay_fixed=True,
            desk="Rates",
        ),
        tq.Trade.ois(
            "EUR-OIS-5Y",
            "EUR.ESTR.OIS",
            "5Y",
            notional=15_000_000.0,
            fixed_rate=0.0250,
            pay_fixed=False,
            desk="Rates",
        ),
        tq.Trade.fx_forward(
            "EURUSD-FWD-1Y",
            "EURUSD",
            "1Y",
            base_notional=10_000_000.0,
            fixed_forward=1.0950,
            desk="FX",
        ),
        tq.Trade.cds(
            "ACME-CDS-5Y",
            "ACME.SNRFOR.USD.XR14",
            "2031-12-20",
            notional=15_000_000.0,
            coupon=0.0100,
            protection_buyer=True,
            desk="Credit",
        ),
    ]
)

rep = book.report(market, reporting_currency="USD")
print(rep)
rep.show()
