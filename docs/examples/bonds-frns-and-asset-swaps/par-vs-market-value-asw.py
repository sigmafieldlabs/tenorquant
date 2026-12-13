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

par_asw = tq.Trade.from_payload(
    "ASW-PAR-9650",
    {
        "type": "bond_asset_swap",
        "currency": "USD",
        "issue_date": "2026-11-20",
        "maturity_date": "2031-11-20",
        "coupon_rate": 0.0350,
        "notional": 10_000_000.0,
        "bond_clean_price": 96.50,
        "float_convention": "USD.SOFR.OIS",
        "market_value_mode": False,
    },
)
mv_asw = tq.Trade.from_payload(
    "ASW-MV-9650",
    {
        "type": "bond_asset_swap",
        "currency": "USD",
        "issue_date": "2026-11-20",
        "maturity_date": "2031-11-20",
        "coupon_rate": 0.0350,
        "notional": 10_000_000.0,
        "bond_clean_price": 96.50,
        "float_convention": "USD.SOFR.OIS",
        "market_value_mode": True,
    },
)
off_asw = tq.Trade.from_payload(
    "ASW-PAR-25BP",
    {
        "type": "bond_asset_swap",
        "currency": "USD",
        "issue_date": "2026-11-20",
        "maturity_date": "2031-11-20",
        "coupon_rate": 0.0350,
        "notional": 10_000_000.0,
        "bond_clean_price": 96.50,
        "spread": 0.0025,
        "float_convention": "USD.SOFR.OIS",
        "market_value_mode": False,
    },
)

s_par = (par_asw.valuation(market).par_rate_or_spread or 0.0) * 10_000.0
s_mv = (mv_asw.valuation(market).par_rate_or_spread or 0.0) * 10_000.0
ratio = s_mv / s_par

print(f"Par-Par ASW (96.50 clean)      : Fair spread {s_par:+.2f} bps")
print(f"Market-Value ASW (96.50 clean) : Fair spread {s_mv:+.2f} bps")
print(
    f"Spread ratio (MV / Par-Par)    : {ratio:.4f} "
    f"(100 / 96.50 = {100.0 / 96.50:.4f})"
)
risk = off_asw.risk(market)
print(risk)
risk.show()
