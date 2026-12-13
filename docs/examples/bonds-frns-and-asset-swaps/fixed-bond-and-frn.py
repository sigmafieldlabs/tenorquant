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

bond = tq.Trade.from_payload(
    "UST-425-31",
    {
        "type": "fixed_bond",
        "currency": "USD",
        "issue_date": "2026-05-15",
        "maturity_date": "2031-11-15",
        "coupon_rate": 0.0425,
        "notional": 10_000_000.0,
        "frequency": "semi_annual",
        "day_count": "act_act_icma",
    },
)
frn = tq.Trade.from_payload(
    "SOFR-FRN-31",
    {
        "type": "frn",
        "convention": "USD.SOFR.OIS",
        "issue_date": "2026-11-20",
        "maturity_date": "2031-11-20",
        "quoted_margin": 0.0035,
        "notional": 10_000_000.0,
        "frequency": "quarterly",
    },
)

b_val = bond.valuation(market)
f_val = frn.valuation(market)
b_risk = bond.risk(market)
f_risk = frn.risk(market)
b_dv01 = float(sum(b_risk.delta))
f_dv01 = float(sum(f_risk.delta))

dirty_100 = b_val.pv / 100_000.0
ai_100 = 100.0 * 0.0425 * (5.0 / (2.0 * 181.0))
clean_100 = dirty_100 - ai_100

print(
    f"5Y 4.25% Bond : Dirty {dirty_100:.4f} | Clean {clean_100:.4f} | "
    f"AI {ai_100:.4f} | DV01 {b_dv01:+.2f} USD/bp"
)
print(
    f"5Y SOFR+35bp  : Dirty {f_val.pv / 100_000.0:.4f} | "
    f"PV {f_val.pv:,.2f} USD | DV01 {f_dv01:+.2f} USD/bp"
)
print(b_risk)
