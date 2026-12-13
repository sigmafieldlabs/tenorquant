import tenorquant as tq

quotes = tq.datasets.hybrid_cross_asset_quotes()
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "2Y", "5Y"],
        },
        {
            "type": "rate_curve",
            "convention": "JPY.TONA.OIS",
            "tenors": ["1Y", "2Y", "5Y"],
        },
        {"type": "fx_spot", "pair": "USDJPY"},
    ],
)

models = [
    {
        "schema_version": 1,
        "id": "HYB.USDJPY.2CHW",
        "spec": {
            "type": "two_currency_rates_fx",
            "pair": "USDJPY",
            "a_dom": 0.03,
            "sigma_dom": 0.007,
            "a_for": 0.05,
            "sigma_for": 0.010,
            "sigma_fx": 0.11,
            "rho_df": 0.25,
            "rho_dx": -0.30,
            "rho_fx": -0.20,
        },
    }
]
setup = {
    "schema_version": 1,
    "name": "prdc-2chw",
    "category_assignments": {
        "prdc": {
            "model_id": "HYB.USDJPY.2CHW",
            "engine": {
                "engine": "monte_carlo",
                "paths": 1024,
                "seed": 77,
                "quasi_random": False,
                "antithetic": True,
                "brownian_bridge": False,
                "lsmc_basis": None,
                "smoothing_half_width": None,
            },
        }
    },
}


def build_prdc(call_idx, tarn):
    return tq.Trade.structured(
        {
            "schema_version": 1,
            "trade_id": "USDJPY-PRDC-3Y",
            "product_category": "prdc",
            "setup": setup,
            "spec": {
                "type": "callable_prdc",
                "pair": "USDJPY",
                "notional": 100_000_000.0,
                "initial_fx": 150.0,
                "foreign_gearing": 0.08,
                "domestic_deduction": 0.04,
                "coupon_cap": 0.10,
                "coupon_dates": ["2027-11-22", "2028-11-20", "2029-11-20"],
                "accruals": [1.0, 1.0, 1.0],
                "callable_from_index": call_idx,
                "tarn_cap": tarn,
            },
        },
        models,
    )


pv_nc = build_prdc(None, None).valuation(market).pv
pv_call = build_prdc(1, None).valuation(market).pv
pv_tarn = build_prdc(None, 0.09).valuation(market).pv

print(f"Non-Callable 3Y USDJPY PRDC Coupon PV : {pv_nc:,.2f} JPY")
print(f"Bermudan Callable (Yr 2+) PRDC PV     : {pv_call:,.2f} JPY")
print(f"Issuer Bermudan Call Option Value     : {pv_nc - pv_call:,.2f} JPY")
print(f"TARN-Capped (9% Target) PRDC PV       : {pv_tarn:,.2f} JPY")
