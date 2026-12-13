import tenorquant as tq

quotes = tq.datasets.equity_and_single_stock_quotes()
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["6M", "1Y", "2Y"],
        },
        {"type": "equity_spot", "index": "SPX"},
    ],
)

models = [
    {
        "schema_version": 1,
        "id": "SPX.HESTON",
        "spec": {
            "type": "equity_heston",
            "underlying": "SPX",
            "currency": "USD",
            "dividend_plus_borrow_rate": 0.0150,
            "v0": 0.0324,
            "kappa": 2.0,
            "theta": 0.0361,
            "xi": 0.38,
            "rho": -0.70,
        },
    }
]
setup = {
    "schema_version": 1,
    "name": "eq-heston-mc",
    "category_assignments": {
        "eq_note": {
            "model_id": "SPX.HESTON",
            "engine": {
                "engine": "monte_carlo",
                "paths": 1024,
                "seed": 42,
                "quasi_random": True,
                "antithetic": True,
                "brownian_bridge": True,
                "lsmc_basis": None,
                "smoothing_half_width": 0.01,
            },
        }
    },
}


def build_phoenix(memory: bool) -> tq.Trade:
    return tq.Trade.structured(
        {
            "schema_version": 1,
            "trade_id": "SPX-PHOENIX-2Y",
            "product_category": "eq_note",
            "setup": setup,
            "spec": {
                "type": "equity_autocallable",
                "currency": "USD",
                "notional": 10_000_000.0,
                "initial_spot": 5900.0,
                "observation_dates": [
                    "2027-05-20",
                    "2027-11-22",
                    "2028-05-22",
                    "2028-11-20",
                ],
                "autocall_barrier_ratios": [1.00, 0.98, 0.95, 0.92],
                "coupon_barrier_ratio": 0.75,
                "periodic_coupon": 0.0450,
                "memory_coupon": memory,
                "put_knock_in_ratio": 0.65,
                "put_strike_ratio": 1.00,
                "smoothing_width_ratio": 0.01,
            },
        },
        models,
    )


phx_no_mem = build_phoenix(False)
phx_mem = build_phoenix(True)
pv_no = phx_no_mem.valuation(market).pv
pv_mem = phx_mem.valuation(market).pv

print(f"Step-Down Phoenix (No Memory) PV : {pv_no:,.2f} USD")
print(f"Step-Down Phoenix (Memory)    PV : {pv_mem:,.2f} USD")
print(f"Snowball Memory Coupon Value     : {pv_mem - pv_no:+,.2f} USD")
risk = phx_mem.risk(market)
print(risk)
risk.show()
