import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:1Y": 0.0420,
        "USD.SOFR.OIS:2Y": 0.0405,
        "USD.SOFR.OIS:5Y": 0.0390,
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
models = [
    {
        "schema_version": 1,
        "id": "USD.HW1F",
        "spec": {
            "type": "hull_white1_f",
            "currency": "USD",
            "discount_curve": None,
            "mean_reversion": 0.03,
            "volatility": 0.0085,
            "terminal_horizon": 6.0,
        },
    }
]
berm_spec = {
    "type": "bermudan_swaption",
    "currency": "USD",
    "is_payer": True,
    "notional": 10_000_000.0,
    "fixed_rate": 0.0390,
    "start_date": "2027-11-22",
    "payment_dates": ["2028-11-20", "2029-11-20", "2030-11-20"],
    "accruals": [1.0, 1.0, 1.0],
    "exercise_dates": ["2027-11-22", "2028-11-20", "2029-11-20"],
}


def price_with_engine(engine_cfg: dict) -> tq.Trade:
    setup = {
        "schema_version": 1,
        "name": "hotswap-setup",
        "category_assignments": {
            "rates_berm": {"model_id": "USD.HW1F", "engine": engine_cfg}
        },
    }
    return tq.Trade.structured(
        {
            "schema_version": 1,
            "trade_id": "BERM-1Y3Y-USD",
            "product_category": "rates_berm",
            "setup": setup,
            "spec": berm_spec,
        },
        models,
    )


tree_trd = price_with_engine({"engine": "trinomial_tree", "steps": 120})
pde_trd = price_with_engine(
    {
        "engine": "pde1_d",
        "space_steps": 120,
        "time_steps": 80,
        "std_devs": 5.0,
        "rannacher_steps": 2,
    }
)
lsmc_trd = price_with_engine(
    {
        "engine": "monte_carlo",
        "paths": 2048,
        "seed": 42,
        "quasi_random": True,
        "antithetic": True,
        "brownian_bridge": True,
        "lsmc_basis": {"kind": "laguerre", "degree": 2},
        "smoothing_half_width": None,
    }
)

print(
    f"Trinomial Tree (120 steps) Bermudan PV : "
    f"{tree_trd.valuation(market).pv:,.2f} USD"
)
print(
    f"1D Rannacher PDE (120x80)  Bermudan PV : "
    f"{pde_trd.valuation(market).pv:,.2f} USD"
)
print(
    f"Sobol LSMC (2048 paths)    Bermudan PV : "
    f"{lsmc_trd.valuation(market).pv:,.2f} USD"
)
