import tenorquant as tq

quotes = tq.datasets.desk_quotes()
market = tq.datasets.calibrate_desk_market(quotes)
book = tq.datasets.desk_book()

swap = tq.Trade.ois(
    "USD-OIS-5Y-SAMPLE",
    "USD.SOFR.OIS",
    "5Y",
    notional=25_000_000.0,
    fixed_rate=0.0365,
    pay_fixed=True,
)
val = swap.valuation(market)
book_val = book.valuation(market, reporting_currency="USD")
book_risk = book.risk(market, reporting_currency="USD")

par_pct = (val.par_rate_or_spread or 0.0) * 100.0
print(f"Single 5Y OIS PV : {val.pv:,.2f} {val.currency} (par {par_pct:.4f}%)")
print(f"20-trade Book PV : {book_val.total_pv:,.2f} {book_val.currency}")
print(
    f"Book Credit Risk : CS01 {book_risk.total_cs01:,.2f} USD"
    f" | JTD {book_risk.total_jump_to_default:,.2f} USD"
)
