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

cpi_5y_lag = market.cpi_value("US.CPI.U", "2031-08-20")

zciis = tq.Trade.from_payload(
    "ZCIIS-5Y-215",
    {
        "type": "zc_inflation_swap",
        "cpi_index": "US.CPI.U",
        "currency": "USD",
        "tenor": "5Y",
        "notional": 20_000_000.0,
        "fixed_rate": 0.0215,
        "base_cpi": 315.0,
        "observation_lag_months": 3,
        "pay_fixed": True,
    },
)
z_val = zciis.valuation(market)
z_par = (z_val.par_rate_or_spread or 0.0) * 100.0

yoyiis = tq.Trade.from_payload(
    "YOYIIS-5Y-PAR",
    {
        "type": "yoy_inflation_swap",
        "cpi_index": "US.CPI.U",
        "currency": "USD",
        "tenor": "5Y",
        "notional": 20_000_000.0,
        "observation_lag_months": 3,
        "pay_fixed": True,
    },
)
y_par = (yoyiis.valuation(market).par_rate_or_spread or 0.0) * 100.0

print(f"5Y Lagged CPI (Aug 2031) : {cpi_5y_lag:.4f} (Base 315.0000)")
print(f"5Y ZCIIS (2.15% K)       : PV {z_val.pv:+.2f} USD | Par {z_par:.4f}%")
print(f"5Y YoYIIS (annual)       : Par YoY rate {y_par:.4f}%")
risk = zciis.risk(market)
print(risk)
risk.show()
