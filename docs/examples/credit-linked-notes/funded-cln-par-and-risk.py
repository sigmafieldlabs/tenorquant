import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:1Y": 0.0420,
        "USD.SOFR.OIS:2Y": 0.0408,
        "USD.SOFR.OIS:3Y": 0.0402,
        "CDS.ACME.SNRFOR.USD.XR14:1Y": 0.0095,
        "CDS.ACME.SNRFOR.USD.XR14:3Y": 0.0135,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "2Y", "3Y"],
        },
        {
            "type": "cds_curve",
            "credit_id": "ACME.SNRFOR.USD.XR14",
            "terms": ["1Y", "3Y"],
            "running_coupon": 0.01,
            "recovery_rate": 0.40,
        },
    ],
)

setup = {
    "schema_version": 1,
    "name": "credit-analytic",
    "category_assignments": {
        "credit": {
            "model_id": "CREDIT.CURVE",
            "engine": {"engine": "closed_form"},
        }
    },
}
ref_key = {
    "entity": "ACME",
    "tier": "SNRFOR",
    "doc_clause": "XR14",
    "currency": "USD",
}
dates = ["2026-11-20", "2027-11-22", "2028-11-20", "2029-11-20"]

cln_float = tq.Trade.structured(
    {
        "schema_version": 1,
        "trade_id": "CLN-FLOAT-3Y",
        "product_category": "credit",
        "setup": setup,
        "spec": {
            "type": "credit_linked_note",
            "reference_credit": ref_key,
            "reference_recovery": 0.40,
            "notional": 10_000_000.0,
            "coupon_or_spread": 0.0135,
            "is_floating_spread": True,
            "schedule_dates": dates,
        },
    },
    [],
)
cln_fixed = tq.Trade.structured(
    {
        "schema_version": 1,
        "trade_id": "CLN-FIXED-3Y",
        "product_category": "credit",
        "setup": setup,
        "spec": {
            "type": "credit_linked_note",
            "reference_credit": ref_key,
            "reference_recovery": 0.40,
            "notional": 10_000_000.0,
            "coupon_or_spread": 0.0535,
            "is_floating_spread": False,
            "schedule_dates": dates,
        },
    },
    [],
)

pv_flt = cln_float.valuation(market).pv
pv_fix = cln_fixed.valuation(market).pv
print(f"3Y Floating CLN (SOFR + 135bp) PV : {pv_flt:,.2f} USD")
print(f"3Y Fixed-Coupon CLN (5.35%)    PV : {pv_fix:,.2f} USD")
risk = cln_fixed.risk(market)
print(risk)
risk.show()
