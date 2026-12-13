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
    "USD-OIS-10Y",
    "USD.SOFR.OIS",
    "10Y",
    notional=10_000_000.0,
    fixed_rate=0.0410,
    pay_fixed=True,
)
reloaded = tq.Trade.from_json(swap.to_json())
risk = reloaded.risk(market)
max_delta = max(abs(d) for d in risk.delta)

bad_rejected = False
try:
    tq.Quotes.from_pairs("2026-11-20", {"BAD.KEY": 0.05})
except tq.ValidationError as err:
    bad_rejected = len(err.issues) >= 1

pv_diff = abs(swap.valuation(market).pv - risk.pv)
print(f"JSON round-trip PV diff : {pv_diff:.8f}")
print(f"Peak quote bucket DV01  : {max_delta:,.2f} USD / +1 bp")
print(f"Structured issue caught : {str(bad_rejected).lower()}")
