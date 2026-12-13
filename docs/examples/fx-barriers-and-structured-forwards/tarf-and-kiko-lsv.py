import tenorquant as tq

quotes = tq.datasets.desk_quotes()
market = tq.datasets.calibrate_desk_market(quotes)

schedule = [
    ["2027-02-18", "2027-02-22"],
    ["2027-05-20", "2027-05-24"],
    ["2027-08-20", "2027-08-24"],
    ["2027-11-18", "2027-11-22"],
]


def lsv_context(mix: float) -> tuple[list[dict], dict]:
    models = [
        {
            "schema_version": 1,
            "id": "EURUSD.LSV",
            "spec": {
                "type": "local_stochastic_vol",
                "pair": "EURUSD",
                "v0": 0.0070,
                "kappa": 1.80,
                "theta": 0.0072,
                "xi": 0.28,
                "rho": -0.35,
                "mixing_factor": mix,
            },
        }
    ]
    setup = {
        "schema_version": 1,
        "name": "fx-lsv-mc",
        "category_assignments": {
            "fx_mc": {
                "model_id": "EURUSD.LSV",
                "engine": {
                    "engine": "monte_carlo",
                    "paths": 512,
                    "seed": 77,
                    "quasi_random": True,
                    "antithetic": True,
                    "brownian_bridge": True,
                    "lsmc_basis": None,
                    "smoothing_half_width": 0.002,
                },
            }
        },
    }
    return models, setup


def build_tarf(mix: float, paid: float) -> tq.Trade:
    models, setup = lsv_context(mix)
    return tq.Trade.structured(
        {
            "schema_version": 1,
            "trade_id": "EURUSD-TARF-1Y",
            "product_category": "fx_mc",
            "setup": setup,
            "state": {
                "schema_version": 1,
                "alive": True,
                "exercised": False,
                "exercise_date": None,
                "knocked_in": False,
                "paid_to_date": paid,
                "accumulated_units": 0.0,
            },
            "spec": {
                "type": "fx_tarf",
                "fx_observable": "SPOT",
                "settlement_currency": "USD",
                "base_notional": 1_000_000.0,
                "strike": 1.0750,
                "downside_gearing": 2.0,
                "target_profit": 60_000.0,
                "exact_cap": True,
                "schedule": schedule,
            },
        },
        models,
    )


models_55, setup_55 = lsv_context(0.55)
kiko = tq.Trade.structured(
    {
        "schema_version": 1,
        "trade_id": "EURUSD-KIKO-1Y",
        "product_category": "fx_mc",
        "setup": setup_55,
        "spec": {
            "type": "fx_kiko",
            "fx_observable": "SPOT",
            "settlement_currency": "USD",
            "base_notional": 1_000_000.0,
            "strike": 1.0800,
            "knock_in_lower": 1.0300,
            "knock_out_upper": 1.1400,
            "is_forward_payoff": True,
            "observation_dates": [row[0] for row in schedule],
            "delivery_date": "2027-11-22",
        },
    },
    models_55,
)

pv_lv = build_tarf(0.0, 0.0).valuation(market).pv
pv_lsv = build_tarf(0.55, 0.0).valuation(market).pv
pv_sv = build_tarf(1.0, 0.0).valuation(market).pv
pv_seasoned = build_tarf(0.55, 40_000.0).valuation(market).pv
pv_kiko = kiko.valuation(market).pv

print(f"TARF PV @ Dupire Local Vol (mix=0.00) : {pv_lv:+,.2f} USD")
print(f"TARF PV @ Blended LSV      (mix=0.55) : {pv_lsv:+,.2f} USD")
print(f"TARF PV @ Full Heston SV   (mix=1.00) : {pv_sv:+,.2f} USD")
print(f"Seasoned TARF ($40k/$60k paid) PV     : {pv_seasoned:+,.2f} USD")
print(f"1Y KIKO Forward [1.03 KI / 1.14 KO]   : {pv_kiko:+,.2f} USD")
