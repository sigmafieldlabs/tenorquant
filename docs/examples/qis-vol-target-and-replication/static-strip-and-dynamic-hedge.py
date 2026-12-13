import tenorquant as tq

static_rep = tq.analyze_qis_and_hedging_report(
    {"mode": "static_replication", "spot": 100.0}
)
print(static_rep)

dyn_hedge = tq.analyze_qis_and_hedging_report(
    {
        "mode": "dynamic_hedge",
        "spot": 100.0,
        "world_vol": 0.24,
        "hedger_vol": 0.20,
        "rebalance_steps": 52,
        "half_spread_bps": 5.0,
    }
)
print(dyn_hedge)
dyn_hedge.show()
