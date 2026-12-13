import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:1Y": 0.0425,
        "USD.SOFR.OIS:2Y": 0.0410,
        "USD.SOFR.OIS:5Y": 0.0395,
        "USD.SOFR.OIS:10Y": 0.0405,
        "ZCINF:US.CPI.U:1Y": 0.0260,
        "ZCINF:US.CPI.U:2Y": 0.0245,
        "ZCINF:US.CPI.U:5Y": 0.0235,
        "ZCINF:US.CPI.U:10Y": 0.0240,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "2Y", "5Y", "10Y"],
        },
        {
            "type": "cpi_curve",
            "index": "US.CPI.U",
            "currency": "USD",
            "base_cpi": 315.0,
            "observation_lag_months": 3,
            "tenors": ["1Y", "2Y", "5Y", "10Y"],
        },
    ],
)

tips_new = tq.Trade.from_payload(
    "TIPS-175-NEW",
    {
        "type": "inflation_linked_bond",
        "cpi_index": "US.CPI.U",
        "currency": "USD",
        "issue_date": "2026-11-20",
        "maturity_date": "2031-11-20",
        "real_coupon_rate": 0.0175,
        "notional": 10_000_000.0,
        "base_cpi": 315.0,
        "observation_lag_months": 3,
        "deflation_floor": True,
    },
)
tips_flr = tq.Trade.from_payload(
    "TIPS-DEF-FLOORED",
    {
        "type": "inflation_linked_bond",
        "cpi_index": "US.CPI.U",
        "currency": "USD",
        "issue_date": "2026-11-20",
        "maturity_date": "2031-11-20",
        "real_coupon_rate": 0.0175,
        "notional": 10_000_000.0,
        "base_cpi": 365.0,
        "observation_lag_months": 3,
        "deflation_floor": True,
    },
)
tips_unflr = tq.Trade.from_payload(
    "TIPS-DEF-UNFLOORED",
    {
        "type": "inflation_linked_bond",
        "cpi_index": "US.CPI.U",
        "currency": "USD",
        "issue_date": "2026-11-20",
        "maturity_date": "2031-11-20",
        "real_coupon_rate": 0.0175,
        "notional": 10_000_000.0,
        "base_cpi": 365.0,
        "observation_lag_months": 3,
        "deflation_floor": False,
    },
)
zc_floor = tq.Trade.from_payload(
    "ZC-DEF-FLOOR-0PCT",
    {
        "type": "inflation_cap_floor",
        "cpi_index": "US.CPI.U",
        "currency": "USD",
        "tenor": "5Y",
        "notional": 10_000_000.0,
        "strike": 0.0000,
        "is_cap": False,
        "is_yoy": False,
        "cpi_volatility": 0.0150,
        "base_cpi": 315.0,
        "observation_lag_months": 3,
        "long": True,
    },
)
yoy_cap = tq.Trade.from_payload(
    "YOY-CAP-3PCT",
    {
        "type": "inflation_cap_floor",
        "cpi_index": "US.CPI.U",
        "currency": "USD",
        "tenor": "5Y",
        "notional": 10_000_000.0,
        "strike": 0.0300,
        "is_cap": True,
        "is_yoy": True,
        "cpi_volatility": 0.0150,
        "base_cpi": 315.0,
        "observation_lag_months": 3,
        "long": True,
    },
)

pv_new = tips_new.valuation(market).pv
pv_flr = tips_flr.valuation(market).pv
pv_unflr = tips_unflr.valuation(market).pv
pv_zcf = zc_floor.valuation(market).pv
pv_yoyc = yoy_cap.valuation(market).pv

print(f"5Y 1.75% New TIPS (Base 315)   : PV {pv_new:,.2f} USD")
print(
    f"Deflated-Base TIPS (Base 365)  : Floored {pv_flr:,.2f} | "
    f"Unfloored {pv_unflr:,.2f} | Floor lift {pv_flr - pv_unflr:+,.2f} USD"
)
print(
    f"5Y 0% ZC Deflation Floor       : PV {pv_zcf:,.2f} USD | "
    f"5Y 3% YoY Cap : PV {pv_yoyc:,.2f} USD"
)
