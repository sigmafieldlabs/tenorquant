import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:1Y": 0.0420,
        "USD.SOFR.OIS:3Y": 0.0402,
        "USD.SOFR.OIS:5Y": 0.0392,
        "CDS.ACME.SNRFOR.USD.XR14:1Y": 0.0070,
        "CDS.ACME.SNRFOR.USD.XR14:3Y": 0.0095,
        "CDS.ACME.SNRFOR.USD.XR14:5Y": 0.0120,
        "HAZARD:BETA.SNRFOR.USD.XR14:1Y": 0.0100,
        "HAZARD:BETA.SNRFOR.USD.XR14:3Y": 0.0130,
        "HAZARD:BETA.SNRFOR.USD.XR14:5Y": 0.0155,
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
        {
            "type": "cds_curve",
            "credit_id": "ACME.SNRFOR.USD.XR14",
            "terms": ["1Y", "3Y", "5Y"],
            "running_coupon": 0.01,
            "recovery_rate": 0.40,
        },
        {
            "type": "direct_credit_curve",
            "credit_id": "BETA.SNRFOR.USD.XR14",
            "input_kind": "hazard_rate",
            "recovery_rate": 0.40,
            "pillars": ["1Y", "3Y", "5Y"],
        },
    ],
)

cdx = tq.Trade.from_payload(
    "CDX-IG43-5Y",
    {
        "type": "credit_index",
        "family": "CDX.NA.IG",
        "series": 43,
        "version": 1,
        "currency": "USD",
        "maturity_or_tenor": "2031-12-20",
        "notional": 20_000_000.0,
        "coupon": 0.0100,
        "quoted_index_spread": 0.0092,
        "constituents": [
            ["ACME.SNRFOR.USD.XR14", 0.50, 0.40],
            ["BETA.SNRFOR.USD.XR14", 0.50, 0.40],
        ],
        "protection_buyer": True,
    },
)
val = cdx.valuation(market)
par_bp = (val.par_rate_or_spread or 0.0) * 10_000.0
skew_bp = 92.0 - par_bp

print(
    f"Intrinsic CDX Par Spread : {par_bp:.2f} bps | "
    f"Index Skew vs 92bp Quote : {skew_bp:+.2f} bps"
)
risk = cdx.risk(market)
print(risk)
risk.show()
