import tenorquant as tq

quotes = tq.datasets.usd_rates_quotes()
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "2Y", "5Y", "10Y"],
        }
    ],
)

n_10y = 10_000_000.0
probe_2y = tq.Trade.ois(
    "PROBE-2Y", "USD.SOFR.OIS", "2Y", notional=n_10y, pay_fixed=False
)
probe_10y = tq.Trade.ois(
    "PROBE-10Y", "USD.SOFR.OIS", "10Y", notional=n_10y, pay_fixed=True
)
dv01_2y = abs(float(sum(probe_2y.risk(market).delta)))
dv01_10y = float(sum(probe_10y.risk(market).delta))
n_2y = float(round(n_10y * dv01_10y / dv01_2y))

steepener = tq.Book.from_trades(
    [
        tq.Trade.ois(
            "REC-SOFR-2Y",
            "USD.SOFR.OIS",
            "2Y",
            notional=n_2y,
            fixed_rate=0.0410,
            pay_fixed=False,
            desk="USD Swaps",
            strategy="2s10s Steepener",
        ),
        tq.Trade.ois(
            "PAY-SOFR-10Y",
            "USD.SOFR.OIS",
            "10Y",
            notional=n_10y,
            fixed_rate=0.0405,
            pay_fixed=True,
            desk="USD Swaps",
            strategy="2s10s Steepener",
        ),
    ]
)

book_risk = steepener.risk(market, reporting_currency="USD")
net_dv01 = float(sum(book_risk.delta))
net_dv01 = 0.0 if abs(net_dv01) < 1e-9 else net_dv01
print(
    f"2Y Rec notional : {n_2y:,.0f} USD | 10Y Pay notional : {n_10y:,.0f} USD"
)
print(f"Net parallel DV01 : {net_dv01:+.2f} USD/bp")
rep = steepener.report(market, reporting_currency="USD")
print(rep)
rep.show()
