import tenorquant as tq

quotes = tq.datasets.desk_quotes()
market = tq.datasets.calibrate_desk_market(quotes)

models = [
    {
        "schema_version": 1,
        "id": "EURUSD.GK",
        "spec": {
            "type": "garman_kohlhagen",
            "pair": "EURUSD",
            "volatility": 0.0845,
        },
    }
]
setup = {
    "schema_version": 1,
    "name": "fx-closed-form",
    "category_assignments": {
        "fx_analytic": {
            "model_id": "EURUSD.GK",
            "engine": {"engine": "closed_form"},
        }
    },
}


def make_barrier(tid: str, knock: str) -> tq.Trade:
    return tq.Trade.structured(
        {
            "schema_version": 1,
            "trade_id": tid,
            "product_category": "fx_analytic",
            "setup": setup,
            "spec": {
                "type": "fx_barrier_option",
                "pair": "EURUSD",
                "option_type": "call",
                "strike": 1.0900,
                "base_notional": 5_000_000.0,
                "expiry_date": "2027-11-20",
                "barrier": {
                    "knock": knock,
                    "lower_level": 1.0300,
                    "upper_level": None,
                    "rebate": 0.0,
                    "monitoring": {"kind": "continuous"},
                },
            },
        },
        models,
    )


dko = make_barrier("EURUSD-DKO-103", "out")
dki = make_barrier("EURUSD-DKI-103", "in")
van = tq.Trade.fx_option(
    "EURUSD-VAN-109",
    "EURUSD",
    "2027-11-20",
    strike=1.0900,
    base_notional=5_000_000.0,
    call=True,
    volatility=0.0845,
)
dnt = tq.Trade.structured(
    {
        "schema_version": 1,
        "trade_id": "EURUSD-DNT",
        "product_category": "fx_analytic",
        "setup": setup,
        "spec": {
            "type": "fx_touch_option",
            "pair": "EURUSD",
            "touch_kind": {
                "kind": "double_no_touch",
                "lower": 1.0400,
                "upper": 1.1300,
            },
            "payout": 250_000.0,
            "expiry_date": "2027-05-20",
        },
    },
    models,
)
dci = tq.Trade.structured(
    {
        "schema_version": 1,
        "trade_id": "EURUSD-DCI-6M",
        "product_category": "fx_analytic",
        "setup": setup,
        "spec": {
            "type": "dual_currency_investment",
            "pair": "EURUSD",
            "principal_quote": 1_085_000.0,
            "enhanced_coupon_rate": 0.0780,
            "accrual_fraction": 0.5,
            "conversion_strike": 1.0850,
            "start_date": "2026-11-20",
            "expiry_date": "2027-05-20",
            "delivery_date": "2027-05-24",
        },
    },
    models,
)

pv_ko = dko.valuation(market).pv
pv_ki = dki.valuation(market).pv
pv_van = van.valuation(market).pv
pv_dnt = dnt.valuation(market).pv
pv_dci = dci.valuation(market).pv

print(f"Down-and-Out Call (1.03 B) : {pv_ko:,.2f} USD")
print(f"Down-and-In  Call (1.03 B) : {pv_ki:,.2f} USD")
print(
    f"DKO + DKI vs Vanilla Call  : {pv_ko + pv_ki:,.2f} vs {pv_van:,.2f} USD"
)
print(f"6M Double-No-Touch [1.04, 1.13] ($250k) : {pv_dnt:,.2f} USD")
print(f"6M 7.80% Dual Currency Deposit ($1.085M): {pv_dci:,.2f} USD")
risk = dko.risk(market)
print(risk)
risk.show()
