import tenorquant as tq

quotes = tq.datasets.g10_cross_currency_quotes()
snap_json = quotes.to_snapshot_json()
book = tq.datasets.sample_book()
book_json = book.to_json()

reloaded_mkt = tq.datasets.calibrate_g10_market(
    tq.Quotes.from_snapshot_json(snap_json)
)
reloaded_book = tq.Book.from_json(book_json)

pv_orig = book.valuation(
    tq.datasets.calibrate_g10_market(quotes), reporting_currency="USD"
).total_pv
pv_reload = reloaded_book.valuation(
    reloaded_mkt, reporting_currency="USD"
).total_pv
diff = pv_reload - pv_orig
print(f"Original Book PV : {pv_orig:,.2f} USD")
print(f"Reloaded Book PV : {pv_reload:,.2f} USD (diff {diff:.2f})")

bad_csv = (
    "trade_id,kind,convention,tenor,notional,fixed_rate\n"
    "BAD1,mystery,X,5Y,-10,0.04\n"
)
try:
    tq.Book.from_csv(bad_csv)
except tq.ValidationError as err:
    ok = "true" if len(err.issues) >= 1 else "false"
    print(f"Caught ValidationError with >= 1 structured issue : {ok}")
