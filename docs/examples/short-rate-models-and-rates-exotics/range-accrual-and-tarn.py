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
        "id": "USD.G2PP",
        "spec": {
            "type": "g2_plus_plus",
            "currency": "USD",
            "a": 0.05,
            "sigma": 0.0075,
            "b": 0.35,
            "eta": 0.0060,
            "rho": -0.65,
            "terminal_horizon": 4.0,
        },
    }
]
setup = {
    "schema_version": 1,
    "name": "g2-mc-setup",
    "category_assignments": {
        "rates_mc": {
            "model_id": "USD.G2PP",
            "engine": {
                "engine": "monte_carlo",
                "paths": 1024,
                "seed": 42,
                "quasi_random": True,
                "antithetic": True,
                "brownian_bridge": True,
                "lsmc_basis": None,
                "smoothing_half_width": 0.001,
            },
        }
    },
}

range_note = tq.Trade.structured(
    {
        "schema_version": 1,
        "trade_id": "RA-CORRIDOR-1Y",
        "product_category": "rates_mc",
        "setup": setup,
        "spec": {
            "type": "range_accrual",
            "currency": "USD",
            "notional": 10_000_000.0,
            "max_coupon_rate": 0.0580,
            "primary_corridor": ["RATE:0.5", 0.0300, 0.0525],
            "periods": [
                {
                    "observation_dates": [
                        "2027-02-22",
                        "2027-05-20",
                        "2027-08-20",
                        "2027-11-18",
                    ],
                    "payment_date": "2027-11-22",
                    "year_fraction": 1.0,
                }
            ],
        },
    },
    models,
)
tarn_note = tq.Trade.structured(
    {
        "schema_version": 1,
        "trade_id": "TARN-3Y-CAP",
        "product_category": "rates_mc",
        "setup": setup,
        "spec": {
            "type": "target_redemption_note",
            "currency": "USD",
            "notional": 10_000_000.0,
            "rate_observable": "RATE:1.0",
            "strike_rate": 0.0900,
            "gearing": 1.5,
            "target_coupon_amount": 800_000.0,
            "include_principal_redemption": True,
            "schedule": [
                ["2027-11-18", "2027-11-22", 1.0],
                ["2028-11-16", "2028-11-20", 1.0],
                ["2029-11-16", "2029-11-20", 1.0],
            ],
        },
    },
    models,
)

pv_ra = range_note.valuation(market).pv
pv_tarn = tarn_note.valuation(market).pv
print(f"1Y Corridor Range Accrual Coupon PV : {pv_ra:,.2f} USD")
print(f"3Y Inverse-Floater TARN Note PV     : {pv_tarn:,.2f} USD")
