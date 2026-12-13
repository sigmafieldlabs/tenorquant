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
long_5y = tq.Trade.from_payload(
    "FIXED-LEG-5Y",
    {
        "type": "fixed_bond",
        "currency": "USD",
        "issue_date": "2026-11-20",
        "maturity_date": "2031-11-20",
        "coupon_rate": 0.0435,
        "notional": 10_000_000.0,
        "frequency": "semi_annual",
        "day_count": "act_act_icma",
    },
)
short_2y = tq.Trade.from_payload(
    "OFFSET-LEG-2Y",
    {
        "type": "fixed_bond",
        "currency": "USD",
        "issue_date": "2026-11-20",
        "maturity_date": "2028-11-20",
        "coupon_rate": 0.0410,
        "notional": 10_000_000.0,
        "frequency": "semi_annual",
        "day_count": "act_act_icma",
    },
    quantity=-1.0,
)
book = tq.Book.from_trades([long_5y, short_2y])

xva_report = tq.analyze_xva_report(
    book,
    market,
    {
        "cpty_hazard_rate": 0.0180,
        "cpty_recovery": 0.40,
        "own_hazard_rate": 0.0085,
        "own_recovery": 0.40,
        "borrowing_spread": 0.0065,
        "lending_spread": 0.0030,
        "wwr_sensitivity_b": 0.0000001,
        "paths": 256,
    },
    reporting_currency="USD",
)
print(xva_report)
xva_report.show()
