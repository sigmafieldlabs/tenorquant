import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:1Y": 0.0420,
        "USD.SOFR.OIS:3Y": 0.0402,
        "USD.SOFR.OIS:5Y": 0.0392,
        "CDS.ACME.SNRFOR.USD.XR14:1Y": 0.0075,
        "CDS.ACME.SNRFOR.USD.XR14:3Y": 0.0110,
        "CDS.ACME.SNRFOR.USD.XR14:5Y": 0.0145,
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
    ],
)

tenors = [("2027-12-20", "1Y"), ("2029-12-20", "3Y"), ("2031-12-20", "5Y")]
for dt, lbl in tenors:
    q_surv = market.survival_probability("ACME.SNRFOR.USD.XR14", dt) * 100.0
    print(f"ACME {lbl} IMM Survival Q(0, {dt}) : {q_surv:.3f}%")

cds_5y = tq.Trade.cds(
    "ACME-CDS-5Y",
    "ACME.SNRFOR.USD.XR14",
    "2031-12-20",
    notional=10_000_000.0,
    coupon=0.0100,
    recovery_rate=0.40,
    protection_buyer=True,
)
val = cds_5y.valuation(market)
par_bp = (val.par_rate_or_spread or 0.0) * 10_000.0
print(
    f"5Y CDS (100bp Cpn) Upfront PV : {val.pv:+,.2f} USD | Par {par_bp:.2f} bp"
)
risk = cds_5y.risk(market)
print(risk)
risk.show()
