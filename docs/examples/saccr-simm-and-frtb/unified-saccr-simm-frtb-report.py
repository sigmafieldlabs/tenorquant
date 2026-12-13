import tenorquant as tq

quotes = tq.datasets.g10_cross_currency_quotes()
market = tq.datasets.calibrate_g10_market(quotes)
book = tq.datasets.sample_book()

reg_report = tq.analyze_regulatory_capital_report(
    book,
    market,
    {
        "netting_set_id": "NS-G10-MACRO-01",
        "collateral_held": 25_000.0,
    },
    reporting_currency="USD",
)
print(reg_report)
reg_report.show()
