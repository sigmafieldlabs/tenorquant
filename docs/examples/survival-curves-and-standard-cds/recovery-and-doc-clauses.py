import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:1Y": 0.0420,
        "USD.SOFR.OIS:3Y": 0.0402,
        "USD.SOFR.OIS:5Y": 0.0392,
        "CDS.ACME.SNRFOR.USD.XR14:1Y": 0.0180,
        "CDS.ACME.SNRFOR.USD.XR14:3Y": 0.0240,
        "CDS.ACME.SNRFOR.USD.XR14:5Y": 0.0285,
    },
)

for rec, tier_lbl in [(0.40, "Senior 40% R"), (0.20, "Subord 20% R")]:
    mkt = tq.Market.calibrate(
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
                "recovery_rate": rec,
            },
        ],
    )
    cds = tq.Trade.cds(
        "ACME-5Y",
        "ACME.SNRFOR.USD.XR14",
        "2031-12-20",
        notional=10_000_000.0,
        coupon=0.0100,
        recovery_rate=rec,
        protection_buyer=True,
    )
    q5 = mkt.survival_probability("ACME.SNRFOR.USD.XR14", "2031-12-20") * 100.0
    bk_risk = tq.Book.from_trades([cds]).risk(mkt, reporting_currency="USD")
    jtd = bk_risk.total_jump_to_default or 0.0
    print(
        f"{tier_lbl} | 5Y Surv {q5:.2f}% | Upfront {bk_risk.pv:+,.2f} | "
        f"JTD {jtd:+,.2f} USD"
    )
