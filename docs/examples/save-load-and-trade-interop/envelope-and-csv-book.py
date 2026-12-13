import tenorquant as tq

tenors = ["1Y", "2Y", "5Y"]
quotes = tq.Quotes.from_pairs(
    "2026-12-12",
    {
        "USD.SOFR.OIS:1Y": 0.0430,
        "USD.SOFR.OIS:2Y": 0.0415,
        "USD.SOFR.OIS:5Y": 0.0405,
        "EUR.ESTR.OIS:1Y": 0.0220,
        "EUR.ESTR.OIS:2Y": 0.0215,
        "EUR.ESTR.OIS:5Y": 0.0225,
        "FX.SPOT:EURUSD": 1.0650,
        "EURUSD.XCS:1Y": -0.0018,
        "EURUSD.XCS:2Y": -0.0020,
        "EURUSD.XCS:5Y": -0.0024,
        "CDS.ACME.SNRFOR.USD.XR14:1Y": 0.0065,
        "CDS.ACME.SNRFOR.USD.XR14:3Y": 0.0082,
        "CDS.ACME.SNRFOR.USD.XR14:5Y": 0.0098,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {"type": "rate_curve", "convention": "USD.SOFR.OIS", "tenors": tenors},
        {"type": "rate_curve", "convention": "EUR.ESTR.OIS", "tenors": tenors},
        {"type": "fx_spot", "pair": "EURUSD"},
        {
            "type": "xcs_curve",
            "base_ois_convention": "EUR.ESTR.OIS",
            "quote_ois_convention": "USD.SOFR.OIS",
            "tenors": tenors,
        },
        {
            "type": "cds_curve",
            "credit_id": "ACME.SNRFOR.USD.XR14",
            "terms": ["1Y", "3Y", "5Y"],
            "running_coupon": 0.01,
            "recovery_rate": 0.40,
        },
    ],
)

csa_swap = tq.Trade.ois(
    "CSA-EUR-5Y",
    "USD.SOFR.OIS",
    "5Y",
    notional=10_000_000.0,
    fixed_rate=0.0380,
).with_policy(
    {"curve_framework": "multi_curve_csa", "collateral_currency": "EUR"}
)
reloaded_swap = tq.Trade.from_json(csa_swap.to_json())
pv_orig = csa_swap.valuation(market).pv
pv_load = reloaded_swap.valuation(market).pv

csv_rows = [
    "id,type,instrument,term,notional,strike_or_rate,side,desk,strategy",
    "OIS-USD-5Y,ois,USD.SOFR.OIS,5Y,10000000,0.0380,pay,Rates,Macro",
    "FWD-EUR-1Y,fx_forward,EURUSD,1Y,5000000,1.0800,buy,FX,G10Carry",
    "CDS-ACME-5Y,cds,ACME.SNRFOR.USD.XR14,5Y,10000000,0.0100,buy,Credit,Flow",
]
book = tq.Book.from_csv("\n".join(csv_rows))
reloaded_book = tq.Book.from_json(book.to_json())
bval = reloaded_book.valuation(market, reporting_currency="USD")

print(
    f"Trade JSON roundtrip : orig={pv_orig:+.2f} | reloaded={pv_load:+.2f} USD"
)
print(
    f"Book JSON ({len(reloaded_book)} trades) :"
    f" Total PV {bval.total_pv:+.2f} {bval.currency}"
)
print(bval)
bval.show()
