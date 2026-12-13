import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:6M": 0.0425,
        "USD.SOFR.OIS:1Y": 0.0410,
        "CM.FWD:HENRY_HUB:F27": 4.10,
        "CM.FWD:HENRY_HUB:G27": 3.95,
        "CM.FWD:HENRY_HUB:H27": 3.45,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["6M", "1Y"],
        },
        {
            "type": "commodity_forward_curve",
            "index": "HENRY_HUB",
            "contract_months": ["F27", "G27", "H27"],
        },
    ],
)

base_top = tq.Trade.from_payload(
    "HH-TOP-BASE-F27",
    {
        "type": "commodity_swing",
        "index": "HENRY_HUB",
        "contract_month": "F27",
        "maturity_date": "2026-12-29",
        "strike": 4.00,
        "volatility": 0.55,
        "min_daily_quantity": 10_000.0,
        "max_daily_quantity": 10_000.0,
        "min_cumulative_quantity": 310_000.0,
        "max_cumulative_quantity": 310_000.0,
        "exercise_dates_count": 31,
        "long": True,
    },
)
swing_dec = tq.Trade.from_payload(
    "HH-SWING-DEC-F27",
    {
        "type": "commodity_swing",
        "index": "HENRY_HUB",
        "contract_month": "F27",
        "maturity_date": "2026-12-29",
        "strike": 4.00,
        "volatility": 0.55,
        "min_daily_quantity": 10_000.0,
        "max_daily_quantity": 25_000.0,
        "min_cumulative_quantity": 310_000.0,
        "max_cumulative_quantity": 775_000.0,
        "exercise_dates_count": 31,
        "long": True,
    },
)
coupled = tq.Trade.from_payload(
    "HH-SWING-COUPLED",
    {
        "type": "commodity_swing",
        "index": "HENRY_HUB",
        "contract_month": "F27",
        "maturity_date": "2026-12-29",
        "strike": 4.00,
        "volatility": 0.55,
        "min_daily_quantity": 10_000.0,
        "max_daily_quantity": 25_000.0,
        "min_cumulative_quantity": 310_000.0,
        "max_cumulative_quantity": 500_000.0,
        "exercise_dates_count": 31,
        "long": True,
    },
)

pv_base = base_top.valuation(market).pv
pv_swing = swing_dec.valuation(market).pv
flex_pv = pv_swing - pv_base

guard_triggered = False
try:
    coupled.valuation(market)
except tq.ValidationError:
    guard_triggered = True

print(f"Mandatory 310k MMBtu Take-or-Pay : PV {pv_base:+,.2f} USD")
print(
    f"Decoupled 310k-775k Gas Swing    : PV {pv_swing:+,.2f} USD "
    f"(Flex +{flex_pv:,.2f} USD)"
)
print(f"CM06 coupled-ACQ guard triggered : {str(guard_triggered).lower()}")
