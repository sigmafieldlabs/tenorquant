import tenorquant as tq

csv_quotes = "\n".join(
    [
        "instrument,value",
        "USD.SOFR.OIS:1M,0.0445",
        "USD.SOFR.OIS:3M,0.0440",
        "ZERO:BRL.NDF.IMPL:1M,0.1110",
        "ZERO:BRL.NDF.IMPL:3M,0.1120",
        "FX.SPOT:USDBRL,5.8000",
        "FIXING:PTAX.USDBRL:2026-11-20,6.0500",
    ]
)
quotes = tq.Quotes.from_csv("2026-11-20", csv_quotes)
market = tq.Market.calibrate(
    quotes,
    allow_provisional=True,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["1M", "3M"],
        },
        {
            "type": "direct_rate_curve",
            "curve_id": "BRL.NDF.IMPL",
            "currency": "BRL",
            "is_discount_default": True,
            "input_kind": "zero_rate",
            "compounding": "continuous",
            "pillars": ["1M", "3M"],
        },
        {"type": "fx_spot", "pair": "USDBRL"},
    ],
)

fixed_today = tq.Trade.from_payload(
    "NDF-FIXED-TODAY",
    {
        "type": "fx_ndf",
        "pair": "USDBRL",
        "fixing_index": "PTAX.USDBRL",
        "settlement_or_tenor": "2026-11-24",
        "base_notional": 10_000_000.0,
        "fixed_forward": 5.8000,
        "long_base": True,
    },
)
val_fix = fixed_today.valuation(market)
risk_fix = fixed_today.risk(market)
spot_d = sum(
    float(v)
    for k, v in zip(risk_fix.quote_keys, risk_fix.delta)
    if k == "FX.SPOT:USDBRL"
)

print(
    f"Fixed PTAX=6.0500 NDF (K=5.8000) : PV {val_fix.pv:+,.2f} "
    f"{val_fix.currency}"
)
print(f"Post-fixing USDBRL spot delta    : {spot_d:+.2f} USD/bp")
