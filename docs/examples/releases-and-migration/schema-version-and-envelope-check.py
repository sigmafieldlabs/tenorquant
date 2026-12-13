import json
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

swap = tq.Trade.ois(
    "USD-OIS-5Y",
    "USD.SOFR.OIS",
    "5Y",
    notional=10_000_000.0,
    fixed_rate=0.0375,
    pay_fixed=True,
)
book = tq.Book.from_trades([swap])

snap_json = quotes.to_snapshot_json()
trade_json = swap.to_json()
book_json = book.to_json()

snap_v = json.loads(snap_json)["schema_version"]
trade_v = json.loads(trade_json)["schema_version"]
book_v = json.loads(book_json)["schema_version"]

q_reload = tq.Quotes.from_snapshot_json(snap_json)
b_reload = tq.Book.from_json(book_json)
hash_ok = q_reload.hash() == quotes.hash()
pv_diff = abs(
    b_reload.valuation(market, reporting_currency="USD").total_pv
    - book.valuation(market, reporting_currency="USD").total_pv
)

future_doc = json.loads(trade_json)
future_doc["schema_version"] = 99
v99_rejected = False
try:
    tq.Trade.from_json(json.dumps(future_doc))
except tq.ValidationError as err:
    v99_rejected = any(
        i.get("path") == "schema_version" for i in err.issues
    )

print(f"Engine release version       : {tq.version()}")
print(
    f"Envelope schema versions     : "
    f"snap={snap_v} trade={trade_v} book={book_v}"
)
print(f"Snapshot SHA-256 preserved   : {str(hash_ok).lower()}")
print(f"Book round-trip PV diff      : {pv_diff:.8f} USD")
print(f"Unknown schema_version=99    : rejected={str(v99_rejected).lower()}")
