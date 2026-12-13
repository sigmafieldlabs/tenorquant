import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:6M": 0.0425,
        "USD.SOFR.OIS:1Y": 0.0410,
        "USD.SOFR.OIS:2Y": 0.0395,
        "CM.FWD:WTI:H27": 74.20,
        "CM.FWD:WTI:M27": 72.60,
        "CM.FWD:WTI:U27": 71.30,
        "CM.FWD:WTI:Z27": 70.20,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["6M", "1Y", "2Y"],
        },
        {
            "type": "commodity_forward_curve",
            "index": "WTI",
            "contract_months": ["H27", "M27", "U27", "Z27"],
        },
    ],
)

otc_fwd = tq.Trade.from_payload(
    "WTI-OTC-Z27",
    {
        "type": "commodity_forward",
        "index": "WTI",
        "contract_month": "Z27",
        "quantity": 50_000.0,
        "strike": 68.50,
        "long": True,
    },
)
nymex_fut = tq.Trade.from_payload(
    "NYMEX-CL-Z27",
    {
        "type": "commodity_forward",
        "index": "WTI",
        "contract_month": "Z27",
        "contract_id": "NYMEX.CL.FUT",
        "quantity": 50.0,
        "strike": 68.50,
        "long": True,
    },
)

v_otc = otc_fwd.valuation(market)
v_fut = nymex_fut.valuation(market)
fair_z27 = v_otc.par_rate_or_spread or 0.0

print(
    f"OTC WTI Z27 (50k bbl)      : Fair {fair_z27:.2f} | "
    f"Discounted PV {v_otc.pv:+,.2f} USD"
)
print(
    f"NYMEX CL Z27 (50x1k bbl)   : Fair {fair_z27:.2f} | "
    f"Margined MTM  {v_fut.pv:+,.2f} USD"
)
risk = otc_fwd.risk(market)
print(risk)
risk.show()
