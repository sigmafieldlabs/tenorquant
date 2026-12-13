import tenorquant as tq

q_pairs = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:1Y": 0.0405,
        "USD.SOFR.OIS:5Y": 0.0388,
        "FX.SPOT:EURUSD": 1.0850,
        "GBPUSD.XCS:5Y": -0.0014,
        "CDS.ACME.SNRFOR.USD.XR14:5Y": 0.0095,
        "SWAPTION:USD.SOFR.OIS:1Yx5Y": 0.0082,
        "FXOPT:EURUSD:6M:25RR": -0.0045,
        "EQ.SPOT:SPX": 5950.0,
        "FIXING:USD.SOFR:2026-11-19": 0.0432,
    },
)

csv_text = "\n".join(
    [
        "instrument,value,unit",
        "USD.SOFR.OIS:1Y,4.05,percent",
        "USD.SOFR.OIS:5Y,3.88,percent",
        "FX.SPOT:EURUSD,1.0850,price",
        "GBPUSD.XCS:5Y,-14.0,bp",
        "CDS.ACME.SNRFOR.USD.XR14:5Y,95.0,bp",
        "SWAPTION:USD.SOFR.OIS:1Yx5Y,82.0,bp",
        "FXOPT:EURUSD:6M:25RR,-0.45,percent",
        "EQ.SPOT:SPX,5950.0,price",
        "FIXING:USD.SOFR:2026-11-19,0.0432,2026-11-20T17:00:00Z",
    ]
)
q_csv = tq.Quotes.from_csv("2026-11-20", csv_text)

stages = [
    {"type": "rate_curve", "convention": "USD.SOFR.OIS", "tenors": ["1Y", "5Y"]}
]
df_pairs = tq.Market.calibrate(q_pairs, stages=stages).discount_factor(
    "USD", "2031-11-24"
)
df_csv = tq.Market.calibrate(q_csv, stages=stages).discount_factor(
    "USD", "2031-11-24"
)

print(
    f"from_pairs : as_of={q_pairs.as_of_date} | quotes={len(q_pairs)}"
    f" | hash={q_pairs.hash()[:12]}"
)
print(
    f"from_csv   : as_of={q_csv.as_of_date} | quotes={len(q_csv)}"
    f" | hash={q_csv.hash()[:12]}"
)
print(f"5Y USD DF  : pairs={df_pairs:.6f} | csv={df_csv:.6f}")
