import tenorquant as tq

quotes = tq.datasets.g10_cross_currency_quotes()
market = tq.datasets.calibrate_g10_market(quotes)
book = tq.datasets.sample_book()

var_report = tq.analyze_book_var_report(
    book,
    market,
    {
        "confidence": 0.99,
        "days": 252,
        "ewma_lambda": 0.94,
        "daily_vol_bps": 5.5,
        "seed": 42,
    },
    reporting_currency="USD",
)
print(var_report)
var_report.show()
