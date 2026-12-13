import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:1Y": 0.0420,
        "USD.SOFR.OIS:3Y": 0.0402,
        "USD.SOFR.OIS:5Y": 0.0392,
        "HAZARD:NAME1.SNRFOR.USD.XR14:5Y": 0.0180,
        "HAZARD:NAME2.SNRFOR.USD.XR14:5Y": 0.0200,
        "HAZARD:NAME3.SNRFOR.USD.XR14:5Y": 0.0220,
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
            for i in [1, 2, 3]
        ],
    ],
)

setup = {
    "schema_version": 1,
    "name": "copula-setup",
    "category_assignments": {
        "credit": {
            "model_id": "CREDIT.COPULA",
            "engine": {"engine": "closed_form"},
        }
    },
}
constituents = [
    {
        "credit": {
            "entity": f"NAME{i}",
            "tier": "SNRFOR",
            "doc_clause": "XR14",
            "currency": "USD",
        },
        "weight": 1.0 / 3.0,
        "recovery_rate": 0.40,
    }
    for i in [1, 2, 3]
]
dates = ["2026-11-20", "2028-11-20", "2030-11-20", "2031-11-20"]


def ntd_pv(k: int, rho: float) -> float:
    t = tq.Trade.structured(
        {
            "schema_version": 1,
            "trade_id": f"NTD-{k}",
            "product_category": "credit",
            "setup": setup,
            "spec": {
                "type": "nth_to_default_basket",
                "basket_id": "CORP-3NAME",
                "constituents": constituents,
                "k": k,
                "correlation": rho,
                "notional": 10_000_000.0,
                "coupon": 0.0100,
                "currency": "USD",
                "schedule_dates": dates,
                "is_protection_buyer": True,
            },
        },
        [],
    )
    return t.valuation(market).pv


for rho in [0.05, 0.40, 0.80]:
    pv1 = ntd_pv(1, rho)
    pv3 = ntd_pv(3, rho)
    print(
        f"Corr rho={rho:.2f} | 1st-to-Default PV {pv1:+,.2f} | "
        f"3rd-to-Default PV {pv3:+,.2f} USD"
    )
