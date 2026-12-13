import tenorquant as tq

quotes = tq.Quotes.from_pairs(
    "2026-11-20",
    {
        "USD.SOFR.OIS:1Y": 0.0420,
        "USD.SOFR.OIS:2Y": 0.0405,
        "USD.SOFR.OIS:3Y": 0.0398,
        "USD.SOFR.OIS:5Y": 0.0392,
        "CAP:USD.SOFR.OIS:1Y:0.04": 0.0078,
        "CAP:USD.SOFR.OIS:2Y:0.04": 0.0084,
        "CAP:USD.SOFR.OIS:3Y:0.04": 0.0088,
        "CAP:USD.SOFR.OIS:5Y:0.04": 0.0091,
    },
)
market = tq.Market.calibrate(
    quotes,
    stages=[
        {
            "type": "rate_curve",
            "convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "2Y", "3Y", "5Y"],
        },
        {
            "type": "caplet_surface",
            "convention": "USD.SOFR.OIS",
            "tenors": ["1Y", "2Y", "3Y", "5Y"],
            "strike": 0.04,
            "model": {"type": "normal"},
        },
    ],
)

cap_400 = tq.Trade.from_payload(
    "CAP-5Y-400",
    {
        "type": "cap_floor",
        "convention": "USD.SOFR.OIS",
        "tenor": "5Y",
        "notional": 10_000_000.0,
        "cap_strike": 0.0400,
        "long": True,
    },
)
flr_400 = tq.Trade.from_payload(
    "FLR-5Y-400",
    {
        "type": "cap_floor",
        "convention": "USD.SOFR.OIS",
        "tenor": "5Y",
        "notional": 10_000_000.0,
        "floor_strike": 0.0400,
        "long": True,
    },
)
flr_350 = tq.Trade.from_payload(
    "FLR-5Y-350",
    {
        "type": "cap_floor",
        "convention": "USD.SOFR.OIS",
        "tenor": "5Y",
        "notional": 10_000_000.0,
        "floor_strike": 0.0350,
        "long": True,
    },
)
collar = tq.Trade.from_payload(
    "COLLAR-5Y",
    {
        "type": "cap_floor",
        "convention": "USD.SOFR.OIS",
        "tenor": "5Y",
        "notional": 10_000_000.0,
        "cap_strike": 0.0400,
        "floor_strike": 0.0350,
        "long": True,
    },
)
swap_400 = tq.Trade.ois(
    "OIS-5Y-400",
    "USD.SOFR.OIS",
    "5Y",
    notional=10_000_000.0,
    fixed_rate=0.0400,
    pay_fixed=True,
)

pv_cap = cap_400.valuation(market).pv
pv_flr4 = flr_400.valuation(market).pv
pv_flr35 = flr_350.valuation(market).pv
pv_col = collar.valuation(market).pv
pv_swp = swap_400.valuation(market).pv
col_err = abs(pv_col - (pv_cap - pv_flr35))

print(f"5Y 4.00% Cap PV            : {pv_cap:+,.2f} USD")
print(f"5Y 4.00% Floor PV          : {pv_flr4:+,.2f} USD")
print(f"Cap - Floor (4.00% K)      : {pv_cap - pv_flr4:+,.2f} USD")
print(f"5Y 4.00% Payer OIS PV      : {pv_swp:+,.2f} USD")
print(
    f"4.00%/3.50% Collar PV      : {pv_col:+,.2f} USD "
    f"(decomp diff {col_err:.2f} USD)"
)
