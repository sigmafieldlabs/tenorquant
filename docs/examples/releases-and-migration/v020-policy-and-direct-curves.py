import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "ZERO:USD.DIRECT:1Y": 0.0420,
        "ZERO:USD.DIRECT:2Y": 0.0410,
        "ZERO:USD.DIRECT:5Y": 0.0400,
        "HAZARD:ACME.SNRFOR.USD.XR14:1Y": 0.0110,
        "HAZARD:ACME.SNRFOR.USD.XR14:3Y": 0.0135,
        "HAZARD:ACME.SNRFOR.USD.XR14:5Y": 0.0160,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "direct_rate_curve",
            "curve_id": "USD.DIRECT",
            "currency": "USD",
            "is_discount_default": True,
            "input_kind": "zero_rate",
            "compounding": "continuous",
            "interpolation": "linear_zero_rate",
            "pillars": ["1Y", "2Y", "5Y"],
        },
        {
            "type": "direct_credit_curve",
            "credit_id": "ACME.SNRFOR.USD.XR14",
            "input_kind": "hazard_rate",
            "recovery_rate": 0.40,
            "pillars": ["1Y", "3Y", "5Y"],
        },
    ],
)

ois_csa = tq.Trade.ois(
    "USD-OIS-5Y",
    "USD.SOFR.OIS",
    "5Y",
    notional=10_000_000.0,
    fixed_rate=0.0365,
    pay_fixed=True,
)
ois_funded = ois_csa.with_policy(
    {
        "curve_framework": "default",
        "funding_mode": "discount_on_funding",
        "funding_spread": 0.0080,
    }
)

pv_csa = ois_csa.valuation(market).pv
pv_fnd = ois_funded.valuation(market).pv
print(f"CSA-discounted 5Y OIS PV     : {pv_csa:+,.2f} USD")
print(f"Treasury-funded (+80bp) PV   : {pv_fnd:+,.2f} USD")
print(f"Implied +80bp funding cost   : {pv_csa - pv_fnd:+,.2f} USD")

risk = ois_funded.risk(market)
print(risk)
risk.show()
