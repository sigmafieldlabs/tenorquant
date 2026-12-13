import tenorquant as tq

mkt0 = tq.datasets.calibrate_g10_market(
    tq.datasets.g10_cross_currency_quotes()
)
mkt1 = tq.datasets.calibrate_g10_market(
    tq.datasets.g10_cross_currency_next_quotes()
)
book = tq.datasets.sample_book()

eod_tearsheet = book.report(mkt0, next_market=mkt1, reporting_currency="USD")
print(eod_tearsheet)
eod_tearsheet.show()
