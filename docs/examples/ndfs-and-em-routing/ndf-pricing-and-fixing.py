import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:3M": 0.0440,
        "USD.SOFR.OIS:6M": 0.0430,
        "USD.SOFR.OIS:1Y": 0.0418,
        "ZERO:BRL.NDF.IMPL:3M": 0.1120,
        "ZERO:BRL.NDF.IMPL:6M": 0.1145,
        "ZERO:BRL.NDF.IMPL:1Y": 0.1170,
        "FX.SPOT:USDBRL": 5.8000,
    },
)
market = tq.Market.calibrate(
    quotes,
    allow_provisional=True,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["3M", "6M", "1Y"],
        },
        {
            "type": "direct_rate_curve",
            "curve_id": "BRL.NDF.IMPL",
            "currency": "BRL",
            "is_discount_default": True,
            "input_kind": "zero_rate",
            "compounding": "continuous",
            "pillars": ["3M", "6M", "1Y"],
        },
        {"type": "fx_spot", "pair": "USDBRL"},
    ],
)

ndf_6m = tq.Trade.from_payload(
    "USDBRL-NDF-6M",
    {
        "type": "fx_ndf",
        "pair": "USDBRL",
        "settlement_or_tenor": "6M",
        "base_notional": 10_000_000.0,
        "fixed_forward": 5.9500,
        "long_base": True,
    },
)
val = ndf_6m.valuation(market)
par_ndf = val.par_rate_or_spread or 0.0

print(
    f"6M USDBRL NDF (K=5.9500) : PV {val.pv:+,.2f} {val.currency} | "
    f"Par NDF {par_ndf:.4f}"
)
risk = ndf_6m.risk(market)
print(risk)
risk.show()
