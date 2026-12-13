import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:1Y": 0.0420,
        "USD.SOFR.OIS:3Y": 0.0402,
        "USD.SOFR.OIS:5Y": 0.0392,
        "HAZARD:NAME1.SNRFOR.USD.XR14:5Y": 0.0200,
        "HAZARD:NAME2.SNRFOR.USD.XR14:5Y": 0.0220,
        "HAZARD:NAME3.SNRFOR.USD.XR14:5Y": 0.0240,
        "HAZARD:NAME4.SNRFOR.USD.XR14:5Y": 0.0260,
        "HAZARD:NAME5.SNRFOR.USD.XR14:5Y": 0.0280,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "3Y", "5Y"],
        },
        *[
            {
                "type": "direct_credit_curve",
                "credit_id": f"NAME{i}.SNRFOR.USD.XR14",
                "input_kind": "hazard_rate",
                "recovery_rate": 0.40,
                "pillars": ["5Y"],
            }
            for i in [1, 2, 3, 4, 5]
        ],
    ],
)

setup = {
    "schema_version": 1,
    "name": "tranche-setup",
    "category_assignments": {
        "credit": {
            "model_id": "CREDIT.COPULA",
            "engine": {"engine": "closed_form"},
        }
    },
}
pool = [
    {
        "credit": {
            "entity": f"NAME{i}",
            "tier": "SNRFOR",
            "doc_clause": "XR14",
            "currency": "USD",
        },
        "weight": 0.20,
        "recovery_rate": 0.40,
    }
    for i in [1, 2, 3, 4, 5]
]
dates = ["2026-11-20", "2028-11-20", "2030-11-20", "2031-11-20"]


def make_tranche(tid: str, att: float, det: float, cpn: float, rho: float):
    return tq.Trade.structured(
        {
            "schema_version": 1,
            "trade_id": tid,
            "product_category": "credit",
            "setup": setup,
            "spec": {
                "type": "cds_index_tranche",
                "index_name": "BESPOKE-5",
                "constituents": pool,
                "attach": att,
                "detach": det,
                "notional": 10_000_000.0,
                "running_coupon": cpn,
                "upfront_fee_fraction": 0.0,
                "compound_correlation": rho,
                "currency": "USD",
                "schedule_dates": dates,
                "is_protection_buyer": True,
            },
        },
        [],
    )


for rho in [0.15, 0.55]:
    eq = make_tranche("EQ-0-15", 0.00, 0.15, 0.0500, rho).valuation(market).pv
    sr = make_tranche("SR-30-60", 0.30, 0.60, 0.0100, rho).valuation(market).pv
    print(
        f"Corr rho={rho:.2f} | Equity [0-15%] PV {eq:+,.2f} | "
        f"Senior [30-60%] PV {sr:+,.2f} USD"
    )

mezz = make_tranche("MEZZ-15-30", 0.15, 0.30, 0.0100, 0.30)
risk = mezz.risk(market)
print(risk)
risk.show()
