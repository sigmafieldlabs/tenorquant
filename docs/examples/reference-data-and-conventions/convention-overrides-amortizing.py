import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-12-15",
    {
        "USD.SOFR.OIS:1Y": 0.0420,
        "USD.SOFR.OIS:2Y": 0.0410,
        "USD.SOFR.OIS:5Y": 0.0405,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "2Y", "5Y"],
        }
    ],
)

bullet = tq.Trade.ois(
    "CORP-5Y",
    "USD.SOFR.OIS",
    "5Y",
    notional=10_000_000.0,
    fixed_rate=0.0350,
    pay_fixed=True,
)
amort = bullet.with_policy(
    {},
    convention_overrides={
        "fixed_frequency": "quarterly",
        "fixed_day_count": "thirty360_bond_basis",
        "rfr_method": "averaging",
        "lookback_days": 2,
        "lockout_days": 2,
        "notional_profile": {
            "mode": "linear_amortizing",
            "final_notional": 2_000_000.0,
        },
    },
)

b_risk = bullet.risk(market)
a_risk = amort.risk(market)
b_dv01 = float(sum(b_risk.delta))
a_dv01 = float(sum(a_risk.delta))

print(f"Bullet 10M     : PV {b_risk.pv:+.2f} USD | DV01 {b_dv01:+.2f} USD/bp")
print(f"Amort 10M->2M  : PV {a_risk.pv:+.2f} USD | DV01 {a_dv01:+.2f} USD/bp")
print(a_risk)
a_risk.show()
