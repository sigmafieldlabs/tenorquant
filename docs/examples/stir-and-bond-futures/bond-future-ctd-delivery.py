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

cand_7y = tq.Trade.from_payload(
    "TYH7-CTD-7Y",
    {
        "type": "bond_future",
        "currency": "USD",
        "delivery_date": "2027-03-31",
        "futures_price": 110.2500,
        "contracts": 50.0,
        "contract_notional": 100_000.0,
        "bond_issue_date": "2026-05-15",
        "bond_maturity_date": "2033-11-15",
        "bond_coupon_rate": 0.0375,
        "conversion_factor": 0.8732,
        "long": True,
    },
)
cand_10y = tq.Trade.from_payload(
    "TYH7-ALT-10Y",
    {
        "type": "bond_future",
        "currency": "USD",
        "delivery_date": "2027-03-31",
        "futures_price": 110.2500,
        "contracts": 50.0,
        "contract_notional": 100_000.0,
        "bond_issue_date": "2026-05-15",
        "bond_maturity_date": "2036-05-15",
        "bond_coupon_rate": 0.0450,
        "conversion_factor": 0.8965,
        "long": True,
    },
)

v_7y = cand_7y.valuation(market)
v_10y = cand_10y.valuation(market)
imp_7y = v_7y.par_rate_or_spread or 0.0
imp_10y = v_10y.par_rate_or_spread or 0.0

print(
    f"7Y 3.75% (CF 0.8732)  : Converted clean {imp_7y:.4f} | "
    f"Fut PV {v_7y.pv:+.2f} USD"
)
print(
    f"10Y 4.50% (CF 0.8965) : Converted clean {imp_10y:.4f} | "
    f"Fut PV {v_10y.pv:+.2f} USD"
)
risk = cand_7y.risk(market)
print(risk)
risk.show()
