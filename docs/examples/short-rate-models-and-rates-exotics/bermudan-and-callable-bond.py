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

models = [
    {
        "schema_version": 1,
        "id": "USD.HW1F",
        "spec": {
            "type": "hull_white1_f",
            "currency": "USD",
            "mean_reversion": 0.04,
            "volatility": 0.0085,
            "terminal_horizon": 6.0,
        },
    }
]
setup = {
    "schema_version": 1,
    "name": "hw-tree-setup",
    "category_assignments": {
        "rates_tree": {
            "model_id": "USD.HW1F",
            "engine": {"engine": "trinomial_tree", "steps": 120},
        }
    },
}

euro_1y3y = tq.Trade.structured(
    {
        "schema_version": 1,
        "trade_id": "EURO-1Y3Y",
        "product_category": "rates_tree",
        "setup": setup,
        "spec": {
            "type": "bermudan_swaption",
            "currency": "USD",
            "is_payer": True,
            "notional": 10_000_000.0,
            "fixed_rate": 0.0395,
            "start_date": "2027-11-22",
            "payment_dates": ["2028-11-20", "2029-11-20", "2030-11-20"],
            "accruals": [1.0, 1.0, 1.0],
            "exercise_dates": ["2027-11-22"],
        },
    },
    models,
)
berm_3nc1 = tq.Trade.structured(
    {
        "schema_version": 1,
        "trade_id": "BERM-4NC1",
        "product_category": "rates_tree",
        "setup": setup,
        "spec": {
            "type": "bermudan_swaption",
            "currency": "USD",
            "is_payer": True,
            "notional": 10_000_000.0,
            "fixed_rate": 0.0395,
            "start_date": "2027-11-22",
            "payment_dates": ["2028-11-20", "2029-11-20", "2030-11-20"],
            "accruals": [1.0, 1.0, 1.0],
            "exercise_dates": ["2027-11-22", "2028-11-20", "2029-11-20"],
        },
    },
    models,
)
callable_bond = tq.Trade.structured(
    {
        "schema_version": 1,
        "trade_id": "CALL-BOND-4NC1",
        "product_category": "rates_tree",
        "setup": setup,
        "spec": {
            "type": "callable_bond",
            "currency": "USD",
            "face_amount": 10_000_000.0,
            "coupon_rate": 0.0440,
            "payment_dates": [
                "2027-11-22",
                "2028-11-20",
                "2029-11-20",
                "2030-11-20",
            ],
            "accruals": [1.0, 1.0, 1.0, 1.0],
            "call_schedule": [
                ["2027-11-22", 1.0],
                ["2028-11-20", 1.0],
                ["2029-11-20", 1.0],
            ],
        },
    },
    models,
)

pv_euro = euro_1y3y.valuation(market).pv
pv_berm = berm_3nc1.valuation(market).pv
switch_val = pv_berm - pv_euro
pv_call = callable_bond.valuation(market).pv
risk = berm_3nc1.risk(market)

print(f"Co-terminal 1Yx3Y European PV : {pv_euro:,.2f} USD")
print(f"Annual 4NC1 Bermudan PV       : {pv_berm:,.2f} USD")
print(f"Multi-date switch optionity   : {switch_val:+,.2f} USD")
print(f"4.40% Callable Bond (par call): {pv_call:,.2f} USD")
print(risk)
risk.show()
