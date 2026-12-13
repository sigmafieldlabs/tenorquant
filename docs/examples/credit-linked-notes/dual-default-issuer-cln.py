import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:1Y": 0.0420,
        "USD.SOFR.OIS:3Y": 0.0402,
        "CDS.ACME.SNRFOR.USD.XR14:1Y": 0.0095,
        "CDS.ACME.SNRFOR.USD.XR14:3Y": 0.0135,
        "HAZARD:ISSUERBK.SNRFOR.USD.XR14:1Y": 0.0065,
        "HAZARD:ISSUERBK.SNRFOR.USD.XR14:3Y": 0.0085,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "3Y"],
        },
        {
            "type": "cds_curve",
            "credit_id": "ACME.SNRFOR.USD.XR14",
            "terms": ["1Y", "3Y"],
            "running_coupon": 0.01,
            "recovery_rate": 0.40,
        },
        {
            "type": "direct_credit_curve",
            "credit_id": "ISSUERBK.SNRFOR.USD.XR14",
            "input_kind": "hazard_rate",
            "recovery_rate": 0.40,
            "pillars": ["1Y", "3Y"],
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
iss_key = {
    "entity": "ISSUERBK",
    "tier": "SNRFOR",
    "doc_clause": "XR14",
    "currency": "USD",
}
dates = ["2026-11-20", "2027-11-22", "2028-11-20", "2029-11-20"]

spv_cln = tq.Trade.structured(
    {
        "schema_version": 1,
        "trade_id": "SPV-CLN-3Y",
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
bank_cln = tq.Trade.structured(
    {
        "schema_version": 1,
        "trade_id": "BANK-CLN-3Y",
        "product_category": "credit",
        "setup": setup,
        "spec": {
            "type": "credit_linked_note",
            "reference_credit": ref_key,
            "reference_recovery": 0.40,
            "issuer_credit": [iss_key, 0.40],
            "notional": 10_000_000.0,
            "coupon_or_spread": 0.0535,
            "is_floating_spread": False,
            "schedule_dates": dates,
        },
    },
    [],
)

pv_spv = spv_cln.valuation(market).pv
pv_bnk = bank_cln.valuation(market).pv
wedge = pv_bnk - pv_spv

print(f"Collateralized SPV CLN PV    : {pv_spv:,.2f} USD")
print(f"Bank-Issued Dual-Default PV  : {pv_bnk:,.2f} USD")
print(f"Issuer Credit Risk Discount  : {wedge:+,.2f} USD")
